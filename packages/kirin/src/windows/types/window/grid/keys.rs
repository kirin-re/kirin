//! Layout table keys.
//!
//! The layout table handles key presses both while the cursor moves and while a cell is edited.

use zgui::prelude::*;

use super::super::model::Model;
use super::Move;

impl Model {
    /// Handles a key press on the table while no cell is being edited.
    ///
    /// Returns `true` if the table used the key.
    pub(crate) fn grid_key(self, ev: &EventCx<'_, events::KeyDown>) -> bool {
        if self.grid.editing.get_untracked().is_some() {
            return false;
        }
        let modifiers = ev.modifiers;
        let primary = modifiers.primary();
        let plain = !modifiers.control() && !modifiers.alt() && !modifiers.meta();
        let shift = modifiers.shift();
        match &ev.key {
            Key::Named(NamedKey::ArrowUp) if modifiers.alt() => self.move_item(-1),
            Key::Named(NamedKey::ArrowDown) if modifiers.alt() => self.move_item(1),
            Key::Named(key @ (NamedKey::ArrowUp | NamedKey::ArrowDown)) if plain && shift => {
                if self.grid.marks.with_untracked(|m| m.anchor.is_none()) {
                    let anchor = self.grid.cursor.get_untracked().map(|c| c.key);
                    self.grid.marks.update(|m| m.anchor = anchor);
                }
                self.step(if *key == NamedKey::ArrowUp {
                    Move::Up
                } else {
                    Move::Down
                });
                self.extend_marks();
            }
            Key::Named(key @ (NamedKey::ArrowUp | NamedKey::ArrowDown)) if plain => {
                self.grid.marks.update(super::Marks::clear);
                self.step(if *key == NamedKey::ArrowUp {
                    Move::Up
                } else {
                    Move::Down
                });
            }
            Key::Named(NamedKey::ArrowLeft) if plain && !shift => self.step(Move::Left),
            Key::Named(NamedKey::ArrowRight) if plain && !shift => self.step(Move::Right),
            Key::Named(NamedKey::Tab) if plain && shift => self.step(Move::Left),
            Key::Named(NamedKey::Tab) if plain => self.step(Move::Right),
            Key::Named(NamedKey::Enter | NamedKey::F2) if plain && !shift => self.start_edit(None),
            Key::Named(NamedKey::Delete | NamedKey::Backspace)
                if plain && !shift && !self.selection().is_empty() =>
            {
                self.remove_item()
            }
            _ if primary && !modifiers.alt() && ev.key_without_modifiers.as_str() == Some("a") => {
                self.select_all_rows()
            }
            _ if primary && !modifiers.alt() && ev.key_without_modifiers.as_str() == Some("c") => {
                self.copy_rows()
            }
            key => {
                let Some(text) = key
                    .inserted_text()
                    .filter(|t| plain && !t.is_empty() && !t.chars().any(char::is_control))
                else {
                    return false;
                };
                if self.grid.cursor.get_untracked().is_none() {
                    self.step(Move::Stay);
                }
                self.start_edit(Some(text.to_owned()));
            }
        }
        true
    }

    /// Handles a key press in the cell being edited after the field has handled it.
    ///
    /// Returns `true` if the key was used.
    pub(crate) fn cell_key(self, ev: &EventCx<'_, events::KeyDown>) -> bool {
        let modifiers = ev.modifiers;
        if modifiers.control() || modifiers.alt() || modifiers.meta() {
            return false;
        }
        let shift = modifiers.shift();
        let step = match &ev.key {
            Key::Named(NamedKey::Escape) => {
                self.cancel_edit();
                return true;
            }
            Key::Named(NamedKey::Tab) if shift => Move::Left,
            Key::Named(NamedKey::Tab) => Move::Right,
            Key::Named(NamedKey::Enter) if shift => Move::Up,
            Key::Named(NamedKey::Enter) => Move::Down,
            Key::Named(NamedKey::ArrowUp) => Move::Up,
            Key::Named(NamedKey::ArrowDown) => Move::Down,
            _ => return false,
        };
        self.commit_edit(step);
        true
    }
}
