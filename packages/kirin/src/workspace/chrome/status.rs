//! Status bar of a main window.
//!
//! It shows the active program, its architecture, and the cursor address on the left.
//!
//! The leftmost segment opens a project management popover for switching, adding, and
//! removing programs. The Notification Center sits on the right. Empty slots use no space.

use crate::state::App;
use crate::widgets::{IconProps, icons};
use kirin_app::commands;
use std::time::Duration;
use zgui::prelude::*;
use zgui::reactive::RenderEffect;
use zgui_ui::prelude::*;
use zgui_ui_primitives::{Align, Placement, Side};

use super::notifications::NotificationCenterStatusProps;
use crate::widgets::search_bar::SearchBarProps;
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
                p.get(&context.program.id)
                    .and_then(|p| p.program(&context.program.id))
                    .map(|program| program.name.clone())
            })
            .unwrap_or_else(|| context.program.name.clone());
        Some(Shown {
            image: context.program.id.clone(),
            name,
            architecture: context.program.architecture.clone(),
            address: context.address(),
            selected: context.selection.byte_len(),
        })
    });
    let server_enabled = Memo::new(move |_| app.prefs.values.with(|p| p.server.enabled));
    view! {
        row(class = "kirin-statusbar") {
            {{move || shown.get().map(|shown| view! {
                ProgramSegment(workspace = workspace, image = shown.image.clone(), name = shown.name.clone())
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

/// Snapshot of the active project shown inside the status bar's project popover.
#[derive(Clone, PartialEq)]
struct ProjectOverview {
    title: String,
    file: Option<std::path::PathBuf>,
    modified: bool,
    programs: Vec<(String, String)>,
}

/// Shows the active program's name and opens a project management popover for switching, adding,
/// and removing programs.
#[component]
fn ProgramSegment(workspace: Workspace, image: String, name: String) -> impl IntoView {
    let app = App::get();
    let open = RwSignal::new_local(false);
    let filter = RwSignal::new_local(String::new());
    let reset_filter = RenderEffect::new(move |_| {
        if !open.get() {
            filter.set(String::new());
        }
    });
    on_cleanup_local(move || drop(reset_filter));

    let active_image = StoredValue::new_local(image);
    let overview = Memo::new(move |_| {
        let current = active_image.get_value();
        app.hub.projects.with(|projects| {
            let state = projects.get(&current)?;
            Some(ProjectOverview {
                title: state.title(),
                file: state.file.clone(),
                modified: state.modified(),
                programs: state
                    .programs
                    .iter()
                    .map(|p| (p.image.clone(), p.name.clone()))
                    .collect(),
            })
        })
    });

    view! {
        StatusSegment(interactive = true) {
            Popover(open = open) {
                PopoverTrigger(
                    variant = ButtonVariant::Ghost,
                    size = ButtonSize::Xs,
                    class = "kirin-status-segment__button kirin-status-program kirin-ellipsis",
                    a11y:label = tr!("status-project-manage")
                ) {
                    text(class = "kirin-ellipsis") {{name}}
                    Icon(icon = icons::CHEVRONS_UP_DOWN)
                }
                PopoverContent(
                    placement = Placement::new(Side::Top, Align::Start),
                    offset = 8.0,
                    class = "kirin-project-popover"
                ) {
                    {move || {
                        let Some(project) = overview.get() else {
                            return AnyView::new(());
                        };
                        let current = active_image.get_value();
                        let save_image = current.clone();
                        let add_image = current.clone();
                        let reveal_path = project.file.clone();
                        let path_text = project.file.as_deref().map(kirin_app::text::tilde);
                        let badge = if project.file.is_none() {
                            Some(tr!("status-project-unsaved"))
                        } else if project.modified {
                            Some(tr!("status-project-modified"))
                        } else {
                            None
                        };
                        let can_save = project.file.is_none() || project.modified;
                        let show_search = project.programs.len() >= 5;
                        let total_programs = project.programs.len();
                        let all_programs = project.programs;

                        AnyView::new(view! {
                            row(class = "kirin-project-popover__header") {
                                row(class = "kirin-project-popover__title-group") {
                                    PopoverTitle(class = "kirin-ellipsis") {{project.title}}
                                    {badge.map(|label| view! {
                                        Badge(variant = BadgeVariant::Outline) {{label}}
                                    }.into_view())}
                                }
                                row(class = "kirin-project-popover__header-actions") {
                                    {can_save.then(|| view! {
                                        Tooltip {
                                            TooltipTrigger {
                                                Button(
                                                    variant = ButtonVariant::Ghost,
                                                    size = ButtonSize::IconXs,
                                                    a11y:label = tr!("status-project-save"),
                                                    on:click = move |_| {
                                                        open.set(false);
                                                        crate::workspace::session::projects::save_project(
                                                            workspace,
                                                            save_image.clone(),
                                                            false,
                                                            |_| {},
                                                        );
                                                    }
                                                ) {
                                                    Icon(icon = icons::SAVE)
                                                }
                                            }
                                            TooltipContent {{tr!("status-project-save")}}
                                        }
                                    }.into_view())}
                                    {reveal_path.map(|path| {
                                        let reveal_label = crate::workspace::welcome::show_in_folder();
                                        let tooltip_label = reveal_label.clone();
                                        view! {
                                            Tooltip {
                                                TooltipTrigger {
                                                    Button(
                                                        variant = ButtonVariant::Ghost,
                                                        size = ButtonSize::IconXs,
                                                        a11y:label = reveal_label.clone(),
                                                        on:click = move |_| {
                                                            open.set(false);
                                                            let _ = opener::reveal(&path);
                                                        }
                                                    ) {
                                                        Icon(icon = icons::FOLDER_OPEN)
                                                    }
                                                }
                                                TooltipContent {{tooltip_label.clone()}}
                                            }
                                        }.into_view()
                                    })}
                                }
                            }
                            {path_text.map(|path| view! {
                                text(class = "kirin-project-popover__path kirin-mono kirin-ellipsis") {{path}}
                            }.into_view())}
                            column(class = "kirin-project-popover__body") {
                                Separator()
                                text(class = "kirin-project-popover__section") {{tr!("status-project-programs")}}
                                {show_search.then(|| view! {
                                    SearchBar(
                                        value = filter,
                                        placeholder = tr!("status-file-search-placeholder")
                                    )
                                }.into_view())}
                                {move || {
                                    let query = filter.get().trim().to_lowercase();
                                    let open_images: std::collections::HashSet<String> = app
                                        .hub
                                        .contexts
                                        .with(|c| c.values().map(|c| c.program.id.clone()).collect());
                                    let filtered: Vec<_> = all_programs
                                        .iter()
                                        .filter(|(_, label)| {
                                            query.is_empty() || label.to_lowercase().contains(&query)
                                        })
                                        .cloned()
                                        .collect();
                                    if filtered.is_empty() {
                                        return AnyView::new(view! {
                                            text(class = "kirin-project-popover__empty") {{tr!("status-file-search-empty")}}
                                        });
                                    }
                                    let rows: Vec<AnyView> = filtered
                                        .into_iter()
                                        .map(|(prog_image, label)| {
                                            let is_active = prog_image == current;
                                            let is_open = open_images.contains(&prog_image);
                                            let status_label = if is_active {
                                                tr!("status-project-program-active")
                                            } else if is_open {
                                                tr!("status-project-program-open")
                                            } else {
                                                tr!("status-file-not-open")
                                            };
                                            let switch_image = prog_image.clone();
                                            let rename_image = prog_image.clone();
                                            let export_image = prog_image.clone();
                                            let remove_image = prog_image;
                                            let can_remove = total_programs > 1;
                                            AnyView::new(view! {
                                                Item(
                                                    variant = ItemVariant::Outline,
                                                    size = ItemSize::Sm,
                                                    class = "kirin-project-popover__item"
                                                ) {
                                                    control(
                                                        class = "kirin-project-popover__select",
                                                        tabindex = Focus::Sequential,
                                                        a11y:role = Role::Button,
                                                        a11y:label = label.clone(),
                                                        on:click = move |_| {
                                                            open.set(false);
                                                            crate::workspace::dock::views::show_program(
                                                                workspace,
                                                                &switch_image,
                                                            );
                                                        }
                                                    ) {
                                                        ItemMedia {
                                                            Icon(icon = if is_active { icons::CHECK } else { icons::FILE_CODE })
                                                        }
                                                        ItemContent {
                                                            ItemTitle(class = "kirin-ellipsis") {{label}}
                                                            ItemDescription(class = "kirin-ellipsis") {{status_label}}
                                                        }
                                                    }
                                                    ItemActions {
                                                        Tooltip {
                                                            TooltipTrigger {
                                                                Button(
                                                                    variant = ButtonVariant::Ghost,
                                                                    size = ButtonSize::IconXs,
                                                                    a11y:label = tr!("status-project-program-rename"),
                                                                    on:click = move |_| {
                                                                        open.set(false);
                                                                        crate::workspace::session::projects::rename_program(
                                                                            workspace,
                                                                            rename_image.clone(),
                                                                        );
                                                                    }
                                                                ) {
                                                                    Icon(icon = icons::PENCIL)
                                                                }
                                                            }
                                                            TooltipContent {{tr!("status-project-program-rename")}}
                                                        }
                                                        Tooltip {
                                                            TooltipTrigger {
                                                                Button(
                                                                    variant = ButtonVariant::Ghost,
                                                                    size = ButtonSize::IconXs,
                                                                    a11y:label = tr!("status-project-program-export"),
                                                                    on:click = move |_| {
                                                                        open.set(false);
                                                                        crate::workspace::session::projects::export_program(
                                                                            workspace,
                                                                            export_image.clone(),
                                                                        );
                                                                    }
                                                                ) {
                                                                    Icon(icon = icons::ARROW_RIGHT_FROM_LINE)
                                                                }
                                                            }
                                                            TooltipContent {{tr!("status-project-program-export")}}
                                                        }
                                                        {can_remove.then(|| view! {
                                                            Tooltip {
                                                                TooltipTrigger {
                                                                    Button(
                                                                        variant = ButtonVariant::Ghost,
                                                                        size = ButtonSize::IconXs,
                                                                        a11y:label = tr!("status-project-program-remove"),
                                                                        on:click = move |_| {
                                                                            open.set(false);
                                                                            crate::workspace::session::projects::remove_program(
                                                                                workspace,
                                                                                remove_image.clone(),
                                                                            );
                                                                        }
                                                                    ) {
                                                                        Icon(icon = icons::TRASH_2)
                                                                    }
                                                                }
                                                                TooltipContent {{tr!("status-project-program-remove")}}
                                                            }
                                                        }.into_view())}
                                                    }
                                                }
                                            })
                                        })
                                        .collect();
                                    AnyView::new(view! {
                                        column(class = "kirin-project-popover__list") {
                                            {rows}
                                        }
                                    })
                                }}
                                Separator()
                                Button(
                                    variant = ButtonVariant::Outline,
                                    size = ButtonSize::Xs,
                                    class = "kirin-project-popover__add",
                                    on:click = move |_| {
                                        open.set(false);
                                        crate::workspace::session::import::choose_into(
                                            workspace,
                                            add_image.clone(),
                                        );
                                    }
                                ) {
                                    Icon(icon = icons::PLUS)
                                    text {{tr!("status-project-add-program")}}
                                }
                            }
                        })
                    }}
                }
            }
        }
    }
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
            crate::server::ServerStatus::Stopped => {
                "MCP Server: stopped (click to configure)".to_owned()
            }
            crate::server::ServerStatus::Failed(reason) => format!("MCP Server error: {reason}"),
            crate::server::ServerStatus::Running(info) => {
                let mode = if info.read_only {
                    "read-only"
                } else {
                    "read-write"
                };
                if sessions.is_empty() {
                    format!("MCP Server: listening on :{} ({mode})", info.port)
                } else {
                    let names: Vec<&str> =
                        sessions.iter().map(|s| s.client_name.as_str()).collect();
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
                                let count = sessions.len();
                                let busy = sessions.iter().any(|s| s.active_tool.is_some());
                                let label = tr!("status-server-label", count = count);
                                let indicator = match status {
                                    crate::server::ServerStatus::Stopped => AnyView::new(view! {
                                        row(class = "kirin-status-mcp__dot kirin-status-mcp__dot--stopped")
                                    }),
                                    crate::server::ServerStatus::Failed(_) => AnyView::new(view! {
                                        row(class = "kirin-status-mcp__dot kirin-status-mcp__dot--error")
                                    }),
                                    crate::server::ServerStatus::Running(_) if busy => AnyView::new(view! {
                                        Spinner(class = "kirin-status-spinner")
                                    }),
                                    crate::server::ServerStatus::Running(_) if count > 0 => AnyView::new(view! {
                                        row(class = "kirin-status-mcp__dot kirin-status-mcp__dot--connected")
                                    }),
                                    crate::server::ServerStatus::Running(_) => AnyView::new(view! {
                                        row(class = "kirin-status-mcp__dot kirin-status-mcp__dot--listening")
                                    }),
                                };
                                AnyView::new(view! {
                                    {indicator}
                                    text() {{label}}
                                })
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
                                    let (variant, badge_text) = match status {
                                        crate::server::ServerStatus::Stopped => (
                                            BadgeVariant::Secondary,
                                            tr!("status-server-popover-stopped"),
                                        ),
                                        crate::server::ServerStatus::Failed(_) => (
                                            BadgeVariant::Destructive,
                                            tr!("status-server-popover-error"),
                                        ),
                                        crate::server::ServerStatus::Running(_) if count > 0 => (
                                            BadgeVariant::Success,
                                            tr!("status-server-popover-connected", count = count),
                                        ),
                                        crate::server::ServerStatus::Running(_) => (
                                            BadgeVariant::Outline,
                                            tr!("status-server-popover-listening"),
                                        ),
                                    };
                                    view! { Badge(variant = variant) {{badge_text}} }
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
                                    Separator()
                                    Alert(variant = AlertVariant::Destructive) {
                                        AlertDescription {{reason}}
                                    }
                                })),
                                crate::server::ServerStatus::Running(info) => {
                                    let sessions = app.server.sessions.get();
                                    let endpoint = info.mcp_url.clone();
                                    Some(AnyView::new(view! {
                                        Separator()
                                        text(class = "kirin-mcp-popover__endpoint kirin-mono kirin-ellipsis") {{endpoint}}
                                        {if sessions.is_empty() {
                                            AnyView::new(view! {
                                                row(class = "kirin-mcp-popover__empty") {
                                                    Spinner(class = "kirin-status-spinner")
                                                    text() {{tr!("status-server-popover-waiting")}}
                                                }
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
                                                        Item(variant = ItemVariant::Outline, size = ItemSize::Sm) {
                                                            ItemMedia {
                                                                {if is_busy {
                                                                    AnyView::new(view! { Spinner(class = "kirin-mcp-popover__client-spinner") })
                                                                } else {
                                                                    AnyView::new(view! { row(class = "kirin-status-mcp__dot kirin-status-mcp__dot--connected") })
                                                                }}
                                                            }
                                                            ItemContent {
                                                                ItemTitle(class = "kirin-ellipsis") {{title}}
                                                                ItemDescription(class = "kirin-ellipsis") {{detail}}
                                                            }
                                                            ItemActions {
                                                                Button(
                                                                    variant = ButtonVariant::Ghost,
                                                                    size = ButtonSize::IconXs,
                                                                    on:click = move |_| app.server.disconnect_session(&sid)
                                                                ) {
                                                                    Icon(icon = icons::X)
                                                                }
                                                            }
                                                        }
                                                    })
                                                })
                                                .collect();
                                            AnyView::new(view! {
                                                text(class = "kirin-mcp-popover__section") {{tr!("status-server-popover-clients")}}
                                                column(class = "kirin-mcp-popover__clients") {
                                                    {rows}
                                                }
                                            })
                                        }}
                                        Separator()
                                        ButtonGroup(class = "kirin-mcp-popover__actions") {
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
