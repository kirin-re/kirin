use crate::{panel_hub, *};
use gpui_kit::component::{
    IndexPath,
    command::{Command as CommandList, CommandItem, CommandState},
};
use gpui_kit::prelude::FluentBuilder;
use kirin_application::navigation::Binding;

pub(super) struct Palette {
    state: Entity<CommandState>,
    find: bool,
    source: Option<u64>,
    previous_focus: Option<FocusHandle>,
    search_key: Option<SearchKey>,
    results: Option<kirin_application::search::Results>,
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
    Address(kirin_domain::Location),
}
#[derive(Action, Clone, PartialEq, serde::Deserialize)]
#[action(namespace = kirin, no_json)]
pub(super) struct InvokeCommand {
    pub id: String,
}

pub(super) fn bind_workspace_commands(cx: &mut App) {
    for (key, id) in [
        ("ctrl-z", "kirin.undo-knowledge"),
        ("ctrl-shift-z", "kirin.redo-knowledge"),
        ("ctrl-y", "kirin.redo-knowledge"),
    ] {
        cx.bind_keys([KeyBinding::new(
            key,
            InvokeCommand { id: id.into() },
            Some("Workspace && !Input && !Dialog"),
        )]);
    }
}

pub(super) fn bind_program_commands(cx: &mut App) {
    for (key, id) in [
        ("g", "kirin.goto"),
        ("ctrl-h", "kirin.inspect-bytes"),
        ("x", "kirin.references"),
        ("alt-home", "kirin.function-start"),
        ("ctrl-alt-down", "kirin.next-function"),
        ("ctrl-alt-up", "kirin.previous-function"),
        ("alt-left", "kirin.back"),
        ("alt-right", "kirin.forward"),
        ("enter", "kirin.follow-target"),
        ("alt-down", "kirin.next-block"),
        ("alt-up", "kirin.previous-block"),
    ] {
        cx.bind_keys([KeyBinding::new(
            key,
            InvokeCommand { id: id.into() },
            Some("Program && !ProgramControls && !Input"),
        )]);
    }
}

fn navigation_jump(id: &str) -> Option<kirin_application::program_view::Jump> {
    use kirin_application::program_view::Jump;
    match id {
        "kirin.function-start" => Some(Jump::FunctionStart),
        "kirin.next-function" => Some(Jump::NextFunction),
        "kirin.previous-function" => Some(Jump::PreviousFunction),
        "kirin.next-block" => Some(Jump::NextBlock),
        "kirin.previous-block" => Some(Jump::PreviousBlock),
        "kirin.follow-target" => Some(Jump::Target),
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
                .get(&1)
                .and_then(|id| hub.contexts.get(id))
                && let Some(document) = crate::knowledge_ui::snapshot(&context.program.image, cx)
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
        ids: &'static [&'static str],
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
                    self.registry.commands.get(id)?;
                    let action: Box<dyn Action> = match id {
                        "kirin.open" => Box::new(OpenBinary),
                        "kirin.find" => Box::new(FindProgram),
                        "kirin.commands" => Box::new(RunCommand),
                        "kirin.quit" => Box::new(QuitKirin),
                        "kirin.preferences" => Box::new(OpenPreferences),
                        _ => Box::new(InvokeCommand { id: id.into() }),
                    };
                    Some(OwnedMenuItem::Action {
                        name: self.command_label(id, cx),
                        action,
                        os_action: None,
                        checked: false,
                        disabled: self.command_reason(id, cx).is_some(),
                    })
                })
                .collect(),
        }
    }
    pub(super) fn command_reason(&self, id: &str, cx: &App) -> Option<String> {
        if id == "kirin.disassemble" {
            let hub = panel_hub::hub(cx).read(cx);
            let source = hub
                .sources
                .last_active
                .get(&1)
                .and_then(|id| hub.views.get(id))
                .and_then(|view| view.upgrade());
            if source
                .as_ref()
                .is_none_or(|view| view.read(cx).source().is_none())
            {
                return Some("Disassembly requires an open source binary".into());
            }
        }
        if id == "kirin.retry-decoding" {
            let hub = panel_hub::hub(cx).read(cx);
            let panel = hub
                .sources
                .last_active
                .get(&1)
                .and_then(|id| hub.views.get(id))
                .and_then(|view| view.upgrade());
            let Some(panel) = panel else {
                return Some("Open a program first".into());
            };
            let panel = panel.read(cx);
            return panel
                .retry_decode_target(panel.view.selected_address(), cx)
                .err()
                .map(str::to_owned);
        }
        if navigation_jump(id).is_some() || matches!(id, "kirin.back" | "kirin.forward") {
            let hub = panel_hub::hub(cx).read(cx);
            let view = hub
                .sources
                .last_active
                .get(&1)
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
                        .get(&1)
                        .and_then(|id| panel_hub::hub(cx).read(cx).contexts.get(id))
                        .is_none() =>
                {
                    Some("Open a program first")
                }
                "movable-panel" if self.movable_panel_count(cx) == 0 => Some("Open a panel first"),
                "analysis" if self.pending.is_none() => Some("No binary is being opened"),
                "previous-layout" if self.previous.is_none() => {
                    Some("No previous layout to restore")
                }
                "knowledge" | "undo-knowledge" | "redo-knowledge" => {
                    let hub = panel_hub::hub(cx);
                    let hub = hub.read(cx);
                    let Some(context) = hub
                        .sources
                        .last_active
                        .get(&1)
                        .and_then(|id| hub.contexts.get(id))
                    else {
                        return Some("Open a program first".into());
                    };
                    if id == "kirin.edit-function-comment"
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
                "program" | "analysis" | "previous-layout" | "movable-panel" => None,
                _ => Some("Required capability is unavailable"),
            };
            if let Some(reason) = reason {
                return Some(reason.into());
            }
        }
        None
    }
    pub(super) fn execute_command(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(
            id,
            "kirin.quit" | "kirin.reset-layout" | "kirin.restore-layout"
        ) && !panel_hub::allow_discarding_views(window, cx)
        {
            return;
        }
        if let Some(reason) = self.command_reason(id, cx) {
            self.status = reason;
            cx.notify();
            return;
        }
        if navigation_jump(id).is_some() || matches!(id, "kirin.back" | "kirin.forward") {
            let hub = panel_hub::hub(cx).read(cx);
            let view = hub
                .sources
                .last_active
                .get(&1)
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
            "kirin.about" => about_ui::open(cx),
            "kirin.preferences" => preferences_ui::open(cx),
            "kirin.memory-blocks"
            | "kirin.references"
            | "kirin.inspect-bytes"
            | "kirin.goto"
            | "kirin.retry-decoding"
            | "kirin.disassemble"
            | "kirin.define-data"
            | "kirin.undefine"
            | "kirin.restore-classification" => {
                let hub = panel_hub::hub(cx).read(cx);
                let view = hub
                    .sources
                    .last_active
                    .get(&1)
                    .and_then(|id| hub.views.get(id))
                    .cloned();
                if let Some(view) = view {
                    let source_view = view.clone();
                    let _ = view.update(cx, |panel, cx| {
                        if id == "kirin.memory-blocks" {
                            crate::memory_ui::open(
                                panel.context_at(panel.view.selected_address(), cx),
                                panel.source().cloned(),
                                source_view,
                                cx,
                            );
                            return;
                        }
                        if matches!(
                            id,
                            "kirin.disassemble"
                                | "kirin.define-data"
                                | "kirin.undefine"
                                | "kirin.restore-classification"
                        ) {
                            let kind = match id {
                                "kirin.define-data" => {
                                    Some(kirin_application::knowledge::Classification::Data(
                                        kirin_domain::data::DataType::Scalar(
                                            kirin_domain::data::Scalar::Unsigned(4),
                                        ),
                                    ))
                                }
                                "kirin.disassemble" => {
                                    Some(kirin_application::knowledge::Classification::Code)
                                }
                                "kirin.undefine" => {
                                    Some(kirin_application::knowledge::Classification::Undefined)
                                }
                                _ => None,
                            };
                            crate::classification_form::open(
                                panel.context_at(panel.view.selected_address(), cx),
                                kind,
                                panel.source().cloned(),
                                window,
                                cx,
                            );
                        } else if id == "kirin.retry-decoding" {
                            panel.retry_decoding(panel.view.selected_address(), window, cx);
                        } else if id == "kirin.goto" {
                            panel.go_to(window, cx);
                        } else if id == "kirin.inspect-bytes" {
                            panel.inspect_bytes(panel.view.selected_address(), window, cx);
                        } else {
                            panel.show_references(panel.view.selected_address(), window, cx);
                        }
                    });
                }
            }
            "kirin.open" => self.choose_file(&OpenBinary, window, cx),
            "kirin.import-raw" => self.choose_raw(window, cx),
            "kirin.cancel-analysis" => self.cancel_analysis(&CancelAnalysis, window, cx),
            "kirin.move-panel" => self.open_panel_movement(window, cx),
            "kirin.reset-layout" => {
                self.previous = Some(self.dock.read(cx).dump(cx));
                self.reset_layout(window, cx);
                self.save(cx);
            }
            "kirin.restore-layout" => self.restore_previous_layout(window, cx),
            "kirin.pseudocode" => {
                let binding = panel_hub::hub(cx)
                    .read(cx)
                    .sources
                    .last_active
                    .get(&1)
                    .copied()
                    .map(Binding::FollowView)
                    .unwrap_or(Binding::FollowActive);
                let panel =
                    cx.new(|cx| pseudocode_panel::PseudocodePanel::new(binding, window, cx));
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
            "kirin.explorer" | "kirin.context" => {
                let role = if id == "kirin.explorer" {
                    Companion::Explorer
                } else {
                    Companion::Context
                };
                let placement = if role == Companion::Explorer {
                    DockPlacement::Left
                } else {
                    DockPlacement::Right
                };
                let panel = cx.new(|cx| CompanionPanel::new(role, window, cx));
                self.dock.update(cx, |dock, cx| {
                    dock.add_panel_view(panel_handle(panel), placement, None, window, cx)
                });
            }
            "kirin.duplicate-program" => {
                let hub = panel_hub::hub(cx);
                let hub = hub.read(cx);
                let view = hub
                    .sources
                    .last_active
                    .get(&1)
                    .and_then(|id| hub.views.get(id))
                    .and_then(|v| v.upgrade());
                if let Some(view) = view {
                    let (view, notes, source) = view.read(cx).prepare_duplicate();
                    let panel = cx.new(|cx| {
                        let mut panel = program_panel::ProgramPanel::from_view(view, notes, cx);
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
            | "kirin.undo-knowledge"
            | "kirin.redo-knowledge"
            | "kirin.reload-knowledge" => {
                let hub = panel_hub::hub(cx);
                let hub = hub.read(cx);
                let context = hub
                    .sources
                    .last_active
                    .get(&1)
                    .and_then(|id| hub.contexts.get(id))
                    .cloned();
                if let Some(context) = context {
                    match id {
                        "kirin.edit-function-comment" => {
                            if let Some(function) = context.program.function_at(context.address()) {
                                let mut function_context = context.clone();
                                function_context.selection = kirin_domain::Selection::Object(
                                    context.program.location(function.start),
                                );
                                crate::knowledge_ui::open_editor(
                                    function_context,
                                    kirin_application::knowledge::Property::FunctionComment,
                                    window,
                                    cx,
                                );
                            }
                        }
                        "kirin.undo-knowledge" => crate::knowledge_ui::undo(context, cx),
                        "kirin.redo-knowledge" => crate::knowledge_ui::redo(context, cx),
                        "kirin.reload-knowledge" => {
                            crate::knowledge_ui::ensure(context.program, None, true, cx)
                        }
                        _ => crate::knowledge_ui::open_editor(
                            context,
                            if id == "kirin.edit-name" {
                                kirin_application::knowledge::Property::Name
                            } else {
                                kirin_application::knowledge::Property::Comment
                            },
                            window,
                            cx,
                        ),
                    }
                }
            }
            "kirin.quit" => cx.quit(),
            "kirin.commands" => self.open_palette(false, window, cx),
            "kirin.find" => self.open_palette(true, window, cx),
            "kirin.copy-address" => {
                let hub = panel_hub::hub(cx);
                let hub = hub.read(cx);
                if let Some(context) = hub
                    .sources
                    .last_active
                    .get(&1)
                    .and_then(|id| hub.contexts.get(id))
                {
                    cx.write_to_clipboard(ClipboardItem::new_string(format!(
                        "0x{:x}",
                        context.address()
                    )));
                }
            }
            _ => self.status = format!("No handler for command {id}"),
        }
        cx.notify();
    }
    fn open_palette(&mut self, find: bool, window: &mut Window, cx: &mut Context<Self>) {
        let previous_focus = window.focused(cx);
        let source = panel_hub::hub(cx)
            .read(cx)
            .sources
            .last_active
            .get(&1)
            .copied();
        let state = cx.new(|cx| CommandState::new(window, cx));
        state.update(cx, |state, cx| state.focus(window, cx));
        self.palette = Some(Palette {
            state,
            find,
            source,
            previous_focus,
            search_key: None,
            results: None,
            search_task: None,
        });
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
        let knowledge = crate::knowledge_ui::snapshot(&context.program.image, cx);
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
                kirin_application::search::search_with_knowledge(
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
        self.refresh_palette_search(cx);
        let Some(palette) = &self.palette else {
            return div().into_any_element();
        };
        let viewport = window.viewport_size();
        let width = (f32::from(viewport.width) - 24.).clamp(1., 650.);
        let left = (f32::from(viewport.width) - width) / 2.;
        let top = (f32::from(viewport.height) * 0.1).min(88.);
        let list_height = (f32::from(viewport.height) - top - 120.).clamp(80., 360.);
        let mut destinations = Vec::new();
        let mut items = Vec::new();
        let mut notice = String::new();
        if palette.find {
            let hub = panel_hub::hub(cx);
            let hub = hub.read(cx);
            if palette
                .source
                .is_some_and(|id| hub.contexts.contains_key(&id))
            {
                if let Some(results) = &palette.results {
                    notice = results.diagnostic.clone().unwrap_or_default();
                    if results.truncated {
                        notice.push_str(" Showing the first 200 matches; refine your query.");
                    }
                    for result in &results.matches {
                        let label = result.label.clone();
                        let description = result.description.clone();
                        let address = format!("0x{:x}", result.destination.virtual_address);
                        items.push(CommandItem::new().label(label.clone()).child(move |_, cx| {
                            div()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .flex()
                                        .justify_between()
                                        .gap_2()
                                        .child(label.clone())
                                        .child(
                                            div()
                                                .font_family("Noto Sans Mono")
                                                .text_color(cx.theme().muted_foreground)
                                                .child(address.clone()),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(description.clone()),
                                )
                        }));
                        destinations.push(Destination::Address(result.destination.clone()));
                    }
                }
            } else {
                notice =
                    "Source program closed. Open Find in program from another program view.".into();
            }
        } else {
            for command in self.registry.commands.values().cloned() {
                let reason = self.command_reason(&command.id, cx);
                let label = self.command_label(&command.id, cx);
                let detail = match &reason {
                    Some(reason) => format!("{} · {reason}", command.description),
                    None => command.description.clone(),
                };
                let shortcut = command.shortcut.unwrap_or_default();
                items.push(
                    CommandItem::new()
                        .label(label.clone())
                        .keywords([
                            command.id.clone(),
                            command.description,
                            shortcut.clone(),
                            reason.clone().unwrap_or_default(),
                        ])
                        .disabled(reason.is_some())
                        .child(move |_, cx| {
                            div()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .flex()
                                        .justify_between()
                                        .child(label.clone())
                                        .child(shortcut.clone()),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(detail.clone()),
                                )
                        }),
                );
                destinations.push(Destination::Command(command.id));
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
        let list = CommandList::new(&palette.state)
            .bordered(false)
            .max_h(px(list_height))
            .items(items)
            .empty(move |_, _, cx| {
                div()
                    .p_3()
                    .text_color(cx.theme().muted_foreground)
                    .child(if searching {
                        "Searching…"
                    } else {
                        "No matching results"
                    })
            })
            .filterable(!palette.find)
            .placeholder(if palette.find {
                "Find symbol, annotation, or address (hex)…"
            } else {
                "Run command…"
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
                let Some(destination) = destinations.get(index.row).cloned() else {
                    return;
                };
                let _ = weak.update(cx, |this, cx| {
                    if find
                        && !this.palette.as_ref().is_some_and(|palette| {
                            palette.state.entity_id() == identity
                                && palette.state.read(cx).query(cx).as_ref() == rendered_query
                                && palette.results.is_some()
                        })
                    {
                        return;
                    }
                    this.close_palette(window, cx);
                    match destination {
                        Destination::Command(id) => this.execute_command(&id, window, cx),
                        Destination::Address(location) => {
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
                                this.status = "Search source changed; run the query again.".into();
                            }
                        }
                    }
                });
            });
        div()
            .id("command-overlay")
            .on_mouse_down_out(
                cx.listener(|this, _: &MouseDownEvent, window, cx| this.close_palette(window, cx)),
            )
            .absolute()
            .top(px(top))
            .left(px(left))
            .w(px(width))
            .bg(cx.theme().background)
            .rounded(cx.theme().radius_lg)
            .overflow_hidden()
            .border_1()
            .border_color(cx.theme().border)
            .shadow_lg()
            .child(list)
            .when(!notice.is_empty(), |body| {
                body.child(div().p_2().child(notice))
            })
            .into_any_element()
    }
}
