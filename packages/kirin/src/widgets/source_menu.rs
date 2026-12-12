//! Follow and Unfollow controls.
//!
//! Panels that track a program view (e.g. the Inventory, Context, and Decompiler) have
//! Follow and Unfollow controls. The toggle goes in the panel header. The items go in the ⋯ menu of
//! the panel.
//!
//! A following panel is bound with `Binding::FollowActive` to the active program view of the
//! window. Unfollowing pins a snapshot of the selection and revision of the view as
//! `Binding::Pinned`.

use crate::widgets::{IconProps, icons};
use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;
use zgui_ui::prelude::*;

/// Binding of a panel to a program view as its toggle and menu show it.
///
/// Copy it out of the `BoundContext` of the panel in a memo.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SourceState {
    /// If true, the panel is unfollowed and shows a pinned snapshot of its view.
    pub pinned: bool,
    /// Program name and address that the view last showed. Unfollowing needs them to pin.
    pub retained: Option<(String, u64)>,
    /// If true, the view that the panel follows has closed.
    pub source_closed: bool,
}

impl SourceState {
    /// Returns the mode to which choosing the toggle switches.
    pub fn next(&self) -> SourceMode {
        if self.pinned {
            SourceMode::Linked
        } else {
            SourceMode::Unlinked
        }
    }
}

/// Binding of a panel to its program view, either following it or pinned to a snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceMode {
    Linked,
    Unlinked,
}

impl SourceMode {
    pub fn label(self) -> String {
        match self {
            Self::Linked => tr!("follow-program-view"),
            Self::Unlinked => tr!("unfollow-program-view"),
        }
    }

    /// Returns `true` if the mode can be chosen in `state`.
    ///
    /// Unfollowing needs a retained program and address to pin.
    pub fn available(self, state: &SourceState) -> bool {
        matches!(self, Self::Linked) || state.retained.is_some()
    }
}

/// Shows the toolbar toggle, which is an icon button whose tooltip shows what a click does.
#[component]
pub fn SourceToggle(
    #[prop(into)] state: Signal<SourceState, LocalStorage>,
    #[prop(into, default = Signal::stored_local(true))] enabled: Signal<bool, LocalStorage>,
    on_change: UnsyncCallback<SourceMode>,
) -> impl IntoView {
    let mode = Signal::derive_local(move || state.with(SourceState::next));
    let label = move || mode.get().label();
    view! {
        Tooltip {
            TooltipTrigger {
                Button(
                    variant = ButtonVariant::Ghost,
                    size = ButtonSize::IconXs,
                    class = "kirin-source-toggle",
                    disabled = Signal::derive_local(move || {
                        !enabled.get() || !state.with(|s| mode.get().available(s))
                    }),
                    a11y:label = label,
                    // The drag handling of the dock header is kept out of this small click target.
                    on:pointer_down = |event| event.stop_propagation(),
                    on:click = move |event| {
                        event.stop_propagation();
                        on_change.run(mode.get_untracked());
                    }
                ) {
                    Icon(icon = Signal::derive_local(move || match mode.get() {
                        SourceMode::Linked => icons::UNLINK,
                        SourceMode::Unlinked => icons::LINK,
                    }))
                }
            }
            TooltipContent {{label}}
        }
    }
}

/// Shows the Follow and Unfollow items of a ⋯ menu.
///
/// The menu first labels the bound source as "{name} at 0x{address}", followed by a "Program view
/// closed" label once that view has closed. The toggle item is checked while the panel follows,
/// and its label shows the action that a click performs. Place it inside the content of the menu.
#[component]
pub fn SourceMenuItems(
    #[prop(into)] state: Signal<SourceState, LocalStorage>,
    on_change: UnsyncCallback<SourceMode>,
) -> impl IntoView {
    let mode = Signal::derive_local(move || state.with(SourceState::next));
    let source = move || {
        state.with(|s| {
            s.retained
                .as_ref()
                .map_or_else(String::new, |(name, address)| {
                    tr!(
                        "widget-source-location",
                        name = name.as_str(),
                        address = format!("{address:#x}")
                    )
                })
        })
    };
    view! {
        if move || state.with(|s| s.retained.is_some()) {
            MenuLabel {{source}}
        }
        if move || state.with(|s| s.retained.is_some() && s.source_closed) {
            MenuLabel {{tr!("widget-program-view-closed")}}
        }
        MenuCheckboxItem(
            checked = zgui_ui::prelude::Binding::controlled(Signal::derive_local(move || !state.with(|s| s.pinned)), |_| {}),
            disabled = Signal::derive_local(move || !state.with(|s| mode.get().available(s))),
            on_change = UnsyncCallback::new(move |_| on_change.run(mode.get_untracked()))
        ) {
            {move || mode.get().label()}
        }
    }
}
