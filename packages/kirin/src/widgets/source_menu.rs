//! Follow and Unfollow program view, for panels that follow a program view such as the Inventory,
//! Context and Decompiler. It provides a toggle for the panel header and items for the panel's ⋯
//! menu.
//!
//! A following panel is bound with `Binding::FollowActive` to the window's active program view.
//! Unfollowing pins a snapshot of the view's selection and revision with `Binding::Pinned`.

use crate::widgets::{IconProps, icons};
use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;
use zgui_ui::prelude::*;

/// Binding of a panel to a program view, as its toggle and menu show it.
///
/// Copy it out of the `BoundContext` of the panel in a memo.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SourceState {
    /// Unfollowed: a pinned snapshot.
    pub pinned: bool,
    /// The program view's program name and address it shows, once it showed one.
    pub retained: Option<(String, u64)>,
    /// The view it shows has closed.
    pub source_closed: bool,
}

impl SourceState {
    /// Returns the mode that choosing the toggle switches to.
    pub fn next(&self) -> SourceMode {
        if self.pinned {
            SourceMode::Linked
        } else {
            SourceMode::Unlinked
        }
    }
}

/// Follow or unfollow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceMode {
    Linked,
    Unlinked,
}

impl SourceMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Linked => "Follow program view",
            Self::Unlinked => "Unfollow program view",
        }
    }

    /// Returns true if the mode can be chosen in `state`.
    ///
    /// Unfollowing needs a retained program and address to pin.
    pub fn available(self, state: &SourceState) -> bool {
        matches!(self, Self::Linked) || state.retained.is_some()
    }
}

/// Shows the toolbar toggle: an icon button whose tooltip names what clicking it does.
#[component]
pub fn SourceToggle(
    #[prop(into)] state: Signal<SourceState, LocalStorage>,
    #[prop(into, default = Signal::stored_local(true))] enabled: Signal<bool, LocalStorage>,
    on_change: UnsyncCallback<SourceMode>,
) -> impl IntoView {
    let mode = Signal::derive_local(move || state.with(SourceState::next));
    let label = move || mode.get().label().to_owned();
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
                    // Keep the dock header's drag handling out of this small click target.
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
/// After a separator, it names the bound source as "{name} at 0x{address}", adding " (source
/// closed)" once that view has closed. The Follow program view item below it is checked while the
/// panel follows. Place it inside the menu's content.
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
                    let closed = if s.source_closed {
                        " (source closed)"
                    } else {
                        ""
                    };
                    format!("{name} at 0x{address:x}{closed}")
                })
        })
    };
    view! {
        MenuSeparator()
        if move || state.with(|s| s.retained.is_some()) {
            MenuLabel {{source}}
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
