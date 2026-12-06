//! The Keyboard shortcuts window, opened from Help. It lists every command by menu with its keys,
//! which can be changed here.
//!
//! Changes are saved to `keybindings.json` and apply everywhere straight away. Recording listens in
//! the capture phase, before anything else in the window, so the key being recorded never also runs
//! the command it is bound to.

mod fixed;
mod row;

use std::rc::Rc;

use crate::state::App;
use kirin_app::commands;
use kirin_app::commands::Registry;
use kirin_app::keybindings::{self, Keybindings, display};
use zgui::prelude::*;

use zgui_ui::prelude::*;

use crate::forms::frame::{self, *};
use crate::widgets::alerts::AlertStripProps;
use crate::widgets::filter::FilterProps;

/// Opens the editor, or raises it.
pub fn open(app: App) {
    frame::open(
        app,
        "shortcuts",
        "Keyboard shortcuts",
        (660.0, 640.0),
        || {
            view! { Editor() }
        },
    );
}

/// The editor's current action and the message it shows, shared by its rows.
#[derive(Clone, Copy)]
pub(super) struct State {
    /// The command whose next key is being recorded.
    recording: RwSignal<Option<String>, LocalStorage>,
    /// A note under one command's row after a change: (command, text).
    notice: RwSignal<Option<(String, String)>, LocalStorage>,
    /// Why the shortcuts could not be read or saved.
    problem: RwSignal<Option<String>, LocalStorage>,
}

impl State {
    /// Applies `change` to the shortcuts, saves them, and returns what `change` returned.
    ///
    /// If saving fails, the error is shown as the window's problem.
    fn edit<R>(self, app: App, change: impl FnOnce(&mut Keybindings) -> R) -> R {
        let mut result = None;
        let saved = app.keymap.edit(|bindings| result = Some(change(bindings)));
        self.problem.set(
            saved
                .err()
                .map(|error| format!("Shortcuts could not be saved: {error}")),
        );
        result.expect("the change ran")
    }

    /// Assigns `key` to the command being recorded.
    ///
    /// Notes what the key was taken from and which panel keys it shadows.
    fn recorded(self, app: App, registry: &Registry, key: Option<String>) {
        let Some(command) = self.recording.get_untracked() else {
            return;
        };
        self.recording.set(None);
        let Some(key) = key else {
            return;
        };
        let result = self.edit(app, |bindings| bindings.assign(&command, &key));
        let mut notes = Vec::new();
        match result {
            Ok(taken) => {
                let shown =
                    keybindings::normalize(&key).map_or_else(|| key.clone(), |key| display(&key));
                for other in taken {
                    let label = registry
                        .commands
                        .get(&other)
                        .map_or(other.clone(), |c| c.label.trim_end_matches('…').into());
                    notes.push(format!("{shown} was removed from {label}."));
                }
                let fixed = fixed::uses(&key);
                if !fixed.is_empty() {
                    notes.push(format!(
                        "In program views {shown} also means {}; this shortcut takes precedence there.",
                        fixed.join(", ").to_lowercase()
                    ));
                }
            }
            Err(error) => notes.push(error),
        }
        self.notice
            .set((!notes.is_empty()).then(|| (command, notes.join(" "))));
    }
}

/// Returns the problem with the saved file: keys it holds that cannot be used.
fn unreadable(bindings: &Keybindings) -> Option<String> {
    let invalid = bindings.invalid();
    (!invalid.is_empty()).then(|| {
        format!(
            "Ignored {} unreadable key{} in {}: {}",
            invalid.len(),
            if invalid.len() == 1 { "" } else { "s" },
            keybindings::path().display(),
            invalid
                .iter()
                .map(|(_, key)| format!("“{key}”"))
                .collect::<Vec<_>>()
                .join(", ")
        )
    })
}

/// Returns true for a modifier key. A modifier is never recorded by itself.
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

/// Returns the menus' commands, each menu a section, then the commands in no menu.
fn sections(registry: &Registry) -> Vec<(&'static str, Vec<String>)> {
    let mut sections: Vec<(&'static str, Vec<String>)> = commands::MENUS
        .iter()
        .map(|menu| {
            (
                menu.title,
                menu.ids().into_iter().map(str::to_owned).collect(),
            )
        })
        .collect();
    let in_menus: Vec<String> = sections.iter().flat_map(|(_, ids)| ids.clone()).collect();
    let others = registry
        .commands
        .keys()
        .filter(|id| !in_menus.contains(id))
        .cloned()
        .collect();
    sections.push(("Other commands", others));
    sections
}

/// Returns true if `command` matches the lowercase search `query` by its label, description or
/// keys.
fn matches(command: &kirin_app::commands::Command, keys: &[String], query: &str) -> bool {
    query.is_empty()
        || command.label.to_lowercase().contains(query)
        || command.description.to_lowercase().contains(query)
        || keys
            .iter()
            .any(|key| display(key).to_lowercase().contains(query))
}

/// Creates the rows of a section's commands.
fn command_rows(registry: &Registry, ids: &[String], state: State) -> Vec<AnyView> {
    ids.iter()
        .filter_map(|id| registry.commands.get(id).cloned())
        .map(|command| AnyView::new(view! { row::CommandRow(command = command, state = state) }))
        .collect()
}

#[component]
fn Editor() -> impl IntoView {
    install_stylesheet("kirin-shortcuts", include_str!("shortcuts.css"));
    let app = App::get();
    let registry = Rc::new(commands::builtins());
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

    let record = {
        let registry = Rc::clone(&registry);
        move |ev: &mut EventCx<'_, events::KeyDown>| {
            if state.recording.with_untracked(Option::is_none) || modifier_only(&ev.key) {
                return;
            }
            // Consumed, so it does not also run what it is bound to.
            ev.stop_propagation();
            ev.prevent_default();
            let cancel = is_escape(ev);
            let key = crate::state::keys::chords(ev).into_iter().next();
            state.recorded(app, &registry, (!cancel).then_some(key).flatten());
        }
    };
    let shown = {
        let registry = Rc::clone(&registry);
        Signal::derive_local(move || {
            let query = query.get().trim().to_lowercase();
            let bindings = app.keymap.overrides.get();
            sections(&registry)
                .into_iter()
                .map(|(title, ids)| {
                    let ids: Vec<String> = ids
                        .into_iter()
                        .filter(|id| {
                            registry
                                .commands
                                .get(id)
                                .is_some_and(|c| matches(c, &bindings.keys(id), &query))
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
        state.edit(app, |bindings| bindings.overrides.clear());
        state.notice.set(None);
        state.recording.set(None);
    };
    let row_registry = Rc::clone(&registry);
    let saved_to = format!("Saved to {}", keybindings::path().display());
    view! {
        FormFrame(title = "Keyboard shortcuts".to_owned()) {
            column(class = "kirin-form__grow", on:key_down:capture = record) {
                FormBody {
                    if move || state.problem.with(Option::is_some) {
                        AlertStrip(
                            tone = crate::widgets::alerts::Tone::Warning,
                            message = Signal::derive_local(move || state.problem.get().unwrap_or_default()),
                            density = crate::widgets::alerts::Density::Compact
                        )
                    }
                    Filter(value = query, node_ref = search, placeholder = "Search shortcuts…")
                    for section in move || shown.get(), key = |section: &(&'static str, Vec<String>)| section.0 {
                        column(class = "kirin-shortcuts__section") {
                            text(class = "kirin-shortcuts__heading") {{section.0}}
                            {command_rows(&row_registry, &section.1, state)}
                        }
                    }
                    if move || fixed_rows.with(|rows| !rows.is_empty()) {
                        column(class = "kirin-shortcuts__section") {
                            text(class = "kirin-shortcuts__heading") {"Program listing (fixed)"}
                            for entry in move || fixed_rows.get(), key = |entry: &(String, &'static str)| entry.0.clone() {
                                row(class = "kirin-shortcuts__fixed") {
                                    box(class = "kirin-shortcuts__fixed-keys") { Kbd {{entry.0.clone()}} }
                                    text(class = "kirin-shortcuts__fixed-what") {{entry.1}}
                                }
                            }
                        }
                    }
                    if move || shown.with(Vec::is_empty) && fixed_rows.with(Vec::is_empty) {
                        text(class = "kirin-hint") {"No command or key matches the search."}
                    }
                }
                FormFooter(start = move || AnyView::new(view! {
                    text(class = "kirin-hint kirin-shortcuts__path kirin-ellipsis") {{saved_to}}
                })) {
                    Button(
                        variant = ButtonVariant::Outline,
                        size = ButtonSize::Sm,
                        disabled = Signal::derive_local(move || !customized()),
                        on:click = reset_all
                    ) {"Reset all"}
                }
            }
        }
    }
}
