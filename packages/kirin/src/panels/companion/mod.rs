//! Dock panel that lists the Inventory groups of a program and shows the Context details
//! of the selected symbol.

mod items;
mod layout;
mod rename;

use crate::panel_hub;
use crate::widgets::panel_state::{self, Tone};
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
use items::Items;
use kirin_app::inventory::Category;
use kirin_app::{context::BoundContext, navigation::Binding};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

/// Top-level Inventory groups in display order.
const GROUPS: [(Category, &str); 4] = [
    (Category::Symbols, "Symbols"),
    (Category::Annotations, "Annotations"),
    (Category::Types, "Types"),
    (Category::Regions, "Regions"),
];

/// Subgroups listed inside the Symbols group, in display order.
const SYMBOLS: [(Category, &str); 4] = [
    (Category::Imports, "Imports"),
    (Category::Exports, "Exports"),
    (Category::Code, "Code"),
    (Category::Data, "Data"),
];

/// Returns the icon and colour for a symbol row.
///
/// Colours come from the base palette of the theme, because its hues stay distinct in every
/// theme. Syntax colours often coincide, such as keyword and function.
fn symbol_icon(
    symbol: kirin_app::inventory::Symbol,
    cx: &App,
) -> (gpui_kit::assets::IconName, Hsla) {
    use gpui_kit::assets::IconName as I;
    use kirin_app::inventory::Symbol;
    let theme = cx.theme();

    match symbol {
        Symbol::Function => (I::SquareFunction, theme.blue),
        // A function named by a signature file is still a function, so it keeps the same blue.
        Symbol::Library => (I::SquareLibrary, theme.blue),
        Symbol::Data => (I::Variable, theme.cyan),
        Symbol::String => (I::Quote, theme.green),
        Symbol::Label => (I::Tag, theme.yellow),
    }
}

/// Row in the list of an Inventory group.
#[derive(Clone)]
enum Item {
    /// Index into `CompanionPanel::rows`.
    Entry(usize),

    /// Header of a subgroup within the Symbols list.
    Header {
        category: Category,
        title: &'static str,
        count: usize,
        closed: bool,
    },
}

/// Sticky header for the current subgroup of the Symbols list.
///
/// The header stays pinned to the top of the list until the next subgroup header pushes it up.
/// It is drawn as a list decoration so it uses the same scroll offset as the rows in every frame.
struct SubgroupSticky {
    items: std::rc::Rc<Items>,
    view: WeakEntity<CompanionPanel>,
}
impl UniformListDecoration for SubgroupSticky {
    fn compute(
        &self,
        _visible: std::ops::Range<usize>,
        bounds: Bounds<Pixels>,
        scroll_offset: Point<Pixels>,
        item_height: Pixels,
        _count: usize,
        _window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let height = f32::from(item_height);
        let scroll_top = -f32::from(scroll_offset.y);

        if scroll_top <= 0. || height <= 0. {
            return div().into_any_element();
        }
        let top = (scroll_top / height).floor() as usize;
        let Some((header, end)) = self
            .items
            .heading(top.min(self.items.len().saturating_sub(1)))
        else {
            return div().into_any_element();
        };
        let shift = self.items.shift(end);
        let y = scroll_top + (end as f32 * height - shift - scroll_top - height).min(0.);
        div()
            .child(
                div()
                    .absolute()
                    .top(px(y))
                    .left_0()
                    .w(bounds.size.width)
                    .h(item_height)
                    .bg(cx.theme().background)
                    // Clicks belong to the header; the wheel still scrolls.
                    .block_mouse_except_scroll()
                    .child(subgroup_row(
                        self.view.clone(),
                        &self.items.row(header),
                        true,
                        cx,
                    )),
            )
            .into_any_element()
    }
}

/// Returns the header row of a Symbols subgroup, which collapses or expands the subgroup.
///
/// If `sticky` is true, the row is the pinned copy drawn by `SubgroupSticky`.
fn subgroup_row(
    view: WeakEntity<CompanionPanel>,
    item: &Item,
    sticky: bool,
    cx: &App,
) -> AnyElement {
    let Item::Header {
        category,
        title,
        count,
        closed,
    } = *item
    else {
        return div().into_any_element();
    };
    let label = format!("{title} ({count})");
    let id = if sticky {
        "inventory-subgroup-sticky"
    } else {
        "inventory-subgroup"
    };
    let menu_view = view.clone();
    div()
        .id((id, category as usize))
        // Full width, so the whole header is its hit target.
        .w_full()
        .h(px(ROW_HEIGHT))
        .flex()
        .items_center()
        .pt(px(3.))
        .child(
            Button::new((id, category as usize))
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
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(cx.theme().foreground)
                        .child(label),
                )
                .on_click(move |_, _, cx| {
                    let _ = view.update(cx, |panel, cx| {
                        panel.toggle_group(category);

                        // The real header is scrolled away when the pinned copy is clicked,
                        // so scroll it back to the top where the user saw it.
                        if sticky {
                            panel.reveal_subgroup(category);
                        }
                        panel_hub::notify_session(cx);
                        cx.notify();
                    });
                }),
        )
        .context_menu(move |menu, _, _| {
            let view = menu_view.clone();
            menu.item(
                PopupMenuItem::new(if closed {
                    "Expand section"
                } else {
                    "Collapse section"
                })
                .on_click(move |_, _, cx| {
                    let _ = view.update(cx, |panel, cx| {
                        panel.toggle_group(category);
                        panel_hub::notify_session(cx);
                        cx.notify();
                    });
                }),
            )
        })
        .into_any_element()
}

/// Height of Inventory rows and group headers, in pixels.
const ROW_HEIGHT: f32 = 24.;

/// Space between top-level groups, in pixels.
const GROUP_GAP: f32 = 4.;

/// Indent of subgroup headers and rows relative to their parent group, in pixels.
const SUBGROUP_INDENT: f32 = 12.;

/// Role of a companion panel.
#[derive(Clone, Copy, PartialEq)]
pub enum Companion {
    Inventory,
    Context,
}

/// Panel listing an inventory or the context of the active program.
pub struct CompanionPanel {
    id: u64,
    role: Companion,
    state: BoundContext,
    focus: FocusHandle,
    query: Entity<InputState>,
    rows: Arc<Vec<kirin_app::inventory::Row>>,

    /// Indices of `rows` by group, computed once per rebuild.
    ///
    /// A large program lists hundreds of thousands of rows, too many to scan each frame.
    grouped: Arc<Grouped>,
    collapsed: BTreeSet<Category>,
    filtered_collapsed: BTreeSet<Category>,
    inventory_key: Option<(String, u64, Option<u64>, String)>,
    inventory_generation: u64,
    inventory_running: bool,
    inventory_published: Option<(String, String)>,
    loading: bool,
    references_tab: bool,

    /// References table, created when the References tab is first shown.
    reference_table: Option<Entity<crate::windows::references::ReferenceTable>>,
    group_scroll: BTreeMap<Category, UniformListScrollHandle>,

    /// Animation start time for each group that is opening (`true`) or closing (`false`).
    group_motion: BTreeMap<Category, (std::time::Instant, bool)>,

    /// Height shared by the groups in the most recent layout, in pixels.
    sections_height: std::rc::Rc<std::cell::Cell<f32>>,
    renaming: Option<rename::InlineRename>,
}
impl CompanionPanel {
    /// Returns the tab title for this role.
    pub fn tab_label(&self) -> &'static str {
        if self.role == Companion::Inventory {
            "Inventory"
        } else {
            "Context"
        }
    }

    /// Creates the panel for `role`.
    pub fn new(role: Companion, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&panel_hub::hub(cx), |_, _, cx| cx.notify())
            .detach();
        cx.on_release(|this, cx| panel_hub::activity(this.id, None, cx))
            .detach();
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Filter Inventory…"));
        cx.subscribe_in(&query, window, |this, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::PressEnter { .. })
                && !this.loading
                && this
                    .inventory_key
                    .as_ref()
                    .is_some_and(|(_, _, _, query)| query == this.query.read(cx).value().as_ref())
                && let Some((address, function)) =
                    this.grouped.first_navigation(this.active_collapsed())
            {
                this.navigate(address, function, cx);
            }
            cx.notify();
        })
        .detach();
        Self {
            id: kirin_app::identity::allocate(),
            query,
            rows: Arc::new(vec![]),
            grouped: Arc::default(),
            collapsed: BTreeSet::new(),
            filtered_collapsed: BTreeSet::new(),
            inventory_key: None,
            inventory_generation: 0,
            inventory_running: false,
            inventory_published: None,
            loading: false,
            references_tab: false,
            reference_table: None,
            group_scroll: BTreeMap::new(),
            group_motion: BTreeMap::new(),
            sections_height: Default::default(),
            renaming: None,
            role,
            state: BoundContext::default(),
            focus: cx.focus_handle(),
        }
    }

    /// Rebuilds a saved panel from its session state.
    pub fn restore(value: &serde_json::Value, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let role = if value["role"] == "inventory" {
            Companion::Inventory
        } else {
            Companion::Context
        };
        let mut panel = Self::new(role, window, cx);
        panel.id = kirin_app::identity::restore(value["id"].as_u64());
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
    }

    /// Opens the Memory regions window, editing the region at `edit` if given.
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
            context.selection = kirin_core::Selection::Object(context.program.location(address));
        }
        let Some(view) = hub.views.get(&context.source).cloned() else {
            return;
        };
        let source = view
            .upgrade()
            .and_then(|panel| panel.read(cx).source().cloned());
        crate::windows::memory::open(context, source, edit.is_some(), cx);
    }

    /// Opens the Types window, selecting the type `select` if given.
    fn manage_types(&self, select: Option<u64>, cx: &mut Context<Self>) {
        if let Some(context) = &self.state.retained {
            let select = select
                .and_then(|id| u32::try_from(id).ok())
                .map(kirin_core::types::TypeId);
            crate::windows::types::open(context.clone(), select, cx);
        }
    }

    //
    // MARK: Inventory
    //
    fn inventory_sections(
        &mut self,
        selected: u64,
        source_closed: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        self.group_motion
            .retain(|_, (start, _)| start.elapsed() < GROUP_MOTION);
        // Heights come from the last measured size. The first frame estimates from the window.
        let measured = self.sections_height.get();
        let available = if measured > 0. {
            measured
        } else {
            f32::from(window.viewport_size().height) - 120.
        };

        // Symbols is a single list of subgroup headers, each followed by its entries unless it
        // is collapsed. Its rows share one height. While a subgroup opens or closes, it shows
        // at most a screenful of its first rows with the last row partly hidden, and every
        // row after it is drawn higher by the hidden amount.
        let reach = (available / ROW_HEIGHT).ceil().max(0.) as usize + 1;
        let mut symbol_items = Items::new(self.grouped.clone());
        let mut shift = 0.;

        for &(category, title) in &SYMBOLS {
            let entries = self.group_entries(category);
            let (closed, openness) = self.group_state(category);
            let (shown, hidden) = match openness {
                Some(open) => {
                    let rows = open * entries.len().min(reach) as f32;
                    let whole = rows.ceil();
                    (whole as usize, (whole - rows) * ROW_HEIGHT)
                }
                None if closed => (0, 0.),
                None => (entries.len(), 0.),
            };
            symbol_items.push(
                category,
                Some(Item::Header {
                    category,
                    title,
                    count: entries.len(),
                    closed,
                }),
                shown.min(entries.len()),
                shift,
            );
            shift += hidden;
        }
        let symbol_hidden = shift;

        symbol_items.finish(shift);
        let symbol_count = symbol_items.len();
        let mut symbol_items = Some(symbol_items);
        let mut items = |this: &Self, category: Category| {
            if category == Category::Symbols {
                symbol_items.take().expect("symbols group occurs once")
            } else {
                let mut items = Items::new(this.grouped.clone());
                items.push(category, None, this.group_entries(category).len(), 0.);
                items
            }
        };
        let nodes: Vec<layout::Node> = GROUPS
            .iter()
            .map(|&(category, _)| {
                let (closed, openness) = self.group_state(category);
                let hidden = if category == Category::Symbols {
                    symbol_hidden
                } else {
                    0.
                };
                layout::Node {
                    demand: if category == Category::Symbols {
                        symbol_count
                    } else {
                        self.group_entries(category).len()
                    } as f32
                        * ROW_HEIGHT
                        - hidden,
                    open: !closed,
                    // `openness` measures how open the group is. `progress` measures movement
                    // toward its target state.
                    progress: openness.map(|open| if closed { 1. - open } else { open }),
                }
            })
            .collect();
        let placed = layout::layout(
            &nodes,
            available,
            &layout::Metrics {
                header: ROW_HEIGHT,
                gap: GROUP_GAP,
            },
        );
        let cell = self.sections_height.clone();
        let view = cx.entity().downgrade();
        let mut sections = div()
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(GROUP_GAP))
            .overflow_hidden()
            // Measures the space the groups share and lays out again if it changed.
            .child(
                canvas(
                    move |bounds, _, cx| {
                        let height = f32::from(bounds.size.height);

                        if (cell.get() - height).abs() > 0.5 {
                            cell.set(height);
                            let _ = view.update(cx, |_, cx| cx.notify());
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            );
        for (index, (((category, title), node), place)) in
            GROUPS.into_iter().zip(&nodes).zip(placed).enumerate()
        {
            let items = items(self, category);
            sections = sections.child(self.group(
                category,
                title,
                items,
                node,
                &place,
                index,
                selected,
                source_closed,
                cx,
            ));
        }
        sections
    }

    /// Scrolls the Symbols list so the header of `category` is at its top.
    fn reveal_subgroup(&mut self, category: Category) {
        let mut position = 0;

        for &(child, _) in &SYMBOLS {
            if child == category {
                break;
            }
            position += 1;
            if !self.active_collapsed().contains(&child) {
                position += self.group_entries(child).len();
            }
        }
        self.group_scroll
            .entry(Category::Symbols)
            .or_default()
            .scroll_to_item(position, ScrollStrategy::Top);
    }

    fn group_entries(&self, category: Category) -> &[usize] {
        self.grouped
            .entries
            .get(&category)
            .map_or(&[], Vec::as_slice)
    }

    /// Returns whether `category` is collapsed, and its openness while it animates.
    ///
    /// Openness runs from 0 (closed) to 1 (open). It is `None` when the group is not animating.
    fn group_state(&self, category: Category) -> (bool, Option<f32>) {
        let closed = self.active_collapsed().contains(&category);
        let openness = self.group_motion.get(&category).map(|(start, opening)| {
            let t = start.elapsed().as_secs_f32() / GROUP_MOTION.as_secs_f32();
            let eased = ease_in_out(t.min(1.));
            if *opening { eased } else { 1. - eased }
        });
        (closed, openness)
    }

    /// Renders a group header and its list, if any, at the heights given by `place`.
    ///
    /// Content beyond the group height is clipped.
    #[allow(clippy::too_many_arguments)]
    fn group(
        &mut self,
        category: Category,
        title: &str,
        items: Items,
        node: &layout::Node,
        place: &layout::Placed,
        section_index: usize,
        selected: u64,
        source_closed: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let count = items.len();

        // The Symbols list mixes subgroup headers with entries, and collapsed subgroups hide
        // their entries. An import stub or an export also appears as a function or data, so
        // the Symbols total counts each address once.
        let total = if category == Category::Symbols {
            self.grouped.symbols
        } else {
            count
        };
        let header = self.group_header(category, title, total, section_index, source_closed, cx);
        let section = div()
            .h(px(place.height))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(header);
        if count == 0 || place.list <= 0. {
            return section;
        }

        // The gutter is decided from the layout rather than measured, so it cannot flip while
        // the group animates.
        let gutter = place.list + 0.5 < node.demand;
        section.child(self.group_list(
            items,
            category,
            section_index,
            place.list,
            gutter,
            selected,
            source_closed,
            cx,
        ))
    }
    #[allow(clippy::too_many_arguments)]
    fn group_header(
        &self,
        category: Category,
        title: &str,
        count: usize,
        section_index: usize,
        source_closed: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let (closed, _) = self.group_state(category);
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
                Button::new("manage-inventory-memory")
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
                Button::new("manage-inventory-types")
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
        div()
            .id(("inventory-group-menu", section_index))
            .child(header)
            .context_menu(move |mut menu, _, _| {
                if category == Category::Types {
                    for (kind, label) in crate::windows::types::NewKind::ALL {
                        let view = group_view.clone();
                        menu = menu.item(
                            PopupMenuItem::new(format!("New {}", label.to_lowercase()))
                                .disabled(source_closed)
                                .on_click(move |_, _, cx| {
                                    let _ = view.update(cx, |panel, cx| {
                                        if let Some(context) = panel.state.retained.clone() {
                                            crate::windows::types::create(context, kind, cx);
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
                                    let _ =
                                        view.update(cx, |panel, cx| panel.manage_types(None, cx));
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
                                    let _ =
                                        view.update(cx, |panel, cx| panel.manage_memory(None, cx));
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
                                for group in
                                    GROUPS.iter().chain(SYMBOLS.iter()).map(|(group, _)| *group)
                                {
                                    if panel.active_collapsed().contains(&group) != (action == 2) {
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
            })
    }
    #[allow(clippy::too_many_arguments)]
    fn group_list(
        &mut self,
        items: Items,
        category: Category,
        section_index: usize,
        height: f32,
        gutter: bool,
        selected: u64,
        source_closed: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let count = items.len();
        let items = std::rc::Rc::new(items);

        let rows = self.rows.clone();
        let menu_context = self.state.retained.clone();
        let weak = cx.entity().downgrade();
        let renaming = self
            .renaming
            .as_ref()
            .filter(|r| {
                r.category == category
                    || (category == Category::Symbols
                        && SYMBOLS.iter().any(|(child, _)| *child == r.category))
            })
            .map(|r| (r.category, r.address, r.input.clone(), r.busy));
        let sticky = (category == Category::Symbols).then(|| SubgroupSticky {
            items: items.clone(),
            view: cx.entity().downgrade(),
        });
        let scroll = self.group_scroll.entry(category).or_default();
        div()
            .h(px(height))
            .flex_shrink_0()
            .flex()
            .flex_col()

            // The subgroups of Symbols are indented as a block.
            .when(category == Category::Symbols, |list| list.pl(px(SUBGROUP_INDENT)))
            .child(div().id(("inventory-scroll", section_index)).relative().flex_1().min_h_0().when(gutter, |list| list.pr_3()).overflow_hidden().child(
                uniform_list(("inventory-section", section_index), count, move |range, _, cx| {
                    let end = range.end;
                    let render = |position: usize, cx: &mut App| -> AnyElement {
                        let index = match &items.row(position) {
                            Item::Entry(index) => *index,
                            header => return subgroup_row(weak.clone(), header, false, cx),
                        };
                        let row = &rows[index];
                        let address = row.address.expect("section entries have addresses");
                        let function = row.function;
                        let weak = weak.clone();

                        if let Some((_, _, input, busy)) = renaming
                            .as_ref()
                            .filter(|(kind, editing, ..)| *kind == row.category && *editing == address)
                        {
                            let weak = weak.clone();

                            // Mirrors the box of the row button (small ghost: 24px, px_2, inner
                            // pl_1, `sidebar_row`) so only the caret shows that a row is editing.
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
                                    // Pressing another row, a gap or another panel does not
                                    // always move keyboard focus, so relying on blur alone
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

                                            // The text element of the input paints glyphs
                                            // 1px below the row label at the same box and
                                            // line height, as measured in screenshots.
                                            .mt(px(-1.))
                                            .font_family(cx.theme().mono_font_family.clone())
                                            .disabled(*busy),
                                    )
                                    .child(div().flex_shrink_0().font_family(cx.theme().mono_font_family.clone()).text_xs()
                                        .text_color(cx.theme().muted_foreground).child(format!("{address:x}"))))
                                .into_any_element();
                        }
                        let renamable = !source_closed
                            && matches!(row.category, Category::Code | Category::Data);
                        let category = row.category;
                        let rename_view = weak.clone();
                        let button = Button::new(("inventory", index))
                            .accessibility_label(format!("Go to {} at 0x{address:x}{}", row.label,
                                if row.contains(selected) { ", contains current selection" } else { "" }))
                            .small().ghost().selected(row.contains(selected))
                            .when(row.contains(selected) && !source_closed, |button| button.bg(cx.theme().selection))
                            .disabled(source_closed).w_full()
                            .child({
                                // Type rows read like the Types window: kind, name, size.
                                let (kind, trailing) = match row.detail.split_once(" · ") {
                                    Some((kind, size)) if row.category == Category::Types => {
                                        (Some(SharedString::from(kind.to_owned())), size.to_owned())
                                    }

                                    // Imports name their library instead of an address.
                                    _ if row.aside.is_some() => (None, row.aside.clone().unwrap_or_default()),
                                    _ => (None, format!("{address:x}")),
                                };
                                crate::widgets::sidebar_row::content(
                                    row.symbol.map(|symbol| symbol_icon(symbol, cx)),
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
                            .context_menu(move |menu, window, cx| {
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
                                    }) as crate::widgets::location_menu::InlineRename
                                });
                                let edit_region = (category == Category::Regions).then(|| {
                                    let view = rename_view.clone();
                                    std::rc::Rc::new(move |_: &mut Window, cx: &mut App| {
                                        let _ = view.update(cx, |this, cx| this.manage_memory(Some(address), cx));
                                    }) as crate::widgets::location_menu::InlineRename
                                });

                                if let Some(context) = &menu_context {
                                    crate::widgets::location_menu::build(
                                        context.clone(),
                                        crate::widgets::location_menu::Entry { address, whole_function: function, rename, edit_region },
                                        menu,
                                        window,
                                        cx,
                                    )
                                } else { menu }
                            }).into_any_element()
                    };
                    range.map(|position| {
                        let shift = |position: usize| items.shift(position);

                        if shift(position) <= 0. {
                            return render(position, cx);
                        }

                        // The row is drawn above its slot, over the partly shown row
                        // before it.
                        let background = cx.theme().background;
                        let row = |top: f32, element: AnyElement| {
                            div().absolute().top(px(top)).left_0().w_full().h(px(ROW_HEIGHT)).bg(background).child(element)
                        };
                        let mut slot = div().relative().w_full().h(px(ROW_HEIGHT))
                            .child(row(-shift(position), render(position, cx)));
                        // The list draws only rows whose slots start inside it, so the
                        // last slot also draws the next row into the space left by the shift.
                        if position + 1 == end && end < count {
                            let next = render(end, cx);
                            slot = slot.child(row(ROW_HEIGHT - shift(end), next));
                        }
                        slot.into_any_element()
                    }).collect::<Vec<_>>()
                }).track_scroll(scroll).size_full()
                .when_some(sticky, |list, sticky| list.with_decoration(sticky))
            ).vertical_scrollbar(scroll))
    }

    //
    // MARK: Context details
    //
    /// Renders the Details tab for `address`.
    ///
    /// The tab shows the selected location, then what is at that address, then annotations,
    /// then program-wide facts.
    fn details(
        &self,
        context: &kirin_app::context::ProgramContext,
        address: u64,
        cx: &mut Context<Self>,
    ) -> Div {
        use kirin_app::knowledge::Property;
        let program = &context.program;
        let knowledge = crate::project::knowledge::snapshot(&program.image, cx);
        let number = syntax("number", cx);
        let function_color = syntax("function", cx);
        let muted = cx.theme().muted_foreground;
        let mut details = div().flex().flex_col().gap_1();

        // Location
        let selection = match &context.selection {
            kirin_core::Selection::Range { start, length } => Some(format!(
                "0x{:x}..0x{:x}, {length} bytes",
                start.virtual_address,
                start.virtual_address.saturating_add(*length)
            )),
            kirin_core::Selection::Ranges { ranges, .. } => Some(format!(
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
                .context_menu(move |menu, window, cx| {
                    crate::widgets::location_menu::build(
                        menu_context.clone(),
                        crate::widgets::location_menu::Entry::at(address),
                        menu,
                        window,
                        cx,
                    )
                })
                .flex()
                .flex_col()
                .pb_1()
                .child(
                    div()
                        .font_family(cx.theme().mono_font_family.clone())
                        .text_base()
                        .text_color(number)
                        .child(format!("0x{address:x}")),
                )
                .when_some(selection, |block, selection| {
                    block.child(
                        div()
                            .font_family(cx.theme().mono_font_family.clone())
                            .text_xs()
                            .text_color(muted)
                            .child(selection),
                    )
                }),
        );

        if let Some(function) = program.function_at(address) {
            let name = kirin_app::symbols::name(program, knowledge.as_deref(), function.start)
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
                            .child(mono(name, function_color, cx))
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.navigate(start, true, cx)),
                            ),
                    )
                    .when(offset != 0, |row| {
                        row.child(mono(format!("+0x{offset:x}"), number, cx))
                    }),
                cx,
            ));
        }

        // Linkage covers an import stub or slot, or an export. It is looked up at the start of
        // the enclosing function first, then at the address itself.
        let link = program
            .function_at(address)
            .and_then(|function| kirin_app::linkage::at(program, function.start))
            .or_else(|| kirin_app::linkage::at(program, address));
        if let Some(link) = link {
            use kirin_app::inventory::Symbol;
            let (icon, color) = symbol_icon(
                // Uses the icon that the Inventory shows for imports and exports.
                if program.function_at(address).is_some() {
                    Symbol::Function
                } else {
                    Symbol::Data
                },
                cx,
            );
            let mut text = link.describe();

            if let Some(first) = text.get_mut(..1) {
                first.make_ascii_uppercase();
            }
            details = details.child(detail(
                "Linkage",
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .min_w_0()
                    .child(
                        gpui_kit::component::Icon::new(icon)
                            .xsmall()
                            .flex_shrink_0()
                            .text_color(color),
                    )
                    .child(div().min_w_0().text_ellipsis().child(text)),
                cx,
            ));
        }

        // Names the signature file that identified the function, if any.
        if let Some(matched) = program
            .function_at(address)
            .and_then(|function| program.library_functions.get(&function.start))
        {
            let source = matched.source();
            let text = match &matched.library {
                Some(library) => format!("{library} · {source}"),
                None if matched.file.is_some() => {
                    format!("{source} ({})", matched.by.label())
                }
                None => source,
            };
            let path = matched
                .file
                .as_ref()
                .map(|file| SharedString::from(file.display().to_string()));
            let (icon, color) = symbol_icon(kirin_app::inventory::Symbol::Library, cx);
            details = details.child(detail(
                "Library",
                div()
                    .id("context-library")
                    .flex()
                    .items_center()
                    .gap_1()
                    .min_w_0()
                    .child(
                        gpui_kit::component::Icon::new(icon)
                            .xsmall()
                            .flex_shrink_0()
                            .text_color(color),
                    )
                    .child(div().min_w_0().text_ellipsis().child(text))
                    .when_some(path, |this, path| {
                        this.tooltip(move |window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(path.clone())
                                .build(window, cx)
                        })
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
                    .child(mono(region.name.clone(), cx.theme().foreground, cx))
                    .child(mono(
                        format!(
                            "{}{}{}",
                            if region.readable { "r" } else { "-" },
                            if region.writable { "w" } else { "-" },
                            if region.executable { "x" } else { "-" }
                        ),
                        muted,
                        cx,
                    )),
                None => mono("Unmapped", muted, cx),
            },
            cx,
        ));

        // Shows the decoded instruction or defined data at the address.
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
            let operands = kirin_app::symbols::operands(
                program,
                knowledge.as_deref(),
                instruction.address,
                &instruction.operands,
                instruction.target,
            );
            details = details
                .child(section_title("Instruction", cx))
                .child(
                    div()
                        .font_family(cx.theme().mono_font_family.clone())
                        .text_ellipsis()
                        .child(crate::widgets::assembly_style::render(
                            kirin_app::program_view::assembly::instruction(
                                &program.architecture,
                                &instruction.mnemonic,
                                &operands,
                                false,
                            ),
                            cx,
                        )),
                )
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
                        cx,
                    ),
                    cx,
                ))
                .when(instruction.address != address, |details| {
                    details.child(detail(
                        "Starts at",
                        mono(format!("0x{:x}", instruction.address), number, cx),
                        cx,
                    ))
                });
            if let Some(target) = instruction.target {
                let name = kirin_app::symbols::name(program, knowledge.as_deref(), target)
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
                        .child(mono(format!("0x{target:x}"), number, cx))
                        .when_some(name, |row, name| row.child(mono(name, function_color, cx)))
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.navigate(target, false, cx)),
                        ),
                    cx,
                ));
            }
        } else if let Some(data) = data {
            let value_color = if matches!(data.kind, kirin_core::data::DataType::String(_)) {
                syntax("string", cx)
            } else {
                number
            };
            let name = kirin_app::symbols::name(program, knowledge.as_deref(), data.address)
                .unwrap_or(&data.label)
                .to_owned();
            details = details
                .child(section_title("Data", cx))
                .child(detail("Name", mono(name, syntax("variable", cx), cx), cx))
                .child(detail(
                    "Type",
                    mono(
                        data.kind.description(&program.types),
                        syntax("type", cx),
                        cx,
                    ),
                    cx,
                ))
                .child(detail(
                    "Value",
                    div()
                        .font_family(cx.theme().mono_font_family.clone())
                        .text_color(value_color)
                        .line_clamp(3)
                        .child(data.display.clone()),
                    cx,
                ))
                .child(detail(
                    "Size",
                    mono(format!("{} bytes", data.bytes.len()), muted, cx),
                    cx,
                ));
        }

        // Annotations are edited from buttons in the section header.
        let editable = crate::project::knowledge::ready(&program.image, cx);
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
                    crate::widgets::form_popover::anchor_at_mouse(window, cx);
                    crate::project::knowledge::open_editor(context.clone(), property, window, cx)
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
            details = details.child(detail("Name", mono(name, function_color, cx), cx));
        }
        if let Some(comment) = comment {
            details = details.child(detail(
                "Comment",
                div()
                    .id(("annotation-comment", address))
                    .max_h(px(240.))
                    .pr_2()
                    .font_family(cx.theme().mono_font_family.clone())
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
            details = details.child(crate::widgets::alerts::strip(
                crate::widgets::alerts::Tone::Error,
                None,
                error,
                crate::widgets::alerts::Density::Compact,
                cx,
            ));
        }

        // Program-wide facts come last because they do not change with the selection.
        details
            .child(section_title("Program", cx))
            .child(detail(
                "Image",
                div().text_ellipsis().child(program.name.clone()),
                cx,
            ))
            .child(detail(
                "Architecture",
                mono(program.architecture.clone(), cx.theme().foreground, cx),
                cx,
            ))
            .child(detail(
                "Address space",
                mono(program.address_space.clone(), cx.theme().foreground, cx),
                cx,
            ))
    }

    fn reference_table(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<crate::windows::references::ReferenceTable> {
        if let Some(table) = &self.reference_table {
            return table.clone();
        }
        let table =
            cx.new(|cx| crate::windows::references::ReferenceTable::new(false, true, window, cx));
        cx.subscribe(
            &table,
            |this,
             _,
             crate::windows::references::Activate(address): &crate::windows::references::Activate,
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

//
// MARK: Panel traits
//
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
            serde_json::json!({"version":1,"id":self.id,"role": if self.role == Companion::Inventory { "inventory" } else { "context" }, "binding":self.state.binding,"query":self.query.read(cx).value().to_string(),"collapsed_groups":self.collapsed,"context_tab":if self.references_tab { "references" } else { "details" }}),
        );
        state
    }
}
impl CompanionPanel {
    pub(crate) fn role(&self) -> Companion {
        self.role
    }
}
impl Panel for CompanionPanel {
    fn title_suffix(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        crate::workspace::tabs::take_search(cx.entity_id(), cx)
    }

    fn dropdown_menu(
        &mut self,
        menu: PopupMenu,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> PopupMenu {
        let menu =
            crate::panels::source_menu::source_menu(menu, &self.state, cx, |this, mode, cx| {
                mode.apply(&mut this.state);
                cx.emit(PanelEvent::LayoutChanged);
                panel_hub::hub(cx).update(cx, |_, cx| cx.notify());
                cx.notify();
            });
        crate::workspace::detached::menu_item(menu.separator(), cx.entity_id(), window)
    }

    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let role = if self.role == Companion::Inventory {
            "Inventory"
        } else {
            "Context"
        };
        crate::workspace::dock_skin::tab_title(
            cx.entity_id(),
            crate::workspace::dock_skin::panel_title(role, "", cx).child(
                crate::panels::source_menu::binding_toggle(
                    &self.state,
                    true,
                    cx,
                    |this, mode, cx| {
                        mode.apply(&mut this.state);
                        panel_hub::notify_session(cx);
                        cx.notify();
                    },
                ),
            ),
            None,
            false,
            cx,
        )
    }
}
const GROUP_MOTION: std::time::Duration = std::time::Duration::from_millis(160);

//
// MARK: Render
//
impl Render for CompanionPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let hub = panel_hub::hub(cx);
        let hub = hub.read(cx);
        self.state.refresh(
            &hub.sources,
            &hub.contexts,
            crate::workspace::workspaces::id(window),
        );

        // The references table scrolls itself, while the details view scrolls as a page.
        let table_tab = self.role == Companion::Context && self.references_tab;
        let mut content = div()
            .id("companion")
            .track_focus(&self.focus)
            // A click focuses this panel so Ctrl+W and the tab keys act on it. A child that
            // already holds focus, such as the filter, keeps it.
            .on_any_mouse_down(cx.listener(|this, _, window, cx| {
                if !this.focus.contains_focused(window, cx) {
                    window.focus(&this.focus, cx);
                }
            }))
            .size_full()
            .min_h_0()
            .when(self.role == Companion::Context && !table_tab, |body| {
                body.overflow_y_scroll()
            })
            .when(self.role == Companion::Inventory, |panel| panel.p_1())
            .when(self.role != Companion::Inventory, |panel| panel.p_3())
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
        if self.role == Companion::Inventory {
            let query = self.query.read(cx).value().to_string();
            let filtering = !query.trim().is_empty();
            let knowledge = crate::project::knowledge::snapshot(&context.program.image, cx);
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
                self.loading = true;
                panel_hub::activity(self.id, Some("Updating Inventory…".into()), cx);
            }
            if self.loading && !self.inventory_running {
                self.inventory_running = true;
                let generation = self.inventory_generation;
                let published = (context.program.image.clone(), query.clone());
                let program = context.program.clone();
                let work = cx.background_executor().spawn(async move {
                    let rows = kirin_app::inventory::rows_with_knowledge(
                        &program,
                        knowledge.as_deref(),
                        &query,
                    );
                    let grouped = Arc::new(Grouped::new(&rows));
                    let rows = Arc::new(rows);

                    // Results that turn out stale, and panels that close, must also release
                    // large inventories on the retirement worker.
                    crate::retire::retire([rows.clone() as _, grouped.clone() as _]);
                    (rows, grouped)
                });
                cx.spawn(async move |this, cx| {
                    let (rows, grouped) = work.await;
                    let _ = this.update(cx, |this, cx| {
                        this.inventory_running = false;

                        if generation != this.inventory_generation {
                            cx.notify();
                            return;
                        }

                        // The replaced rows may number hundreds of thousands, so they are
                        // freed off the GUI thread.
                        let replaced: [Arc<dyn std::any::Any + Send + Sync>; 2] = [
                            std::mem::replace(&mut this.grouped, grouped) as _,
                            std::mem::replace(&mut this.rows, rows) as _,
                        ];
                        crate::retire::retire(replaced);
                        this.loading = false;
                        panel_hub::activity(this.id, None, cx);

                        if this.inventory_published.as_ref() != Some(&published) {
                            for scroll in this.group_scroll.values() {
                                scroll.scroll_to_item(0, ScrollStrategy::Top);
                            }
                        }
                        this.inventory_published = Some(published);
                        cx.notify();
                    });
                })
                .detach();
            }

            // Insets the filter 2px from the panel edges. The rows below keep their own inset.
            content =
                content.child(div().px(px(2.)).child(
                    Input::new(&self.query).small().prefix(
                        Icon::new(IconName::Search).text_color(cx.theme().muted_foreground),
                    ),
                ));
            let indexed = !self.grouped.entries.is_empty();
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
                let sections = self.inventory_sections(
                    context.address(),
                    self.state.source_closed,
                    window,
                    cx,
                );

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

//
// MARK: Detail helpers
//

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

/// Returns the listing colour for a syntax class, so details read like the listing.
fn syntax(name: &str, cx: &App) -> Hsla {
    cx.theme()
        .highlight_theme
        .style(name)
        .and_then(|style| style.color)
        .unwrap_or(cx.theme().foreground)
}

/// Returns a row with a label and a value.
///
/// `value` is any element, usually monospace and coloured.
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
                // Aligns the label with the first line of a taller value.
                .pt(px(2.))
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(label),
        )
        .child(div().flex_1().min_w_0().overflow_hidden().child(value))
}

fn mono(text: impl Into<SharedString>, color: Hsla, cx: &App) -> Div {
    div()
        .font_family(cx.theme().mono_font_family.clone())
        .text_color(color)
        .text_ellipsis()
        .child(text.into())
}

/// Builds the context menu for a type row.
///
/// `id` is the type identity of the row.
fn types_menu(
    menu: PopupMenu,
    view: WeakEntity<CompanionPanel>,
    context: Option<kirin_app::context::ProgramContext>,
    id: u64,
    kind: &str,
) -> PopupMenu {
    let type_id = kirin_core::types::TypeId(id as u32);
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
                    .on_click(move |_, _, cx| crate::windows::types::copy_as_c(&copy, type_id, cx)),
            )
            .separator()
            .item(
                PopupMenuItem::new(format!("Delete {kind}"))
                    .danger()
                    .on_click(move |_, window, cx| {
                        crate::windows::types::delete(context.clone(), type_id, window, cx)
                    }),
            );
    }
    menu
}

//
// MARK: Grouping
//
/// Inventory row indices by group, with the number of distinct symbol addresses.
#[derive(Default)]
struct Grouped {
    entries: std::collections::BTreeMap<Category, Vec<usize>>,
    symbols: usize,

    /// First entry of each group except Types, as (category, row index, address, is function).
    first: Vec<(Category, usize, u64, bool)>,
}
impl Grouped {
    fn new(rows: &[kirin_app::inventory::Row]) -> Self {
        let mut entries = std::collections::BTreeMap::<Category, Vec<usize>>::new();

        for (index, row) in rows.iter().enumerate() {
            if row.address.is_some() {
                entries.entry(row.category).or_default().push(index);
            }
        }
        let symbols = SYMBOLS
            .iter()
            .flat_map(|(category, _)| entries.get(category).into_iter().flatten())
            .filter_map(|&index| rows[index].address)
            .collect::<std::collections::BTreeSet<_>>()
            .len();
        let mut first: Vec<_> = entries
            .iter()
            .filter(|(category, _)| **category != Category::Types)
            .filter_map(|(&category, indices)| {
                let index = *indices.first()?;
                Some((category, index, rows[index].address?, false))
            })
            .collect();
        let mut functions: BTreeMap<_, _> = first
            .iter()
            .map(|(_, _, address, _)| (*address, false))
            .collect();
        for row in rows.iter().filter(|row| row.function) {
            if let Some(found) = row.address.and_then(|address| functions.get_mut(&address)) {
                *found = true;
            }
        }
        for (_, _, address, function) in &mut first {
            *function = functions[address];
        }
        Self {
            entries,
            symbols,
            first,
        }
    }

    /// Returns the address of the first entry in a visible group, and whether it is a function.
    ///
    /// Collapsing Symbols also hides its subgroups.
    fn first_navigation(&self, collapsed: &BTreeSet<Category>) -> Option<(u64, bool)> {
        self.first
            .iter()
            .filter(|(category, _, _, _)| {
                !collapsed.contains(category)
                    && !(collapsed.contains(&Category::Symbols)
                        && SYMBOLS.iter().any(|(child, _)| child == category))
            })
            .min_by_key(|(_, index, _, _)| *index)
            .map(|(_, _, address, function)| (*address, *function))
    }
}
