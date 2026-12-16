//! Example full-featured Kirin extension combining:
//! - A custom dockable panel (`panels::Panels`) with live filtering, cursor tracking, and a
//!   virtualized function table
//! - A per-workspace background service (`service::Service`) activated on workspace open
//! - Notification Center notices and progress slots (`notifications::notify` / `set_progress` / `clear_progress`)
//! - Live panel refresh from background events (`panels::invalidate`)
//! - Explicit undoable background transactions (`transactions::begin` / `commit` / `abort`)
//! - Workspace project control (`workspace::state` / `workspace::open_project`)
//!
//! Build with:
//! `cargo build -p kirin-extension-api --example workspace_bridge --target wasm32-wasip2`
//! The component is `target/wasm32-wasip2/debug/examples/workspace_bridge.wasm`.

use std::sync::{Mutex, OnceLock};

use kirin_extension_api::{
    annotations, commands, dialogs, functions, log, manifest, notifications, panels, preferences,
    prelude::*, program, service, transactions, ui, workspace,
};

const PROGRESS_SLOT: &str = "bridge";
const PANEL_ID: &str = "bridge";

#[derive(Default)]
struct PanelState {
    filter: String,
    cursor: Option<u64>,
    sort: Option<ui::TableSort>,
    rows: Vec<(u64, String)>,
}

fn panel_state() -> &'static Mutex<PanelState> {
    static STATE: OnceLock<Mutex<PanelState>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(PanelState::default()))
}

struct WorkspaceBridge;

impl Extension for WorkspaceBridge {
    fn manifest() -> Manifest {
        Manifest {
            id: "example.workspace-bridge".into(),
            name: "Workspace Bridge".into(),
            version: "0.1.0".into(),
            description: "Example background service with a custom panel that tracks workspace \
                          state, browses functions, opens projects, and annotates entry points."
                .into(),
            permissions: vec![
                manifest::Permission::RunInBackground,
                manifest::Permission::ManageProjects,
                manifest::Permission::EditProject,
            ],
            commands: vec![commands::Command {
                id: "open-project".into(),
                label: "Open project by path".into(),
                description: "Opens a .kirin project in this workspace (if on the welcome screen) \
                              or in a new workspace window."
                    .into(),
                applies_to: commands::AppliesTo::Always,
            }],
            menu_items: vec![manifest::MenuItem {
                command: "open-project".into(),
                place: manifest::MenuPlace::Extensions,
            }],
            preferences: vec![preferences::Preference {
                key: "auto-annotate-entry".into(),
                label: "Annotate first function on project open".into(),
                description: "Adds a starter comment to the first function when a project opens."
                    .into(),
                kind: preferences::PreferenceKind::Toggle(false),
            }],
            panels: vec![panels::Panel {
                id: PANEL_ID.into(),
                title: "Workspace Bridge".into(),
                placement: panels::PanelPlacement::Right,
                scope: panels::PanelScope::ProgramView,
                follows_cursor: true,
            }],
            capabilities: manifest::Capabilities {
                http_hosts: vec![],
                socket_endpoints: vec![manifest::SocketEndpoint {
                    host: "127.0.0.1".into(),
                    port: Some(7420),
                    protocol: manifest::SocketProtocol::Tcp,
                    allow_bind: true,
                }],
            },
            service: Some(service::Config {
                activation: service::Activation::OnWorkspaceOpen,
                events: vec![
                    service::Trigger::ProjectOpened,
                    service::Trigger::ProjectClosed,
                ],
            }),
        }
    }

    fn run_command(
        command: String,
        _invocation: commands::Invocation,
    ) -> Result<Option<String>, String> {
        match command.as_str() {
            "open-project" => {
                let Some(path) =
                    dialogs::input("Open Kirin project", "Path to .kirin project file:", "")
                else {
                    return Ok(None);
                };
                let opened = workspace::open_project(&path)
                    .map_err(|err| format!("Could not open project: {err:?}"))?;
                let where_msg = if opened.same_workspace {
                    format!("Opened in current workspace (#{})", opened.workspace_id)
                } else {
                    format!("Opened in new workspace window (#{})", opened.workspace_id)
                };
                Ok(Some(where_msg))
            }
            _ => Err(format!("Unknown command {command}")),
        }
    }
}

impl Panels for WorkspaceBridge {
    fn open_panel(panel: String, state: Option<String>) -> Result<ui::ViewTree, String> {
        if panel != PANEL_ID {
            return Err(format!("Unknown panel {panel}"));
        }
        let mut st = panel_state().lock().expect("panel state lock");
        if let Some(saved_filter) = state {
            st.filter = saved_filter;
        }
        refresh_rows(&mut st);
        Ok(build_panel_tree(&st))
    }

    fn panel_event(panel: String, event: panels::Event) -> Result<ui::ViewTree, String> {
        if panel != PANEL_ID {
            return Err(format!("Unknown panel {panel}"));
        }
        let mut st = panel_state().lock().expect("panel state lock");
        match event {
            panels::Event::TextChanged((key, value)) if key == "filter" => {
                st.filter = value;
                refresh_rows(&mut st);
            }
            panels::Event::Button(key) if key == "refresh" => {
                refresh_rows(&mut st);
            }
            panels::Event::Button(key) if key == "annotate-cursor" => {
                if let Some(addr) = st.cursor
                    && let Some(func) = functions::function_at(addr)
                {
                    let info = program::info();
                    let note = format!("Tagged from Workspace Bridge ({})", info.name);
                    annotations::set_annotation(
                        func.entry,
                        annotations::AnnotationKind::FunctionComment,
                        &note,
                    )
                    .map_err(|err| format!("Could not annotate: {err:?}"))?;
                    notifications::notify(
                        notifications::Tone::Info,
                        &format!("Annotated {} ({:#x})", func.name, func.entry),
                    );
                }
            }
            panels::Event::CursorMoved(addr) => {
                st.cursor = addr;
            }
            panels::Event::Refresh => {
                refresh_rows(&mut st);
            }
            _ => {}
        }
        Ok(build_panel_tree(&st))
    }

    fn panel_rows(
        panel: String,
        key: String,
        start: u32,
        count: u32,
        sort: Option<ui::TableSort>,
    ) -> Vec<ui::TableRow> {
        if panel != PANEL_ID || key != "functions" {
            return Vec::new();
        }
        let mut st = panel_state().lock().expect("panel state lock");
        let sort_key = |s: Option<ui::TableSort>| s.map(|v| (v.column, v.descending));
        if sort_key(sort) != sort_key(st.sort) {
            st.sort = sort;
            sort_rows(&mut st.rows, sort);
        }
        let begin = (start as usize).min(st.rows.len());
        let end = begin.saturating_add(count as usize).min(st.rows.len());
        st.rows[begin..end]
            .iter()
            .map(|(entry, name)| ui::TableRow {
                key: format!("{entry:#x}"),
                cells: vec![
                    ui::TableCell::Text(name.clone()),
                    ui::TableCell::AddressLink(ui::AddressLink {
                        address: *entry,
                        label: Some(format!("{entry:#x}")),
                    }),
                ],
            })
            .collect()
    }

    fn save_panel(panel: String) -> Option<String> {
        if panel != PANEL_ID {
            return None;
        }
        let filter = panel_state()
            .lock()
            .expect("panel state lock")
            .filter
            .clone();
        (!filter.is_empty()).then_some(filter)
    }

    fn close_panel(_panel: String) {}
}

impl Service for WorkspaceBridge {
    fn start() -> Result<(), String> {
        let state = workspace::state();
        log::log(
            log::Level::Info,
            &format!(
                "Workspace Bridge started in workspace #{} (open={})",
                state.workspace_id, state.open
            ),
        );
        notifications::notify(
            notifications::Tone::Info,
            &format!(
                "Workspace Bridge active on workspace #{}",
                state.workspace_id
            ),
        );
        Ok(())
    }

    fn on_event(event: service::Event) {
        match event {
            service::Event::ProjectOpened => {
                let info = program::info();
                let funcs = functions::functions(0, 1);
                if auto_annotate_enabled()
                    && let Some(first) = funcs.first()
                {
                    notifications::set_progress(
                        PROGRESS_SLOT,
                        &format!("Annotating {}", info.name),
                        0,
                        1,
                    );
                    if let Err(err) = annotate_entry_in_transaction(first.entry, &info.name) {
                        log::log(
                            log::Level::Warning,
                            &format!("Skipped auto-annotation: {err}"),
                        );
                    }
                    notifications::clear_progress(PROGRESS_SLOT);
                }
                panels::invalidate(PANEL_ID);
            }
            service::Event::ProjectClosed => {
                notifications::clear_progress(PROGRESS_SLOT);
                panels::invalidate(PANEL_ID);
            }
            _ => {}
        }
    }

    fn stop() {
        notifications::clear_progress(PROGRESS_SLOT);
        log::log(log::Level::Info, "Workspace Bridge stopped");
    }
}

fn refresh_rows(st: &mut PanelState) {
    let needle = st.filter.to_ascii_lowercase();
    let mut rows = Vec::new();
    let mut start = 0u64;
    loop {
        let page = functions::functions(start, 1024);
        let Some(last) = page.last() else { break };
        for func in &page {
            if needle.is_empty() || func.name.to_ascii_lowercase().contains(&needle) {
                rows.push((func.entry, func.name.clone()));
            }
        }
        let Some(next) = last.entry.checked_add(1) else {
            break;
        };
        start = next;
    }
    sort_rows(&mut rows, st.sort);
    st.rows = rows;
}

fn sort_rows(rows: &mut [(u64, String)], sort: Option<ui::TableSort>) {
    let Some(sort) = sort else { return };
    rows.sort_by(|a, b| {
        let ord = match sort.column {
            0 => a.1.cmp(&b.1),
            _ => a.0.cmp(&b.0),
        };
        if sort.descending { ord.reverse() } else { ord }
    });
}

fn build_panel_tree(st: &PanelState) -> ui::ViewTree {
    let info = program::info();
    let ws = workspace::state();
    let mut nodes: Vec<ui::ViewNode> = Vec::new();
    let mut push = |key: Option<&str>, kind: ui::NodeKind| -> u32 {
        let idx = nodes.len() as u32;
        nodes.push(ui::ViewNode {
            key: key.map(str::to_owned),
            kind,
        });
        idx
    };

    let heading = push(None, ui::NodeKind::Heading(info.name.clone()));
    let meta = push(
        None,
        ui::NodeKind::Text(ui::TextNode {
            text: format!(
                "Workspace #{} · {} · {} matching functions",
                ws.workspace_id,
                info.architecture,
                st.rows.len()
            ),
            style: ui::TextStyle::Muted,
        }),
    );

    let filter = push(
        Some("filter"),
        ui::NodeKind::TextField(ui::TextInputNode {
            label: None,
            value: st.filter.clone(),
            placeholder: Some("Filter functions…".into()),
        }),
    );
    let annotate_btn = push(
        Some("annotate-cursor"),
        ui::NodeKind::Button(ui::ButtonNode {
            label: "Annotate cursor".into(),
            style: ui::ButtonStyle::Primary,
            disabled: st.cursor.is_none(),
        }),
    );
    let refresh_btn = push(
        Some("refresh"),
        ui::NodeKind::Button(ui::ButtonNode {
            label: "Refresh".into(),
            style: ui::ButtonStyle::Normal,
            disabled: false,
        }),
    );
    let toolbar = push(
        None,
        ui::NodeKind::Row(vec![filter, annotate_btn, refresh_btn]),
    );

    let body = if st.rows.is_empty() {
        push(
            None,
            ui::NodeKind::EmptyState(ui::EmptyStateNode {
                title: "No matching functions".into(),
                description: Some("Clear the filter or click Refresh.".into()),
            }),
        )
    } else {
        push(
            Some("functions"),
            ui::NodeKind::Table(ui::TableNode {
                columns: vec![
                    ui::TableColumn {
                        label: "Function".into(),
                        sortable: true,
                    },
                    ui::TableColumn {
                        label: "Address".into(),
                        sortable: true,
                    },
                ],
                row_count: st.rows.len() as u32,
                sort: st.sort,
            }),
        )
    };

    let root = push(
        None,
        ui::NodeKind::Column(vec![heading, meta, toolbar, body]),
    );
    ui::ViewTree { root, nodes }
}

fn auto_annotate_enabled() -> bool {
    matches!(
        preferences::get("auto-annotate-entry"),
        Some(preferences::PreferenceValue::Toggle(true))
    )
}

fn annotate_entry_in_transaction(entry: u64, program_name: &str) -> Result<(), String> {
    transactions::begin("Bridge: annotate first function")
        .map_err(|err| format!("begin failed: {err:?}"))?;

    let comment = format!("Loaded by Workspace Bridge ({program_name})");
    if let Err(err) = annotations::set_annotation(
        entry,
        annotations::AnnotationKind::FunctionComment,
        &comment,
    ) {
        transactions::abort();
        return Err(format!("set_annotation failed: {err:?}"));
    }

    transactions::commit().map_err(|err| format!("commit failed: {err:?}"))?;
    notifications::notify(
        notifications::Tone::Info,
        &format!("Annotated function at {entry:#x}"),
    );
    Ok(())
}

export_full!(WorkspaceBridge);
