//! Shows a searchable list in a popover, similar to the tab search of a browser.
//!
//! A search field sits over rows with a name and an optional detail line.
//!
//! - Typing filters by both the name and the detail.
//! - Arrow keys and Enter pick a row, and Escape closes the popover.
//! - The current row is checked.
//! - A row may offer a close button that shows on hover.
//!
//! The tab search in the tab bar and the file picker in the status bar use it.

use gpui_kit::{
    component::{
        ActiveTheme, Icon, IconName, IndexPath, Sizable,
        button::{Button, ButtonVariants},
        command::{Command, CommandItem, CommandState},
        popover::Popover,
    },
    prelude::FluentBuilder,
    *,
};
use std::rc::Rc;

type Handler = Rc<dyn Fn(&mut Window, &mut App)>;

/// Row of the search list.
#[derive(Clone)]
pub struct Entry {
    /// Identifier that is stable within the list, used as the element ID of the close button.
    pub key: u64,
    pub label: SharedString,
    pub detail: Option<SharedString>,
    pub checked: bool,
    pub pick: Handler,

    /// Action of the close button shown on hover.
    ///
    /// The popover closes before the action runs.
    pub close: Option<Handler>,
}

impl Entry {
    /// Creates an entry for `key` with its label and pick handler.
    pub fn new(
        key: u64,
        label: impl Into<SharedString>,
        pick: impl Fn(&mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            key,
            label: label.into(),
            detail: None,
            checked: false,
            pick: Rc::new(pick),
            close: None,
        }
    }

    /// Sets the secondary text shown beside the label.
    pub fn detail(mut self, detail: Option<SharedString>) -> Self {
        self.detail = detail;
        self
    }

    /// Marks the entry as the current choice.
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    /// Sets the callback that runs after the entry is picked and the popover closes.
    pub fn close(mut self, close: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.close = Some(Rc::new(close));
        self
    }
}

/// Texts and placement of the popover.
pub struct Options {
    pub id: ElementId,
    pub anchor: Anchor,
    pub placeholder: &'static str,
    pub empty: &'static str,

    /// Tooltip and accessibility label that describe what the close button of a row does.
    pub close_label: &'static str,
}

/// Renders `trigger` as a button that opens the search over `entries`.
pub fn render(
    options: Options,
    trigger: Button,
    entries: Vec<Entry>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let state = window.use_keyed_state(options.id.clone(), cx, |window, cx| {
        cx.new(|cx| CommandState::new(window, cx))
    });
    let state = state.read(cx).clone();
    let opened = state.clone();
    let Options {
        id,
        anchor,
        placeholder,
        empty,
        close_label,
    } = options;
    Popover::new(id)
        .anchor(anchor)
        .appearance(false)
        .on_open_change(move |open, window, cx| {
            if *open {
                // Each opening starts an empty search with the field focused.
                opened.update(cx, |state, cx| {
                    state.set_query("", window, cx);
                    state.focus(window, cx);
                });
            }
        })
        .trigger(trigger)
        .content(move |_, window, cx| {
            let popover = cx.entity().downgrade();
            let dismiss: Handler = Rc::new(move |window: &mut Window, cx: &mut App| {
                let _ = popover.update(cx, |popover, cx| popover.dismiss(window, cx));
            });
            let width = (f32::from(window.viewport_size().width) - 24.).clamp(240., 380.);
            let tallest = (f32::from(window.viewport_size().height) * 0.6).clamp(120., 360.);
            let items = entries.iter().map(|entry| {
                let mut item = CommandItem::new().label(entry.label.clone());

                if let Some(detail) = &entry.detail {
                    item = item.keywords([detail.clone()]);
                }
                let (entry, dismiss) = (entry.clone(), dismiss.clone());
                item.child(move |_, cx| render_row(&entry, &dismiss, close_label, cx))
            });
            let picked = entries.clone();
            let dismiss_on_pick = dismiss.clone();
            div()
                .w(px(width))
                .bg(cx.theme().popover)
                .border_1()
                .border_color(cx.theme().border)
                .rounded(cx.theme().radius_lg)
                .shadow_lg()
                .overflow_hidden()
                .child(
                    Command::new(&state)
                        .items(items)
                        .placeholder(placeholder)
                        .highlight_matches(true)
                        .bordered(false)
                        .max_h(px(tallest))
                        .empty(move |_, _, cx| {
                            div()
                                .p_3()
                                .text_sm()
                                .text_color(cx.theme().muted_foreground)
                                .child(empty)
                        })
                        .on_confirm(move |index: IndexPath, window, cx| {
                            if let Some(entry) = picked.get(index.row) {
                                dismiss_on_pick(window, cx);
                                (entry.pick)(window, cx);
                            }
                        })
                        .on_cancel(move |window, cx| dismiss(window, cx)),
                )
        })
        .into_any_element()
}

fn render_row(entry: &Entry, dismiss: &Handler, close_label: &'static str, cx: &App) -> AnyElement {
    let group: SharedString = format!("search-popover-row-{}", entry.key).into();
    div()
        .group(group.clone())
        .w_full()
        .flex()
        .items_center()
        .gap_2()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_sm()
                        .text_ellipsis()
                        .when(entry.checked, |label| label.font_weight(FontWeight::MEDIUM))
                        .child(entry.label.clone()),
                )
                .when_some(entry.detail.clone(), |column, detail| {
                    column.child(
                        div()
                            .text_xs()
                            .text_ellipsis()
                            .text_color(cx.theme().muted_foreground)
                            .child(detail),
                    )
                }),
        )
        .when(entry.checked, |line| {
            line.child(
                Icon::new(IconName::Check)
                    .size_3p5()
                    .text_color(cx.theme().muted_foreground),
            )
        })
        .when_some(entry.close.clone(), |line, close| {
            let dismiss = dismiss.clone();
            line.child(
                div()
                    .invisible()
                    .group_hover(group, |button| button.visible())
                    .child(
                        Button::new(("search-popover-close", entry.key))
                            .xsmall()
                            .ghost()
                            .icon(IconName::Close)
                            .tab_stop(false)
                            .accessibility_label(close_label)
                            .tooltip(close_label)
                            .on_click(move |_, window, cx| {
                                cx.stop_propagation();

                                // Closing may ask about unsaved changes, and the open
                                // popover would cover that prompt.
                                dismiss(window, cx);
                                close(window, cx);
                            }),
                    ),
            )
        })
        .into_any_element()
}
