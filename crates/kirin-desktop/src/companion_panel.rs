mod rename;
use crate::panel_hub;
use crate::panel_state::{self, Tone};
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
    /// Created when the References tab is first shown.
    reference_table: Option<Entity<crate::reference_ui::ReferenceTable>>,
    group_scroll: BTreeMap<Category, UniformListScrollHandle>,
    /// Groups opening (`true`) or closing, and when they started.
    group_motion: BTreeMap<Category, (std::time::Instant, bool)>,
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
                && let Some(address) = this
                    .visible_rows
                    .iter()
                    .filter(|&&i| this.rows[i].category != Category::Types)
                    .find_map(|&i| this.rows[i].address)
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
            reference_table: None,
            group_scroll: BTreeMap::new(),
            group_motion: BTreeMap::new(),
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
        let opening = groups.remove(&category);
        if !opening {
            groups.insert(category);
        }
        self.group_motion
            .insert(category, (std::time::Instant::now(), opening));
        self.visible_rows = Arc::new(visible_indices(&self.rows, self.active_collapsed()));
    }
    /// Open Memory regions, on the region at `edit` when given.
    fn manage_memory(&self, edit: Option<u64>, cx: &mut Context<Self>) {
        let Some(retained) = &self.state.retained else {
            return;
        };
        let hub = panel_hub::hub(cx);
        let hub = hub.read(cx);
        let Some(mut context) = hub
            .contexts
            .get(&retained.source)
            .filter(|context| context.program.image == retained.program.image)
            .cloned()
        else {
            return;
        };
        if let Some(address) = edit {
            context.selection = kirin_domain::Selection::Object(context.program.location(address));
        }
        let Some(view) = hub.views.get(&context.source).cloned() else {
            return;
        };
        let source = view
            .upgrade()
            .and_then(|panel| panel.read(cx).source().cloned());
        crate::memory_ui::open(context, source, view, edit.is_some(), cx);
    }
    /// Open the Types window, on type `select` when given.
    fn manage_types(&self, select: Option<u64>, cx: &mut Context<Self>) {
        if let Some(context) = &self.state.retained {
            let select = select
                .and_then(|id| u32::try_from(id).ok())
                .map(kirin_domain::types::TypeId);
            crate::types_ui::open(context.clone(), select, cx);
        }
    }
    fn explorer_sections(
        &mut self,
        selected: u64,
        source_closed: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut sections = div().flex_1().min_h_0().flex().flex_col().gap(px(4.));
        self.group_motion
            .retain(|_, (start, _)| start.elapsed() < GROUP_MOTION);
        for (section_index, (category, title)) in [
            (Category::Functions, "Functions"),
            (Category::Data, "Data"),
            (Category::Annotations, "Annotations"),
            (Category::Types, "Types"),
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
            // How open the group is, 0 to 1, while it opens or closes.
            let openness = self.group_motion.get(&category).map(|(start, opening)| {
                let t = start.elapsed().as_secs_f32() / GROUP_MOTION.as_secs_f32();
                let eased = ease_in_out(t.min(1.));
                if *opening { eased } else { 1. - eased }
            });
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
                        .tooltip("Edit memory regions")
                        .accessibility_label("Edit memory regions")
                        .disabled(source_closed)
                        .flex_shrink_0()
                        .on_click(cx.listener(|this, _, _, cx| this.manage_memory(None, cx))),
                )
            });
            let header = header.when(category == Category::Types, |header| {
                header.child(
                    Button::new("manage-explorer-types")
                        .xsmall()
                        .ghost()
                        .icon(gpui_kit::assets::IconName::Braces)
                        .label("Edit")
                        .tooltip("Edit types")
                        .accessibility_label("Edit types")
                        .disabled(source_closed)
                        .flex_shrink_0()
                        .on_click(cx.listener(|this, _, _, cx| this.manage_types(None, cx))),
                )
            });
            let group_view = cx.entity().downgrade();
            let header = div()
                .id(("explorer-group-menu", section_index))
                .child(header)
                .context_menu(move |mut menu, _, _| {
                    if category == Category::Types {
                        for (kind, label) in crate::types_ui::NewKind::ALL {
                            let view = group_view.clone();
                            menu = menu.item(
                                PopupMenuItem::new(format!("New {}", label.to_lowercase()))
                                    .disabled(source_closed)
                                    .on_click(move |_, _, cx| {
                                        let _ = view.update(cx, |panel, cx| {
                                            if let Some(context) = panel.state.retained.clone() {
                                                crate::types_ui::create(context, kind, cx);
                                            }
                                        });
                                    }),
                            );
                        }
                        menu = menu.separator();
                        let view = group_view.clone();
                        menu = menu
                            .item(
                                PopupMenuItem::new("Edit types…")
                                    .disabled(source_closed)
                                    .on_click(move |_, _, cx| {
                                        let _ = view
                                            .update(cx, |panel, cx| panel.manage_types(None, cx));
                                    }),
                            )
                            .separator();
                    }
                    if category == Category::Regions {
                        let view = group_view.clone();
                        menu = menu
                            .item(
                                PopupMenuItem::new("Edit memory regions…")
                                    .disabled(source_closed)
                                    .on_click(move |_, _, cx| {
                                        let _ = view
                                            .update(cx, |panel, cx| panel.manage_memory(None, cx));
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
                                        Category::Types,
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
            if (closed && openness.is_none()) || count == 0 {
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
                // Reserve the scrollbar's gutter only when this group overflows,
                // as measured by the list's last layout; re-render if that changes.
                let overflowing = |scroll: &UniformListScrollHandle| {
                    scroll
                        .0
                        .borrow()
                        .last_item_size
                        .is_some_and(|size| size.contents.height > size.item.height + px(0.5))
                };
                let gutter = overflowing(scroll);
                let measured = scroll.clone();
                let gutter_view = cx.entity().downgrade();
                section = section.flex_1().max_h(px(24. + count as f32 * 24.));
                // Growing from nothing: with grow factors summing below 1,
                // flex layout hands out only that share of the free space.
                if let Some(openness) = openness {
                    section.style().flex_grow = Some(openness);
                }
                section = section
                    .child(div().id(("explorer-scroll", section_index)).relative().flex_1().min_h_0().when(gutter, |list| list.pr_3()).overflow_hidden().child(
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
                                    // Mirror the row button's box (small ghost: 24px, px_2,
                                    // inner pl_1, `sidebar_row`) so only a caret distinguishes editing.
                                    return div()
                                        .id(("inventory-rename", index))
                                        .h(px(24.))
                                        .w_full()
                                        .px_2()
                                        .rounded(cx.theme().radius)
                                        .when(row.contains(selected), |row| row.bg(cx.theme().selection))
                                        .flex()
                                        .items_center()
                                        .on_mouse_down_out({
                                            // Pressing on another row, a gap or another panel
                                            // need not move keyboard focus, so blur alone
                                            // would leave the editor open.
                                            let weak = weak.clone();
                                            move |_, window, cx| {
                                                let _ = weak.update(cx, |this, cx| this.commit_rename(false, window, cx));
                                            }
                                        })
                                        .on_action(move |_: &gpui_kit::component::input::Escape, window, cx| {
                                            let _ = weak.update(cx, |this, cx| this.cancel_rename(window, cx));
                                        })
                                        .child(div().w_full().h_full().flex().items_center().gap_2().pl_1().text_xs().overflow_hidden()
                                            .child(
                                                Input::new(input)
                                                    .appearance(false)
                                                    .flex_1()
                                                    .min_w_0()
                                                    .h(rems(1.))
                                                    .p_0()
                                                    .text_xs()
                                                    .line_height(rems(1.))
                                                    // Measured in captures: the input's text
                                                    // element paints glyphs 1px below the row
                                                    // label at the same box and line height.
                                                    .mt(px(-1.))
                                                    .font_family("Noto Sans Mono")
                                                    .disabled(*busy),
                                            )
                                            .child(div().flex_shrink_0().font_family("Noto Sans Mono").text_xs()
                                                .text_color(cx.theme().muted_foreground).child(format!("{address:x}"))))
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
                                    .child({
                                        // Types read as in the Types window: kind, name, size.
                                        let (kind, trailing) = match row.detail.split_once(" · ") {
                                            Some((kind, size)) if row.category == Category::Types => {
                                                (Some(SharedString::from(kind.to_owned())), size.to_owned())
                                            }
                                            _ => (None, format!("{address:x}")),
                                        };
                                        crate::sidebar_row::content(
                                            kind,
                                            row.label.clone(),
                                            row.category != Category::Annotations,
                                            trailing,
                                            cx,
                                        )
                                    })
                                    .tooltip(if source_closed { "Source closed; reconnect this panel to navigate.".to_owned() } else { row.detail.clone() })
                                    .on_click(move |event, window, cx| {
                                        let _ = weak.update(cx, |this, cx| {
                                            if category == Category::Types {
                                                this.manage_types(Some(address), cx);
                                            } else if category == Category::Regions && event.click_count() >= 2 {
                                                this.manage_memory(Some(address), cx);
                                            } else if renamable && event.click_count() >= 2 {
                                                this.start_rename(category, address, window, cx);
                                            } else {
                                                this.navigate(address, function, cx);
                                            }
                                        });
                                    });
                                let menu_context = menu_context.clone();
                                let row_detail = row.detail.clone();
                                div().id(("inventory-context", index)).h(px(24.)).child(button)
                                    .context_menu(move |menu, _, cx| {
                                        if category == Category::Types {
                                            let kind = row_detail.split_once(" · ").map_or("type", |(kind, _)| kind);
                                            return types_menu(menu, rename_view.clone(), menu_context.clone(), address, kind);
                                        }
                                        let rename = renamable.then(|| {
                                            let view = rename_view.clone();
                                            std::rc::Rc::new(move |window: &mut Window, cx: &mut App| {
                                                let _ = view.update(cx, |this, cx| {
                                                    this.start_rename(category, address, window, cx)
                                                });
                                            }) as crate::location_menu::InlineRename
                                        });
                                        let edit_region = (category == Category::Regions).then(|| {
                                            let view = rename_view.clone();
                                            std::rc::Rc::new(move |_: &mut Window, cx: &mut App| {
                                                let _ = view.update(cx, |this, cx| this.manage_memory(Some(address), cx));
                                            }) as crate::location_menu::InlineRename
                                        });
                                        if let Some(context) = &menu_context {
                                            crate::location_menu::build(context.clone(), address, function, rename, edit_region, menu, cx)
                                        } else { menu }
                                    }).into_any_element()
                            }).collect::<Vec<_>>()
                        }).track_scroll(scroll).size_full()
                    ).vertical_scrollbar(scroll))
                    // Prepaints after the list has measured itself.
                    .child(canvas(move |_, _, cx| {
                        if overflowing(&measured) != gutter {
                            let _ = gutter_view.update(cx, |_, cx| cx.notify());
                        }
                    }, |_, _, _, _| {}).absolute().size_0());
            }
            sections = sections.child(section);
        }
        sections
    }
    /// The Details tab: what is selected, then what it is, then the program.
    fn details(
        &self,
        context: &kirin_application::context::ProgramContext,
        address: u64,
        cx: &mut Context<Self>,
    ) -> Div {
        use kirin_application::knowledge::Property;
        let program = &context.program;
        let knowledge = crate::knowledge_ui::snapshot(&program.image, cx);
        let number = syntax("number", cx);
        let function_color = syntax("function", cx);
        let muted = cx.theme().muted_foreground;
        let mut details = div().flex().flex_col().gap_1();

        // Location
        let selection = match &context.selection {
            kirin_domain::Selection::Range { start, length } => Some(format!(
                "0x{:x}..0x{:x}, {length} bytes",
                start.virtual_address,
                start.virtual_address.saturating_add(*length)
            )),
            kirin_domain::Selection::Ranges { ranges, .. } => Some(format!(
                "{} ranges, {} bytes",
                ranges.len(),
                context.selection.byte_len().unwrap_or(0)
            )),
            _ => None,
        };
        let menu_context = context.clone();
        details = details.child(
            div()
                .id("context-selection-menu")
                .context_menu(move |menu, _, cx| {
                    crate::location_menu::build(
                        menu_context.clone(),
                        address,
                        false,
                        None,
                        None,
                        menu,
                        cx,
                    )
                })
                .flex()
                .flex_col()
                .pb_1()
                .child(
                    div()
                        .font_family("Noto Sans Mono")
                        .text_base()
                        .text_color(number)
                        .child(format!("0x{address:x}")),
                )
                .when_some(selection, |block, selection| {
                    block.child(
                        div()
                            .font_family("Noto Sans Mono")
                            .text_xs()
                            .text_color(muted)
                            .child(selection),
                    )
                }),
        );
        if let Some(function) = program.function_at(address) {
            let name =
                kirin_application::symbols::name(program, knowledge.as_deref(), function.start)
                    .unwrap_or(&function.name)
                    .to_owned();
            let offset = address - function.start;
            let start = function.start;
            details = details.child(detail(
                "Function",
                div()
                    .flex()
                    .min_w_0()
                    .child(
                        div()
                            .id("context-function")
                            .cursor_pointer()
                            .hover(|style| style.underline())
                            .child(mono(name, function_color))
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.navigate(start, true, cx)),
                            ),
                    )
                    .when(offset != 0, |row| {
                        row.child(mono(format!("+0x{offset:x}"), number))
                    }),
                cx,
            ));
        }
        let region = program
            .regions
            .partition_point(|region| region.start <= address)
            .checked_sub(1)
            .map(|index| &program.regions[index])
            .filter(|region| region.contains(address));
        details = details.child(detail(
            "Region",
            match region {
                Some(region) => div()
                    .flex()
                    .gap_2()
                    .min_w_0()
                    .child(mono(region.name.clone(), cx.theme().foreground))
                    .child(mono(
                        format!(
                            "{}{}{}",
                            if region.readable { "r" } else { "-" },
                            if region.writable { "w" } else { "-" },
                            if region.executable { "x" } else { "-" }
                        ),
                        muted,
                    )),
                None => mono("Unmapped", muted),
            },
            cx,
        ));

        // What is at the address: a decoded instruction or defined data.
        let instruction = program
            .instructions
            .partition_point(|instruction| instruction.address <= address)
            .checked_sub(1)
            .map(|index| &program.instructions[index])
            .filter(|instruction| {
                address
                    < instruction
                        .address
                        .saturating_add(instruction.bytes.len().max(1) as u64)
            });
        let data = program
            .data
            .partition_point(|data| data.address <= address)
            .checked_sub(1)
            .map(|index| &program.data[index])
            .filter(|data| address < data.address.saturating_add(data.bytes.len().max(1) as u64));
        if let Some(instruction) = instruction {
            let operands = kirin_application::symbols::operands(
                program,
                knowledge.as_deref(),
                &instruction.operands,
                instruction.target,
            );
            details = details
                .child(section_title("Instruction", cx))
                .child(div().font_family("Noto Sans Mono").text_ellipsis().child(
                    crate::assembly_style::render(
                        kirin_application::assembly::instruction(
                            &program.architecture,
                            &instruction.mnemonic,
                            &operands,
                            false,
                        ),
                        cx,
                    ),
                ))
                .child(detail(
                    "Bytes",
                    mono(
                        instruction
                            .bytes
                            .iter()
                            .map(|byte| format!("{byte:02x}"))
                            .collect::<Vec<_>>()
                            .join(" "),
                        muted,
                    ),
                    cx,
                ))
                .when(instruction.address != address, |details| {
                    details.child(detail(
                        "Starts at",
                        mono(format!("0x{:x}", instruction.address), number),
                        cx,
                    ))
                });
            if let Some(target) = instruction.target {
                let name = kirin_application::symbols::name(program, knowledge.as_deref(), target)
                    .map(str::to_owned);
                details = details.child(detail(
                    "Target",
                    div()
                        .id("context-target")
                        .flex()
                        .gap_2()
                        .min_w_0()
                        .cursor_pointer()
                        .hover(|style| style.underline())
                        .child(mono(format!("0x{target:x}"), number))
                        .when_some(name, |row, name| row.child(mono(name, function_color)))
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.navigate(target, false, cx)),
                        ),
                    cx,
                ));
            }
        } else if let Some(data) = data {
            let value_color = if matches!(data.kind, kirin_domain::data::DataType::String(_)) {
                syntax("string", cx)
            } else {
                number
            };
            let name =
                kirin_application::symbols::name(program, knowledge.as_deref(), data.address)
                    .unwrap_or(&data.label)
                    .to_owned();
            details = details
                .child(section_title("Data", cx))
                .child(detail("Name", mono(name, syntax("variable", cx)), cx))
                .child(detail(
                    "Type",
                    mono(data.kind.description(&program.types), syntax("type", cx)),
                    cx,
                ))
                .child(detail(
                    "Value",
                    div()
                        .font_family("Noto Sans Mono")
                        .text_color(value_color)
                        .line_clamp(3)
                        .child(data.display.clone()),
                    cx,
                ))
                .child(detail(
                    "Size",
                    mono(format!("{} bytes", data.bytes.len()), muted),
                    cx,
                ));
        }

        // Annotations, edited from the section header.
        let editable = crate::knowledge_ui::ready(&program.image, cx);
        let edit = |id: &'static str,
                    property: Property,
                    icon: gpui_kit::assets::IconName,
                    tooltip: &'static str| {
            let context = context.clone();
            Button::new(id)
                .xsmall()
                .ghost()
                .icon(icon)
                .tooltip(tooltip)
                .disabled(!editable)
                .on_click(move |_, window, cx| {
                    crate::knowledge_ui::open_editor(context.clone(), property, window, cx)
                })
        };
        details = details.child(
            section_title("Annotations", cx)
                .child(edit(
                    "edit-user-name",
                    Property::Name,
                    gpui_kit::assets::IconName::Pencil,
                    "Edit name",
                ))
                .child(edit(
                    "edit-user-comment",
                    Property::Comment,
                    gpui_kit::assets::IconName::MessageSquare,
                    "Edit comment",
                )),
        );
        let location = program.location(address);
        let value = |property| {
            knowledge
                .as_deref()
                .and_then(|k| k.value(&location, property))
                .map(str::to_owned)
        };
        let (name, comment) = (value(Property::Name), value(Property::Comment));
        if name.is_none() && comment.is_none() {
            details = details.child(
                div()
                    .text_xs()
                    .text_color(muted)
                    .child("No name or comment at this address."),
            );
        }
        if let Some(name) = name {
            details = details.child(detail("Name", mono(name, function_color), cx));
        }
        if let Some(comment) = comment {
            details = details.child(detail(
                "Comment",
                div()
                    .id(("annotation-comment", address))
                    .max_h(px(240.))
                    .pr_2()
                    .font_family("Noto Sans Mono")
                    .text_color(syntax("comment", cx))
                    .child(comment)
                    .overflow_y_scrollbar(),
                cx,
            ));
        }
        if let Some(error) = panel_hub::hub(cx)
            .read(cx)
            .knowledge
            .get(&program.image)
            .and_then(|state| state.error.clone())
        {
            details = details.child(crate::alerts::strip(
                crate::alerts::Tone::Error,
                None,
                error,
                crate::alerts::Density::Compact,
                cx,
            ));
        }

        // Program-wide facts last: they do not change with the selection.
        details
            .child(section_title("Program", cx))
            .child(detail(
                "Image",
                div().text_ellipsis().child(program.name.clone()),
                cx,
            ))
            .child(detail(
                "Architecture",
                mono(program.architecture.clone(), cx.theme().foreground),
                cx,
            ))
            .child(detail(
                "Address space",
                mono(program.address_space.clone(), cx.theme().foreground),
                cx,
            ))
    }
    fn reference_table(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<crate::reference_ui::ReferenceTable> {
        if let Some(table) = &self.reference_table {
            return table.clone();
        }
        let table = cx.new(|cx| crate::reference_ui::ReferenceTable::new(false, true, window, cx));
        cx.subscribe(
            &table,
            |this,
             _,
             crate::reference_ui::Activate(address): &crate::reference_ui::Activate,
             cx| {
                if !this.state.source_closed {
                    this.navigate(*address, false, cx);
                }
            },
        )
        .detach();
        self.reference_table = Some(table.clone());
        table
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
const GROUP_MOTION: std::time::Duration = std::time::Duration::from_millis(160);

impl Render for CompanionPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let hub = panel_hub::hub(cx);
        let hub = hub.read(cx);
        self.state.refresh(&hub.sources, &hub.contexts, 1);
        // The references table scrolls itself; the details view scrolls as a page.
        let table_tab = self.role == Companion::Context && self.references_tab;
        let mut content = div()
            .id("companion")
            .track_focus(&self.focus)
            .size_full()
            .min_h_0()
            .when(self.role == Companion::Context && !table_tab, |body| {
                body.overflow_y_scroll()
            })
            .when(self.role == Companion::Explorer, |panel| panel.p_1())
            .when(self.role != Companion::Explorer, |panel| panel.p_3())
            .flex()
            .flex_col()
            .gap_2()
            .text_sm();
        let pinned = matches!(self.state.binding, Binding::Pinned { .. });
        let Some(context) = self.state.retained.clone() else {
            return content.child(if pinned {
                panel_state::empty(
                    IconName::CircleAlert,
                    Tone::Warning,
                    "Program unavailable",
                    Some("Reopen its program or choose Follow program view.".into()),
                    cx,
                )
            } else {
                panel_state::empty(
                    IconName::FolderOpen,
                    Tone::Neutral,
                    "No program open",
                    Some("Import a binary to explore its contents.".into()),
                    cx,
                )
            });
        };
        if self.state.source_closed {
            content = content.child(panel_state::notice(
                if pinned {
                    "Source closed. Activate a program and choose Follow program view to reconnect."
                } else {
                    "Source closed. Activate a program to reconnect."
                },
                Tone::Neutral,
                false,
                cx,
            ));
        }
        if self.role == Companion::Explorer {
            let query = self.query.read(cx).value().to_string();
            let filtering = !query.trim().is_empty();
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
            // Inset 2px from the panel's edges; the rows below keep theirs.
            content =
                content.child(div().px(px(2.)).child(
                    Input::new(&self.query).small().prefix(
                        Icon::new(IconName::Search).text_color(cx.theme().muted_foreground),
                    ),
                ));
            let indexed = self.rows.iter().any(|row| row.address.is_some());
            content = if self.loading && !indexed {
                content.child(panel_state::loading("Indexing program…", None))
            } else if !indexed && filtering {
                content.child(panel_state::empty(
                    IconName::Search,
                    Tone::Neutral,
                    "No matches",
                    Some("Try a different name or address.".into()),
                    cx,
                ))
            } else {
                let sections =
                    self.explorer_sections(context.address(), self.state.source_closed, cx);
                if !self.group_motion.is_empty() {
                    window.request_animation_frame();
                }
                content.child(sections)
            };
        } else {
            let address = context.address();
            let incoming = context.references.incoming_item(&context.program, address);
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
                let table = self.reference_table(window, cx);
                table.update(cx, |table, cx| table.show(context.clone(), address, cx));
                return content.child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .border_1()
                        .border_color(cx.theme().border)
                        .rounded(cx.theme().radius)
                        .overflow_hidden()
                        .child(table),
                );
            }
            content = content.child(self.details(&context, address, cx));
        }
        content
    }
}

fn section_title(label: &'static str, cx: &App) -> Div {
    div()
        .flex()
        .items_center()
        .gap_1()
        .min_h(px(22.))
        .mt_1()
        .pt_2()
        .border_t_1()
        .border_color(cx.theme().border)
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(cx.theme().muted_foreground)
        .child(div().flex_1().child(label))
}

/// The listing's colour for a syntax class, so details read like the listing.
fn syntax(name: &str, cx: &App) -> Hsla {
    cx.theme()
        .highlight_theme
        .style(name)
        .and_then(|style| style.color)
        .unwrap_or(cx.theme().foreground)
}

/// A label/value row; `value` is any element, usually monospace and coloured.
fn detail(label: &'static str, value: impl IntoElement, cx: &App) -> Div {
    div()
        .flex()
        .items_start()
        .gap_2()
        .min_h(px(20.))
        .child(
            div()
                .w(px(92.))
                .flex_shrink_0()
                // Sits on the first line of a taller value.
                .pt(px(2.))
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(label),
        )
        .child(div().flex_1().min_w_0().overflow_hidden().child(value))
}

fn mono(text: impl Into<SharedString>, color: Hsla) -> Div {
    div()
        .font_family("Noto Sans Mono")
        .text_color(color)
        .text_ellipsis()
        .child(text.into())
}

/// A type row's menu; `id` is the row's type identity.
fn types_menu(
    menu: PopupMenu,
    view: WeakEntity<CompanionPanel>,
    context: Option<kirin_application::context::ProgramContext>,
    id: u64,
    kind: &str,
) -> PopupMenu {
    let type_id = kirin_domain::types::TypeId(id as u32);
    let edit = view.clone();
    let mut menu = menu.item(PopupMenuItem::new(format!("Edit {kind}…")).on_click(
        move |_, _, cx| {
            let _ = edit.update(cx, |panel, cx| panel.manage_types(Some(id), cx));
        },
    ));
    if let Some(context) = context {
        let copy = context.program.clone();
        menu = menu
            .item(
                PopupMenuItem::new(format!("Copy {kind} as C"))
                    .on_click(move |_, _, cx| crate::types_ui::copy_as_c(&copy, type_id, cx)),
            )
            .separator()
            .item(
                PopupMenuItem::new(format!("Delete {kind}")).on_click(move |_, window, cx| {
                    crate::types_ui::delete(context.clone(), type_id, window, cx)
                }),
            );
    }
    menu
}
