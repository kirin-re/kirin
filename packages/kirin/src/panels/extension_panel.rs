//! Dockable extension panels (RFC 0011).
//!
//! Each panel declared in an extension's manifest is registered as a panel kind
//! (`extension.<extension-id>.<panel-id>`) owned by [`Owner::Extension`], along with a
//! `"Show <title>"` command in the command palette and Extensions menu.
//!
//! Open panels pin their extension's lazy-resident host alive (preventing idle shutdown and soft
//! memory recycling), process events sequentially with `panel-rows` priority, follow the active
//! program cursor when `follows_cursor` is true, and show a busy state while a command of the
//! same extension runs.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use kirin_app::commands::{Command, ProvidedText, Target};
use kirin_app::extensions::{
    self, Cancellation, Extension, Host, MenuPlace, Panel, PanelContext, PanelEvent,
    PanelPlacement, PanelQueue, PanelWork, Permission, Ran, RunError, TableSort, ViewTree,
    panel_kind_id, show_panel_command_id,
};
use kirin_app::navigation::PanelId;
use serde::{Deserialize, Serialize};
use zgui::prelude::*;
use zgui::reactive::{RenderEffect, on_cleanup_local};
use zgui_ui::prelude::*;

use crate::extensions::{ExtensionManager, PanelNotice};
use crate::state::App;
use crate::state::commands::CommandState;
use crate::state::hub::{Reveal, WindowKey};
use crate::state::menus::MenuContribution;
use crate::state::owner::Owner;
use crate::state::panels::{KindSpec, PanelKind, Placement};
use crate::state::tasks;
use crate::widgets::extension_ui::{TableWindow, UiCallbacks, render_tree};
use crate::workspace::panel_kinds::kind_name;
use crate::workspace::workspaces::Workspaces;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct SavedPanelState {
    #[serde(default)]
    state: Option<String>,
}

/// Reactive state of one open extension panel instance, stored under its panel reactive owner.
#[derive(Clone)]
struct ExtensionPanelModel {
    extension: Arc<Extension>,
    panel: Panel,
    host: Host,
    window: RwSignal<Option<WindowKey>, LocalStorage>,
    tree: RwSignal<Option<ViewTree>, LocalStorage>,
    error: RwSignal<Option<String>, LocalStorage>,
    in_flight: RwSignal<bool, LocalStorage>,
    expanded_trees: RwSignal<HashSet<String>, LocalStorage>,
    table_windows: RwSignal<HashMap<String, TableWindow>, LocalStorage>,
    saved_state: RwSignal<Option<String>, LocalStorage>,
    queue: StoredValue<Rc<RefCell<PanelQueue>>, LocalStorage>,
    last_cursor: RwSignal<Option<u64>, LocalStorage>,
    last_notice_seq: RwSignal<u64, LocalStorage>,
    cancel: StoredValue<Cancellation, LocalStorage>,
}

impl ExtensionPanelModel {
    fn new(
        extension: Arc<Extension>,
        panel: Panel,
        host: Host,
        initial_state: Option<String>,
    ) -> Self {
        host.pin(&extension.path);
        let cancel = Cancellation::default();
        let model = Self {
            extension: Arc::clone(&extension),
            panel: panel.clone(),
            host: host.clone(),
            window: RwSignal::new_local(None),
            tree: RwSignal::new_local(None),
            error: RwSignal::new_local(None),
            in_flight: RwSignal::new_local(false),
            expanded_trees: RwSignal::new_local(HashSet::new()),
            table_windows: RwSignal::new_local(HashMap::new()),
            saved_state: RwSignal::new_local(initial_state),
            queue: StoredValue::new_local(Rc::new(RefCell::new(PanelQueue::default()))),
            last_cursor: RwSignal::new_local(None),
            last_notice_seq: RwSignal::new_local(0),
            cancel: StoredValue::new_local(cancel.clone()),
        };

        // Unpin the resident host and notify `close-panel` when this panel's reactive scope drops.
        let close_host = host;
        let close_ext = extension;
        let close_panel = panel;
        let close_cancel = cancel;
        on_cleanup_local(move || {
            close_cancel.cancel();
            close_host.unpin(&close_ext.path);
            let h = close_host.clone();
            let path = close_ext.path.clone();
            let panel_id = close_panel.id.clone();
            tasks::run(async move {
                zgui::reactive::blocking(move || {
                    extensions::close_panel_best_effort(&h, &path, &panel_id);
                })
                .await;
            });
        });

        model
    }

    fn workspace(&self) -> Option<crate::workspace::frame::Workspace> {
        let workspaces = Workspaces::get();
        if let Some(win) = self.window.get_untracked()
            && let Some(ws) = workspaces.workspace_untracked(win)
        {
            return Some(ws);
        }
        workspaces.frontmost()
    }

    fn enqueue(&self, work: PanelWork) {
        self.queue.with_value(|q| q.borrow_mut().push(work));
        self.pump_queue();
    }

    fn open_now(&self) {
        if self.in_flight.get_untracked() {
            return;
        }
        let Some(ws) = self.workspace() else {
            self.error.set(Some(tr!("extension-panel-no-program")));
            return;
        };
        let Some(context) = ws.active_context() else {
            self.error.set(Some(tr!("extension-panel-no-program")));
            return;
        };
        let image = context.program.image.clone();
        let Some(snapshot) = crate::project::knowledge::snapshot(&image) else {
            self.error.set(Some(tr!("extension-project-busy")));
            return;
        };

        self.in_flight.set(true);
        self.error.set(None);
        let model = self.clone();
        let host = self.host.clone();
        let extension = Arc::clone(&self.extension);
        let panel = self.panel.clone();
        let saved = self.saved_state.get_untracked();
        let granted = granted_for(&extension.manifest.id);
        let stored_prefs = stored_prefs_for(&extension.manifest.id);
        let cancel = self.cancel.with_value(Cancellation::clone);
        let window_id = ws.frame.window_id();

        tasks::run(async move {
            let (dialog_sender, dialog_runner) = crate::extension_dialogs::bridge();
            let dialog_task =
                tasks::run_with_reply(dialog_runner.drive(window_id, cancel.clone()));
            let cancel_worker = cancel.clone();
            let res = zgui::reactive::blocking(move || {
                let mut answer_dialog =
                    |req, c: &Cancellation| dialog_sender.answer(req, c);
                extensions::open_panel_on_snapshot(
                    &host,
                    PanelContext {
                        extension: &extension,
                        panel: &panel,
                        program: &context.program,
                        references: &context.references,
                        knowledge: &snapshot,
                        granted: &granted,
                        preferences: stored_prefs.as_ref(),
                        storage_folder: None,
                        dialogs: Some(&mut answer_dialog),
                    },
                    saved,
                    &cancel_worker,
                    |_| {},
                )
            })
            .await;
            let _ = dialog_task.await;

            match res {
                Ok(staged_tree) => {
                    if let Err(err) = commit_panel_edits(&image, staged_tree.staged).await {
                        model.error.set(Some(err));
                    } else {
                        model.table_windows.update(HashMap::clear);
                        model.tree.set(Some(staged_tree.tree));
                        model.error.set(None);
                    }
                }
                Err(RunError::Cancelled) => {}
                Err(RunError::Failed(reason)) => {
                    model.error.set(Some(reason));
                }
            }
            model.in_flight.set(false);
            model.pump_queue();
        });
    }

    fn reload(&self) {
        self.queue.with_value(|q| q.borrow_mut().clear());
        self.table_windows.update(HashMap::clear);
        self.error.set(None);
        let host = self.host.clone();
        let path = self.extension.path.clone();
        let model = self.clone();
        tasks::run(async move {
            zgui::reactive::blocking(move || host.stop(&path)).await;
            model.open_now();
        });
    }

    fn pump_queue(&self) {
        if self.in_flight.get_untracked() {
            return;
        }
        let next = self.queue.with_value(|q| q.borrow_mut().pop());
        let Some(work) = next else {
            return;
        };
        let Some(ws) = self.workspace() else {
            return;
        };
        let Some(context) = ws.active_context() else {
            return;
        };
        let image = context.program.image.clone();
        let Some(snapshot) = crate::project::knowledge::snapshot(&image) else {
            return;
        };

        self.in_flight.set(true);
        let model = self.clone();
        let host = self.host.clone();
        let extension = Arc::clone(&self.extension);
        let panel = self.panel.clone();
        let granted = granted_for(&extension.manifest.id);
        let stored_prefs = stored_prefs_for(&extension.manifest.id);
        let cancel = self.cancel.with_value(Cancellation::clone);
        let window_id = ws.frame.window_id();

        tasks::run(async move {
            match work {
                PanelWork::Rows {
                    key,
                    start,
                    count,
                    sort,
                } => {
                    let key_worker = key.clone();
                    let res = zgui::reactive::blocking(move || {
                        extensions::panel_rows_on_snapshot(
                            &host,
                            PanelContext {
                                extension: &extension,
                                panel: &panel,
                                program: &context.program,
                                references: &context.references,
                                knowledge: &snapshot,
                                granted: &granted,
                                preferences: stored_prefs.as_ref(),
                                storage_folder: None,
                                dialogs: None,
                            },
                            &key_worker,
                            start,
                            count,
                            sort,
                            &cancel,
                            |_| {},
                        )
                    })
                    .await;
                    match res {
                        Ok(rows) => {
                            model.table_windows.update(|map| {
                                map.insert(key, TableWindow { start, sort, rows });
                            });
                        }
                        Err(RunError::Cancelled) => {}
                        Err(RunError::Failed(reason)) => {
                            model.error.set(Some(reason));
                        }
                    }
                }
                PanelWork::Event(event) => {
                    let (dialog_sender, dialog_runner) = crate::extension_dialogs::bridge();
                    let dialog_task =
                        tasks::run_with_reply(dialog_runner.drive(window_id, cancel.clone()));
                    let cancel_worker = cancel.clone();
                    let res = zgui::reactive::blocking(move || {
                        let mut answer_dialog =
                            |req, c: &Cancellation| dialog_sender.answer(req, c);
                        extensions::panel_event_on_snapshot(
                            &host,
                            PanelContext {
                                extension: &extension,
                                panel: &panel,
                                program: &context.program,
                                references: &context.references,
                                knowledge: &snapshot,
                                granted: &granted,
                                preferences: stored_prefs.as_ref(),
                                storage_folder: None,
                                dialogs: Some(&mut answer_dialog),
                            },
                            event,
                            &cancel_worker,
                            |_| {},
                        )
                    })
                    .await;
                    let _ = dialog_task.await;
                    match res {
                        Ok(staged_tree) => {
                            if let Err(err) = commit_panel_edits(&image, staged_tree.staged).await {
                                model.error.set(Some(err));
                            } else {
                                model.table_windows.update(HashMap::clear);
                                model.tree.set(Some(staged_tree.tree));
                                model.error.set(None);
                            }
                        }
                        Err(RunError::Cancelled) => {}
                        Err(RunError::Failed(reason)) => {
                            model.error.set(Some(reason));
                        }
                    }
                }
            }
            model.in_flight.set(false);
            model.pump_queue();
        });
    }
}

/// Registers every panel declared in `extension.manifest.panels`, along with `"Show <title>"`
/// commands in the command palette and Extensions menu (RFC 0011).
pub fn register_panels(mgr: ExtensionManager, host: Host, extension: Arc<Extension>) {
    let app = App::get();
    let manifest = &extension.manifest;
    let owner = Owner::Extension(manifest.id.clone());
    let mut menu_contributions: Vec<MenuContribution> = Vec::new();

    for panel in &manifest.panels {
        let kind: PanelKind = kind_name(&panel_kind_id(&manifest.id, &panel.id));
        let placement = match panel.placement {
            PanelPlacement::Detached(size) => {
                Placement::Detached(size.width as f32, size.height as f32)
            }
            PanelPlacement::Left
            | PanelPlacement::Right
            | PanelPlacement::Bottom
            | PanelPlacement::Center => Placement::Docked,
        };

        let title_str = panel.title.clone();
        let tooltip_str = format!("{} — {}", manifest.name, panel.title);
        let ext_for_restore = Arc::clone(&extension);
        let panel_for_restore = panel.clone();
        let host_for_restore = host.clone();

        let spec = KindSpec {
            title: Rc::new(move |_| title_str.clone()),
            tooltip: Rc::new(move |_| Some(tooltip_str.clone())),
            view: Rc::new(move |id| AnyView::new(view! { ExtensionPanelView(id = id, mgr = mgr) })),
            menu: None,
            save: Rc::new(move |id| {
                let state = App::get()
                    .panels
                    .get::<ExtensionPanelModel>(id)
                    .and_then(|m| m.saved_state.get_untracked());
                serde_json::to_value(SavedPanelState { state }).ok()
            }),
            restore: Rc::new(move |id, value| {
                let saved: SavedPanelState = serde_json::from_value(value).unwrap_or_default();
                let ext = Arc::clone(&ext_for_restore);
                let p = panel_for_restore.clone();
                let h = host_for_restore.clone();
                let model = App::get().panels.insert(id, kind, move || {
                    ExtensionPanelModel::new(ext, p, h, saved.state)
                });
                model.open_now();
                Ok(())
            }),
            placed: Some(Rc::new(move |id, window| {
                if let Some(model) = App::get().panels.get::<ExtensionPanelModel>(id) {
                    model.window.set(Some(window));
                    if model.tree.with_untracked(Option::is_none)
                        && !model.in_flight.get_untracked()
                    {
                        model.open_now();
                    }
                }
            })),
            placement,
        };

        app.panels.register_kind_owned(owner.clone(), kind, spec);

        // Register `"Show <title>"` command in palette and Extensions menu.
        let cmd_id = show_panel_command_id(&manifest.id, &panel.id);
        let show_label = tr!("extension-panel-show", title = panel.title.as_str());
        let command = Command {
            id: Cow::Owned(cmd_id.clone()),
            requires: &[],
            target: Target::MainWindow,
            discards_edits: false,
            provided: Some(Arc::new(ProvidedText {
                label: tr!(
                    "extension-command",
                    extension = manifest.name.as_str(),
                    command = show_label.as_str()
                ),
                description: show_label.clone(),
            })),
        };
        let ext_for_cmd = Arc::clone(&extension);
        let panel_for_cmd = panel.clone();
        let host_for_cmd = host.clone();
        app.commands.register_owned(
            owner.clone(),
            &command,
            move |invocation| {
                let ext = Arc::clone(&ext_for_cmd);
                let p = panel_for_cmd.clone();
                let h = host_for_cmd.clone();
                let window = invocation.window;
                crate::workspace::shell::show_or_open(window, kind, move || {
                    let id = kirin_app::identity::allocate();
                    let model = App::get().panels.insert(id, kind, move || {
                        ExtensionPanelModel::new(ext, p, h, None)
                    });
                    model.window.set(Some(window));
                    model.open_now();
                    id
                });
            },
            |_| CommandState::READY,
        );

        menu_contributions.push(MenuContribution {
            owner: owner.clone(),
            extension_name: manifest.name.clone(),
            command_id: cmd_id,
            label: show_label,
            place: MenuPlace::Extensions,
        });
    }

    if !menu_contributions.is_empty() {
        app.menus.extend(menu_contributions);
    }
}

#[component]
fn ExtensionPanelView(id: PanelId, mgr: ExtensionManager) -> impl IntoView {
    install_stylesheet("kirin-ext-ui", include_str!("../widgets/extension_ui.css"));
    let Some(model) = App::get().panels.get::<ExtensionPanelModel>(id) else {
        return AnyView::new(view! { column {} });
    };

    // React to command finish / host reset notices for this extension.
    let notice_model = model.clone();
    let notice_effect = RenderEffect::new(move |_| {
        let Some((seq, ext_id, notice)) = mgr.panel_notice.get() else {
            return;
        };
        if ext_id != notice_model.extension.manifest.id {
            return;
        }
        if notice_model.last_notice_seq.get_untracked() >= seq {
            return;
        }
        notice_model.last_notice_seq.set(seq);
        match notice {
            PanelNotice::CommandFinished => {
                if notice_model.tree.with_untracked(Option::is_some) {
                    notice_model.enqueue(PanelWork::Event(PanelEvent::Refresh));
                }
            }
            PanelNotice::HostFailed(reason) => {
                notice_model.queue.with_value(|q| q.borrow_mut().clear());
                notice_model.error.set(Some(reason));
            }
        }
    });
    on_cleanup_local(move || drop(notice_effect));

    // Follow active program cursor when `follows_cursor` is true.
    if model.panel.follows_cursor {
        let cursor_model = model.clone();
        let cursor_effect = RenderEffect::new(move |_| {
            let current = cursor_model
                .workspace()
                .and_then(|ws| ws.active_context())
                .map(|ctx| ctx.selection.location().virtual_address);
            if cursor_model.last_cursor.get_untracked() != current {
                cursor_model.last_cursor.set(current);
                if cursor_model.tree.with_untracked(Option::is_some) {
                    cursor_model.enqueue(PanelWork::Event(PanelEvent::CursorMoved(current)));
                }
            }
        });
        on_cleanup_local(move || drop(cursor_effect));
    }

    let model_for_view = model.clone();
    AnyView::new(view! {
        scroll(class = "kirin-ext-panel__page") {
            {move || {
                let ext_id = model_for_view.extension.manifest.id.clone();
                let command_busy = mgr
                    .busy_extension
                    .with(|b| b.as_deref() == Some(ext_id.as_str()));
                let busy_banner = command_busy.then(|| {
                    view! {
                        row(class = "kirin-ext-panel__banner") {
                            text {{tr!("extension-panel-busy")}}
                        }
                    }
                    .into_view()
                });

                if let Some(err) = model_for_view.error.get() {
                    let reload_model = model_for_view.clone();
                    return AnyView::new(view! {
                        column {
                            {busy_banner}
                            column(class = "kirin-ext-panel__error") {
                                text(class = "kirin-ext-ui__text--error") {{err}}
                                Button(
                                    variant = ButtonVariant::Outline,
                                    size = ButtonSize::Sm,
                                    on:click = move |_: &mut EventCx<'_, events::Click>| {
                                        reload_model.reload();
                                    }
                                ) {{tr!("extension-panel-reload")}}
                            }
                        }
                    });
                }

                let Some(tree) = model_for_view.tree.get() else {
                    return AnyView::new(view! {
                        column {
                            {busy_banner}
                            column(class = "kirin-ext-ui__empty") {
                                text(class = "kirin-ext-ui__text--muted") {{tr!("extension-panel-loading")}}
                            }
                        }
                    });
                };

                let m_ev = model_for_view.clone();
                let m_rows = model_for_view.clone();
                let m_nav = model_for_view.clone();
                let cb = UiCallbacks {
                    on_event: Rc::new(move |ev| m_ev.enqueue(PanelWork::Event(ev))),
                    on_rows: Rc::new(move |key, start, count, sort: Option<TableSort>| {
                        m_rows.enqueue(PanelWork::Rows {
                            key,
                            start,
                            count,
                            sort,
                        });
                    }),
                    on_navigate: Rc::new(move |addr| {
                        if let Some(ws) = m_nav.workspace()
                            && let Some(source) = crate::workspace::shell::panels_of(
                                ws.key,
                                crate::workspace::panel_kinds::PROGRAM,
                            )
                            .into_iter()
                            .next()
                        {
                            App::get().hub.reveal.emit(&Reveal {
                                source,
                                address: addr,
                            });
                        }
                    }),
                    expanded_trees: model_for_view.expanded_trees,
                    table_windows: model_for_view.table_windows,
                };
                let body = render_tree(&tree, &cb);
                AnyView::new(view! {
                    column {
                        {busy_banner}
                        {body}
                    }
                })
            }}
        }
    })
}

fn granted_for(extension_id: &str) -> Vec<Permission> {
    App::get().prefs.values.with_untracked(|values| {
        values
            .extension_grants
            .get(extension_id)
            .map(|g| g.permissions.clone())
            .unwrap_or_default()
    })
}

fn stored_prefs_for(extension_id: &str) -> Option<BTreeMap<String, serde_json::Value>> {
    App::get()
        .prefs
        .values
        .with_untracked(|values| values.extension_preferences.get(extension_id).cloned())
}

async fn commit_panel_edits(
    image: &str,
    staged: extensions::StagedRun,
) -> Result<(), String> {
    if staged.has_project_changes() {
        let Some(latest) = crate::project::knowledge::document(image) else {
            return Err(tr!("extension-project-busy"));
        };
        let committed = crate::project::knowledge::edit(image, move || {
            let res = extensions::commit_staged(&latest, staged);
            Ok(match res {
                Ok(Ran {
                    knowledge: Some(edited),
                    ..
                }) => (Arc::new(edited), Ok(())),
                Ok(Ran {
                    knowledge: None, ..
                }) => (latest, Ok(())),
                Err(RunError::Failed(msg)) => (latest, Err(msg)),
                Err(RunError::Cancelled) => (latest, Ok(())),
            })
        })
        .await;
        match committed {
            Ok(res) => res,
            Err(reason) => Err(reason),
        }
    } else {
        zgui::reactive::blocking(move || staged.storage.commit_user())
            .await
    }
}
