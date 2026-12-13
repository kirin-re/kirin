//! Extension commands in the desktop.
//!
//! At startup, Kirin reads the manifests of the extensions in the extensions folder on a worker and
//! registers a command for every command that an extension offers. The commands are listed in the
//! command palette with the name of their extension. `kirin_app::extensions` runs them.
//!
//! Running a command first asks the user for the permissions that the extension declares and that
//! were not granted yet (or re-asks if a different `.wasm` file name claims an already-granted
//! ID). The command runs on a worker against a snapshot without blocking the project, and commits
//! its staged edits onto the latest knowledge with conflict checking (RFC 0007).

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use kirin_app::commands::{self, Command, ProvidedText, Requirement, Target};
use kirin_app::extensions::{
    self, AppliesTo, Cancellation, Extension, Host, Invocation, InvocationSource, Level,
    Permission, Ran, Report, Run, RunError, Subject, folder,
};
use kirin_app::preferences::ExtensionGrant;
use kirin_core::Selection;
use zgui::prelude::*;

use crate::state::App;
use crate::state::commands::CommandState;
use crate::state::tasks;
use crate::widgets::alerts::Tone;
use crate::workspace::frame::Workspace;
use crate::workspace::prompt::{Choice, Emphasis, Prompt};
use crate::workspace::workspaces::Workspaces;

/// Activity owner of the running extension command in the status bar.
const ACTIVITY: u64 = u64::MAX - 2;

/// Registers Cancel extension command and starts loading the installed extensions.
pub fn register() {
    let app = App::get();
    let host = Host::discover();
    let running: RwSignal<Option<Cancellation>, LocalStorage> = RwSignal::new_local(None);
    app.commands.register_with_state(
        &commands::CANCEL_EXTENSION,
        move |_| {
            if let Some(cancel) = running.get_untracked() {
                cancel.cancel();
            }
        },
        move |_| match running.with(Option::is_some) {
            true => CommandState::READY,
            false => CommandState::disabled(tr!("extension-none-running")),
        },
    );
    let discovery_host = host.clone();
    tasks::run(async move {
        let (found, broken) = zgui::reactive::blocking(move || {
            extensions::discover(&discovery_host, &folder(), &Cancellation::default())
        })
        .await;
        for broken in broken {
            log::warn!(
                target: "kirin::extension",
                "{} did not load: {}",
                broken.path.display(),
                broken.reason
            );
        }
        for extension in found {
            log::info!(
                target: "kirin::extension",
                "Loaded {} {} from {}",
                extension.manifest.id,
                extension.manifest.version,
                extension.path.display()
            );
            let extension = Arc::new(extension);
            for index in 0..extension.manifest.commands.len() {
                register_command(host.clone(), Arc::clone(&extension), index, running);
            }
        }
    });
}

fn requirements_for(applies_to: AppliesTo) -> &'static [Requirement] {
    match applies_to {
        AppliesTo::Always => &[],
        AppliesTo::Program => &[Requirement::Program],
        AppliesTo::Function => &[Requirement::InFunction],
        AppliesTo::Selection => &[Requirement::Selection],
    }
}

// Registers command `index` of `extension` as `extension.<extension ID>.<command ID>`.
fn register_command(
    host: Host,
    extension: Arc<Extension>,
    index: usize,
    running: RwSignal<Option<Cancellation>, LocalStorage>,
) {
    let manifest = &extension.manifest;
    let offered = &manifest.commands[index];
    let command = Command {
        id: Cow::Owned(format!("extension.{}.{}", manifest.id, offered.id)),
        requires: requirements_for(offered.applies_to),
        target: Target::MainWindow,
        discards_edits: false,
        provided: Some(Arc::new(ProvidedText {
            label: tr!(
                "extension-command",
                extension = manifest.name.as_str(),
                command = offered.label.as_str()
            ),
            description: offered.description.clone(),
        })),
    };
    App::get().commands.register_with_state(
        &command,
        move |invocation| {
            if let Some(workspace) = Workspaces::get().workspace_untracked(invocation.window) {
                ask_then_run(host.clone(), workspace, Arc::clone(&extension), index, running);
            }
        },
        move |_| match running.with(Option::is_some) {
            true => CommandState::disabled(tr!("extension-already-running")),
            false => CommandState::READY,
        },
    );
}

fn component_file_name(extension: &Extension) -> String {
    extension
        .path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

// Asks for the permissions that the extension declares and that the user has not granted, then
// runs the command. A different `.wasm` file name claiming an already-granted ID is treated as
// unconfirmed so one file cannot silently impersonate another.
fn ask_then_run(
    host: Host,
    workspace: Workspace,
    extension: Arc<Extension>,
    index: usize,
    running: RwSignal<Option<Cancellation>, LocalStorage>,
) {
    let prefs = App::get().prefs;
    let manifest = &extension.manifest;
    let file_name = component_file_name(&extension);
    let granted: Vec<Permission> = prefs.values.with_untracked(|values| {
        match values.extension_grants.get(&manifest.id) {
            Some(record) if record.file_name.is_empty() || record.file_name == file_name => {
                record.permissions.clone()
            }
            _ => Vec::new(),
        }
    });
    let missing: Vec<Permission> = manifest
        .permissions
        .iter()
        .copied()
        .filter(|permission| !granted.contains(permission))
        .collect();
    if missing.is_empty() {
        start(host, workspace, &extension, index, granted, running);
        return;
    }
    let list = missing
        .iter()
        .map(|permission| permission_text(*permission))
        .collect::<Vec<_>>()
        .join(", ");
    let choice = |label: String, emphasis: Emphasis, allow: bool| {
        let host = host.clone();
        let extension = Arc::clone(&extension);
        let granted = granted.clone();
        let missing = missing.clone();
        let file_name = file_name.clone();
        Choice {
            label,
            emphasis,
            run: std::rc::Rc::new(move || {
                let mut granted = granted.clone();
                if allow {
                    granted.extend(missing.iter().copied());
                    granted.sort();
                    granted.dedup();
                    let id = extension.manifest.id.clone();
                    let record = ExtensionGrant {
                        permissions: granted.clone(),
                        file_name: file_name.clone(),
                        sha256: extension.sha256.clone(),
                    };
                    prefs.edit(move |values| {
                        values.extension_grants.insert(id, record);
                    });
                }
                start(host.clone(), workspace, &extension, index, granted, running);
            }),
        }
    };
    workspace.frame.ask(Prompt {
        title: tr!(
            "extension-permission-title",
            extension = manifest.name.as_str()
        ),
        description: tr!(
            "extension-permission-description",
            extension = manifest.name.as_str(),
            permissions = list
        ),
        choices: vec![
            choice(tr!("extension-permission-deny"), Emphasis::Secondary, false),
            choice(tr!("extension-permission-allow"), Emphasis::Primary, true),
        ],
        dismiss: None,
    });
}

fn permission_text(permission: Permission) -> String {
    match permission {
        Permission::EditProject => tr!("extension-permission-edit-project"),
    }
}

// Runs command `index` on a snapshot of the active program without marking the project busy, then
// commits staged edits onto the latest knowledge with conflict checking (RFC 0007).
fn start(
    host: Host,
    workspace: Workspace,
    extension: &Arc<Extension>,
    index: usize,
    granted: Vec<Permission>,
    running: RwSignal<Option<Cancellation>, LocalStorage>,
) {
    let app = App::get();
    let Some(context) = workspace.active_context() else {
        return;
    };
    let image = context.program.image.clone();
    let Some(snapshot) = crate::project::knowledge::snapshot(&image) else {
        workspace
            .frame
            .toast(Tone::Warning, tr!("extension-project-busy"));
        return;
    };
    if running.with_untracked(Option::is_some) {
        return;
    }
    let cancel = Cancellation::default();
    running.set(Some(cancel.clone()));
    let label = extension.manifest.commands[index].label.clone();
    app.hub.set_activity(
        ACTIVITY,
        Some(tr!("extension-running", command = label.as_str())),
    );

    let stored_prefs: Option<BTreeMap<String, serde_json::Value>> = app
        .prefs
        .values
        .with_untracked(|values| values.extension_preferences.get(&extension.manifest.id).cloned());

    // The worker writes the latest progress here, and the UI copies it into the status bar.
    let progress: Arc<Mutex<Option<String>>> = Arc::default();
    let invocation = invocation(&context.selection);
    let extension = Arc::clone(extension);
    let reported = Arc::clone(&progress);
    let cancel_worker = cancel.clone();

    let shown = label.clone();
    let poll = tasks::run_with_reply(async move {
        while running.with_untracked(Option::is_some) {
            if let Some(text) = progress.lock().expect("progress lock").clone() {
                App::get().hub.set_activity(
                    ACTIVITY,
                    Some(tr!(
                        "extension-progress",
                        command = shown.as_str(),
                        progress = text
                    )),
                );
            }
            tasks::sleep(Duration::from_millis(200)).await;
        }
    });

    tasks::run(async move {
        let staged = zgui::reactive::blocking(move || {
            let command = &extension.manifest.commands[index];
            extensions::run_on_snapshot(
                &host,
                Run {
                    extension: &extension,
                    command,
                    invocation,
                    program: &context.program,
                    references: &context.references,
                    knowledge: &snapshot,
                    granted: &granted,
                    preferences: stored_prefs.as_ref(),
                    storage_folder: None,
                },
                &cancel_worker,
                |report| record(&extension.manifest.id, report, &reported),
            )
        })
        .await;

        let outcome: Result<Option<String>, RunError> = match staged {
            Ok(staged) if staged.has_project_changes() => {
                match crate::project::knowledge::document(&image) {
                    Some(latest) => {
                        let committed = crate::project::knowledge::edit(&image, move || {
                            let res = extensions::commit_staged(&latest, staged);
                            Ok(match res {
                                Ok(Ran {
                                    message,
                                    knowledge: Some(edited),
                                }) => (Arc::new(edited), Ok(message)),
                                Ok(Ran {
                                    message,
                                    knowledge: None,
                                }) => (latest, Ok(message)),
                                Err(error) => (latest, Err(error)),
                            })
                        })
                        .await;
                        match committed {
                            Ok(result) => result,
                            Err(reason) => Err(RunError::Failed(reason)),
                        }
                    }
                    None => Err(RunError::Failed(tr!("extension-project-busy"))),
                }
            }
            Ok(staged) => {
                // Only user storage (or no edits) — commit user storage without touching project.
                let committed = zgui::reactive::blocking(move || {
                    staged.storage.commit_user().map_err(RunError::Failed)?;
                    Ok(staged.message)
                })
                .await;
                committed
            }
            Err(error) => Err(error),
        };

        running.set(None);
        let _ = poll.await;
        App::get().hub.set_activity(ACTIVITY, None);
        let frame = workspace.frame;
        match outcome {
            Ok(Some(message)) => frame.toast(Tone::Info, message),
            Ok(None) => frame.toast(Tone::Info, tr!("extension-finished", command = label)),
            Err(RunError::Cancelled) => {}
            Err(RunError::Failed(reason)) => frame.toast(
                Tone::Error,
                tr!("extension-failed", command = label, reason = reason),
            ),
        }
    });
}

// Returns what the user targeted: the selected ranges if any, otherwise the cursor address.
fn invocation(selection: &Selection) -> Invocation {
    let subject = match selection.byte_ranges() {
        Some(ranges) if !ranges.is_empty() => Subject::Selection(ranges),
        _ => Subject::Address(selection.location().virtual_address),
    };
    Invocation {
        subject,
        source: InvocationSource::Palette,
    }
}

// Writes a log line of the extension `id` to Kirin's log, or keeps its progress for the status
// bar.
fn record(id: &str, report: Report, progress: &Mutex<Option<String>>) {
    match report {
        Report::Log { level, text } => {
            let level = match level {
                Level::Debug => log::Level::Debug,
                Level::Info => log::Level::Info,
                Level::Warning => log::Level::Warn,
                Level::Error => log::Level::Error,
            };
            log::log!(target: "kirin::extension", level, "{id}: {text}");
        }
        Report::Progress {
            done,
            total,
            message,
        } => {
            let text = if total == 0 {
                tr!("extension-progress-count", message = message, done = done)
            } else {
                tr!(
                    "extension-progress-share",
                    message = message,
                    done = done,
                    total = total
                )
            };
            *progress.lock().expect("progress lock") = Some(text);
        }
    }
}
