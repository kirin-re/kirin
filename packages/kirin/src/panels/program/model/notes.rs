//! Analysis notes of a program view (e.g. coverage and diagnostics).
//!
//! Each note appears once, in the order in which it arrived.

use kirin_core::note::Note;
use std::collections::HashSet;
use std::sync::{Arc, Weak};

/// Analysis notes of a view in arrival order and without duplicates.
#[derive(Clone, Default)]
pub struct Notes {
    list: Vec<Note>,
    /// Set of the notes in `list`. `extend` checks it before adding a note.
    seen: HashSet<Note>,
    /// Shared note list that was merged last so that merging it again costs only a pointer
    /// comparison.
    merged: Option<Weak<Vec<Note>>>,
}

impl Notes {
    /// Creates a note list that contains `notes` without duplicates.
    pub fn new(notes: Vec<Note>) -> Self {
        let mut this = Self::default();
        this.extend(notes);
        this
    }

    /// Returns the notes in arrival order.
    pub fn list(&self) -> &[Note] {
        &self.list
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    /// Adds the notes not seen before and returns `true` if any were added.
    pub fn extend(&mut self, notes: impl IntoIterator<Item = Note>) -> bool {
        let before = self.list.len();
        for note in notes {
            if self.seen.insert(note.clone()) {
                self.list.push(note);
            }
        }
        self.list.len() != before
    }

    /// Merges a shared note list unless it is the one that was merged last.
    ///
    /// Returns `true` if the list was merged.
    pub fn merge_shared(&mut self, notes: &Arc<Vec<Note>>) -> bool {
        let current = Arc::downgrade(notes);
        if self
            .merged
            .as_ref()
            .is_some_and(|previous| previous.ptr_eq(&current))
        {
            return false;
        }
        self.merged = Some(current);
        self.extend(notes.iter().cloned());
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(text: &str) -> Note {
        Note::Engine(text.to_owned())
    }

    #[test]
    fn notes_are_kept_once_in_arrival_order() {
        let mut notes = Notes::new(vec![note("a"), note("b"), note("a")]);
        assert_eq!(notes.list(), [note("a"), note("b")]);
        assert!(notes.extend([note("c")]));
        assert!(!notes.extend([note("c")]));
        assert_eq!(notes.list()[2], note("c"));
    }

    #[test]
    fn a_shared_list_is_merged_once_until_it_is_replaced() {
        let mut notes = Notes::default();
        let shared = Arc::new(vec![note("x")]);
        assert!(notes.merge_shared(&shared));
        assert!(!notes.merge_shared(&shared));
        let mut copy = (*shared).clone();
        copy.push(note("y"));
        let replaced = Arc::new(copy);
        assert!(notes.merge_shared(&replaced));
        assert_eq!(notes.list(), [note("x"), note("y")]);
    }
}
