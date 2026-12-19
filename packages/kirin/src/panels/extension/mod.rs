//! Dockable extension panels (RFC 0011).
//!
//! Each panel declared in an extension's manifest is registered as a panel kind
//! (`extension.<extension-id>.<panel-id>`) owned by [`Owner::Extension`], along with a
//! `"Show <title>"` command in the command palette and Extensions menu.
//!
//! - `PanelScope::ProgramView` panels register through [`crate::panels::bound::register_owned`],
//!   inheriting Kirin's shared `Bound` state, `BoundFrame` empty/detached chrome, `SourceMenuItems`
//!   (Follow/Pin menu), and session binding persistence.
//! - `PanelScope::Application` panels register as lightweight app-scoped `KindSpec` panels.
//!
//! Open panels pin their extension's lazy-resident host alive (preventing idle shutdown and soft
//! memory recycling), process events sequentially with `panel-rows` priority, follow the active
//! program cursor when `follows_cursor` is true, and show a native [`Notice`] strip while a
//! command of the same extension runs.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;
use std::sync::{Arc, mpsc};

use kirin_app::commands::{Command, ProvidedText, Target};
use kirin_app::context::ProgramContext;
use kirin_app::extensions::{
    self, Cancellation, Extension, FilesystemPolicy, Host, MenuPlace, NetworkPolicy, Panel,
    PanelContext, PanelEvent, PanelPlacement, PanelQueue, PanelScope, PanelWork, Permission,
    RunError, TableSort, ViewTree, panel_kind_id, show_panel_command_id,
};
use kirin_app::navigation::Binding;
use serde::{Deserialize, Serialize};
use zgui::prelude::*;
use zgui::reactive::{RenderEffect, on_cleanup_local};
use zgui_ui::prelude::*;

use crate::extensions::ui::{TableWindow, UiCallbacks, render_tree};
use crate::extensions::{ExtensionManager, PanelNotice, commit_to_project};
use crate::panels::bound::{self, Bound, Kind as BoundKind, State as BoundState};
use crate::state::App;
use crate::state::commands::CommandState;
use crate::state::hub::{Reveal, WindowKey};
use crate::state::menus::MenuContribution;
use crate::state::owner::Owner;
use crate::state::panels::{KindSpec, PanelKind, Placement};
use crate::state::tasks;
use crate::widgets::icons;
use crate::widgets::panel_state::{EmptyStateProps, LoadingProps, NoticeProps, Tone as PanelTone};
use crate::workspace::dock::panel_kinds::kind_name;
use crate::workspace::dock::workspaces::Workspaces;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct SavedPanelState {
    #[serde(default)]
    state: Option<String>,
}

/// Reactive state of one open extension panel instance, stored under its panel reactive owner.
///
/// `Copy` so it can serve directly as the model type `M` for [`bound::Kind<M>`] as well as for
/// application-scoped extension panels.
#[derive(Copy, Clone)]
struct ExtensionPanelModel {
    extension: StoredValue<Arc<Extension>, LocalStorage>,
    panel: StoredValue<Panel, LocalStorage>,
    host: StoredValue<Host, LocalStorage>,
    bound: Option<Bound>,
    window: RwSignal<Option<WindowKey>, LocalStorage>,
    tree: RwSignal<Option<ViewTree>, LocalStorage>,
    error: RwSignal<Option<String>, LocalStorage>,
    in_flight: RwSignal<bool, LocalStorage>,
    expanded_trees: RwSignal<HashSet<String>, LocalStorage>,
    table_windows: RwSignal<HashMap<String, TableWindow>, LocalStorage>,
    saved_state: RwSignal<Option<String>, LocalStorage>,
    queue: StoredValue<Rc<RefCell<PanelQueue>>, LocalStorage>,
    last_cursor: RwSignal<Option<u64>, LocalStorage>,
    last_image: RwSignal<Option<String>, LocalStorage>,
    last_notice_seq: RwSignal<u64, LocalStorage>,
    cancel: StoredValue<Cancellation, LocalStorage>,
}

impl ExtensionPanelModel {
    fn new(
        extension: Arc<Extension>,
        panel: Panel,
        host: Host,
        initial_state: Option<String>,
        bound: Option<Bound>,
    ) -> Self {
        let cancel = Cancellation::default();
        let model = Self {
            extension: StoredValue::new_local(Arc::clone(&extension)),
            panel: StoredValue::new_local(panel.clone()),
            host: StoredValue::new_local(host.clone()),
            bound,
            window: RwSignal::new_local(None),
            tree: RwSignal::new_local(None),
            error: RwSignal::new_local(None),
            in_flight: RwSignal::new_local(false),
            expanded_trees: RwSignal::new_local(HashSet::new()),
            table_windows: RwSignal::new_local(HashMap::new()),
            saved_state: RwSignal::new_local(initial_state),
            queue: StoredValue::new_local(Rc::new(RefCell::new(PanelQueue::default()))),
            last_cursor: RwSignal::new_local(None),
            last_image: RwSignal::new_local(None),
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

    fn workspace(self) -> Option<crate::workspace::frame::Workspace> {
        let workspaces = Workspaces::get();
        let win = self
            .bound
            .and_then(|b| b.window.get_untracked())
            .or_else(|| self.window.get_untracked());
        if let Some(win) = win
            && let Some(ws) = workspaces.workspace_untracked(win)
        {
            return Some(ws);
        }
        workspaces.frontmost()
    }

    /// Reads the panel's current [`ProgramContext`] reactively (for effects/views).
    fn context(self) -> Option<ProgramContext> {
        if let Some(bound) = self.bound {
            bound.retained.get()
        } else {
            self.workspace().and_then(|ws| ws.active_context())
        }
    }

    /// Reads the panel's current [`ProgramContext`] without subscribing.
    fn context_untracked(self) -> Option<ProgramContext> {
        if let Some(bound) = self.bound {
            bound.retained.get_untracked()
        } else {
            self.workspace()
                .and_then(|ws| ws.active_context_untracked())
        }
    }

    fn enqueue(self, work: PanelWork) {
        self.queue.with_value(|q| q.borrow_mut().push(work));
        self.pump_queue();
    }

    fn open_now(self) {
        if self.in_flight.get_untracked() {
            return;
        }
        let Some(context) = self.context_untracked() else {
            self.error.set(Some(tr!("extension-panel-no-program")));
            return;
        };
        let image = context.program.image.clone();
        let Some(snapshot) = crate::project::knowledge::snapshot(&image) else {
            self.error.set(Some(tr!("extension-project-busy")));
            return;
        };

        self.last_image.set(Some(image.clone()));
        self.in_flight.set(true);
        self.error.set(None);
        let host = self.host.with_value(Host::clone);
        let extension = self.extension.with_value(Arc::clone);
        let panel = self.panel.get_value();
        let saved = self.saved_state.get_untracked();
        let stored_prefs = stored_prefs_for(&extension.manifest.id);
        let (granted, network, filesystem) = policies_for(&extension, stored_prefs.as_ref());
        let cancel = self.cancel.with_value(Cancellation::clone);
        let workspace = self.workspace();
        let window_id = workspace.and_then(|ws| ws.frame.window_id());
        let source_path = crate::panels::program::source(context.source);
        let ext_id = extension.manifest.id.clone();

        tasks::run(async move {
            let (dialog_sender, dialog_runner) = crate::extensions::dialogs::bridge();
            let dialog_task = tasks::run_with_reply(dialog_runner.drive(window_id, cancel.clone()));
            let (report_tx, report_rx) = mpsc::channel();
            let cancel_worker = cancel.clone();
            let ext_id_worker = ext_id.clone();
            let res = zgui::reactive::blocking(move || {
                let mut answer_dialog = |req, c: &Cancellation| dialog_sender.answer(req, c);
                extensions::open_panel_on_snapshot(
                    &host,
                    PanelContext {
                        extension: &extension,
                        panel: &panel,
                        program: &context.program,
                        references: &context.references,
                        knowledge: &snapshot,
                        granted: &granted,
                        network,
                        filesystem,
                        preferences: stored_prefs.as_ref(),
                        storage_folder: None,
                        dialogs: Some(&mut answer_dialog),
                        source: source_path.as_deref(),
                    },
                    saved,
                    &cancel_worker,
                    |report| crate::extensions::forward_report(&ext_id_worker, report, &report_tx),
                )
            })
            .await;
            let _ = dialog_task.await;
            if let (Some(ws), Some(mgr)) = (workspace, crate::extensions::manager()) {
                while let Ok(rep) = report_rx.try_recv() {
                    crate::extensions::apply_ui_report(mgr, ws, &ext_id, rep);
                }
            }

            match res {
                Ok(staged_tree) => match commit_to_project(&image, staged_tree.staged).await {
                    Ok(_) => {
                        self.table_windows.update(HashMap::clear);
                        self.tree.set(Some(staged_tree.tree));
                        self.error.set(None);
                    }
                    Err(RunError::Cancelled) => {}
                    Err(RunError::Failed(err)) => self.error.set(Some(err)),
                },
                Err(RunError::Cancelled) => {}
                Err(RunError::Failed(reason)) => {
                    self.error.set(Some(reason));
                }
            }
            self.in_flight.set(false);
            self.pump_queue();
        });
    }

    fn reload(self) {
        self.queue.with_value(|q| q.borrow_mut().clear());
        self.table_windows.update(HashMap::clear);
        self.error.set(None);
        let host = self.host.with_value(Host::clone);
        let path = self.extension.with_value(|ext| ext.path.clone());
        tasks::run(async move {
            zgui::reactive::blocking(move || host.stop(&path)).await;
            self.open_now();
        });
    }

    fn pump_queue(self) {
        if self.in_flight.get_untracked() {
            return;
        }
        let next = self.queue.with_value(|q| q.borrow_mut().pop());
        let Some(work) = next else {
            return;
        };
        let Some(context) = self.context_untracked() else {
            return;
        };
        let image = context.program.image.clone();
        let Some(snapshot) = crate::project::knowledge::snapshot(&image) else {
            return;
        };

        self.in_flight.set(true);
        let host = self.host.with_value(Host::clone);
        let extension = self.extension.with_value(Arc::clone);
        let panel = self.panel.get_value();
        let stored_prefs = stored_prefs_for(&extension.manifest.id);
        let (granted, network, filesystem) = policies_for(&extension, stored_prefs.as_ref());
        let cancel = self.cancel.with_value(Cancellation::clone);
        let workspace = self.workspace();
        let window_id = workspace.and_then(|ws| ws.frame.window_id());
        let source_path = crate::panels::program::source(context.source);
        let ext_id = extension.manifest.id.clone();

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
                                network,
                                filesystem,
                                preferences: stored_prefs.as_ref(),
                                storage_folder: None,
                                dialogs: None,
                                source: source_path.as_deref(),
                            },
                            extensions::PanelRowsQuery {
                                key: &key_worker,
                                start,
                                count,
                                sort,
                            },
                            &cancel,
                            |_| {},
                        )
                    })
                    .await;
                    match res {
                        Ok(rows) => {
                            self.table_windows.update(|map| {
                                let generation = map
                                    .get(&key)
                                    .map_or(1, |prev| prev.generation.wrapping_add(1));
                                map.insert(
                                    key,
                                    TableWindow {
                                        start,
                                        sort,
                                        rows,
                                        generation,
                                    },
                                );
                            });
                        }
                        Err(RunError::Cancelled) => {}
                        Err(RunError::Failed(reason)) => {
                            self.error.set(Some(reason));
                        }
                    }
                }
                PanelWork::Event(event) => {
                    let (dialog_sender, dialog_runner) = crate::extensions::dialogs::bridge();
                    let dialog_task =
                        tasks::run_with_reply(dialog_runner.drive(window_id, cancel.clone()));
                    let (report_tx, report_rx) = mpsc::channel();
                    let cancel_worker = cancel.clone();
                    let ext_id_worker = ext_id.clone();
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
                                network,
                                filesystem,
                                preferences: stored_prefs.as_ref(),
                                storage_folder: None,
                                dialogs: Some(&mut answer_dialog),
                                source: source_path.as_deref(),
                            },
                            event,
                            &cancel_worker,
                            |report| {
                                crate::extensions::forward_report(
                                    &ext_id_worker,
                                    report,
                                    &report_tx,
                                )
                            },
                        )
                    })
                    .await;
                    let _ = dialog_task.await;
                    if let (Some(ws), Some(mgr)) = (workspace, crate::extensions::manager()) {
                        while let Ok(rep) = report_rx.try_recv() {
                            crate::extensions::apply_ui_report(mgr, ws, &ext_id, rep);
                        }
                    }
                    match res {
                        Ok(staged_tree) => {
                            match commit_to_project(&image, staged_tree.staged).await {
                                Ok(_) => {
                                    self.table_windows.update(HashMap::clear);
                                    self.tree.set(Some(staged_tree.tree));
                                    self.error.set(None);
                                }
                                Err(RunError::Cancelled) => {}
                                Err(RunError::Failed(err)) => self.error.set(Some(err)),
                            }
                        }
                        Err(RunError::Cancelled) => {}
                        Err(RunError::Failed(reason)) => {
                            self.error.set(Some(reason));
                        }
                    }
                }
            }
            self.in_flight.set(false);
            self.pump_queue();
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

        match panel.scope {
            PanelScope::ProgramView => {
                let title_str = panel.title.clone();
                let ext_for_create = Arc::clone(&extension);
                let panel_for_create = panel.clone();
                let host_for_create = host.clone();

                let bound_kind: BoundKind<ExtensionPanelModel> = BoundKind {
                    id: kind,
                    title: Rc::new(move || title_str.clone()),
                    placement,
                    create: Rc::new(move |_id, bound| {
                        ExtensionPanelModel::new(
                            Arc::clone(&ext_for_create),
                            panel_for_create.clone(),
                            host_for_create.clone(),
                            None,
                            Some(bound),
                        )
                    }),
                    view: Rc::new(move |model, _bound| {
                        AnyView::new(view! { ExtensionPanelView(model = model, mgr = mgr) })
                    }),
                    state: Some(BoundState {
                        save: Rc::new(|model: ExtensionPanelModel| {
                            serde_json::to_value(SavedPanelState {
                                state: model.saved_state.get_untracked(),
                            })
                            .unwrap_or(serde_json::Value::Null)
                        }),
                        restore: Rc::new(|model: ExtensionPanelModel, value| {
                            let saved: SavedPanelState =
                                serde_json::from_value(value.clone()).unwrap_or_default();
                            model.saved_state.set(saved.state);
                            Ok(())
                        }),
                    }),
                };

                bound::register_owned(owner.clone(), bound_kind.clone());
                crate::workspace::dock::panel_kinds::restore_unavailable(kind);

                app.commands.register_owned(
                    owner.clone(),
                    &command,
                    move |invocation| {
                        bound::reveal(&bound_kind, invocation.window, Binding::FollowActive);
                    },
                    bound::needs_program,
                );
            }
            PanelScope::Application => {
                let title_str = panel.title.clone();
                let tooltip_str = format!("{} — {}", manifest.name, panel.title);
                let ext_for_restore = Arc::clone(&extension);
                let panel_for_restore = panel.clone();
                let host_for_restore = host.clone();

                let spec = KindSpec {
                    title: Rc::new(move |_| title_str.clone()),
                    tooltip: Rc::new(move |_| Some(tooltip_str.clone())),
                    view: Rc::new(move |id| {
                        let Some(model) = App::get().panels.get::<ExtensionPanelModel>(id) else {
                            return AnyView::new(());
                        };
                        AnyView::new(view! { ExtensionPanelView(model = model, mgr = mgr) })
                    }),
                    menu: None,
                    save: Rc::new(move |id| {
                        let state = App::get()
                            .panels
                            .get::<ExtensionPanelModel>(id)
                            .and_then(|m| m.saved_state.get_untracked());
                        serde_json::to_value(SavedPanelState { state }).ok()
                    }),
                    restore: Rc::new(move |id, value| {
                        let saved: SavedPanelState =
                            serde_json::from_value(value).unwrap_or_default();
                        let ext = Arc::clone(&ext_for_restore);
                        let p = panel_for_restore.clone();
                        let h = host_for_restore.clone();
                        let model = App::get().panels.insert(id, kind, move || {
                            ExtensionPanelModel::new(ext, p, h, saved.state, None)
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
                    requires_open_project: false,
                };

                app.panels.register_kind_owned(owner.clone(), kind, spec);
                crate::workspace::dock::panel_kinds::restore_unavailable(kind);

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
                        crate::workspace::dock::shell::show_or_open(window, kind, move || {
                            let id = kirin_app::identity::allocate();
                            let model = App::get().panels.insert(id, kind, move || {
                                ExtensionPanelModel::new(ext, p, h, None, None)
                            });
                            model.window.set(Some(window));
                            model.open_now();
                            id
                        });
                    },
                    |_| CommandState::READY,
                );
            }
        }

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
fn ExtensionPanelView(model: ExtensionPanelModel, mgr: ExtensionManager) -> impl IntoView {
    install_stylesheet("kirin-ext-ui", include_str!("../../extensions/ui.css"));

    // Open or reopen the panel when its bound/active program image appears or switches.
    let context_effect = RenderEffect::new(move |_| {
        let current_image = model.context().map(|ctx| ctx.program.image.clone());
        let Some(image) = current_image else {
            return;
        };
        let needs_open = model.tree.with_untracked(Option::is_none)
            || model
                .last_image
                .with_untracked(|prev| prev.as_deref() != Some(image.as_str()));
        if needs_open && !model.in_flight.get_untracked() {
            model.open_now();
        }
    });
    on_cleanup_local(move || drop(context_effect));

    // React to command finish / host reset notices for this extension.
    let notice_effect = RenderEffect::new(move |_| {
        let Some((seq, ext_id, notice)) = mgr.panel_notice.get() else {
            return;
        };
        if model.extension.with_value(|ext| ext.manifest.id != ext_id) {
            return;
        }
        if model.last_notice_seq.get_untracked() >= seq {
            return;
        }
        model.last_notice_seq.set(seq);
        match notice {
            PanelNotice::CommandFinished => {
                if model.tree.with_untracked(Option::is_some) {
                    model.enqueue(PanelWork::Event(PanelEvent::Refresh));
                }
            }
            PanelNotice::HostFailed(reason) => {
                model.queue.with_value(|q| q.borrow_mut().clear());
                model.error.set(Some(reason));
            }
            PanelNotice::Invalidate(panel_id) => {
                let matches = panel_id
                    .as_deref()
                    .is_none_or(|target| model.panel.with_value(|p| p.id == target));
                if matches && model.tree.with_untracked(Option::is_some) {
                    model.enqueue(PanelWork::Event(PanelEvent::Refresh));
                }
            }
        }
    });
    on_cleanup_local(move || drop(notice_effect));

    // Follow active/bound program cursor when `follows_cursor` is true.
    if model.panel.with_value(|p| p.follows_cursor) {
        let cursor_effect = RenderEffect::new(move |_| {
            let current = model
                .context()
                .map(|ctx| ctx.selection.location().virtual_address);
            if model.last_cursor.get_untracked() != current {
                model.last_cursor.set(current);
                if model.tree.with_untracked(Option::is_some) {
                    model.enqueue(PanelWork::Event(PanelEvent::CursorMoved(current)));
                }
            }
        });
        on_cleanup_local(move || drop(cursor_effect));
    }

    AnyView::new(view! {
        scroll(class = "kirin-ext-panel__page") {
            {move || {
                let ext_id = model.extension.with_value(|ext| ext.manifest.id.clone());
                let command_busy = mgr
                    .busy_extension
                    .with(|b| b.as_deref() == Some(ext_id.as_str()));
                let busy_banner = command_busy.then(|| {
                    view! {
                        Notice(text = tr!("extension-panel-busy"), busy = true)
                    }
                    .into_view()
                });

                if let Some(err) = model.error.get() {
                    return AnyView::new(view! {
                        column {
                            {busy_banner}
                            column(class = "kirin-ext-panel__error") {
                                EmptyState(
                                    icon = icons::TRIANGLE_ALERT,
                                    tone = PanelTone::Warning,
                                    title = tr!("extension-panel-reload"),
                                    detail = err
                                )
                                Button(
                                    variant = ButtonVariant::Outline,
                                    size = ButtonSize::Sm,
                                    on:click = move |_: &mut EventCx<'_, events::Click>| {
                                        model.reload();
                                    }
                                ) {{tr!("extension-panel-reload")}}
                            }
                        }
                    });
                }

                let Some(tree) = model.tree.get() else {
                    return AnyView::new(view! {
                        column {
                            {busy_banner}
                            Loading(title = tr!("extension-panel-loading"))
                        }
                    });
                };

                let context = model.context_untracked();
                let cb = UiCallbacks {
                    on_event: Rc::new(move |ev| model.enqueue(PanelWork::Event(ev))),
                    on_rows: Rc::new(move |key, start, count, sort: Option<TableSort>| {
                        model.enqueue(PanelWork::Rows {
                            key,
                            start,
                            count,
                            sort,
                        });
                    }),
                    on_navigate: Rc::new(move |addr| {
                        let source = model
                            .context_untracked()
                            .map(|ctx| ctx.source)
                            .or_else(|| {
                                model.workspace().and_then(|ws| {
                                    crate::workspace::dock::shell::panels_of(
                                        ws.key,
                                        crate::workspace::dock::panel_kinds::PROGRAM,
                                    )
                                    .into_iter()
                                    .next()
                                })
                            });
                        if let Some(source) = source {
                            App::get().hub.reveal.emit(&Reveal {
                                source,
                                address: addr,
                            });
                        }
                    }),
                    context,
                    expanded_trees: model.expanded_trees,
                    table_windows: model.table_windows,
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

fn policies_for(
    extension: &Extension,
    stored_prefs: Option<&BTreeMap<String, serde_json::Value>>,
) -> (Vec<Permission>, NetworkPolicy, FilesystemPolicy) {
    let file_name = extension
        .path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let grant = App::get().prefs.values.with_untracked(|values| {
        values
            .extension_grants
            .get(&extension.manifest.id)
            .cloned()
            .filter(|g| g.file_name.is_empty() || g.file_name == file_name)
    });
    let requested = extensions::requested_capabilities(&extension.manifest, stored_prefs);
    let granted = grant
        .as_ref()
        .map(|g| g.permissions.clone())
        .unwrap_or_default();
    let (network, filesystem) = extensions::effective_policies(&requested, grant.as_ref());
    (granted, network, filesystem)
}

fn stored_prefs_for(extension_id: &str) -> Option<BTreeMap<String, serde_json::Value>> {
    App::get()
        .prefs
        .values
        .with_untracked(|values| values.extension_preferences.get(extension_id).cloned())
}
