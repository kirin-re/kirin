//! Key chord spelling.
//!
//! Kirin converts key presses into the spelling of the binding table (e.g. `secondary-shift-p`,
//! `alt-left`, or `*`).

use kirin_app::keybindings::normalize;
use zgui::prelude::*;

/// Returns the binding-table name of `key`, or `None` if the table has no name for it.
///
/// Modifiers have no name, so they are never bound.
pub fn named(key: NamedKey) -> Option<&'static str> {
    Some(match key {
        NamedKey::Enter => "enter",
        NamedKey::Tab => "tab",
        NamedKey::Space => "space",
        NamedKey::Escape => "escape",
        NamedKey::Backspace => "backspace",
        NamedKey::Delete => "delete",
        NamedKey::Insert => "insert",
        NamedKey::ArrowLeft => "left",
        NamedKey::ArrowRight => "right",
        NamedKey::ArrowUp => "up",
        NamedKey::ArrowDown => "down",
        NamedKey::Home => "home",
        NamedKey::End => "end",
        NamedKey::PageUp => "pageup",
        NamedKey::PageDown => "pagedown",
        NamedKey::F1 => "f1",
        NamedKey::F2 => "f2",
        NamedKey::F3 => "f3",
        NamedKey::F4 => "f4",
        NamedKey::F5 => "f5",
        NamedKey::F6 => "f6",
        NamedKey::F7 => "f7",
        NamedKey::F8 => "f8",
        NamedKey::F9 => "f9",
        NamedKey::F10 => "f10",
        NamedKey::F11 => "f11",
        NamedKey::F12 => "f12",
        _ => return None,
    })
}

fn prefix(modifiers: Modifiers, shift: bool) -> String {
    let mut out = String::new();
    for (held, name) in [
        (modifiers.control(), "ctrl-"),
        (modifiers.alt(), "alt-"),
        (shift && modifiers.shift(), "shift-"),
        (modifiers.meta(), "super-"),
    ] {
        if held {
            out.push_str(name);
        }
    }
    out
}

fn base(key: &Key) -> Option<String> {
    match key {
        Key::Named(named_key) => named(*named_key).map(str::to_owned),
        Key::Character(text) => {
            let text = text.as_str();
            (text.chars().count() == 1).then(|| text.to_lowercase())
        }
        _ => None,
    }
}

/// Returns every spelling under which `event` could be bound. The most specific spelling comes
/// first.
///
/// - The key with every modifier held (e.g. `shift-8` or `shift-d`).
/// - For a shifted symbol, the symbol itself without Shift (e.g. `*`).
///
/// Spellings are normalized, so `ctrl` becomes `secondary`.
pub fn chords(event: &EventCx<'_, events::KeyDown>) -> Vec<String> {
    let modifiers = event.modifiers;
    let mut out = Vec::new();
    if let Some(key) = base(&event.key_without_modifiers) {
        out.extend(normalize(&format!("{}{key}", prefix(modifiers, true))));
    }
    if modifiers.shift()
        && let Key::Character(text) = &event.key
        && let Some(symbol) = base(&event.key)
        && !text.chars().any(char::is_alphanumeric)
    {
        out.extend(normalize(&format!("{}{symbol}", prefix(modifiers, false))));
    }
    out.dedup();
    out
}
