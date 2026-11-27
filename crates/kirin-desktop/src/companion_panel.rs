mod rename;
use crate::panel_hub;
use gpui_kit::component::{
    ActiveTheme, Disableable, Icon, IconName, Selectable, Sizable,
    button::{Button, ButtonVariants},
    dock::{BasePanel, Panel, PanelEvent, PanelInfo, PanelState},
    input::{Input, InputEvent, InputState},
    menu::{ContextMenuExt, PopupMenu, PopupMenuItem},
    scroll::ScrollableElement,
    tab::{Tab, TabBar},
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use kirin_application::inventory::{Category, visible_indices};
use kirin_application::{context::BoundContext, navigation::Binding};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

#[derive(Clone, Copy, PartialEq)]
pub enum Companion {
    Explorer,
    Context,
}
pub struct CompanionPanel {
    id: u64,
    role: Companion,
    state: BoundContext,
    focus: FocusHandle,
    query: Entity<InputState>,
    rows: Arc<Vec<kirin_application::inventory::Row>>,
    visible_rows: Arc<Vec<usize>>,
    collapsed: BTreeSet<Category>,
    filtered_collapsed: BTreeSet<Category>,
    inventory_key: Option<(String, u64, Option<u64>, String)>,
    inventory_generation: u64,
    loading: bool,
    references_tab: bool,
    group_scroll: BTreeMap<Category, UniformListScrollHandle>,
    renaming: Option<rename::InlineRename>,
}
impl CompanionPanel {
    pub fn new(role: Companion, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&panel_hub::hub(cx), |_, _, cx| cx.notify())
            .detach();
        cx.on_release(|this, cx| panel_hub::activity(this.id, None, cx))
            .detach();
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Filter Explorer…"));
        cx.subscribe_in(&query, window, |this, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::PressEnter { .. })
                && !this.loading
                && this
                    .inventory_key
                    .as_ref()
                    .is_some_and(|(_, _, _, query)| query == this.query.read(cx).value().as_ref())
                && let Some(address) = this.visible_rows.iter().find_map(|&i| this.rows[i].address)
            {
                this.navigate(
                    address,
                    this.rows.iter().any(|row| {
                        row.address == Some(address) && row.category == Category::Functions
                    }),
                    cx,
                );
            }
            cx.notify();
        })
        .detach();
        Self {
            id: kirin_application::identity::allocate(),
            query,
            rows: Arc::new(vec![]),
            visible_rows: Arc::new(vec![]),
            collapsed: BTreeSet::new(),
            filtered_collapsed: BTreeSet::new(),
            inventory_key: None,
            inventory_generation: 0,
            loading: false,
            references_tab: false,
            group_scroll: BTreeMap::new(),
            renaming: None,
            role,
            state: BoundContext::default(),
            focus: cx.focus_handle(),
        }
    }
    pub fn restore(value: &serde_json::Value, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let role = if value["role"] == "explorer" {
            Companion::Explorer
        } else {
            Companion::Context
        };
        let mut panel = Self::new(role, window, cx);
        panel.id = kirin_application::identity::restore(value["id"].as_u64());
        panel.collapsed =
            serde_json::from_value(value["collapsed_groups"].clone()).unwrap_or_default();
        panel.references_tab = value["context_tab"] == "references";
        if let Some(query) = value["query"].as_str() {
            panel.query.update(cx, |state, cx| {
                state.set_value(query.to_owned(), window, cx)
            });
        }
        if let Ok(binding) = serde_json::from_value(value["binding"].clone()) {
            panel.state.binding = binding;
        }
        panel
    }
    fn active_collapsed(&self) -> &BTreeSet<Category> {
        if self
            .inventory_key
            .as_ref()
            .is_some_and(|(_, _, _, query)| !query.trim().is_empty())
        {
            &self.filtered_collapsed
        } else {
            &self.collapsed
        }
    }
    fn toggle_group(&mut self, category: Category) {
        let groups = if self
            .inventory_key
            .as_ref()
            .is_some_and(|(_, _, _, query)| !query.trim().is_empty())
        {
            &mut self.filtered_collapsed
        } else {
            &mut self.collapsed
        };
        if !groups.remove(&category) {
            groups.insert(category);
        }
        self.visible_rows = Arc::new(visible_indices(&self.rows, self.active_collapsed()));
    }
    fn manage_memory(&self, cx: &mut Context<Self>) {
        let Some(retained) = &self.state.retained else {
            return;
        };
        let hub = panel_hub::hub(cx);
        let hub = hub.read(cx);
        let Some(context) = hub
            .contexts
            .get(&retained.source)
            .filter(|context| context.program.image == retained.program.image)
            .cloned()
        else {
            return;
        };
        let Some(view) = hub.views.get(&context.source).cloned() else {
            return;
        };
        let source = view
            .upgrade()
            .and_then(|panel| panel.read(cx).source().cloned());
        crate::memory_ui::open(context, source, view, cx);
    }
    fn explorer_sections(
        &mut self,
        selected: u64,
        source_closed: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut sections = div().flex_1().min_h_0().flex().flex_col().gap(px(4.));
        for (section_index, (category, title)) in [
            (Category::Functions, "Functions"),
            (Category::Data, "Data"),
            (Category::Annotations, "Annotations"),
            (Category::Regions, "Memory regions"),
        ]
        .into_iter()
        .enumerate()
        {
            let entries: Vec<_> = self
                .rows
                .iter()
                .enumerate()
                .filter_map(|(index, row)| {
                    (row.category == category && row.address.is_some()).then_some(index)
                })
                .collect();
            let count = entries.len();
            let closed = self.active_collapsed().contains(&category);
            let label = format!("{title} ({count})");
            let header = div()
                .flex()
                .items_center()
                .h(px(24.))
                .flex_shrink_0()
                .pt(px(3.))
                .when(section_index > 0, |header| {
                    header.border_t_1().border_color(cx.theme().border)
                })
                .child(
                    Button::new(("inventory-group", section_index))
                        .xsmall()
                        .ghost()
                        .flex_1()
                        .min_w_0()
                        .accessibility_label(format!(
                            "{} {label}",
                            if closed { "Expand" } else { "Collapse" }
                        ))
                        .icon(if closed {
                            IconName::ChevronRight
                        } else {
                            IconName::ChevronDown
                        })
                        .child(
                            div()
                                .flex_1()
                                .text_left()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(label),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.toggle_group(category);
                            panel_hub::notify_session(cx);
                            cx.notify();
                        })),
                );
            let header = header.when(category == Category::Regions, |header| {
                header.child(
                    Button::new("manage-explorer-memory")
                        .xsmall()
                        .ghost()
                        .icon(IconName::Map)
                        .label("Edit")
                        .tooltip("Manage memory blocks")
                        .accessibility_label("Manage memory blocks")
                        .disabled(source_closed)
                        .flex_shrink_0()
                        .on_click(cx.listener(|this, _, _, cx| this.manage_memory(cx))),
                )
            });
            let group_view = cx.entity().downgrade();
            let header = div()
                .id(("explorer-group-menu", section_index))
                .child(header)
                .context_menu(move |mut menu, _, _| {
                    if category == Category::Regions {
                        let view = group_view.clone();
                        menu = menu
                            .item(
                                PopupMenuItem::new("Manage memory blocks…")
                                    .disabled(source_closed)
                                    .on_click(move |_, _, cx| {
                                        let _ =
                                            view.update(cx, |panel, cx| panel.manage_memory(cx));
                                    }),
                            )
                            .separator();
                    }
                    for (label, action) in [
                        (
                            if closed {
                                "Expand section"
                            } else {
                                "Collapse section"
                            },
                            0,
                        ),
                        ("Expand all sections", 1),
                        ("Collapse all sections", 2),
                    ] {
                        let view = group_view.clone();
                        menu = menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| {
                            let _ = view.update(cx, |panel, cx| {
                                if action == 0 {
                                    panel.toggle_group(category);
                                } else {
                                    for group in [
                                        Category::Functions,
                                        Category::Data,
                                        Category::Annotations,
                                        Category::Regions,
                                    ] {
                                        if panel.active_collapsed().contains(&group)
                                            != (action == 2)
                                        {
                                            panel.toggle_group(group);
                                        }
                                    }
                                }
                                panel_hub::notify_session(cx);
                                cx.notify();
                            });
                        }));
                    }
                    menu
                });
            let mut section = div().flex().flex_col().min_h(px(24.)).child(header);
            if closed || count == 0 {
                section = section.h(px(24.)).flex_shrink_0();
            } else {
                let rows = self.rows.clone();
                let menu_context = self.state.retained.clone();
                let weak = cx.entity().downgrade();
                let renaming = self
                    .renaming
                    .as_ref()
                    .filter(|r| r.category == category)
                    .map(|r| (r.address, r.input.clone(), r.busy));
                let scroll = self.group_scroll.entry(category).or_default();
                section = section.flex_1().max_h(px(24. + count as f32 * 24.))
                    .child(div().id(("explorer-scroll", section_index)).relative().flex_1().min_h_0().pr_3().overflow_hidden().child(
                        uniform_list(("explorer-section", section_index), count, move |range, _, cx| {
                            range.map(|position| {
                                let index = entries[position];
                                let row = &rows[index];
                                let address = row.address.expect("section entries have addresses");
                                let function = row.category == Category::Functions;
                                let weak = weak.clone();
                                if let Some((_, input, busy)) =
                                    renaming.as_ref().filter(|(editing, ..)| *editing == address)
                                {
                                    let weak = weak.clone();
                                    return div()
                                        .id(("inventory-rename", index))
                                        .h(px(24.))
                                        .w_full()
                                        .flex()
                                        .items_center()
                                        .on_action(move |_: &gpui_kit::component::input::Escape, window, cx| {
                                            let _ = weak.update(cx, |this, cx| this.cancel_rename(window, cx));
                                        })
                                        .child(
                                            Input::new(input)
                                                .xsmall()
                                                .w_full()
                                                .font_family("Noto Sans Mono")
                                                .disabled(*busy),
                                        )
                                        .into_any_element();
                                }
                                let renamable = !source_closed
                                    && matches!(row.category, Category::Functions | Category::Data);
                                let category = row.category;
                                let rename_view = weak.clone();
                                let button = Button::new(("inventory", index))
                                    .accessibility_label(format!("Go to {} at 0x{address:x}{}", row.label,
                                        if row.contains(selected) { ", contains current selection" } else { "" }))
                                    .small().ghost().selected(row.contains(selected))
                                    .when(row.contains(selected) && !source_closed, |button| button.bg(cx.theme().selection))
                                    .disabled(source_closed).w_full()
                                    .child(div().w_full().flex().items_center().gap_2().text_left().text_xs().pl_2().overflow_hidden()
                                        .child(div().flex_1().min_w_0().text_ellipsis()
                                            .when(row.category != Category::Annotations, |label| label.font_family("Noto Sans Mono"))
                                            .child(row.label.clone()))
                                        .child(div().flex_shrink_0().font_family("Noto Sans Mono").text_xs()
                                            .text_color(cx.theme().muted_foreground).child(format!("{address:x}"))))
                                    .tooltip(if source_closed { "Source closed; reconnect this panel to navigate.".to_owned() } else { row.detail.clone() })
                                    .on_click(move |event, window, cx| {
                                        let _ = weak.update(cx, |this, cx| {
                                            if renamable && event.click_count() >= 2 {
                                                this.start_rename(category, address, window, cx);
                                            } else {
                                                this.navigate(address, function, cx);
                                            }
                                        });
                                    });
                                let menu_context = menu_context.clone();
                                div().id(("inventory-context", index)).h(px(24.)).child(button)
                                    .context_menu(move |menu, _, cx| {
                                        let rename = renamable.then(|| {
                                            let view = rename_view.clone();
                                            std::rc::Rc::new(move |window: &mut Window, cx: &mut App| {
                                                let _ = view.update(cx, |this, cx| {
                                                    this.start_rename(category, address, window, cx)
                                                });
                                            }) as crate::location_menu::InlineRename
                                        });
                                        if let Some(context) = &menu_context {
                                            crate::location_menu::build(context.clone(), address, function, rename, menu, cx)
                                        } else { menu }
                                    }).into_any_element()
                            }).collect::<Vec<_>>()
                        }).track_scroll(scroll).size_full()
                    ).vertical_scrollbar(scroll));
            }
            sections = sections.child(section);
        }
        sections
    }
    fn navigate(&self, address: u64, function: bool, cx: &mut Context<Self>) {
        let Some(context) = &self.state.retained else {
            return;
        };
        let source = panel_hub::hub(cx)
            .read(cx)
            .views
            .get(&context.source)
            .cloned();
        if let Some(source) = source {
            let _ = source.update(cx, |program, cx| {
                program.navigate(address, cx);
                if function {
                    program.select_function(address, cx);
                }
            });
        }
    }
}
impl Focusable for CompanionPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}
impl EventEmitter<PanelEvent> for CompanionPanel {}
impl BasePanel for CompanionPanel {
    fn panel_name(&self) -> &'static str {
        "kirin.companion"
    }
    fn dump(&self, cx: &App) -> PanelState {
        let mut state = PanelState::new("kirin.companion");
        state.info = PanelInfo::panel(
            serde_json::json!({"version":1,"id":self.id,"role": if self.role == Companion::Explorer { "explorer" } else { "context" }, "binding":self.state.binding,"query":self.query.read(cx).value().to_string(),"collapsed_groups":self.collapsed,"context_tab":if self.references_tab { "references" } else { "details" }}),
        );
        state
    }
}
impl Panel for CompanionPanel {
    fn dropdown_menu(
        &mut self,
        menu: PopupMenu,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> PopupMenu {
        crate::source_menu::source_menu(menu, &self.state, cx, |this, mode, cx| {
            mode.apply(&mut this.state);
            cx.emit(PanelEvent::LayoutChanged);
            panel_hub::hub(cx).update(cx, |_, cx| cx.notify());
            cx.notify();
        })
    }

    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let role = if self.role == Companion::Explorer {
            "Explorer"
        } else {
            "Context"
        };
        crate::dock_skin::panel_title(role, "", cx).child(crate::source_menu::binding_toggle(
            &self.state,
            true,
            cx,
            |this, mode, cx| {
                mode.apply(&mut this.state);
                panel_hub::notify_session(cx);
                cx.notify();
            },
        ))
    }
}
impl Render for CompanionPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let hub = panel_hub::hub(cx);
        let hub = hub.read(cx);
        self.state.refresh(&hub.sources, &hub.contexts, 1);
        let mut content = div()
            .id("companion")
            .track_focus(&self.focus)
            .size_full()
            .min_h_0()
            .when(self.role == Companion::Context, |body| {
                body.overflow_y_scroll()
            })
            .when(self.role == Companion::Explorer, |panel| panel.p_1())
            .when(self.role != Companion::Explorer, |panel| panel.p_3())
            .flex()
            .flex_col()
            .gap_2()
            .text_sm();
        if self.state.source_closed {
            content = content.child(if matches!(self.state.binding, Binding::Pinned { .. }) {
                "Source closed. Activate a program and choose Follow program view to reconnect."
            } else {
                "Source closed. Activate a program to reconnect."
            });
        }
        let Some(context) = self.state.retained.clone() else {
            return content.child(if matches!(self.state.binding, Binding::Pinned { .. }) {
                "Snapshot is unavailable. Reopen its program or choose Follow program view."
            } else {
                "Open a program to inspect its contents."
            });
        };
        if self.role == Companion::Explorer {
            let query = self.query.read(cx).value().to_string();
            let knowledge = crate::knowledge_ui::snapshot(&context.program.image, cx);
            let key = (
                context.program.image.clone(),
                context.program.revision,
                knowledge.as_ref().map(|document| document.revision()),
                query.clone(),
            );
            if self.inventory_key.as_ref() != Some(&key) {
                if self
                    .inventory_key
                    .as_ref()
                    .is_none_or(|(_, _, _, previous)| previous != &query)
                {
                    self.filtered_collapsed.clear();
                }
                self.inventory_key = Some(key);
                self.inventory_generation += 1;
                let generation = self.inventory_generation;
                self.loading = true;
                panel_hub::activity(self.id, Some("Updating Explorer…".into()), cx);
                let program = context.program.clone();
                let work = cx.background_executor().spawn(async move {
                    kirin_application::inventory::rows_with_knowledge(
                        &program,
                        knowledge.as_deref(),
                        &query,
                    )
                });
                cx.spawn(async move |this, cx| {
                    let rows = work.await;
                    let _ = this.update(cx, |this, cx| {
                        if generation != this.inventory_generation {
                            return;
                        }
                        this.visible_rows =
                            Arc::new(visible_indices(&rows, this.active_collapsed()));
                        this.rows = Arc::new(rows);
                        this.loading = false;
                        panel_hub::activity(this.id, None, cx);
                        for scroll in this.group_scroll.values() {
                            scroll.scroll_to_item(0, ScrollStrategy::Top);
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            content = content.child(
                Input::new(&self.query)
                    .small()
                    .prefix(Icon::new(IconName::Search).text_color(cx.theme().muted_foreground)),
            );
            content = content.child(self.explorer_sections(
                context.address(),
                self.state.source_closed,
                cx,
            ));
        } else {
            let address = context.address();
            let incoming = context.references.incoming(address);
            let outgoing = context.references.outgoing(address);
            let reference_count = incoming.len() + outgoing.len();
            content = content.child(
                TabBar::new("context-tabs")
                    .small()
                    .segmented()
                    .w_full()
                    .selected_index(usize::from(self.references_tab))
                    .child(
                        Tab::new()
                            .flex_1()
                            .label("Details")
                            .aria_label("Selection details"),
                    )
                    .child(
                        Tab::new()
                            .flex_1()
                            .label(format!("References ({reference_count})"))
                            .aria_label("Selection references"),
                    )
                    .on_click(cx.listener(|this, index: &usize, _, cx| {
                        this.references_tab = *index == 1;
                        cx.emit(PanelEvent::LayoutChanged);
                        cx.notify();
                    })),
            );
            if self.references_tab {
                content = content
                    .child(
                        div()
                            .font_family("Noto Sans Mono")
                            .child(format!("0x{address:x}")),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!(
                                "{} incoming · {} outgoing",
                                incoming.len(),
                                outgoing.len()
                            )),
                    );
                let references: Vec<_> = incoming
                    .iter()
                    .map(|reference| (true, *reference))
                    .chain(outgoing.iter().map(|reference| (false, *reference)))
                    .collect();
                if references.is_empty() {
                    return content.child(
                        div()
                            .text_color(cx.theme().muted_foreground)
                            .child("No known direct references at this address."),
                    );
                }
                let program = context.program.clone();
                let knowledge = crate::knowledge_ui::snapshot(&program.image, cx);
                let menu_context = context.clone();
                let source_closed = self.state.source_closed;
                let weak = cx.entity().downgrade();
                return content.child(
                    uniform_list(
                        "context-references",
                        references.len(),
                        move |range, _, _cx| {
                            range
                                .map(|index| {
                                    let (incoming, reference) = references[index];
                                    let destination = if incoming {
                                        reference.source
                                    } else {
                                        reference.target
                                    };
                                    let mapped = program
                                        .regions
                                        .iter()
                                        .any(|region| region.contains(destination));
                                    let name = kirin_application::symbols::name(
                                        &program,
                                        knowledge.as_deref(),
                                        destination,
                                    )
                                    .map(str::to_owned)
                                    .or_else(|| {
                                        program.function_at(destination).map(|function| {
                                            let name = kirin_application::symbols::name(
                                                &program,
                                                knowledge.as_deref(),
                                                function.start,
                                            )
                                            .unwrap_or(&function.name);
                                            format!("{name}+0x{:x}", destination - function.start)
                                        })
                                    })
                                    .unwrap_or_default();
                                    let row_context = menu_context.clone();
                                    let kind = reference.label(&program);
                                    let label = format!(
                                        "{} 0x{destination:x} {name} · {}{}",
                                        if incoming { "From" } else { "To" },
                                        kind,
                                        if mapped { "" } else { " (unmapped)" }
                                    );
                                    let weak = weak.clone();
                                    div()
                                        .h(px(48.))
                                        .child(
                                            Button::new(("reference", index))
                                                .small()
                                                .ghost()
                                                .w_full()
                                                .h(px(46.))
                                                .accessibility_label(label.clone())
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .min_w_0()
                                                        .flex()
                                                        .flex_col()
                                                        .text_left()
                                                        .text_xs()
                                                        .child(
                                                            div()
                                                                .font_family("Noto Sans Mono")
                                                                .text_ellipsis()
                                                                .child(format!(
                                                                    "{} 0x{destination:x}{}",
                                                                    if incoming {
                                                                        "From"
                                                                    } else {
                                                                        "To"
                                                                    },
                                                                    if mapped {
                                                                        ""
                                                                    } else {
                                                                        " (unmapped)"
                                                                    }
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .font_family("Noto Sans Mono")
                                                                .text_ellipsis()
                                                                .child(format!("{name} · {kind}")),
                                                        ),
                                                )
                                                .tooltip(label)
                                                .disabled(source_closed || !mapped)
                                                .on_click(move |_, _, cx| {
                                                    let _ = weak.update(cx, |this, cx| {
                                                        this.navigate(destination, false, cx)
                                                    });
                                                }),
                                        )
                                        .id(("reference-context", index))
                                        .context_menu(move |menu, _, cx| {
                                            crate::location_menu::build(
                                                row_context.clone(),
                                                destination,
                                                false,
                                                None,
                                                menu,
                                                cx,
                                            )
                                        })
                                })
                                .collect::<Vec<_>>()
                        },
                    )
                    .flex_1()
                    .min_h_0(),
                );
            }
            let selection_context = context.clone();
            content = content
                .child(section_title("Selection", cx))
                .child(
                    div()
                        .id("context-selection-menu")
                        .context_menu(move |menu, _, cx| {
                            crate::location_menu::build(
                                selection_context.clone(),
                                address,
                                false,
                                None,
                                menu,
                                cx,
                            )
                        })
                        .font_family(cx.theme().font_family.clone())
                        .child(div().font_family("Noto Sans Mono").child(
                            match &context.selection {
                                kirin_domain::Selection::Range { start, length } => format!(
                                    "0x{:x}..0x{:x} ({length} bytes, end exclusive)",
                                    start.virtual_address,
                                    start.virtual_address.saturating_add(*length)
                                ),
                                kirin_domain::Selection::Ranges { ranges, .. } => format!(
                                    "{} ranges ({} bytes)",
                                    ranges.len(),
                                    context.selection.byte_len().unwrap_or(0)
                                ),
                                _ => format!("0x{address:x}"),
                            },
                        )),
                )
                .child(detail("Image", context.program.name.clone(), cx))
                .child(detail(
                    "Architecture",
                    context.program.architecture.clone(),
                    cx,
                ))
                .child(detail("Space", context.program.address_space.clone(), cx));
            if let Some(function) = context.program.function_at(address) {
                let knowledge = crate::knowledge_ui::snapshot(&context.program.image, cx);
                let name = kirin_application::symbols::name(
                    &context.program,
                    knowledge.as_deref(),
                    function.start,
                )
                .unwrap_or(&function.name)
                .to_owned();
                content = content.child(detail("Function", name, cx));
            }
            if let Some(instruction) = context
                .program
                .instructions
                .iter()
                .find(|i| i.address == address)
            {
                content = content.child(div().font_family("Noto Sans Mono").py_1().child(format!(
                    "{} {}",
                    instruction.mnemonic,
                    kirin_application::symbols::operands(
                        &context.program,
                        crate::knowledge_ui::snapshot(&context.program.image, cx).as_deref(),
                        &instruction.operands,
                        instruction.target
                    )
                )));
                if let Some(target) = instruction.target {
                    content = content.child(
                        Button::new("target")
                            .small()
                            .ghost()
                            .label(format!("Follow reference to 0x{target:x}"))
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.navigate(target, false, cx)),
                            ),
                    );
                }
            }
            content = content.child(section_title("Annotations", cx));
            let editable = crate::knowledge_ui::ready(&context.program.image, cx);
            let name_context = context.clone();
            let comment_context = context.clone();
            content = content.child(
                div()
                    .flex()
                    .gap_1()
                    .child(
                        Button::new("edit-user-name")
                            .xsmall()
                            .ghost()
                            .label("Edit name")
                            .disabled(!editable)
                            .on_click(move |_, window, cx| {
                                crate::knowledge_ui::open_editor(
                                    name_context.clone(),
                                    kirin_application::knowledge::Property::Name,
                                    window,
                                    cx,
                                )
                            }),
                    )
                    .child(
                        Button::new("edit-user-comment")
                            .xsmall()
                            .ghost()
                            .label("Edit comment")
                            .disabled(!editable)
                            .on_click(move |_, window, cx| {
                                crate::knowledge_ui::open_editor(
                                    comment_context.clone(),
                                    kirin_application::knowledge::Property::Comment,
                                    window,
                                    cx,
                                )
                            }),
                    ),
            );
            let location = context.program.location(address);
            if let Some(knowledge) = crate::knowledge_ui::snapshot(&context.program.image, cx) {
                if let Some(name) =
                    knowledge.value(&location, kirin_application::knowledge::Property::Name)
                {
                    content = content.child(
                        div()
                            .font_family("Noto Sans Mono")
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .font_family(cx.theme().font_family.clone())
                                    .text_color(cx.theme().muted_foreground)
                                    .child("Name"),
                            )
                            .child(name.to_owned()),
                    );
                }
                if let Some(comment) =
                    knowledge.value(&location, kirin_application::knowledge::Property::Comment)
                {
                    content = content.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("Comment"),
                            )
                            .child(
                                div()
                                    .max_h(px(240.))
                                    .pr_2()
                                    .child(comment.to_owned())
                                    .overflow_y_scrollbar()
                                    .id(("annotation-comment", address)),
                            ),
                    );
                }
            }
            if let Some(error) = panel_hub::hub(cx)
                .read(cx)
                .knowledge
                .get(&context.program.image)
                .and_then(|s| s.error.clone())
            {
                content = content.child(error);
            }
        }
        content
    }
}

fn section_title(label: &'static str, cx: &App) -> Div {
    div()
        .mt_2()
        .pt_2()
        .border_t_1()
        .border_color(cx.theme().border)
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(cx.theme().muted_foreground)
        .child(label)
}

fn detail(label: &'static str, value: String, cx: &App) -> Div {
    div()
        .flex()
        .gap_2()
        .child(
            div()
                .w(px(82.))
                .flex_shrink_0()
                .text_color(cx.theme().muted_foreground)
                .child(label),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .when(matches!(label, "Function" | "Space"), |value| {
                    value.font_family("Noto Sans Mono")
                })
                .child(value),
        )
}
