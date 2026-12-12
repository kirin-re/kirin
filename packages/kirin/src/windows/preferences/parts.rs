//! Controls that the Preferences pages share.
//!
//! The Preferences pages share these controls: a page heading, a select over choices that can
//! change, and a number field.

use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;
use zgui_ui::prelude::*;

/// Shows the title of a pane and what its settings apply to above a divider.
///
/// `children` are actions for the whole pane. They are shown at the end of the heading.
#[component]
pub fn PaneHeading(
    #[prop(into)] title: String,
    #[prop(into)] description: String,
    #[prop(optional)] children: Option<Children>,
) -> impl IntoView {
    view! {
        row(class = "kirin-prefs__heading") {
            column(class = "kirin-prefs__heading-text") {
                text(class = "kirin-prefs__title") {{title}}
                text(class = "kirin-hint") {{description}}
            }
            {children.map(|children| children.into_view_once())}
        }
    }
}

/// Shows a select over `(value, label)` choices that may change while it is shown.
#[component]
pub fn Choice(
    /// Choices the select offers.
    choices: Signal<Vec<(String, String)>, LocalStorage>,
    /// Value the select shows.
    value: Signal<String, LocalStorage>,
    /// Callback called with a value that the user chose.
    on_choose: UnsyncCallback<String>,
) -> impl IntoView {
    view! {
        Select(value = Binding::controlled(value, move |chosen: String| on_choose.run(chosen))) {
            SelectTrigger(size = SelectTriggerSize::Sm, class = "kirin-prefs__control", {..use_settings_item_attrs()}) {
                SelectValue()
            }
            SelectContent {
                for choice in move || choices.get(), key = |choice: &(String, String)| choice.0.clone() {
                    SelectItem(value = choice.0.clone(), text = choice.1.clone()) {{choice.1.clone()}}
                }
            }
        }
    }
}

/// Shows a number field that calls `on_change` with each value typed within `min..=max`.
#[component]
pub fn Number(
    /// Value shown when the field opens.
    initial: f64,
    min: f64,
    max: f64,
    /// If true, only whole numbers are accepted.
    #[prop(default = false)]
    whole: bool,
    /// Callback called with every valid value typed.
    on_change: UnsyncCallback<f64>,
) -> impl IntoView {
    let text = RwSignal::new_local(format_number(initial, whole));
    let invalid = Signal::derive_local(move || parse(&text.get(), min, max, whole).is_none());
    let changed = UnsyncCallback::new(move |typed: String| {
        if let Some(value) = parse(&typed, min, max, whole) {
            on_change.run(value);
        }
    });
    view! {
        Input(
            value = text,
            on_change = changed,
            invalid = invalid,
            class = "kirin-prefs__number",
            {..use_settings_item_attrs()}
        )
    }
}

fn format_number(value: f64, whole: bool) -> String {
    if whole || value.fract() == 0.0 {
        format!("{value:.0}")
    } else {
        format!("{value}")
    }
}

/// Returns the number written in `text` if it is finite and within `min..=max`.
///
/// If `whole` is true, the number must also have no fraction.
pub(super) fn parse(text: &str, min: f64, max: f64, whole: bool) -> Option<f64> {
    let value: f64 = text.trim().parse().ok()?;
    let fits = value.is_finite() && (min..=max).contains(&value);
    (fits && (!whole || value.fract() == 0.0)).then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_apply_only_within_their_range() {
        assert_eq!(parse("4", 0.25, 1024.0, false), Some(4.0));
        assert_eq!(parse(" 0.5 ", 0.25, 1024.0, false), Some(0.5));
        assert_eq!(parse("0.1", 0.25, 1024.0, false), None);
        assert_eq!(parse("2.5", 1.0, 64.0, true), None);
        assert_eq!(parse("many", 1.0, 64.0, true), None);
        assert_eq!(format_number(4.0, false), "4");
        assert_eq!(format_number(0.75, false), "0.75");
    }
}
