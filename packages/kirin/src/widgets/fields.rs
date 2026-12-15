//! Shared declarative form and panel input controls (RFC 0009, RFC 0011, RFC 0012).
//!
//! Used by both extension dialog forms (`extensions::dialogs`) and declarative extension panels
//! (`widgets::extension_ui`) so text, bounded number, checkbox, and choice controls share one
//! visual style and one integer-bounds validation path.

use kirin_app::extensions::ui::ChoiceOption;
use zgui::prelude::*;
use zgui_ui::prelude::*;

use crate::forms::frame::autofocus;

/// Validates a string representation of an integer against optional inclusive `min`/`max` bounds.
///
/// # Errors
///
/// Returns a localized validation message naming `label` if `raw` is not a valid `i64` or falls
/// outside bounds.
pub fn validate_number(
    raw: &str,
    label: &str,
    min: Option<i64>,
    max: Option<i64>,
) -> Result<i64, String> {
    let trimmed = raw.trim();
    let value = trimmed
        .parse::<i64>()
        .map_err(|_| tr!("extension-dialog-number-invalid", field = label))?;
    if let Some(min) = min
        && value < min
    {
        return Err(tr!(
            "extension-dialog-number-min",
            field = label,
            min = min
        ));
    }
    if let Some(max) = max
        && value > max
    {
        return Err(tr!(
            "extension-dialog-number-max",
            field = label,
            max = max
        ));
    }
    Ok(value)
}

/// Renders a single-line text input with optional label, description, placeholder, autofocus, and
/// live change callback.
pub fn render_text_input(
    sig: RwSignal<String, LocalStorage>,
    label: Option<String>,
    aria_label: String,
    placeholder: String,
    description: Option<String>,
    focus: bool,
    on_change: Option<UnsyncCallback<String>>,
) -> AnyView {
    let node = NodeRef::new();
    if focus {
        autofocus(node);
    }
    let label_view = label.map(|l| {
        view! { text(class = "kirin-ext-ui__label") {{l}} }.into_view()
    });
    let desc_view = description.map(|d| {
        view! { text(class = "kirin-ext-ui__text--muted") {{d}} }.into_view()
    });
    let input_view = match on_change {
        Some(cb) => AnyView::new(view! {
            Input(
                value = sig,
                node_ref = node,
                placeholder = placeholder,
                label = aria_label,
                on_change = cb
            )
        }),
        None => AnyView::new(view! {
            Input(
                value = sig,
                node_ref = node,
                placeholder = placeholder,
                label = aria_label
            )
        }),
    };
    AnyView::new(view! {
        column(class = "kirin-ext-ui__field") {
            {label_view}
            column { {input_view} }
            {desc_view}
        }
    })
}

/// Renders an integer input with optional label, description, bounds validation callback, and
/// autofocus.
#[allow(clippy::too_many_arguments)]
pub fn render_number_input(
    sig: RwSignal<String, LocalStorage>,
    label: Option<String>,
    aria_label: String,
    description: Option<String>,
    min: Option<i64>,
    max: Option<i64>,
    focus: bool,
    on_valid: Option<UnsyncCallback<i64>>,
) -> AnyView {
    let node = NodeRef::new();
    if focus {
        autofocus(node);
    }
    let field_name = label.clone().unwrap_or_else(|| aria_label.clone());
    let label_view = label.map(|l| {
        view! { text(class = "kirin-ext-ui__label") {{l}} }.into_view()
    });
    let desc_view = description.map(|d| {
        view! { text(class = "kirin-ext-ui__text--muted") {{d}} }.into_view()
    });
    let on_change = on_valid.map(|cb| {
        UnsyncCallback::new(move |raw: String| {
            if let Ok(value) = validate_number(&raw, &field_name, min, max) {
                cb.run(value);
            }
        })
    });
    let input_view = match on_change {
        Some(cb) => AnyView::new(view! {
            Input(
                value = sig,
                node_ref = node,
                label = aria_label,
                on_change = cb
            )
        }),
        None => AnyView::new(view! {
            Input(
                value = sig,
                node_ref = node,
                label = aria_label
            )
        }),
    };
    AnyView::new(view! {
        column(class = "kirin-ext-ui__field") {
            {label_view}
            column { {input_view} }
            {desc_view}
        }
    })
}

/// Renders a labeled checkbox backed by `sig`, optionally notifying `on_change` when toggled.
pub fn render_checkbox(
    sig: RwSignal<bool, LocalStorage>,
    label: String,
    description: Option<String>,
    on_change: Option<UnsyncCallback<bool>>,
) -> AnyView {
    let checked = Binding::controlled(
        Signal::derive_local(move || if sig.get() { Checked::Yes } else { Checked::No }),
        move |state: Checked| {
            let next = state.is_checked();
            sig.set(next);
            if let Some(cb) = on_change {
                cb.run(next);
            }
        },
    );
    let desc_view = description.map(|d| {
        view! { text(class = "kirin-ext-ui__text--muted") {{d}} }.into_view()
    });
    AnyView::new(view! {
        column(class = "kirin-ext-ui__field") {
            row(class = "kirin-ext-ui__checkbox-row") {
                Checkbox(checked = checked)
                text(class = "kirin-ext-ui__label") {{label}}
            }
            {desc_view}
        }
    })
}

/// Renders a select/choice dropdown backed by `sig`, optionally notifying `on_change` when the
/// selection changes.
pub fn render_select(
    sig: RwSignal<String, LocalStorage>,
    label: Option<String>,
    aria_label: String,
    description: Option<String>,
    options: Vec<ChoiceOption>,
    on_change: Option<UnsyncCallback<String>>,
) -> AnyView {
    let options = StoredValue::new_local(options);
    let label_view = label.map(|l| {
        view! { text(class = "kirin-ext-ui__label") {{l}} }.into_view()
    });
    let desc_view = description.map(|d| {
        view! { text(class = "kirin-ext-ui__text--muted") {{d}} }.into_view()
    });
    let value_binding = Binding::controlled(
        Signal::derive_local(move || sig.get()),
        move |next: String| {
            sig.set(next.clone());
            if let Some(cb) = on_change {
                cb.run(next);
            }
        },
    );
    AnyView::new(view! {
        column(class = "kirin-ext-ui__field") {
            {label_view}
            Select(value = value_binding) {
                SelectTrigger(size = SelectTriggerSize::Sm, label = aria_label) {
                    SelectValue()
                }
                SelectContent {
                    {options
                        .get_value()
                        .into_iter()
                        .map(|opt| {
                            view! {
                                SelectItem(value = opt.value, text = opt.label.clone()) {{opt.label}}
                            }
                            .into_view()
                        })
                        .collect::<Vec<_>>()}
                }
            }
            {desc_view}
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_number_checks_integer_and_bounds() {
        assert_eq!(validate_number("42", "Count", Some(0), Some(100)), Ok(42));
        assert_eq!(validate_number("  -5 ", "Count", Some(-10), Some(0)), Ok(-5));
        assert!(validate_number("abc", "Count", None, None).is_err());
        assert!(validate_number("-1", "Count", Some(0), Some(10)).is_err());
        assert!(validate_number("11", "Count", Some(0), Some(10)).is_err());
    }
}
