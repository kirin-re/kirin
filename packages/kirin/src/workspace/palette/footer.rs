//! Footer of the palette with the match count and keys.

use zgui::prelude::*;
use zgui_ui::prelude::*;

/// Returns the count and its noun (e.g. "12 commands" or "3 results").
pub fn count_text(find: bool, count: usize) -> String {
    if find {
        tr!("palette-result-count", count = count)
    } else {
        tr!("palette-command-count", count = count)
    }
}

#[component]
pub fn Footer(find: bool, #[prop(into)] count: Signal<usize, LocalStorage>) -> impl IntoView {
    view! {
        row(class = "kirin-palette__footer") {
            text(class = "kirin-palette__count") {{move || count_text(find, count.get())}}
            row(class = "kirin-palette__hint") { Kbd {"↑"} Kbd {"↓"} text {{tr!("select")}} }
            row(class = "kirin-palette__hint") {
                Kbd {"Enter"}
                text {{if find { tr!("go-to") } else { tr!("run") }}}
            }
            row(class = "kirin-palette__hint") { Kbd {"Esc"} text {{tr!("close")}} }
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
