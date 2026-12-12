//! The footer of the palette shows how many rows match and which keys work.

use zgui::prelude::*;
use zgui_ui::prelude::*;

/// Returns the count and its noun (for example, "12 commands" or "3 results").
///
/// A count of 1 uses the singular noun.
pub fn count_text(find: bool, count: usize) -> String {
    match (find, count) {
        (true, 1) => "1 result".to_owned(),
        (true, n) => format!("{n} results"),
        (false, 1) => "1 command".to_owned(),
        (false, n) => format!("{n} commands"),
    }
}

#[component]
pub fn Footer(find: bool, #[prop(into)] count: Signal<usize, LocalStorage>) -> impl IntoView {
    view! {
        row(class = "kirin-palette__footer") {
            text(class = "kirin-palette__count") {{move || count_text(find, count.get())}}
            row(class = "kirin-palette__hint") { Kbd {"↑"} Kbd {"↓"} text {"Select"} }
            row(class = "kirin-palette__hint") {
                Kbd {"Enter"}
                text {{if find { "Go to" } else { "Run" }}}
            }
            row(class = "kirin-palette__hint") { Kbd {"Esc"} text {"Close"} }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::count_text;

    #[test]
    fn counts_read_singular_for_one() {
        assert_eq!(count_text(false, 1), "1 command");
        assert_eq!(count_text(false, 3), "3 commands");
        assert_eq!(count_text(true, 1), "1 result");
        assert_eq!(count_text(true, 0), "0 results");
    }
}
