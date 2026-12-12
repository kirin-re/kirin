//! Decompiler menus described as plain data and drawn by one renderer.
//!
//! The code context menu, the language menu, and the suggested types menu are built this way, so
//! ordinary code chooses their entries.

use std::rc::Rc;

use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;
use zgui_ui::prelude::*;

/// Converts any view into an `AnyView` for branches that return different view types.
pub(crate) trait IntoAnyView {
    fn into_any_view(self) -> AnyView;
}

impl<T: IntoView> IntoAnyView for T {
    fn into_any_view(self) -> AnyView {
        AnyView::new(self)
    }
}

/// Action that runs when an entry is chosen.
pub(crate) type Run = Rc<dyn Fn()>;

/// Entry of a menu. [`render`] turns the entries into menu items.
#[derive(Clone)]
pub(crate) enum Entry {
    Item {
        label: String,
        disabled: bool,
        shortcut: Option<String>,
        run: Run,
    },
    Check {
        label: String,
        checked: bool,
        disabled: bool,
        run: Run,
    },
    Label(String),
    Separator,
    Sub {
        label: String,
        entries: Vec<Entry>,
    },
}

impl Entry {
    /// Returns an enabled item that runs `run` when chosen.
    pub fn item(label: impl Into<String>, run: impl Fn() + 'static) -> Self {
        Self::Item {
            label: label.into(),
            disabled: false,
            shortcut: None,
            run: Rc::new(run),
        }
    }

    /// Returns an item that is greyed out and does nothing when chosen.
    pub fn disabled(label: impl Into<String>) -> Self {
        Self::Item {
            label: label.into(),
            disabled: true,
            shortcut: None,
            run: Rc::new(|| {}),
        }
    }

    /// Returns a checkable item that shows `checked` and runs `run` when chosen.
    pub fn check(label: impl Into<String>, checked: bool, run: impl Fn() + 'static) -> Self {
        Self::Check {
            label: label.into(),
            checked,
            disabled: false,
            run: Rc::new(run),
        }
    }

    /// Returns the same item, showing `key` (a key in the form of the key bindings, e.g.
    /// `secondary-c`) as its shortcut.
    ///
    /// Other entries are returned unchanged.
    pub fn with_shortcut(mut self, key: &str) -> Self {
        if let Self::Item { shortcut, .. } = &mut self {
            *shortcut = Some(kirin_app::keybindings::display(key));
        }
        self
    }

    /// Returns the same entry, greyed out if `disabled` is true.
    ///
    /// Labels, separators, and submenus are returned unchanged.
    pub fn disabled_if(mut self, disabled: bool) -> Self {
        match &mut self {
            Self::Item { disabled: d, .. } | Self::Check { disabled: d, .. } => *d |= disabled,
            _ => {}
        }
        self
    }
}

/// Removes the separators at either end and every run of repeated separators.
pub(crate) fn tidy(entries: Vec<Entry>) -> Vec<Entry> {
    let mut tidy: Vec<Entry> = Vec::with_capacity(entries.len());
    for entry in entries {
        let separator = matches!(entry, Entry::Separator);
        if separator
            && tidy
                .last()
                .is_none_or(|last| matches!(last, Entry::Separator))
        {
            continue;
        }
        tidy.push(entry);
    }
    while tidy
        .last()
        .is_some_and(|last| matches!(last, Entry::Separator))
    {
        tidy.pop();
    }
    tidy
}

/// Returns the menu items for `entries` after [`tidy`] has removed redundant separators.
pub(crate) fn render(entries: Vec<Entry>) -> Vec<AnyView> {
    tidy(entries).into_iter().map(render_one).collect()
}

fn render_one(entry: Entry) -> AnyView {
    match entry {
        Entry::Item {
            label,
            disabled,
            shortcut,
            run,
        } => {
            let select = UnsyncCallback::new(move |_: ()| run());
            match shortcut {
                Some(shortcut) => view! {
                    MenuItem(
                        disabled = Signal::stored_local(disabled),
                        shortcut = shortcut,
                        on_select = select
                    ) {{label}}
                }
                .into_any_view(),
                None => view! {
                    MenuItem(disabled = Signal::stored_local(disabled), on_select = select) {{label}}
                }
                .into_any_view(),
            }
        }
        Entry::Check {
            label,
            checked,
            disabled,
            run,
        } => view! {
            MenuCheckboxItem(
                checked = Binding::controlled(Signal::stored_local(checked), move |_| run()),
                disabled = Signal::stored_local(disabled)
            ) {{label}}
        }
        .into_any_view(),
        Entry::Label(label) => view! { MenuLabel {{label}} }.into_any_view(),
        Entry::Separator => view! { MenuSeparator() }.into_any_view(),
        Entry::Sub { label, entries } => view! {
            MenuSub {
                MenuSubTrigger {{label}}
                MenuSubContent {{render(entries.clone())}}
            }
        }
        .into_any_view(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separators_only_divide_groups() {
        let entries = tidy(vec![
            Entry::Separator,
            Entry::disabled("a"),
            Entry::Separator,
            Entry::Separator,
            Entry::disabled("b"),
            Entry::Separator,
        ]);
        assert_eq!(entries.len(), 3);
        assert!(matches!(entries[1], Entry::Separator));
    }
}
