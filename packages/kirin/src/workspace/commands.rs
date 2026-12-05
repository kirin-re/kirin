//! Command palette: the command list, search results and navigation that act on the
//! focused window.

use super::*;
use gpui_kit::component::{
    ActiveTheme, Icon, IndexPath, Sizable,
    command::{Command as CommandList, CommandGroup, CommandItem, CommandState},
    kbd::Kbd,
    spinner::Spinner,
};
use gpui_kit::prelude::FluentBuilder;
use kirin_app::navigation::Binding;

pub(super) struct Palette {
    state: Entity<CommandState>,

    /// Window that shows the palette: the main window or one of its detached windows.
    window: AnyWindowHandle,
    find: bool,
    source: Option<u64>,
    previous_focus: Option<FocusHandle>,
    search_key: Option<SearchKey>,
    results: Option<kirin_app::search::Results>,
    search_task: Option<Task<()>>,
}
#[derive(Clone, PartialEq, Eq)]
struct SearchKey {
    image: String,
    analysis_revision: u64,
    knowledge_revision: Option<u64>,
    query: String,
}

#[derive(Clone)]
enum Destination {
    Command(String),

    /// Search result, valid only for the query that produced it.
    Address(kirin_core::Location),

    /// Go to expression resolved while typing, without a search.
    Jump(kirin_core::Location),
}

fn navigation_jump(id: &str) -> Option<kirin_app::program_view::Jump> {
    use kirin_app::program_view::Jump;

    match id {
        "kirin.function-start" => Some(Jump::FunctionStart),
        "kirin.next-function" => Some(Jump::NextFunction),
        "kirin.previous-function" => Some(Jump::PreviousFunction),
        "kirin.next-block" => Some(Jump::NextBlock),
        "kirin.previous-block" => Some(Jump::PreviousBlock),
        "kirin.follow-target" => Some(Jump::Target),
        "kirin.next-unclassified" => Some(Jump::NextUnclassified),
        "kirin.next-data" => Some(Jump::NextData),
        "kirin.next-code" => Some(Jump::NextCode),
        _ => None,
    }
}

impl Workspace {
    fn command_label(&self, id: &str, cx: &App) -> String {
        if matches!(id, "kirin.undo-knowledge" | "kirin.redo-knowledge") {
            let hub = panel_hub::hub(cx);
            let hub = hub.read(cx);

            if let Some(context) = hub
                .sources
                .last_active
                .get(&self.window_id)
                .and_then(|id| hub.contexts.get(id))
                && let Some(document) =
                    crate::project::knowledge::snapshot(&context.program.image, cx)
                && let Some(label) = if id == "kirin.undo-knowledge" {
                    document.undo_label()
                } else {
                    document.redo_label()
                }
            {
                return format!(
                    "{} {label}",
                    if id == "kirin.undo-knowledge" {
                        "Undo"
                    } else {
                        "Redo"
                    }
                );
            }
        }
        self.registry
            .commands
            .get(id)
            .map(|c| c.label.clone())
            .unwrap_or_else(|| id.into())
    }
    pub(super) fn command_menu(
        &self,
        title: &'static str,
        ids: &[&'static str],
        cx: &App,
    ) -> OwnedMenu {
        OwnedMenu {
            name: title.into(),
            disabled: false,
            items: ids
                .iter()
                .filter_map(|&id| {
                    if id.is_empty() {
                        return Some(OwnedMenuItem::Separator);
                    }
                    if let Some(menu) = kirin_app::commands::submenu(id) {
                        let mut submenu = self.command_menu(menu.title, menu.commands, cx);
                        let prefix = format!("{} ", menu.title);

                        for item in &mut submenu.items {
                            if let OwnedMenuItem::Action { name, .. } = item
                                && let Some(rest) = name.strip_prefix(&prefix)
                            {
                                *name = rest.to_owned();
                            }
                        }
                        return Some(OwnedMenuItem::Submenu(submenu));
                    }
                    self.registry.commands.get(id)?;

                    if !self.command_applies(id, cx) {
                        return None;
                    }
                    let action = crate::keybindings::command_action(id);
                    Some(OwnedMenuItem::Action {
                        name: self.command_label(id, cx),
                        action,
                        os_action: None,
                        checked: (id == "kirin.toggle-graph" && self.graph_shown(cx))
                            || (id == "kirin.toggle-fullscreen" && self.fullscreen),
                        disabled: self.command_reason(id, cx).is_some(),
                    })
                })
                .collect(),
        }
    }

    /// Returns a filter for the commands the window listens for in `command_actions::listen`.
    ///
    /// On macOS, the filter accepts only commands that can run now, so the system menus grey
    /// out the rest. On other platforms it accepts every command, so a key whose command
    /// cannot run can explain why.
    pub(super) fn listens(&self, cx: &App) -> impl Fn(&str) -> bool + 'static {
        let available: Option<std::collections::HashSet<&'static str>> =
            super::menus::NATIVE.then(|| {
                crate::command_actions::IDS
                    .iter()
                    .copied()
                    .filter(|id| {
                        self.command_applies(id, cx) && self.command_reason(id, cx).is_none()
                    })
                    .collect()
            });
        move |id| {
            available
                .as_ref()
                .is_none_or(|available| available.contains(id))
        }
    }

    /// Returns `true` if the active program view shows a graph.
    fn graph_shown(&self, cx: &App) -> bool {
        let hub = panel_hub::hub(cx).read(cx);
        hub.sources
            .last_active
            .get(&self.window_id)
            .and_then(|id| hub.views.get(id))
            .and_then(|view| view.upgrade())
            .is_some_and(|panel| {
                panel.read(cx).view.navigation.current.presentation
                    == kirin_app::navigation::Presentation::Graph
            })
    }

    /// Returns `true` if command `id` can apply to the active program at all.
    ///
    /// Menus and the palette leave out commands that cannot apply instead of disabling them.
    /// For example, choosing ARM or Thumb never applies to an x86 program.
    pub(super) fn command_applies(&self, id: &str, cx: &App) -> bool {
        if matches!(id, "kirin.disassemble-arm" | "kirin.disassemble-thumb") {
            let hub = panel_hub::hub(cx).read(cx);
            return hub
                .sources
                .last_active
                .get(&self.window_id)
                .and_then(|id| hub.views.get(id))
                .and_then(|view| view.upgrade())
                .is_some_and(|panel| {
                    panel
                        .read(cx)
                        .view
                        .program
                        .raw_image
                        .as_ref()
                        .is_some_and(|raw| raw.isa.is_some())
                });
        }
        true
    }
    pub(super) fn command_reason(&self, id: &str, cx: &App) -> Option<String> {
        if id == "kirin.analyze"
            && let Some(image) = self.active_image(cx)
            && crate::project::analysis::running(&image, cx)
        {
            return Some("The program is being analyzed".into());
        }
        if id == "kirin.disassemble" {
            let hub = panel_hub::hub(cx).read(cx);
            let source = hub
                .sources
                .last_active
                .get(&self.window_id)
                .and_then(|id| hub.views.get(id))
                .and_then(|view| view.upgrade());
            if source
                .as_ref()
                .is_none_or(|view| view.read(cx).source().is_none())
            {
                return Some("Disassembly requires an open source binary".into());
            }
        }

        if matches!(id, "kirin.disassemble-arm" | "kirin.disassemble-thumb") {
            let hub = panel_hub::hub(cx).read(cx);
            let panel = hub
                .sources
                .last_active
                .get(&self.window_id)
                .and_then(|id| hub.views.get(id))
                .and_then(|view| view.upgrade());
            let Some(panel) = panel else {
                return Some("Open a program first".into());
            };
            let program = &panel.read(cx).view.program;

            if !program
                .raw_image
                .as_ref()
                .is_some_and(|raw| raw.isa.is_some())
            {
                return Some("Only ARM raw images choose an instruction set".into());
            }
        }

        if id == "kirin.toggle-graph" {
            let hub = panel_hub::hub(cx).read(cx);
            let Some(view) = hub
                .sources
                .last_active
                .get(&self.window_id)
                .and_then(|id| hub.views.get(id))
                .and_then(|view| view.upgrade())
            else {
                return Some("Open a program first".into());
            };
            let view = &view.read(cx).view;

            if view.navigation.current.presentation != kirin_app::navigation::Presentation::Graph
                && view
                    .program
                    .function_at(view.selected_address())
                    .is_none_or(|function| function.blocks.is_empty())
            {
                return Some("No decoded control flow at this location".into());
            }
        }

        if navigation_jump(id).is_some() || matches!(id, "kirin.back" | "kirin.forward") {
            let hub = panel_hub::hub(cx).read(cx);
            let view = hub
                .sources
                .last_active
                .get(&self.window_id)
                .and_then(|id| hub.views.get(id))
                .and_then(|view| view.upgrade());
            let Some(view) = view else {
                return Some("Open a program first".into());
            };
            let view = &view.read(cx).view;

            if id == "kirin.follow-target" {
                return (!view
                    .references
                    .targets(&view.program, view.selected_address())
                    .iter()
                    .any(|reference| {
                        view.program
                            .regions
                            .iter()
                            .any(|r| r.contains(reference.target))
                    }))
                .then(|| "No mapped reference destination".into());
            }
            if let Some(jump) = navigation_jump(id) {
                return view.destination(jump).err().map(str::to_owned);
            }
            let available = if id == "kirin.back" {
                view.navigation.can_go_back()
            } else {
                view.navigation.can_go_forward()
            };
            return (!available).then(|| "No location in this direction".into());
        }

        let registry = &self.registry;
        let Some(command) = registry.commands.get(id) else {
            return Some("Command is no longer registered".into());
        };

        for capability in &command.required_capabilities {
            let reason = match capability.as_str() {
                "program"
                    if panel_hub::hub(cx)
                        .read(cx)
                        .sources
                        .last_active
                        .get(&self.window_id)
                        .and_then(|id| panel_hub::hub(cx).read(cx).contexts.get(id))
                        .is_none() =>
                {
                    Some("Open a program first")
                }

                // The welcome screen replaces the dock, so there is no layout to change until
                // a program is open.
                "layout" | "movable-panel" | "previous-layout" if !self.has_views(cx) => {
                    Some("Open a program first")
                }
                "movable-panel" if self.movable_panel_count(cx) == 0 => Some("Open a panel first"),
                "analysis"
                    if self.pending.is_none()
                        && self
                            .active_image(cx)
                            .is_none_or(|image| !crate::project::analysis::running(&image, cx)) =>
                {
                    Some("Nothing is being imported or analyzed")
                }
                "previous-layout" if self.previous.is_none() => {
                    Some("No previous layout to restore")
                }
                "knowledge" | "undo-knowledge" | "redo-knowledge" => {
                    let hub = panel_hub::hub(cx);
                    let hub = hub.read(cx);
                    let Some(context) = hub
                        .sources
                        .last_active
                        .get(&self.window_id)
                        .and_then(|id| hub.contexts.get(id))
                    else {
                        return Some("Open a program first".into());
                    };

                    if matches!(id, "kirin.edit-function-comment" | "kirin.edit-signature")
                        && context.program.function_at(context.address()).is_none()
                    {
                        return Some("Select a location inside a known function".into());
                    }
                    let Some(state) = hub.knowledge.get(&context.program.image) else {
                        return Some("Annotations are loading".into());
                    };

                    if let Some(error) = &state.error {
                        return Some(error.clone());
                    }
                    if state.busy {
                        return Some("Project storage is busy".into());
                    }
                    let Some(document) = &state.document else {
                        return Some("Annotations are unavailable".into());
                    };

                    if capability == "undo-knowledge" && document.undo_label().is_none() {
                        Some("No project edit to undo")
                    } else if capability == "redo-knowledge" && document.redo_label().is_none() {
                        Some("No project edit to redo")
                    } else {
                        None
                    }
                }
                "program" | "layout" | "analysis" | "previous-layout" | "movable-panel" => None,
                _ => Some("Required capability is unavailable"),
            };

            if let Some(reason) = reason {
                return Some(reason.into());
            }
        }
        None
    }

    //
    // MARK: Execution
    //
    pub(super) fn execute_command(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if crate::project::cleanup::quitting(cx) {
            return;
        }
        if matches!(
            id,
            "kirin.quit" | "kirin.reset-layout" | "kirin.restore-layout"
        ) && !panel_hub::allow_discarding_views(window, cx)
        {
            return;
        }
        if let Some(reason) = self.command_reason(id, cx) {
            alerts::toast(window, alerts::Tone::Info, reason, cx);
            return;
        }
        if id == "kirin.close-window" && super::workspaces::own_id(window) != self.window_id {
            super::detached::close(window, cx);
            return;
        }

        // Commands from a detached window that arrange its own dock or open its forms run in
        // that window instead of the main window.
        if super::workspaces::own_id(window) != self.window_id
            && matches!(
                id,
                "kirin.move-panel"
                    | "kirin.reset-layout"
                    | "kirin.restore-layout"
                    | "kirin.decompiler"
                    | "kirin.show-decompiler"
                    | "kirin.inventory"
                    | "kirin.context"
                    | "kirin.program-view"
            )
        {
            let (handle, workspace, id) = (self.handle, cx.entity().downgrade(), id.to_owned());
            cx.defer(move |cx| {
                let _ = handle.update(cx, |_, window, cx| {
                    window.activate_window();
                    let _ = workspace.update(cx, |this, cx| this.execute_command(&id, window, cx));
                });
            });
            return;
        }
        if self.tab_command(id, window, cx) {
            return;
        }
        if navigation_jump(id).is_some() || matches!(id, "kirin.back" | "kirin.forward") {
            let hub = panel_hub::hub(cx).read(cx);
            let view = hub
                .sources
                .last_active
                .get(&self.window_id)
                .and_then(|id| hub.views.get(id))
                .cloned();
            if let Some(view) = view {
                let _ = view.update(cx, |panel, cx| {
                    if id == "kirin.follow-target" {
                        window.focus(&panel.focus, cx);
                        panel.follow_at(panel.view.selected_address(), window, cx);
                        return;
                    } else if let Some(jump) = navigation_jump(id) {
                        panel.jump(jump, cx);
                    } else {
                        panel.history(id == "kirin.back", cx);
                    }
                    window.focus(&panel.focus, cx);
                });
            }
            return;
        }
        match id {
            "kirin.about" => crate::windows::about::open(cx),
            "kirin.show-logs" => {
                if let Some(folder) = kirin_app::diagnostics::logs_directory() {
                    let _ = std::fs::create_dir_all(&folder);
                    cx.open_with_system(&folder);
                }
            }
            "kirin.shortcuts" => crate::windows::shortcuts::open(window, cx),
            "kirin.preferences" => crate::windows::preferences::open(cx),
            "kirin.toggle-fullscreen" => window.toggle_fullscreen(),
            "kirin.toggle-graph" => {
                let hub = panel_hub::hub(cx).read(cx);

                if let Some(view) = hub
                    .sources
                    .last_active
                    .get(&self.window_id)
                    .and_then(|id| hub.views.get(id))
                    .cloned()
                {
                    let _ = view.update(cx, |panel, cx| {
                        use kirin_app::navigation::Presentation;
                        let mode = match panel.view.navigation.current.presentation {
                            Presentation::Graph => Presentation::Linear,
                            _ => Presentation::Graph,
                        };
                        panel.change_presentation(mode, cx);
                        window.focus(&panel.focus, cx);
                    });
                }
            }
            "kirin.memory-blocks"
            | "kirin.types"
            | "kirin.strings"
            | "kirin.references"
            | "kirin.disassemble"
            | "kirin.disassemble-arm"
            | "kirin.disassemble-thumb"
            | "kirin.define-data"
            | "kirin.define-cycle"
            | "kirin.define-cycle-back"
            | "kirin.define-string"
            | "kirin.define-array"
            | "kirin.undefine"
            | "kirin.restore-classification"
            | "kirin.create-function"
            | "kirin.edit-function"
            | "kirin.delete-function" => {
                let hub = panel_hub::hub(cx).read(cx);
                let view = hub
                    .sources
                    .last_active
                    .get(&self.window_id)
                    .and_then(|id| hub.views.get(id))
                    .cloned();
                if let Some(view) = view {
                    let _ = view.update(cx, |panel, cx| {
                        if id == "kirin.types" {
                            crate::windows::types::open(
                                panel.context_at(panel.view.selected_address(), cx),
                                None,
                                cx,
                            );
                            return;
                        }
                        if id == "kirin.strings" {
                            let context = panel.context_at(panel.view.selected_address(), cx);
                            crate::windows::strings::open(context, cx.entity().downgrade(), cx);
                            return;
                        }
                        if id == "kirin.memory-blocks" {
                            crate::windows::memory::open(
                                panel.context_at(panel.view.selected_address(), cx),
                                panel.source().cloned(),
                                false,
                                cx,
                            );
                            return;
                        }
                        if matches!(
                            id,
                            "kirin.create-function"
                                | "kirin.edit-function"
                                | "kirin.delete-function"
                        ) {
                            let context = panel.context_at(panel.view.selected_address(), cx);
                            let source = panel.source().cloned();

                            match id {
                                "kirin.create-function" => {
                                    crate::forms::function::create(context, source, window, cx)
                                }
                                "kirin.edit-function" => {
                                    crate::forms::function::open_edit(context, source, window, cx)
                                }
                                _ => crate::forms::function::delete(context, window, cx),
                            }
                            return;
                        }
                        if let Some(isa) = id.strip_prefix("kirin.disassemble-") {
                            let context = panel.context_at(panel.view.selected_address(), cx);
                            let image = context.program.image.clone();

                            if let Some(document) = crate::project::knowledge::snapshot(&image, cx)
                                .filter(|_| crate::project::knowledge::ready(&image, cx))
                            {
                                crate::forms::classification::seed(
                                    context,
                                    document,
                                    Some(isa.into()),
                                    window,
                                    cx,
                                );
                            }
                            return;
                        }
                        if matches!(
                            id,
                            "kirin.disassemble"
                                | "kirin.define-data"
                                | "kirin.define-cycle"
                                | "kirin.define-cycle-back"
                                | "kirin.define-string"
                                | "kirin.define-array"
                                | "kirin.undefine"
                                | "kirin.restore-classification"
                        ) {
                            let context = panel.context_at(panel.view.selected_address(), cx);
                            let address = context.address();
                            let kind = match id {
                                "kirin.define-data" => {
                                    crate::forms::classification::open_type(
                                        context, None, window, cx,
                                    );
                                    return;
                                }
                                "kirin.define-array" => {
                                    let initial = kirin_app::classification::suggested_array(
                                        &context.program,
                                        address,
                                        context.selection.byte_len(),
                                    );
                                    crate::forms::classification::open_type(
                                        context,
                                        Some(initial),
                                        window,
                                        cx,
                                    );
                                    return;
                                }
                                "kirin.define-cycle" | "kirin.define-cycle-back" => {
                                    Some(kirin_app::knowledge::Classification::Data(
                                        kirin_app::classification::cycled_integer(
                                            &context.program,
                                            address,
                                            id == "kirin.define-cycle",
                                        ),
                                    ))
                                }
                                "kirin.define-string" => {
                                    Some(kirin_app::knowledge::Classification::Data(
                                        kirin_core::data::DataType::String(
                                            kirin_core::data::Encoding::Ascii,
                                        ),
                                    ))
                                }
                                "kirin.disassemble" => {
                                    Some(kirin_app::knowledge::Classification::Code)
                                }
                                "kirin.undefine" => {
                                    Some(kirin_app::knowledge::Classification::Undefined)
                                }
                                _ => None,
                            };
                            crate::forms::classification::apply_to_selection(
                                context,
                                kind,
                                panel.source().cloned(),
                                window,
                                cx,
                            );
                        } else {
                            panel.show_references(panel.view.selected_address(), window, cx);
                        }
                    });
                }
            }
            "kirin.import" => self.choose_file(window, cx),
            "kirin.open-project" => self.choose_project(window, cx),
            "kirin.export-flirt" => {
                self.export_signatures(kirin_core::analysis::SignatureKind::Flirt, window, cx)
            }
            "kirin.export-fid" => {
                self.export_signatures(kirin_core::analysis::SignatureKind::Fid, window, cx)
            }
            "kirin.save" | "kirin.save-as" => {
                if let Some(image) = self.project(cx) {
                    self.save_project(image, id == "kirin.save-as", |_, _, _, _| {}, window, cx);
                }
            }
            "kirin.close-project" => {
                if let Some(image) = self.project(cx) {
                    self.close_project(image, window, cx);
                }
            }
            "kirin.import-raw" => self.choose_raw(window, cx),
            "kirin.new-window" => super::workspaces::open_then(cx, |_, _, _| {}),
            "kirin.close-window" => {
                if panel_hub::allow_discarding_views(window, cx) {
                    self.close_window(window, cx);
                }
            }
            "kirin.cancel-analysis" => self.cancel_analysis(window, cx),
            "kirin.analyze" => {
                let hub = panel_hub::hub(cx).read(cx);
                let view = hub
                    .sources
                    .last_active
                    .get(&self.window_id)
                    .and_then(|id| hub.views.get(id))
                    .and_then(|view| view.upgrade());
                let target = view.and_then(|view| {
                    let panel = view.read(cx);
                    Some(crate::project::analysis::Target {
                        image: panel.view.program.image.clone(),
                        name: panel.view.program.name.clone(),
                        source: panel.source()?.clone(),
                        program: panel.view.program.clone(),
                    })
                });

                if let Some(target) = target {
                    crate::project::analysis::prompt(vec![target], window, cx);
                }
            }
            "kirin.move-panel" => self.open_panel_movement(window, cx),
            "kirin.detach-panel" => self.detach_focused(window, cx),
            "kirin.reset-layout" => {
                super::detached::gather(self, window, cx);
                self.previous = Some(self.dock.read(cx).dump(cx));
                self.reset_layout(window, cx);
                self.save(cx);
            }
            "kirin.restore-layout" => self.restore_previous_layout(window, cx),
            "kirin.show-decompiler" => {
                // Shows and focuses an existing decompiler. It follows the program view, so it
                // already shows the function at the cursor.
                let found = {
                    let dock = self.dock.read(cx);
                    [
                        DockPlacement::Right,
                        DockPlacement::Center,
                        DockPlacement::Left,
                        DockPlacement::Bottom,
                    ]
                    .into_iter()
                    .find_map(|placement| {
                        let tree = dock.layout(placement)?;
                        tree.panels().find_map(|id| {
                            let panel = dock.panel(id)?;
                            (panel.panel_name(cx) == "kirin.decompiler")
                                .then(|| (placement, id, panel.focus_handle(cx)))
                        })
                    })
                };

                if let Some((placement, id, focus)) = found {
                    self.dock.update(cx, |dock, cx| {
                        if placement != DockPlacement::Center && !dock.is_dock_open(placement) {
                            dock.toggle_dock(placement, window, cx);
                        }
                        dock.select_panel(id, window, cx);
                    });
                    window.focus(&focus, cx);
                    return;
                }
                self.execute_command("kirin.decompiler", window, cx);
            }
            "kirin.decompiler" => {
                let binding = panel_hub::hub(cx)
                    .read(cx)
                    .sources
                    .last_active
                    .get(&self.window_id)
                    .copied()
                    .map(Binding::FollowView)
                    .unwrap_or(Binding::FollowActive);
                let panel = cx.new(|cx| decompiler::DecompilerPanel::new(binding, window, cx));

                // The decompiler opens in the right sidebar, matching the default layout.
                // Move panel… can put it anywhere else.
                self.open_in_sidebar(panel_handle(panel), DockPlacement::Right, window, cx);
            }
            "kirin.inventory" | "kirin.context" => {
                let role = if id == "kirin.inventory" {
                    Companion::Inventory
                } else {
                    Companion::Context
                };
                let placement = if role == Companion::Inventory {
                    DockPlacement::Left
                } else {
                    DockPlacement::Right
                };
                let panel = cx.new(|cx| CompanionPanel::new(role, window, cx));
                self.open_in_sidebar(panel_handle(panel), placement, window, cx);
            }
            "kirin.program-view" => {
                let hub = panel_hub::hub(cx);
                let hub = hub.read(cx);
                let view = hub
                    .sources
                    .last_active
                    .get(&self.window_id)
                    .and_then(|id| hub.views.get(id))
                    .and_then(|v| v.upgrade());
                if let Some(view) = view {
                    let (view, notes, source) = view.read(cx).prepare_duplicate();
                    let panel = cx.new(|cx| {
                        let mut panel = program::ProgramPanel::from_view(view, notes, cx);

                        if let Some(source) = source {
                            panel.set_source(source);
                        }
                        panel
                    });
                    self.dock.update(cx, |dock, cx| {
                        dock.add_panel_view(
                            panel_handle(panel),
                            DockPlacement::Center,
                            None,
                            window,
                            cx,
                        )
                    });
                }
            }
            "kirin.edit-name"
            | "kirin.edit-comment"
            | "kirin.edit-function-comment"
            | "kirin.edit-signature"
            | "kirin.undo-knowledge"
            | "kirin.redo-knowledge" => {
                let hub = panel_hub::hub(cx);
                let hub = hub.read(cx);
                let context = hub
                    .sources
                    .last_active
                    .get(&self.window_id)
                    .and_then(|id| hub.contexts.get(id))
                    .cloned();
                if let Some(context) = context {
                    match id {
                        "kirin.edit-function-comment" => {
                            if let Some(function) = context.program.function_at(context.address()) {
                                let mut function_context = context.clone();
                                function_context.selection = kirin_core::Selection::Object(
                                    context.program.location(function.start),
                                );
                                crate::project::knowledge::open_editor(
                                    function_context,
                                    kirin_app::knowledge::Property::FunctionComment,
                                    window,
                                    cx,
                                );
                            }
                        }
                        "kirin.edit-signature" => {
                            if let Some(start) = context
                                .program
                                .function_at(context.address())
                                .map(|function| function.start)
                            {
                                crate::forms::signature::edit_function(
                                    context.clone(),
                                    start,
                                    None,
                                    window,
                                    cx,
                                );
                            }
                        }
                        "kirin.undo-knowledge" => crate::project::knowledge::undo(context, cx),
                        "kirin.redo-knowledge" => crate::project::knowledge::redo(context, cx),
                        _ => crate::project::knowledge::open_editor(
                            context,
                            if id == "kirin.edit-name" {
                                kirin_app::knowledge::Property::Name
                            } else {
                                kirin_app::knowledge::Property::Comment
                            },
                            window,
                            cx,
                        ),
                    }
                }
            }
            "kirin.quit" => self.quit(window, cx),
            "kirin.commands" => self.open_palette(false, window, cx),
            "kirin.find" => self.open_palette(true, window, cx),
            "kirin.copy-address" => {
                let hub = panel_hub::hub(cx);
                let hub = hub.read(cx);

                if let Some(context) = hub
                    .sources
                    .last_active
                    .get(&self.window_id)
                    .and_then(|id| hub.contexts.get(id))
                {
                    cx.write_to_clipboard(ClipboardItem::new_string(format!(
                        "0x{:x}",
                        context.address()
                    )));
                }
            }
            _ => alerts::toast(
                window,
                alerts::Tone::Error,
                format!("No handler for command {id}"),
                cx,
            ),
        }
        cx.notify();
    }

    //
    // MARK: Palette
    //
    fn open_palette(&mut self, find: bool, window: &mut Window, cx: &mut Context<Self>) {
        let previous_focus = window.focused(cx);
        let source = panel_hub::hub(cx)
            .read(cx)
            .sources
            .last_active
            .get(&self.window_id)
            .copied();
        let state = cx.new(|cx| CommandState::new(window, cx));
        state.update(cx, |state, cx| state.focus(window, cx));
        self.palette = Some(Palette {
            state,
            window: window.window_handle(),
            find,
            source,
            previous_focus,
            search_key: None,
            results: None,
            search_task: None,
        });
    }

    /// Returns the palette state shown in `window`, if any.
    ///
    /// A detached window observes it to redraw when the palette changes.
    pub(super) fn palette_in(&self, window: &Window) -> Option<Entity<CommandState>> {
        self.palette
            .as_ref()
            .filter(|palette| palette.window == window.window_handle())
            .map(|palette| palette.state.clone())
    }

    fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(palette) = self.palette.take()
            && let Some(focus) = palette.previous_focus
        {
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    fn refresh_palette_search(&mut self, cx: &mut Context<Self>) {
        let Some(palette) = self.palette.as_mut().filter(|palette| palette.find) else {
            return;
        };
        let hub = panel_hub::hub(cx);
        let Some(context) = palette
            .source
            .and_then(|id| hub.read(cx).contexts.get(&id))
            .cloned()
        else {
            palette.search_task = None;
            palette.search_key = None;
            palette.results = None;
            return;
        };
        let knowledge = crate::project::knowledge::snapshot(&context.program.image, cx);
        let key = SearchKey {
            image: context.program.image.clone(),
            analysis_revision: context.program.revision,
            knowledge_revision: knowledge.as_ref().map(|document| document.revision()),
            query: palette.state.read(cx).query(cx).to_string(),
        };

        if palette.search_key.as_ref() == Some(&key) {
            return;
        }
        palette.search_task = None;
        palette.results = None;
        palette.search_key = Some(key.clone());
        let identity = palette.state.entity_id();
        let timer = cx
            .background_executor()
            .timer(std::time::Duration::from_millis(100));
        palette.search_task = Some(cx.spawn(async move |this, cx| {
            timer.await;
            let query = key.query.clone();
            let work = cx.background_executor().spawn(async move {
                kirin_app::search::search_with_knowledge(
                    &context.program,
                    knowledge.as_deref(),
                    &query,
                    200,
                )
            });
            let results = work.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(palette) = &mut this.palette
                    && palette.state.entity_id() == identity
                    && palette.search_key.as_ref() == Some(&key)
                    && palette.state.read(cx).query(cx).as_ref() == key.query
                {
                    palette.results = Some(results);
                    cx.notify();
                }
            });
        }));
    }
    pub(super) fn render_palette(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        if self
            .palette
            .as_ref()
            .is_none_or(|palette| palette.window != window.window_handle())
        {
            return div().into_any_element();
        }
        self.refresh_palette_search(cx);
        let Some(palette) = &self.palette else {
            return div().into_any_element();
        };
        let viewport = window.viewport_size();
        let width = (f32::from(viewport.width) - 24.).clamp(1., 640.);
        let left = (f32::from(viewport.width) - width) / 2.;
        let top = (f32::from(viewport.height) * 0.1).min(88.);
        let list_height = (f32::from(viewport.height) - top - 140.).clamp(80., 420.);
        let query_empty = palette.state.read(cx).query(cx).trim().is_empty();

        // Destinations are indexed like the list: [group][row].
        let mut destinations: Vec<Vec<Destination>> = Vec::new();
        let mut groups: Vec<CommandGroup> = Vec::new();
        let mut notice: Option<(alerts::Tone, String)> = None;
        let mut total = 0;

        if palette.find {
            let hub = panel_hub::hub(cx);
            let hub = hub.read(cx);

            if let Some(context) = palette.source.and_then(|id| hub.contexts.get(&id)) {
                let query = palette.state.read(cx).query(cx).trim().to_owned();
                let jump = go_to(context, &query, cx);

                if let Err(error) = &jump {
                    notice = Some((alerts::Tone::Warning, error.clone()));
                }
                let jump = jump.ok().flatten();
                let mut items = Vec::new();
                let mut rows = Vec::new();

                // An address with 0x, an offset or an exact symbol is what the user means, so it
                // comes first. A bare hex number may be the start of a name, so it follows the
                // search results.
                let jump_first = jump.as_ref().is_some_and(|(_, first)| *first);

                // An exact name that the search also found is shown as the search result.
                let shown = jump.as_ref().map(|(jump, _)| {
                    palette
                        .results
                        .as_ref()
                        .and_then(|results| {
                            results.matches.iter().find(|result| {
                                result.destination == jump.destination && result.label == query
                            })
                        })
                        .unwrap_or(jump)
                });
                let push_jump = |items: &mut Vec<CommandItem>, rows: &mut Vec<Destination>| {
                    if let Some(result) = shown {
                        items.push(find_item(result));
                        rows.push(Destination::Jump(result.destination.clone()));
                    }
                };

                if jump_first {
                    push_jump(&mut items, &mut rows);
                }
                if let Some(results) = &palette.results {
                    // Search reads an address only as plain hex. The Go to resolver also
                    // understands offsets, so its result takes precedence over the diagnostic.
                    if let Some(diagnostic) = &results.diagnostic {
                        if jump.is_none() && notice.is_none() {
                            notice = Some((alerts::Tone::Warning, diagnostic.clone()));
                        }
                    } else if results.truncated {
                        notice = Some((
                            alerts::Tone::Info,
                            format!(
                                "Showing the best {} matches. Refine the search to see others.",
                                results.matches.len()
                            ),
                        ));
                    }
                    for result in &results.matches {
                        // The jump already covers this address.
                        if jump.as_ref().is_some_and(|(jump, _)| {
                            jump.destination == result.destination
                                && (result.kind == kirin_app::search::MatchKind::Address
                                    || result.label == query)
                        }) {
                            continue;
                        }
                        items.push(find_item(result));
                        rows.push(Destination::Address(result.destination.clone()));
                    }
                }
                if !jump_first {
                    push_jump(&mut items, &mut rows);
                }
                total = items.len();

                if !items.is_empty() {
                    groups.push(CommandGroup::new().items(items));
                    destinations.push(rows);
                }
            } else {
                notice = Some((
                    alerts::Tone::Warning,
                    "The program this search belongs to was closed. Open Find from another program view."
                        .into(),
                ));
            }
        } else {
            let mut recent = (Vec::new(), Vec::new());
            let mut available = (Vec::new(), Vec::new());
            let mut unavailable = (Vec::new(), Vec::new());
            let mut commands: Vec<_> = self
                .registry
                .commands
                .values()
                .filter(|command| {
                    command.id != "kirin.commands" && self.command_applies(&command.id, cx)
                })
                .cloned()
                .collect();
            commands.sort_by_key(|command| command.label.to_lowercase());

            for command in commands {
                let reason = self.command_reason(&command.id, cx);
                let label = self.command_label(&command.id, cx);
                let item = command_item(
                    label,
                    command.description.clone(),
                    crate::keybindings::bindings(cx).first(&command.id),
                    reason.clone(),
                    command.id.clone(),
                );
                let group = if reason.is_some() {
                    &mut unavailable
                } else if query_empty && self.recent_commands.contains(&command.id) {
                    &mut recent
                } else {
                    &mut available
                };
                group.0.push(item);
                group.1.push(Destination::Command(command.id));
            }

            // Recently used, most recent first.
            let order = |destination: &Destination| match destination {
                Destination::Command(id) => self
                    .recent_commands
                    .iter()
                    .position(|recent| recent == id)
                    .unwrap_or(usize::MAX),
                Destination::Address(_) | Destination::Jump(_) => usize::MAX,
            };
            let mut paired: Vec<_> = recent.0.into_iter().zip(recent.1).collect();
            paired.sort_by_key(|(_, destination)| order(destination));
            let recent: (Vec<_>, Vec<_>) = paired.into_iter().unzip();
            total = available.0.len() + recent.0.len();

            for (heading, (items, rows)) in [
                ("Recently used", recent),
                (
                    if query_empty {
                        "All commands"
                    } else {
                        "Commands"
                    },
                    available,
                ),
                ("Unavailable now", unavailable),
            ] {
                if !items.is_empty() {
                    groups.push(CommandGroup::new().label(heading).items(items));
                    destinations.push(rows);
                }
            }
        }
        let source = palette.source;
        let identity = palette.state.entity_id();
        let rendered_query = palette.state.read(cx).query(cx).to_string();
        let find = palette.find;
        let searching = find && palette.search_key.is_some() && palette.results.is_none();
        let weak = cx.entity().downgrade();
        let cancel = weak.clone();
        let query = weak.clone();
        let mut list = CommandList::new(&palette.state)
            .bordered(false)
            .max_h(px(list_height))
            .empty(move |state, _, cx| {
                let empty_query = state.query(cx).trim().is_empty();
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .p_3()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .when(searching, |row| row.child(Spinner::new().xsmall()))
                    .child(if searching {
                        "Searching…"
                    } else if find && empty_query {
                        "Type a name, a value, an annotation, an address, or an offset such as main+10 or +20."
                    } else if find {
                        "Nothing in this program matches."
                    } else {
                        "No command matches."
                    })
            })
            .filterable(!palette.find)
            .placeholder(if palette.find {
                "Go to an address or offset, or find a symbol, value or annotation…"
            } else {
                "Run a command…"
            })
            .footer(move |state, _, cx| {
                // Commands filter locally; find results arrive already filtered.
                let shown = if find { total } else { state.matched_count() };
                palette_footer(find, shown, cx)
            })
            .on_query(move |_, _, cx| {
                let _ = query.update(cx, |_, cx| cx.notify());
            })
            .on_cancel(move |window, cx| {
                let cancel = cancel.clone();
                window.defer(cx, move |window, cx| {
                    let _ = cancel.update(cx, |this, cx| this.close_palette(window, cx));
                });
            })
            .on_confirm(move |index: IndexPath, window, cx| {
                let Some(destination) = destinations
                    .get(index.section)
                    .and_then(|rows| rows.get(index.row))
                    .cloned()
                else {
                    return;
                };
                let _ = weak.update(cx, |this, cx| {
                    // Search results must belong to the current query. A jump was resolved
                    // from the query directly, so it needs no results.
                    let jump = matches!(destination, Destination::Jump(_));

                    if find
                        && !this.palette.as_ref().is_some_and(|palette| {
                            palette.state.entity_id() == identity
                                && palette.state.read(cx).query(cx).as_ref() == rendered_query
                                && (jump || palette.results.is_some())
                        })
                    {
                        return;
                    }
                    this.close_palette(window, cx);

                    match destination {
                        Destination::Command(id) => {
                            this.recent_commands.retain(|recent| recent != &id);
                            this.recent_commands.insert(0, id.clone());
                            this.recent_commands.truncate(5);
                            this.execute_command(&id, window, cx)
                        }
                        Destination::Address(location) | Destination::Jump(location) => {
                            let hub = panel_hub::hub(cx);
                            let hub = hub.read(cx);

                            if let Some(context) = source.and_then(|id| hub.contexts.get(&id))
                                && context.program.image == location.image
                                && context.program.address_space == location.address_space
                            {
                                let view = hub.views.get(&context.source).cloned();

                                if let Some(view) = view {
                                    let _ = view.update(cx, |view, cx| {
                                        view.navigate(location.virtual_address, cx)
                                    });
                                }
                            } else {
                                alerts::toast(
                                    window,
                                    alerts::Tone::Warning,
                                    "The program changed since this search. Run it again.",
                                    cx,
                                );
                            }
                        }
                    }
                });
            });
        for group in groups {
            list = list.group(group);
        }
        div()
            .id("command-overlay")
            .on_mouse_down_out(
                cx.listener(|this, _: &MouseDownEvent, window, cx| this.close_palette(window, cx)),
            )
            .absolute()
            .top(px(top))
            .left(px(left))
            .w(px(width))
            .bg(cx.theme().popover)
            .rounded(cx.theme().radius_lg)
            .overflow_hidden()
            .border_1()
            .border_color(cx.theme().border)
            .shadow_lg()
            .children(
                notice.map(|(tone, text)| {
                    alerts::strip(tone, None, text, alerts::Density::Compact, cx)
                }),
            )
            .child(list)
            .into_any_element()
    }
}

//
// MARK: Palette rows
//
/// Creates a palette row for a command.
///
/// The row shows the label, then the reason the command is unavailable or its description,
/// then its shortcut when it is available.
fn command_item(
    label: String,
    description: String,
    shortcut: Option<String>,
    reason: Option<String>,
    id: String,
) -> CommandItem {
    CommandItem::new()
        .label(label.clone())
        .keywords([
            id,
            description.clone(),
            shortcut
                .as_deref()
                .map(kirin_app::keybindings::display)
                .unwrap_or_default(),
        ])
        .disabled(reason.is_some())
        .child(move |_, cx| {
            let muted = cx.theme().muted_foreground;
            div()
                .flex()
                .items_center()
                .gap_3()
                .w_full()
                .min_w_0()
                .h(px(24.))
                .child(
                    div()
                        .flex_shrink_0()
                        .when(reason.is_some(), |label| label.text_color(muted))
                        .child(label.clone()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_xs()
                        .text_color(muted)
                        .text_ellipsis()
                        .child(reason.clone().unwrap_or_else(|| description.clone())),
                )
                .children(
                    shortcut
                        .as_deref()
                        .filter(|_| reason.is_none())
                        .and_then(|shortcut| keystroke(shortcut, cx))
                        .map(|key| div().flex_shrink_0().child(Kbd::new(key))),
                )
        })
}

/// Parses a shortcut in keystroke syntax (`ctrl-shift-p`) as a single keystroke.
fn keystroke(shortcut: &str, cx: &App) -> Option<Keystroke> {
    crate::keybindings::keystroke(shortcut, cx)
}

//
// MARK: Search results
//
/// Resolves the Go to expression in `query` as a palette result.
///
/// The expression can be an address, a symbol, `name+10`, `+20` from the cursor, or
/// `0x50+0x10`. The flag is true when the result should lead the list.
///
/// # Errors
///
/// Returns the resolver error only for a query that can only be an address expression: a
/// leading offset, or `0x` with an offset. Other unresolved queries return `Ok(None)`.
fn go_to(
    context: &kirin_app::context::ProgramContext,
    query: &str,
    cx: &App,
) -> Result<Option<(kirin_app::search::Match, bool)>, String> {
    if query.is_empty() {
        return Ok(None);
    }
    let knowledge = crate::project::knowledge::snapshot(&context.program.image, cx);
    let resolved = kirin_app::goto::resolve(
        &context.program,
        knowledge.as_deref(),
        context.address(),
        query,
    );
    let address = match resolved {
        Ok(address) => address,
        Err(error)
            if query.starts_with(['+', '-'])
                || (query.to_ascii_lowercase().starts_with("0x") && query.contains(['+', '-'])) =>
        {
            return Err(error);
        }
        Err(_) => return Ok(None),
    };
    let lower = query.to_ascii_lowercase();
    let bare_hex =
        !lower.starts_with("0x") && u64::from_str_radix(query, 16).is_ok_and(|v| v == address);
    let arithmetic = query.contains(['+', '-']);
    let description = if (lower.starts_with("0x") || bare_hex) && !arithmetic {
        format!("Address in {}", context.program.address_space)
    } else {
        query.to_owned()
    };
    Ok(Some((
        kirin_app::search::Match {
            label: format!("Go to 0x{address:x}"),
            description,
            kind: kirin_app::search::MatchKind::Address,
            destination: context.program.location(address),
        },
        !bare_hex,
    )))
}

/// Creates a palette row for a find result: kind icon, name in listing colors, detail, address.
fn find_item(result: &kirin_app::search::Match) -> CommandItem {
    use kirin_app::search::MatchKind;
    let label = result.label.clone();
    let description = result.description.clone();
    let kind = result.kind;
    let address = format!("0x{:x}", result.destination.virtual_address);
    CommandItem::new().label(label.clone()).child(move |_, cx| {
        let syntax = |name: &str| {
            cx.theme()
                .highlight_theme
                .style(name)
                .and_then(|style| style.color)
                .unwrap_or(cx.theme().foreground)
        };
        let (icon, color, detail_color) = match kind {
            MatchKind::Address => (
                gpui_kit::assets::IconName::Hash,
                syntax("number"),
                cx.theme().muted_foreground,
            ),
            MatchKind::Function => (
                gpui_kit::assets::IconName::SquareFunction,
                syntax("function"),
                cx.theme().muted_foreground,
            ),
            MatchKind::Data => (
                gpui_kit::assets::IconName::Database,
                syntax("variable"),
                if description.starts_with('"') {
                    syntax("string")
                } else {
                    cx.theme().muted_foreground
                },
            ),
            MatchKind::Label => (
                gpui_kit::assets::IconName::Tag,
                syntax("label"),
                cx.theme().muted_foreground,
            ),
            MatchKind::Annotation => (
                gpui_kit::assets::IconName::MessageSquare,
                syntax("comment"),
                cx.theme().muted_foreground,
            ),
        };
        div()
            .flex()
            .items_center()
            .gap_2()
            .w_full()
            .min_w_0()
            .h(px(24.))
            .child(
                Icon::new(icon)
                    .xsmall()
                    .text_color(cx.theme().muted_foreground)
                    .flex_shrink_0(),
            )
            .child(
                div()
                    .flex_shrink(1.)
                    .max_w(relative(0.5))
                    .min_w_0()
                    .text_ellipsis()
                    .font_family(cx.theme().mono_font_family.clone())
                    .text_color(color)
                    .child(label.clone()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_xs()
                    .text_color(detail_color)
                    .text_ellipsis()
                    .child(description.clone()),
            )
            .when(kind != MatchKind::Address, |row| {
                row.child(
                    div()
                        .flex_shrink_0()
                        .font_family(cx.theme().mono_font_family.clone())
                        .text_xs()
                        .text_color(syntax("number"))
                        .child(address.clone()),
                )
            })
    })
}

fn palette_footer(find: bool, total: usize, cx: &App) -> Div {
    let hint = |keys: &'static str, action: &'static str| {
        div()
            .flex()
            .items_center()
            .gap_1()
            .children(
                keys.split(' ')
                    .filter_map(|key| Keystroke::parse(key).ok())
                    .map(|key| Kbd::new(key).into_any_element()),
            )
            .child(action)
    };
    div()
        .flex()
        .items_center()
        .gap_3()
        .px_3()
        .py_1p5()
        .border_t_1()
        .border_color(cx.theme().border)
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(div().flex_1().child(match (find, total) {
            (true, 1) => "1 result".to_owned(),
            (true, n) => format!("{n} results"),
            (false, 1) => "1 command".to_owned(),
            (false, n) => format!("{n} commands"),
        }))
        .child(hint("up down", "Select"))
        .child(hint("enter", if find { "Go to" } else { "Run" }))
        .child(hint("escape", "Close"))
}
