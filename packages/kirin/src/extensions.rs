//! Extension commands in the desktop.
//!
//! At startup, Kirin reads the manifests of the extensions in the extensions folder on a worker and
//! registers a command for every command that an extension offers. The commands are listed in the
//! command palette with the name of their extension. `kirin_app::extensions` runs them.
//!
//! Running a command first asks the user for the permissions that the extension declares and that
//! were not granted yet. The command then runs on a worker while its project is busy, so the
//! knowledge it reads is still current when its changes are committed. One extension command runs
//! at a time, and Cancel extension command stops it.

use std::borrow::Cow;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use kirin_app::commands::{self, Command, ProvidedText, Requirement, Target};
use kirin_app::extensions::{
    self, Cancellation, Extension, Host, Invocation, Level, Permission, Ran, Report, Run, RunError,
    folder,
};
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
    tasks::run(async move {
        let (found, broken) = zgui::reactive::blocking(|| {
            extensions::discover(&Host::discover(), &folder(), &Cancellation::default())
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
                register_command(Arc::clone(&extension), index, running);
            }
        }
    });
}

// Registers command `index` of `extension` as `extension.<extension ID>.<command ID>`.
fn register_command(
    extension: Arc<Extension>,
    index: usize,
    running: RwSignal<Option<Cancellation>, LocalStorage>,
) {
    let manifest = &extension.manifest;
    let offered = &manifest.commands[index];
    let command = Command {
        id: Cow::Owned(format!("extension.{}.{}", manifest.id, offered.id)),
        requires: &[Requirement::Program, Requirement::Knowledge],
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
                ask_then_run(workspace, Arc::clone(&extension), index, running);
            }
        },
        move |_| match running.with(Option::is_some) {
            true => CommandState::disabled(tr!("extension-already-running")),
            false => CommandState::READY,
        },
    );
}

// Asks for the permissions that the extension declares and that the user has not granted, then
// runs the command. A permission that the user declines stays ungranted, and the extension's calls
// that need it fail.
fn ask_then_run(
    workspace: Workspace,
    extension: Arc<Extension>,
    index: usize,
    running: RwSignal<Option<Cancellation>, LocalStorage>,
) {
    let prefs = App::get().prefs;
    let manifest = &extension.manifest;
    let granted: Vec<Permission> = prefs.values.with_untracked(|values| {
        values
            .extension_grants
            .get(&manifest.id)
            .cloned()
            .unwrap_or_default()
    });
    let missing: Vec<Permission> = manifest
        .permissions
        .iter()
        .copied()
        .filter(|permission| !granted.contains(permission))
        .collect();
    if missing.is_empty() {
        start(workspace, &extension, index, granted, running);
        return;
    }
    let list = missing
        .iter()
        .map(|permission| permission_text(*permission))
        .collect::<Vec<_>>()
        .join(", ");
    let choice = |label: String, emphasis: Emphasis, allow: bool| {
        let extension = Arc::clone(&extension);
        let granted = granted.clone();
        let missing = missing.clone();
        Choice {
            label,
            emphasis,
            run: std::rc::Rc::new(move || {
                let mut granted = granted.clone();
                if allow {
                    granted.extend(missing.iter().copied());
                    let id = extension.manifest.id.clone();
                    let saved = granted.clone();
                    prefs.edit(move |values| {
                        values.extension_grants.insert(id, saved);
                    });
                }
                start(workspace, &extension, index, granted, running);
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

// Runs command `index` on the active program of `workspace` with the permissions in `granted`.
fn start(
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
    let Some(knowledge) = crate::project::knowledge::document(&image) else {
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

    // The worker writes the latest progress here, and the UI copies it into the status bar.
    let progress: Arc<Mutex<Option<String>>> = Arc::default();
    let invocation = invocation(&context.selection);
    let extension = Arc::clone(extension);
    let reported = Arc::clone(&progress);
    let edit = crate::project::knowledge::edit(&image, move || {
        let command = &extension.manifest.commands[index];
        let result = extensions::run(
            &Host::discover(),
            Run {
                extension: &extension,
                command,
                invocation,
                program: &context.program,
                references: &context.references,
                knowledge: &knowledge,
                granted: &granted,
            },
            &cancel,
            |report| record(&extension.manifest.id, report, &reported),
        );
        Ok(match result {
            Ok(Ran {
                message,
                knowledge: Some(edited),
            }) => (Arc::new(edited), Ok(message)),
            Ok(Ran {
                message,
                knowledge: None,
            }) => (knowledge, Ok(message)),
            Err(error) => (knowledge, Err(error)),
        })
    });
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
        let result = edit.await;
        running.set(None);
        let _ = poll.await;
        App::get().hub.set_activity(ACTIVITY, None);
        let frame = workspace.frame;
        match result {
            Ok(Ok(Some(message))) => frame.toast(Tone::Info, message),
            Ok(Ok(None)) => frame.toast(Tone::Info, tr!("extension-finished", command = label)),
            Ok(Err(RunError::Cancelled)) => {}
            Ok(Err(RunError::Failed(reason))) | Err(reason) => frame.toast(
                Tone::Error,
                tr!("extension-failed", command = label, reason = reason),
            ),
        }
    });
}

// Returns where the user ran a command: the cursor, and the selected ranges if there are any.
fn invocation(selection: &Selection) -> Invocation {
    Invocation {
        address: selection.location().virtual_address,
        selection: selection.byte_ranges().unwrap_or_default(),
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
