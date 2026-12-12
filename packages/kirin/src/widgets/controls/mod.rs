//! Controls that panels and dialogs share.
//!
//! Panels and dialogs share these controls: a segmented choice, a toolbar button, a tooltip
//! wrapper, and an error line. The module also installs the stylesheet for their common layouts.

use crate::widgets::IconProps;
use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;
use zgui_ui::prelude::*;

/// Installs the stylesheet for the shared controls and dialog layouts in the current window.
pub fn install() {
    install_stylesheet("kirin-controls", include_str!("controls.css"));
}

/// Shows a segmented control that selects one of `labels` by index.
#[component]
pub fn Segmented(
    labels: Vec<&'static str>,
    #[prop(into)] selected: Signal<usize, LocalStorage>,
    on_select: UnsyncCallback<usize>,
    #[prop(into)] label: String,
    #[prop(into, default = Signal::stored_local(false))] disabled: Signal<bool, LocalStorage>,
) -> impl IntoView {
    let names = StoredValue::new_local(labels.clone());
    let value = Binding::controlled(
        Signal::derive_local(move || {
            names
                .with_value(|n| n.get(selected.get()).map(|l| vec![(*l).to_owned()]))
                .unwrap_or_default()
        }),
        move |next: Vec<String>| {
            let Some(chosen) = next.first() else {
                return;
            };
            if let Some(index) = names.with_value(|n| n.iter().position(|l| l == chosen)) {
                on_select.run(index);
            }
        },
    );
    view! {
        ToggleGroup(
            value = value,
            variant = ToggleVariant::Outline,
            size = ToggleSize::Sm,
            label = label,
            disabled = disabled,
            class = "ki-segmented"
        ) {
            for item in move || labels.clone(), key = |item: &&'static str| *item {
                ToggleGroupItem(value = item) {{item}}
            }
        }
    }
}

/// Shows the highlight pill of a `kirin-view-switch` tab list behind the segment at `index`.
///
/// Place it first inside the `TabsList`. The pill slides when `index` changes.
#[component]
pub fn SwitchPill(#[prop(into)] index: Signal<usize, LocalStorage>) -> impl IntoView {
    view! {
        box(
            class = "kirin-view-switch__pill",
            a11y:hidden = true,
            var:--kirin-switch-index = move || Some(index.get().to_string())
        )
    }
}

/// Shows a ghost icon button with a tooltip, as used in toolbars.
#[component]
pub fn ToolButton(
    #[prop(into)] icon: Signal<&'static str, LocalStorage>,
    /// Name of the action of the button for assistive technology.
    #[prop(into)]
    label: Signal<String, LocalStorage>,
    #[prop(into)] tooltip: Signal<String, LocalStorage>,
    #[prop(into, default = Signal::stored_local(false))] disabled: Signal<bool, LocalStorage>,
    #[prop(into, default = Signal::stored_local(false))] pressed: Signal<bool, LocalStorage>,
    #[prop(default = ButtonSize::IconSm)] size: ButtonSize,
    on_click: UnsyncCallback<()>,
) -> impl IntoView {
    view! {
        Tooltip {
            TooltipTrigger {
                Button(
                    variant = ButtonVariant::Ghost,
                    size = size,
                    disabled = disabled,
                    a11y:label = move || label.get(),
                    attr:data-pressed = move || pressed.get().then(|| "true".to_owned()),
                    on:click = move |_| on_click.run(())
                ) {
                    Icon(icon = icon)
                }
            }
            TooltipContent {{move || tooltip.get()}}
        }
    }
}

/// Wraps `children` in a tooltip that shows `text`.
#[component]
pub fn Tip(#[prop(into)] text: Signal<String, LocalStorage>, children: Children) -> impl IntoView {
    view! {
        Tooltip {
            TooltipTrigger {{children.into_view_once()}}
            TooltipContent {{move || text.get()}}
        }
    }
}

/// Shows `error` with a warning icon. Renders nothing while there is no error.
#[component]
pub fn ErrorLine(#[prop(into)] error: Signal<Option<String>, LocalStorage>) -> impl IntoView {
    install();
    view! {
        if move || error.with(Option::is_some) {
            row(class = "ki-error", a11y:role = {Role::Alert}) {
                Icon(icon = crate::widgets::icons::TRIANGLE_ALERT)
                text {{move || error.get().unwrap_or_default()}}
            }
        } else {}
    }
}
