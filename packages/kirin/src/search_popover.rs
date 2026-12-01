//! A searchable list in a popover, like a browser's tab search: a search
//! field over rows with a name and an optional detail line. Typing filters by
//! both; arrows and Enter pick a row, Escape closes, the current row is
//! checked, and a row may offer a close button shown on hover. The tab bar's
//! tab search and the status bar's file picker use it.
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

/// One row of the list.
#[derive(Clone)]
pub struct Entry {
    /// Stable within the list: names the row's close button.
    pub key: u64,
    pub label: SharedString,
    pub detail: Option<SharedString>,
    pub checked: bool,
    pub pick: Handler,
    /// Shown as a close button on hover; the popover closes first.
    pub close: Option<Handler>,
}

impl Entry {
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
    pub fn detail(mut self, detail: Option<SharedString>) -> Self {
        self.detail = detail;
        self
    }
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }
    pub fn close(mut self, close: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.close = Some(Rc::new(close));
        self
    }
}

/// The popover's texts and placement.
pub struct Options {
    pub id: ElementId,
    pub anchor: Anchor,
    pub placeholder: &'static str,
    pub empty: &'static str,
    /// What a row's close button does, for its tooltip.
    pub close_label: &'static str,
}

/// `trigger` opening the search over `entries`.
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
                // A fresh search each time, typed into at once.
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
                                // Closing may ask about unsaved changes, which
                                // the open popover would cover.
                                dismiss(window, cx);
                                close(window, cx);
                            }),
                    ),
            )
        })
        .into_any_element()
}
