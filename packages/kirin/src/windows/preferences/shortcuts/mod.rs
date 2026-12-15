//! Keyboard shortcuts page of Preferences.
//!
//! It lists each command under its menu with its keys. The user can change the keys here.
//!
//! Changes are saved to `keybindings.json` and apply everywhere at once. Key recording happens in
//! the capture phase, before the window handles Escape or runs commands, so a recorded key does not
//! also run the command bound to it.

mod fixed;
mod row;

use crate::state::App;
use kirin_app::commands;
use kirin_app::keybindings::{self, Keybindings, display};
use zgui::prelude::*;

use zgui_ui::prelude::*;

use super::parts::PaneHeadingProps;
use crate::forms::frame::{autofocus, is_escape};
use crate::widgets::alert_strip::AlertStripProps;
use crate::widgets::search_bar::SearchBarProps;

/// State of the shortcut editor. Its rows use it.
#[derive(Clone, Copy)]
pub(super) struct State {
    /// Command whose next key is being recorded.
    recording: RwSignal<Option<String>, LocalStorage>,
    /// Note shown under the row of one command after a change, as (command, text).
    notice: RwSignal<Option<(String, String)>, LocalStorage>,
    /// Reason why the shortcuts could not be read or saved.
    problem: RwSignal<Option<String>, LocalStorage>,
}

impl State {
    /// Applies `change` to the shortcuts, saves them, and returns the result of `change`.
    ///
    /// If saving fails, the page shows the error as its problem.
    fn edit<R>(self, change: impl FnOnce(&mut Keybindings) -> R) -> R {
        let app = App::get();
        let mut result = None;
        let saved = app.keymap.edit(|bindings| result = Some(change(bindings)));
        self.problem.set(
            saved
                .err()
                .map(|error| tr!("shortcuts-not-saved", reason = error.to_string())),
        );
        result.expect("the change ran")
    }

    /// Assigns `key` to the command being recorded. A `None` key cancels the recording.
    ///
    /// Assigning a key writes a note under the row. The note lists the commands that lost the key,
    /// plus any program view keys that it now overrides.
    fn recorded(self, key: Option<String>) {
        let app = App::get();
        let Some(command) = self.recording.get_untracked() else {
            return;
        };
        self.recording.set(None);
        let Some(key) = key else {
            return;
        };
        let result = self.edit(|bindings| bindings.assign(&command, &key));
        let mut notes = Vec::new();
        match result {
            Ok(taken) => {
                let shown =
                    keybindings::normalize(&key).map_or_else(|| key.clone(), |key| display(&key));
                for other in taken {
                    let label = app
                        .commands
                        .command(&other)
                        .map_or(other.clone(), |c| c.label().trim_end_matches('…').into());
                    notes.push(tr!(
                        "shortcuts-removed-from",
                        key = shown.as_str(),
                        command = label
                    ));
                }
                let fixed = fixed::uses(&key);
                if !fixed.is_empty() {
                    notes.push(tr!(
                        "shortcuts-overrides-fixed",
                        key = shown.as_str(),
                        uses = fixed.join(", ")
                    ));
                }
            }
            Err(error) => notes.push(error),
        }
        self.notice
            .set((!notes.is_empty()).then(|| (command, notes.join(" "))));
    }
}

/// Returns a message that lists the keys in the saved file that cannot be used, or `None` if all
/// keys can be used.
fn unreadable(bindings: &Keybindings) -> Option<String> {
    let invalid = bindings.invalid();
    (!invalid.is_empty()).then(|| {
        let keys = invalid
            .iter()
            .map(|(_, key)| format!("“{key}”"))
            .collect::<Vec<_>>()
            .join(", ");
        tr!(
            "shortcuts-unreadable",
            count = invalid.len(),
            file = keybindings::path().display().to_string(),
            keys = keys
        )
    })
}

/// Returns `true` for a modifier key. A modifier is never recorded by itself.
fn modifier_only(key: &Key) -> bool {
    matches!(
        key,
        Key::Named(
            NamedKey::Shift
                | NamedKey::Control
                | NamedKey::Alt
                | NamedKey::AltGraph
                | NamedKey::Meta
                | NamedKey::Super
                | NamedKey::Hyper
                | NamedKey::Fn
                | NamedKey::CapsLock
        )
    )
}

/// Returns the sections of the shortcut list. There is one section for each menu, followed by one
/// for the commands that no menu contains.
fn sections() -> Vec<(String, Vec<String>)> {
    let app = App::get();
    let mut sections: Vec<(String, Vec<String>)> = commands::MENUS
        .iter()
        .map(|menu| {
            let ids = menu.commands().into_iter().map(|c| c.id.to_string());
            (menu.title(), ids.collect())
        })
        .collect();
    let in_menus: Vec<String> = sections.iter().flat_map(|(_, ids)| ids.clone()).collect();
    let others = app
        .commands
        .all()
        .into_iter()
        .map(|command| command.id.into_owned())
        .filter(|id| !in_menus.contains(id))
        .collect();
    sections.push((tr!("shortcuts-other-commands"), others));
    sections
}

/// Returns `true` if `command` matches the lowercase search `query` by its label, description, or
/// one of its keys.
fn matches(command: &kirin_app::commands::Command, keys: &[String], query: &str) -> bool {
    query.is_empty()
        || command.label().to_lowercase().contains(query)
        || command.description().to_lowercase().contains(query)
        || keys
            .iter()
            .any(|key| display(key).to_lowercase().contains(query))
}

/// Creates the command rows for a section.
fn command_rows(ids: &[String], state: State) -> Vec<AnyView> {
    let app = App::get();
    ids.iter()
        .filter_map(|id| app.commands.command(id))
        .map(|command| AnyView::new(view! { row::CommandRow(command = command, state = state) }))
        .collect()
}

#[component]
pub fn ShortcutsPane() -> impl IntoView {
    install_stylesheet("kirin-shortcuts", include_str!("shortcuts.css"));
    let app = App::get();
    let startup = app
        .startup_problems
        .with_value(|p| p.iter().find(|p| p.contains("keybindings")).cloned());
    let state = State {
        recording: RwSignal::new_local(None),
        notice: RwSignal::new_local(None),
        problem: RwSignal::new_local(
            startup.or_else(|| app.keymap.overrides.with_untracked(unreadable)),
        ),
    };
    let query = RwSignal::new_local(String::new());
    let search = NodeRef::new();
    autofocus(search);
    // A clicked button does not keep focus, so the page takes focus while a key is recorded.
    // Otherwise, the key would go to whatever Preferences focuses instead, outside the page.
    let root = NodeRef::new();
    let hold = zgui::reactive::RenderEffect::new(move |_| {
        if state.recording.with(Option::is_some) {
            root.focus();
        }
    });
    on_cleanup_local(move || drop(hold));

    let record = {
        move |ev: &mut EventCx<'_, events::KeyDown>| {
            if state.recording.with_untracked(Option::is_none) || modifier_only(&ev.key) {
                return;
            }
            // The event stops here so that the command bound to the key does not also run.
            ev.stop_propagation();
            ev.prevent_default();
            let cancel = is_escape(ev);
            let key = crate::state::keys::chords(ev).into_iter().next();
            state.recorded((!cancel).then_some(key).flatten());
        }
    };
    let shown = {
        Signal::derive_local(move || {
            let query = query.get().trim().to_lowercase();
            let bindings = app.keymap.overrides.get();
            sections()
                .into_iter()
                .map(|(title, ids)| {
                    let ids: Vec<String> = ids
                        .into_iter()
                        .filter(|id| {
                            app.commands
                                .command(id)
                                .is_some_and(|c| matches(&c, &bindings.keys(id), &query))
                        })
                        .collect();
                    (title, ids)
                })
                .filter(|(_, ids)| !ids.is_empty())
                .collect::<Vec<_>>()
        })
    };
    let fixed_rows = Signal::derive_local(move || {
        let query = query.get().trim().to_lowercase();
        commands::listing_keys()
            .into_iter()
            .filter(|(keys, what)| {
                query.is_empty()
                    || keys.to_lowercase().contains(&query)
                    || what.to_lowercase().contains(&query)
            })
            .collect::<Vec<_>>()
    });
    let customized = move || app.keymap.overrides.with(|b| !b.overrides.is_empty());
    let reset_all = move |_: &mut EventCx<'_, events::Click>| {
        state.edit(|bindings| bindings.overrides.clear());
        state.notice.set(None);
        state.recording.set(None);
    };
    let saved_to = tr!(
        "shortcuts-saved-to",
        file = keybindings::path().display().to_string()
    );
    view! {
        column(
            class = "kirin-shortcuts",
            node_ref = root,
            tabindex = Focus::Programmatic,
            on:key_down:capture = record
        ) {
            PaneHeading(title = commands::SHORTCUTS.label(), description = saved_to) {
                Button(
                    variant = ButtonVariant::Outline,
                    size = ButtonSize::Sm,
                    disabled = Signal::derive_local(move || !customized()),
                    on:click = reset_all
                ) {{tr!("reset-all")}}
            }
            if move || state.problem.with(Option::is_some) {
                AlertStrip(
                    tone = crate::widgets::alert_strip::Tone::Warning,
                    message = Signal::derive_local(move || state.problem.get().unwrap_or_default()),
                    density = crate::widgets::alert_strip::Density::Compact
                )
            }
            SearchBar(value = query, node_ref = search, placeholder = tr!("shortcuts-search"))
            for section in move || shown.get(), key = |section: &(String, Vec<String>)| section.0.clone() {
                column(class = "kirin-shortcuts__section") {
                    text(class = "kirin-shortcuts__heading") {{section.0.clone()}}
                    {command_rows(&section.1, state)}
                }
            }
            if move || fixed_rows.with(|rows| !rows.is_empty()) {
                column(class = "kirin-shortcuts__section") {
                    text(class = "kirin-shortcuts__heading") {{tr!("shortcuts-fixed-section")}}
                    for entry in move || fixed_rows.get(), key = |entry: &(String, _)| entry.0.clone() {
                        row(class = "kirin-shortcuts__fixed") {
                            box(class = "kirin-shortcuts__fixed-keys") { Kbd {{entry.0.clone()}} }
                            text(class = "kirin-shortcuts__fixed-what") {{entry.1}}
                        }
                    }
                }
            }
            if move || shown.with(Vec::is_empty) && fixed_rows.with(Vec::is_empty) {
                text(class = "kirin-hint") {{tr!("shortcuts-no-matches")}}
            }
        }
    }
}
