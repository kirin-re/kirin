//! Toolbar button that opens a list of warnings or notes.
//!
//! The listing uses it for analysis notes. The decompiler uses it for its warnings. The list is
//! virtualized, so only the rows on screen are built, even for thousands of lines.

use std::rc::Rc;

use crate::widgets::{IconProps, icons};
use zgui::prelude::*;
use zgui_ui::prelude::*;

/// Height of a line in CSS pixels.
const LINE_HEIGHT: f32 = 24.0;
/// Maximum height of the list in CSS pixels. Past this height, the list scrolls.
const LIST_HEIGHT: f32 = 320.0;

/// Shows the button while `count` is above zero, with a popover that lists every line.
///
/// `line` returns a line by index, so each row on screen reads only its own line. The Copy button
/// of the popover copies every line.
#[component]
pub fn WarningsButton(
    /// Popover title and tooltip (e.g. "Analysis notes").
    #[prop(into)]
    title: String,
    /// Muted line under the title.
    #[prop(into, optional)]
    description: Option<String>,
    #[prop(into)] count: Signal<usize, LocalStorage>,
    line: Rc<dyn Fn(usize) -> String>,
    /// Binding through which the caller controls whether the popover is open. It is optional.
    #[prop(into, optional)]
    open: Binding<bool>,
) -> impl IntoView {
    install_stylesheet("kirin-warnings", include_str!("warnings.css"));
    let line = StoredValue::new_local(line);
    let row = move |index: usize| {
        let text = move || line.with_value(|line| line(index));
        view! { text(class = "kirin-warnings__line kirin-ellipsis", a11y:label = text) {{text}} }
    };
    let clipboard = StoredValue::new_local(try_use_clipboard());
    let copy = move |_: &mut EventCx<'_, events::Click>| {
        let text = line.with_value(|line| {
            (0..count.get_untracked())
                .map(|index| line(index))
                .collect::<Vec<_>>()
                .join("\n")
        });
        clipboard.with_value(|clipboard| {
            if let Some(clipboard) = clipboard {
                clipboard.set_text(ClipboardKind::Standard, text);
            }
        });
    };
    let title = StoredValue::new_local(title);
    let description = StoredValue::new_local(description);
    let label = move || format!("{} ({})", title.get_value(), count.get());
    // The tooltip wraps the whole popover. Inside the tooltip, the popover trigger would respond to
    // the tooltip overlay instead of its own.
    view! {
        if move || count.get() > 0 {
            Tooltip {
                TooltipTrigger {
                    Popover(open = open) {
                        PopoverTrigger(
                            variant = ButtonVariant::Ghost,
                            size = ButtonSize::IconSm,
                            class = "kirin-warnings__button",
                            a11y:label = label
                        ) {
                            Icon(icon = icons::TRIANGLE_ALERT)
                        }
                        PopoverContent(class = "kirin-warnings") {
                            row(class = "kirin-warnings__header") {
                                PopoverHeader {
                                    PopoverTitle {{label}}
                                    {description.get_value().map(|d| view! { PopoverDescription {{d}} }.into_view())}
                                }
                                Button(variant = ButtonVariant::Ghost, size = ButtonSize::Xs, on:click = copy) {
                                    Icon(icon = icons::COPY) {}
                                    {{tr!("copy")}}
                                }
                            }
                            VirtualList(
                                count = count,
                                row_size = LINE_HEIGHT,
                                label = title.get_value(),
                                style:height = move || Some(format!("{}px", (count.get() as f32 * LINE_HEIGHT).min(LIST_HEIGHT))),
                                row = row
                            )
                        }
                    }
                }
                TooltipContent {{label}}
            }
        }
    }
}
