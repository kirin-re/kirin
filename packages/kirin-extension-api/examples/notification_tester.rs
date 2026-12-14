//! Example extension with a panel for testing Notification Center notices and progress slots.
//!
//! Build with:
//! `cargo build -p kirin-extension-api --example notification_tester --target wasm32-wasip2`
//! The component is `target/wasm32-wasip2/debug/examples/notification_tester.wasm`.

use std::sync::{Mutex, OnceLock};

use kirin_extension_api::{commands, manifest, notifications, panels, prelude::*, ui};

const PANEL_ID: &str = "tester";
const SLOT_SPINNER: &str = "spinner";
const SLOT_BAR: &str = "bar";
const SLOT_EXTRA_A: &str = "extra-a";
const SLOT_EXTRA_B: &str = "extra-b";
const BAR_TOTAL: u64 = 10;

struct State {
    message: String,
    notices_sent: u64,
    spinner_active: bool,
    bar_done: Option<u64>,
    concurrent_active: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            message: "Test notification message".to_owned(),
            notices_sent: 0,
            spinner_active: false,
            bar_done: None,
            concurrent_active: false,
        }
    }
}

fn state() -> &'static Mutex<State> {
    static STATE: OnceLock<Mutex<State>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(State::default()))
}

struct NotificationTester;

impl Extension for NotificationTester {
    fn manifest() -> Manifest {
        Manifest {
            id: "example.notification-tester".into(),
            name: "Notification Tester".into(),
            version: "0.1.0".into(),
            description: "Panel for testing info, warning, error, spinner, and determinate \
                          progress notifications."
                .into(),
            permissions: vec![],
            commands: vec![],
            menu_items: vec![],
            preferences: vec![],
            panels: vec![panels::Panel {
                id: PANEL_ID.into(),
                title: "Notification Tester".into(),
                placement: panels::PanelPlacement::Right,
                scope: panels::PanelScope::ProgramView,
                follows_cursor: false,
            }],
            capabilities: manifest::Capabilities {
                http_hosts: vec![],
                socket_endpoints: vec![],
            },
            service: None,
        }
    }

    fn run_command(
        command: String,
        _invocation: commands::Invocation,
    ) -> Result<Option<String>, String> {
        Err(format!("Unknown command {command}"))
    }
}

impl Panels for NotificationTester {
    fn open_panel(panel: String, _state: Option<String>) -> Result<ui::ViewTree, String> {
        if panel != PANEL_ID {
            return Err(format!("Unknown panel {panel}"));
        }
        let st = state().lock().expect("state lock");
        Ok(build_tree(&st))
    }

    fn panel_event(panel: String, event: panels::Event) -> Result<ui::ViewTree, String> {
        if panel != PANEL_ID {
            return Err(format!("Unknown panel {panel}"));
        }
        let mut st = state().lock().expect("state lock");
        let text = || {
            let trimmed = st.message.trim();
            if trimmed.is_empty() {
                "Test notification".to_owned()
            } else {
                trimmed.to_owned()
            }
        };

        match event {
            panels::Event::TextChanged((key, value)) if key == "message" => {
                st.message = value;
            }
            panels::Event::Button(key) => match key.as_str() {
                "notify-info" => {
                    notifications::notify(notifications::Tone::Info, &text());
                    st.notices_sent += 1;
                }
                "notify-warning" => {
                    notifications::notify(notifications::Tone::Warning, &text());
                    st.notices_sent += 1;
                }
                "notify-error" => {
                    notifications::notify(notifications::Tone::Error, &text());
                    st.notices_sent += 1;
                }
                "notify-burst" => {
                    let msg = text();
                    notifications::notify(notifications::Tone::Info, &format!("[Info] {msg}"));
                    notifications::notify(
                        notifications::Tone::Warning,
                        &format!("[Warning] {msg}"),
                    );
                    notifications::notify(notifications::Tone::Error, &format!("[Error] {msg}"));
                    st.notices_sent += 3;
                }
                "spinner-start" => {
                    notifications::set_progress(SLOT_SPINNER, &text(), 0, 0);
                    st.spinner_active = true;
                }
                "spinner-clear" => {
                    notifications::clear_progress(SLOT_SPINNER);
                    st.spinner_active = false;
                }
                "bar-step" => {
                    let next = match st.bar_done {
                        None => 2,
                        Some(done) if done >= BAR_TOTAL => 0,
                        Some(done) => (done + 2).min(BAR_TOTAL),
                    };
                    notifications::set_progress(SLOT_BAR, &text(), next, BAR_TOTAL);
                    st.bar_done = Some(next);
                }
                "bar-clear" => {
                    notifications::clear_progress(SLOT_BAR);
                    st.bar_done = None;
                }
                "concurrent-start" => {
                    notifications::set_progress(SLOT_EXTRA_A, "Scanning imports", 0, 0);
                    notifications::set_progress(SLOT_EXTRA_B, "Indexing symbols", 4, 10);
                    st.concurrent_active = true;
                }
                "progress-clear-all" => {
                    notifications::clear_progress(SLOT_SPINNER);
                    notifications::clear_progress(SLOT_BAR);
                    notifications::clear_progress(SLOT_EXTRA_A);
                    notifications::clear_progress(SLOT_EXTRA_B);
                    st.spinner_active = false;
                    st.bar_done = None;
                    st.concurrent_active = false;
                }
                _ => {}
            },
            _ => {}
        }

        Ok(build_tree(&st))
    }

    fn panel_rows(
        _panel: String,
        _key: String,
        _start: u32,
        _count: u32,
        _sort: Option<ui::TableSort>,
    ) -> Vec<ui::TableRow> {
        Vec::new()
    }

    fn save_panel(_panel: String) -> Option<String> {
        None
    }

    fn close_panel(_panel: String) {
        let mut st = state().lock().expect("state lock");
        notifications::clear_progress(SLOT_SPINNER);
        notifications::clear_progress(SLOT_BAR);
        notifications::clear_progress(SLOT_EXTRA_A);
        notifications::clear_progress(SLOT_EXTRA_B);
        st.spinner_active = false;
        st.bar_done = None;
        st.concurrent_active = false;
    }
}

fn build_tree(st: &State) -> ui::ViewTree {
    let mut nodes: Vec<ui::ViewNode> = Vec::new();
    let mut push = |key: Option<&str>, kind: ui::NodeKind| -> u32 {
        let idx = nodes.len() as u32;
        nodes.push(ui::ViewNode {
            key: key.map(str::to_owned),
            kind,
        });
        idx
    };

    let heading = push(None, ui::NodeKind::Heading("Notification Tester".into()));
    let message_input = push(
        Some("message"),
        ui::NodeKind::TextField(ui::TextInputNode {
            label: Some("Message".into()),
            value: st.message.clone(),
            placeholder: Some("Notification text…".into()),
        }),
    );

    let notices_label = push(
        None,
        ui::NodeKind::Text(ui::TextNode {
            text: "Notices (toast + history)".into(),
            style: ui::TextStyle::Muted,
        }),
    );
    let btn_info = push(
        Some("notify-info"),
        ui::NodeKind::Button(ui::ButtonNode {
            label: "Info".into(),
            style: ui::ButtonStyle::Normal,
            disabled: false,
        }),
    );
    let btn_warn = push(
        Some("notify-warning"),
        ui::NodeKind::Button(ui::ButtonNode {
            label: "Warning".into(),
            style: ui::ButtonStyle::Normal,
            disabled: false,
        }),
    );
    let btn_err = push(
        Some("notify-error"),
        ui::NodeKind::Button(ui::ButtonNode {
            label: "Error".into(),
            style: ui::ButtonStyle::Destructive,
            disabled: false,
        }),
    );
    let btn_burst = push(
        Some("notify-burst"),
        ui::NodeKind::Button(ui::ButtonNode {
            label: "Burst (3)".into(),
            style: ui::ButtonStyle::Primary,
            disabled: false,
        }),
    );
    let notices_row = push(
        None,
        ui::NodeKind::Row(vec![btn_info, btn_warn, btn_err, btn_burst]),
    );

    let progress_label = push(
        None,
        ui::NodeKind::Text(ui::TextNode {
            text: "Active progress slots".into(),
            style: ui::TextStyle::Muted,
        }),
    );
    let btn_spinner_start = push(
        Some("spinner-start"),
        ui::NodeKind::Button(ui::ButtonNode {
            label: "Start spinner".into(),
            style: ui::ButtonStyle::Normal,
            disabled: false,
        }),
    );
    let btn_spinner_clear = push(
        Some("spinner-clear"),
        ui::NodeKind::Button(ui::ButtonNode {
            label: "Clear spinner".into(),
            style: ui::ButtonStyle::Normal,
            disabled: !st.spinner_active,
        }),
    );
    let spinner_row = push(
        None,
        ui::NodeKind::Row(vec![btn_spinner_start, btn_spinner_clear]),
    );

    let bar_label = match st.bar_done {
        Some(done) => format!("Advance bar ({done}/{BAR_TOTAL})"),
        None => "Start progress bar".into(),
    };
    let btn_bar_step = push(
        Some("bar-step"),
        ui::NodeKind::Button(ui::ButtonNode {
            label: bar_label,
            style: ui::ButtonStyle::Normal,
            disabled: false,
        }),
    );
    let btn_bar_clear = push(
        Some("bar-clear"),
        ui::NodeKind::Button(ui::ButtonNode {
            label: "Clear bar".into(),
            style: ui::ButtonStyle::Normal,
            disabled: st.bar_done.is_none(),
        }),
    );
    let bar_row = push(None, ui::NodeKind::Row(vec![btn_bar_step, btn_bar_clear]));

    let btn_concurrent = push(
        Some("concurrent-start"),
        ui::NodeKind::Button(ui::ButtonNode {
            label: "Start 2 concurrent".into(),
            style: ui::ButtonStyle::Primary,
            disabled: false,
        }),
    );
    let btn_clear_all = push(
        Some("progress-clear-all"),
        ui::NodeKind::Button(ui::ButtonNode {
            label: "Clear all progress".into(),
            style: ui::ButtonStyle::Destructive,
            disabled: !st.spinner_active && st.bar_done.is_none() && !st.concurrent_active,
        }),
    );
    let multi_row = push(None, ui::NodeKind::Row(vec![btn_concurrent, btn_clear_all]));

    let active_count = usize::from(st.spinner_active)
        + usize::from(st.bar_done.is_some())
        + if st.concurrent_active { 2 } else { 0 };
    let status = push(
        None,
        ui::NodeKind::Text(ui::TextNode {
            text: format!(
                "Sent {} notices · {} active progress slot(s)",
                st.notices_sent, active_count
            ),
            style: ui::TextStyle::Muted,
        }),
    );

    let root = push(
        None,
        ui::NodeKind::Column(vec![
            heading,
            message_input,
            notices_label,
            notices_row,
            progress_label,
            spinner_row,
            bar_row,
            multi_row,
            status,
        ]),
    );
    ui::ViewTree { root, nodes }
}

export_panels!(NotificationTester);
