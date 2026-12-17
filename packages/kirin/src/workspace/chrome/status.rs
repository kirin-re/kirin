//! Status bar of a main window.
//!
//! It shows the active program, its architecture, and the cursor address on the left.
//!
//! In a multi-file project, the program name is a menu for switching files. The Notification
//! Center sits on the right. Empty slots use no space.

use crate::state::App;
use crate::widgets::{IconProps, icons};
use kirin_app::commands;
use kirin_app::navigation::PanelId;
use zgui::prelude::*;
use std::time::Duration;
use zgui::reactive::RenderEffect;
use zgui_ui::prelude::*;
use zgui_ui_primitives::{Align, Placement, Side};

use super::notifications::NotificationCenterStatusProps;
use crate::widgets::search_popover::{Entry, Options, SearchPopoverProps};
use crate::workspace::frame::Workspace;

/// Which side of the status bar a [`StatusSegment`] sits on, determining where its divider draws.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum StatusSide {
    #[default]
    Left,
    Right,
}

/// Standardized full-height segment in the status bar.
///
/// Pass `interactive = true` when wrapping a clickable `zgui_ui` ghost button or popover trigger
/// so the button fills the segment edge-to-edge.
#[component]
pub fn StatusSegment(
    #[prop(default = StatusSide::Left)] side: StatusSide,
    #[prop(default = false)] interactive: bool,
    #[prop(default = false)] fixed: bool,
    #[prop(into, optional)] class: Classes,
    children: Children,
) -> impl IntoView {
    let base = match (side, interactive, fixed) {
        (StatusSide::Left, false, false) => "kirin-status-segment",
        (StatusSide::Left, false, true) => "kirin-status-segment kirin-status-segment--fixed",
        (StatusSide::Left, true, false) => "kirin-status-segment kirin-status-segment--interactive",
        (StatusSide::Left, true, true) => {
            "kirin-status-segment kirin-status-segment--interactive kirin-status-segment--fixed"
        }
        (StatusSide::Right, false, false) => "kirin-status-segment kirin-status-segment--right",
        (StatusSide::Right, false, true) => {
            "kirin-status-segment kirin-status-segment--right kirin-status-segment--fixed"
        }
        (StatusSide::Right, true, false) => {
            "kirin-status-segment kirin-status-segment--right kirin-status-segment--interactive"
        }
        (StatusSide::Right, true, true) => {
            "kirin-status-segment kirin-status-segment--right kirin-status-segment--interactive kirin-status-segment--fixed"
        }
    };
    view! {
        row(class = base, class = class) {
            {children.into_view_once()}
        }
    }
}

/// Content of the left segments of the status bar for the active program view.
#[derive(Clone, PartialEq)]
struct Shown {
    view: PanelId,
    image: String,
    name: String,
    architecture: String,
    address: u64,
    selected: Option<u64>,
}

fn address_text(address: u64, selected: Option<u64>) -> String {
    match selected {
        Some(length) => tr!(
            "status-address-selection",
            address = format!("{address:#x}"),
            count = length,
        ),
        None => format!("0x{address:x}"),
    }
}

#[component]
pub fn StatusBar(workspace: Workspace) -> impl IntoView {
    let app = App::get();
    let shown = Memo::new(move |_| {
        let context = workspace.active_context()?;
        let name = app
            .hub
            .projects
            .with(|p| {
                p.get(&context.program.image)
                    .and_then(|p| p.program(&context.program.image))
                    .map(|program| program.name.clone())
            })
            .unwrap_or_else(|| context.program.name.clone());
        Some(Shown {
            view: context.source,
            image: context.program.image.clone(),
            name,
            architecture: context.program.architecture.clone(),
            address: context.address(),
            selected: context.selection.byte_len(),
        })
    });
    // A change to the files of the project rebuilds the program segment and, with it, the file
    // picker.
    let members = Memo::new(move |_| {
        let image = shown.with(|s| s.as_ref().map(|s| s.image.clone()))?;
        app.hub.projects.with(|p| p.get(&image).map(files))
    });
    let server_enabled = Memo::new(move |_| app.prefs.values.with(|p| p.server.enabled));
    view! {
        row(class = "kirin-statusbar") {
            {{move || shown.get().filter(|_| members.with(|_| true)).map(|shown| view! {
                ProgramSegment(workspace = workspace, view = shown.view, image = shown.image.clone(), name = shown.name.clone())
            }.into_view())}}
            {{move || shown.get().map(|shown| view! {
                StatusSegment(fixed = true) {
                    text(class = "kirin-ellipsis") {{shown.architecture}}
                }
            }.into_view())}}
            {{move || shown.get().map(|shown| {
                view! { AddressSegment(workspace = workspace, address = shown.address, selected = shown.selected) }.into_view()
            })}}
            spacer()
            row(class = "kirin-statusbar__right") {
                row(class = "kirin-statusbar__slot") {
                    {move || server_enabled.get().then(|| view! { ServerStatusSegment() }.into_view())}
                }
                NotificationCenterStatus(workspace = workspace)
            }
        }
    }
}

// Returns the image and display name of each program in `project`, in project order.
fn files(project: &crate::state::hub::Project) -> Vec<(String, String)> {
    project
        .programs
        .iter()
        .map(|program| (program.image.clone(), program.name.clone()))
        .collect()
}

/// Shows the active program's name. In a multi-file project, clicking it opens a menu of the
/// project's files.
#[component]
fn ProgramSegment(
    workspace: Workspace,
    view: PanelId,
    image: String,
    name: String,
) -> impl IntoView {
    let app = App::get();
    let files: Vec<(String, String)> = app
        .hub
        .projects
        .with_untracked(|p| p.get(&image).map(files).unwrap_or_default());
    if files.len() <= 1 {
        return crate::Boxed::boxed(view! {
            StatusSegment(class = "kirin-status-program") {
                text(class = "kirin-ellipsis") {{name}}
            }
        });
    }
    let _ = view;
    // Programs that are not open are marked "Not open", and they open when picked.
    let entries = Signal::derive_local(move || {
        let open: std::collections::HashSet<String> = app
            .hub
            .contexts
            .with(|c| c.values().map(|c| c.program.image.clone()).collect());
        files
            .iter()
            .enumerate()
            .map(|(key, (file, label))| {
                let program = file.clone();
                Entry::new(key as u64, label.clone(), move || {
                    crate::workspace::dock::views::show_program(workspace, &program)
                })
                .detail((!open.contains(file)).then(|| tr!("status-file-not-open")))
                .checked(*file == image)
            })
            .collect::<Vec<_>>()
    });
    crate::Boxed::boxed(view! {
        StatusSegment(interactive = true) {
            SearchPopover(
                options = {Options {
                    placeholder: tr!("status-file-search-placeholder"),
                    empty: tr!("status-file-search-empty"),
                }},
                entries = entries,
                label = tr!("status-switch-file"),
                class = "kirin-status-segment__button kirin-status-program kirin-ellipsis"
            ) {
                text {{name}}
                Icon(icon = icons::CHEVRONS_UP_DOWN)
            }
        }
    })
}

/// Shows the cursor address and selection. Pressing it opens the finder, which goes to an address
/// or symbol.
#[component]
fn AddressSegment(workspace: Workspace, address: u64, selected: Option<u64>) -> impl IntoView {
    let app = App::get();
    let tooltip = move || match app.keymap.label(&commands::FIND.id) {
        Some(key) => tr!(
            "label-with-shortcut",
            label = commands::FIND.label(),
            shortcut = key,
        ),
        None => commands::FIND.label(),
    };
    let hex = format!("0x{address:x}");
    let full = address_text(address, selected);
    let (prefix, suffix) = match full.split_once(&hex) {
        Some((pre, suf)) => (pre.to_owned(), suf.to_owned()),
        None => (full, String::new()),
    };
    view! {
        StatusSegment(interactive = true) {
            Button(
                variant = ButtonVariant::Ghost,
                size = ButtonSize::Xs,
                class = "kirin-status-segment__button kirin-status-address kirin-ellipsis",
                a11y:label = tooltip,
                attr:title = Signal::derive_local(move || Some(tooltip())),
                on:click = move |_| crate::workspace::commands::dispatch::run(workspace.frame, &commands::FIND.id)
            ) {
                {{(!prefix.is_empty()).then(|| view! { text {{prefix}} }.into_view())}}
                text(class = "kirin-status-address__hex kirin-mono") {{hex}}
                {{(!suffix.is_empty()).then(|| view! { text {{suffix}} }.into_view())}}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::address_text;

    #[test]
    fn the_address_names_the_selection_size() {
        assert_eq!(address_text(0x401000, None), "0x401000");
        assert_eq!(address_text(0x10, Some(4)), "0x10, 4 bytes selected");
    }
}

fn format_idle(idle_secs: u64) -> String {
    if idle_secs < 5 {
        "active".to_owned()
    } else if idle_secs < 60 {
        format!("{idle_secs}s ago")
    } else {
        format!("{}m ago", idle_secs / 60)
    }
}

/// Right-side status bar indicator and quick-control popover for the local MCP/RPC server.
#[component]
fn ServerStatusSegment() -> impl IntoView {
    let app = App::get();
    let open = RwSignal::new_local(false);
    let tooltip_open = RwSignal::new_local(false);
    let copied = RwSignal::new_local(0u8); // 0=none, 1=config, 2=token
    let clipboard = StoredValue::new_local(try_use_clipboard());

    let sync_open = RenderEffect::new(move |_| {
        if open.get() {
            tooltip_open.set(false);
            copied.set(0);
        }
    });
    on_cleanup_local(move || drop(sync_open));

    let enabled = Binding::controlled(
        Signal::derive_local(move || app.prefs.values.with(|p| p.server.enabled)),
        move |on: bool| {
            copied.set(0);
            app.prefs.edit(|p| p.server.enabled = on);
        },
    );

    let read_only = Binding::controlled(
        Signal::derive_local(move || app.prefs.values.with(|p| p.server.read_only)),
        move |on: bool| {
            app.prefs.edit(|p| p.server.read_only = on);
        },
    );

    let tooltip_text = Signal::derive_local(move || {
        let status = app.server.status.get();
        let sessions = app.server.sessions.get();
        match status {
            crate::server::ServerStatus::Stopped => "MCP Server: stopped (click to configure)".to_owned(),
            crate::server::ServerStatus::Failed(reason) => format!("MCP Server error: {reason}"),
            crate::server::ServerStatus::Running(info) => {
                let mode = if info.read_only { "read-only" } else { "read-write" };
                if sessions.is_empty() {
                    format!("MCP Server: listening on :{} ({mode})", info.port)
                } else {
                    let names: Vec<&str> = sessions.iter().map(|s| s.client_name.as_str()).collect();
                    format!(
                        "MCP Server: {} connected ({}) · :{} ({mode})",
                        sessions.len(),
                        names.join(", "),
                        info.port
                    )
                }
            }
        }
    });


    view! {
        StatusSegment(side = StatusSide::Right, interactive = true) {
            Tooltip(open = tooltip_open, delay = Duration::from_millis(300)) {
                Popover(open = open) {
                    TooltipTrigger(class = "kirin-status-tooltip-trigger") {
                        PopoverTrigger(
                            variant = ButtonVariant::Ghost,
                            size = ButtonSize::Xs,
                            class = "kirin-status-segment__button kirin-status-mcp",
                            a11y:label = move || tooltip_text.get()
                        ) {
                            {move || {
                                let status = app.server.status.get();
                                let sessions = app.server.sessions.get();
                                let busy = sessions.iter().any(|s| s.active_tool.is_some());
                                match status {
                                    crate::server::ServerStatus::Stopped => AnyView::new(view! {
                                        row(class = "kirin-status-mcp__dot kirin-status-mcp__dot--stopped")
                                        text(class = "kirin-status-mcp__label--stopped") {{tr!("status-server-stopped")}}
                                    }),
                                    crate::server::ServerStatus::Failed(_) => AnyView::new(view! {
                                        row(class = "kirin-status-mcp__dot kirin-status-mcp__dot--error")
                                        text() {{tr!("status-server-error")}}
                                    }),
                                    crate::server::ServerStatus::Running(info) => {
                                        let connected = !sessions.is_empty();
                                        let label = if connected {
                                            tr!("status-server-connected", count = sessions.len())
                                        } else if info.read_only {
                                            tr!("status-server-read-only", port = info.port)
                                        } else {
                                            tr!("status-server-read-write", port = info.port)
                                        };
                                        AnyView::new(view! {
                                            {if busy {
                                                AnyView::new(view! { Spinner(class = "kirin-status-spinner") })
                                            } else if connected {
                                                AnyView::new(view! { row(class = "kirin-status-mcp__dot kirin-status-mcp__dot--connected") })
                                            } else {
                                                AnyView::new(view! { row(class = "kirin-status-mcp__dot kirin-status-mcp__dot--listening") })
                                            }}
                                            text() {{label}}
                                        })
                                    }
                                }
                            }}
                        }
                    }
                    PopoverContent(
                        placement = Placement::new(Side::Top, Align::End),
                        offset = 8.0,
                        class = "kirin-mcp-popover"
                    ) {
                        row(class = "kirin-mcp-popover__header") {
                            row(class = "kirin-mcp-popover__title-group") {
                                PopoverTitle {{tr!("preferences-server")}}
                                {move || {
                                    let status = app.server.status.get();
                                    let count = app.server.sessions.with(|s| s.len());
                                    let (badge_class, badge_text) = match status {
                                        crate::server::ServerStatus::Stopped => (
                                            "kirin-mcp-popover__badge",
                                            tr!("status-server-popover-stopped"),
                                        ),
                                        crate::server::ServerStatus::Failed(_) => (
                                            "kirin-mcp-popover__badge kirin-mcp-popover__badge--error",
                                            tr!("status-server-popover-error"),
                                        ),
                                        crate::server::ServerStatus::Running(_) if count > 0 => (
                                            "kirin-mcp-popover__badge kirin-mcp-popover__badge--connected",
                                            tr!("status-server-popover-connected", count = count),
                                        ),
                                        crate::server::ServerStatus::Running(_) => (
                                            "kirin-mcp-popover__badge",
                                            tr!("status-server-popover-listening"),
                                        ),
                                    };
                                    view! { text(class = badge_class) {{badge_text}} }
                                }}
                            }
                            Button(
                                variant = ButtonVariant::Ghost,
                                size = ButtonSize::IconXs,
                                a11y:label = tr!("status-server-popover-settings"),
                                attr:title = tr!("status-server-popover-settings"),
                                on:click = move |_| {
                                    open.set(false);
                                    crate::windows::preferences::open_server();
                                }
                            ) {
                                Icon(icon = icons::SETTINGS)
                            }
                        }
                        column(class = "kirin-mcp-popover__body") {
                            row(class = "kirin-mcp-popover__toggle") {
                                text(class = "kirin-mcp-popover__toggle-label") {{tr!("status-server-popover-enable")}}
                                Switch(checked = enabled, size = SwitchSize::Sm)
                            }
                            row(class = "kirin-mcp-popover__toggle") {
                                text(class = "kirin-mcp-popover__toggle-label") {{tr!("status-server-popover-read-only")}}
                                Switch(checked = read_only, size = SwitchSize::Sm)
                            }
                            {move || match app.server.status.get() {
                                crate::server::ServerStatus::Failed(reason) => Some(AnyView::new(view! {
                                    text(class = "kirin-mcp-popover__error") {{reason}}
                                })),
                                crate::server::ServerStatus::Running(info) => {
                                    let sessions = app.server.sessions.get();
                                    let endpoint = info.mcp_url.clone();
                                    Some(AnyView::new(view! {
                                        text(class = "kirin-mcp-popover__endpoint kirin-mono kirin-ellipsis") {{endpoint}}
                                        text(class = "kirin-mcp-popover__section") {{tr!("status-server-popover-clients")}}
                                        column(class = "kirin-mcp-popover__clients") {
                                            {if sessions.is_empty() {
                                                AnyView::new(view! {
                                                    text(class = "kirin-mcp-popover__empty") {{tr!("status-server-popover-waiting")}}
                                                })
                                            } else {
                                                let rows: Vec<AnyView> = sessions
                                                    .into_iter()
                                                    .map(|s| {
                                                        let sid = s.id.clone();
                                                        let title = match &s.client_version {
                                                            Some(v) if !v.is_empty() => format!("{} ({v})", s.client_name),
                                                            _ => s.client_name.clone(),
                                                        };
                                                        let detail = match &s.active_tool {
                                                            Some(tool) => format!("Running {tool}…"),
                                                            None => format!(
                                                                "{} · {} calls · {}",
                                                                s.transport.to_uppercase(),
                                                                s.request_count,
                                                                format_idle(s.idle_secs)
                                                            ),
                                                        };
                                                        let is_busy = s.active_tool.is_some();
                                                        AnyView::new(view! {
                                                            row(class = "kirin-mcp-popover__client") {
                                                                row(class = "kirin-mcp-popover__client-main") {
                                                                    {if is_busy {
                                                                        AnyView::new(view! { Spinner(class = "kirin-status-spinner") })
                                                                    } else {
                                                                        AnyView::new(view! { row(class = "kirin-status-mcp__dot kirin-status-mcp__dot--connected") })
                                                                    }}
                                                                    column(class = "kirin-mcp-popover__client-meta") {
                                                                        text(class = "kirin-mcp-popover__client-name kirin-ellipsis") {{title}}
                                                                        text(class = "kirin-mcp-popover__client-detail kirin-ellipsis") {{detail}}
                                                                    }
                                                                }
                                                                Button(
                                                                    variant = ButtonVariant::Ghost,
                                                                    size = ButtonSize::IconXs,
                                                                    on:click = move |_| app.server.disconnect_session(&sid)
                                                                ) {
                                                                    Icon(icon = icons::X)
                                                                }
                                                            }
                                                        })
                                                    })
                                                    .collect();
                                                AnyView::new(rows)
                                            }}
                                        }
                                        row(class = "kirin-mcp-popover__actions") {
                                            Button(
                                                variant = ButtonVariant::Outline,
                                                size = ButtonSize::Xs,
                                                on:click = move |_| {
                                                    if let crate::server::ServerStatus::Running(info) = app.server.status.get_untracked() {
                                                        clipboard.with_value(|cb| {
                                                            if let Some(cb) = cb.as_ref() {
                                                                cb.set_text(ClipboardKind::Standard, info.mcp_client_config_json());
                                                                copied.set(1);
                                                            }
                                                        });
                                                    }
                                                }
                                            ) {
                                                {{move || if copied.get() == 1 {
                                                    tr!("preferences-server-copied")
                                                } else {
                                                    tr!("status-server-popover-copy-config")
                                                }}}
                                            }
                                            Button(
                                                variant = ButtonVariant::Outline,
                                                size = ButtonSize::Xs,
                                                on:click = move |_| {
                                                    if let crate::server::ServerStatus::Running(info) = app.server.status.get_untracked() {
                                                        clipboard.with_value(|cb| {
                                                            if let Some(cb) = cb.as_ref() {
                                                                cb.set_text(ClipboardKind::Standard, info.token);
                                                                copied.set(2);
                                                            }
                                                        });
                                                    }
                                                }
                                            ) {
                                                {{move || if copied.get() == 2 {
                                                    tr!("preferences-server-copied")
                                                } else {
                                                    tr!("status-server-popover-copy-token")
                                                }}}
                                            }
                                        }
                                    }))
                                }
                                crate::server::ServerStatus::Stopped => None,
                            }}
                        }
                    }
                }
                TooltipContent(placement = Placement::new(Side::Top, Align::End), offset = 8.0) {
                    {move || tooltip_text.get()}
                }
            }
        }
    }
}
