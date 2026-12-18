//! Read, Write, and Execute markers of a region.
//!
//! List rows show them as letters colored as in the memory map, and toggles change them.

use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;

use zgui_ui::prelude::*;

/// Values of the `data-kind` attribute that color the Read, Write, and Execute letters.
const KINDS: [&str; 3] = ["read", "write", "execute"];

/// Returns the name of the permission at `index` in Read, Write, and Execute order.
fn permission(index: usize) -> String {
    match index {
        0 => tr!("permission-read"),
        1 => tr!("permission-write"),
        2 => tr!("permission-execute"),
        _ => unreachable!("a region has three permissions"),
    }
}

/// Shows the permissions as `r`, `w`, and `x` letters for list rows.
///
/// A permission that is off is shown as `-`.
#[component]
pub fn PermissionLetters(flags: [bool; 3]) -> impl IntoView {
    let letters = flags
        .into_iter()
        .zip(['r', 'w', 'x'])
        .zip(KINDS)
        .enumerate()
        .map(|(i, ((on, letter), kind))| (i, on, letter, kind))
        .collect::<Vec<_>>();
    view! {
        row(class = "ki-letters kirin-mono") {
            for entry in move || letters.clone(), key = |entry: &(usize, bool, char, &str)| entry.0 {
                {letter(entry)}
            }
        }
    }
}

fn letter((_, on, letter, kind): (usize, bool, char, &'static str)) -> impl IntoView {
    view! {
        text(class = "ki-letter", attr:data-kind = kind, class:ki-letter-off = !on) {
            {if on { letter.to_string() } else { "-".into() }}
        }
    }
}

/// Shows Read, Write, and Execute as toggles. Each toggle calls `toggle` with its index.
#[component]
pub fn PermissionToggles(
    #[prop(into)] flags: Signal<[bool; 3], LocalStorage>,
    toggle: UnsyncCallback<usize>,
    #[prop(into, default = Signal::stored_local(false))] disabled: Signal<bool, LocalStorage>,
) -> impl IntoView {
    let value = Binding::controlled(
        Signal::derive_local(move || {
            let current = flags.get();
            KINDS
                .into_iter()
                .enumerate()
                .filter(|&(i, _)| current[i])
                .map(|(_, kind)| kind.to_owned())
                .collect::<Vec<_>>()
        }),
        move |next: Vec<String>| {
            let current = flags.get_untracked();
            for (index, kind) in KINDS.into_iter().enumerate() {
                let was_on = current[index];
                let is_on = next.iter().any(|v| v == kind);
                if was_on != is_on {
                    toggle.run(index);
                }
            }
        },
    );
    view! {
        ToggleGroup(
            value = value,
            selection = ToggleSelection::Multiple,
            variant = ToggleVariant::Outline,
            size = ToggleSize::Sm,
            disabled = disabled,
            label = tr!("field-permissions")
        ) {
            for index in move || vec![0_usize, 1, 2], key = |index: &usize| *index {
                ToggleGroupItem(value = KINDS[index], label = permission(index)) {
                    {permission(index)}
                }
            }
        }
    }
}
