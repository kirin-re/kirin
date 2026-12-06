//! Analysis notes for a view, such as coverage and diagnostics. Each note is kept once, in the
//! order it arrived.

use std::collections::HashSet;
use std::sync::{Arc, Weak};

#[derive(Clone, Default)]
pub struct Notes {
    list: Vec<String>,
    seen: HashSet<String>,
    /// The shared note list last merged, so unchanged frames cost a pointer comparison.
    merged: Option<Weak<Vec<String>>>,
}

impl Notes {
    pub fn new(notes: Vec<String>) -> Self {
        let mut this = Self::default();
        this.extend(notes);
        this
    }

    pub fn list(&self) -> &[String] {
        &self.list
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    /// Adds the notes not seen before. Says whether any were.
    pub fn extend(&mut self, notes: impl IntoIterator<Item = String>) -> bool {
        let before = self.list.len();
        for note in notes {
            if self.seen.insert(note.clone()) {
                self.list.push(note);
            }
        }
        self.list.len() != before
    }

    /// Adds a decoding failure.
    pub fn decode_error(&mut self, address: u64, error: &str) -> bool {
        self.extend([format!("Decoding at 0x{address:x} failed: {error}")])
    }

    /// Merges a shared note list unless it is the one merged last. Says whether it was new.
    pub fn merge_shared(&mut self, notes: &Arc<Vec<String>>) -> bool {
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

    #[test]
    fn notes_are_kept_once_in_arrival_order() {
        let mut notes = Notes::new(vec!["a".into(), "b".into(), "a".into()]);
        assert_eq!(notes.list(), ["a", "b"]);
        assert!(notes.decode_error(0x10, "bad"));
        assert!(!notes.decode_error(0x10, "bad"));
        assert_eq!(notes.list()[2], "Decoding at 0x10 failed: bad");
    }

    #[test]
    fn a_shared_list_is_merged_once_until_it_is_replaced() {
        let mut notes = Notes::default();
        let shared = Arc::new(vec!["x".to_owned()]);
        assert!(notes.merge_shared(&shared));
        assert!(!notes.merge_shared(&shared));
        let mut copy = (*shared).clone();
        copy.push("y".into());
        let replaced = Arc::new(copy);
        assert!(notes.merge_shared(&replaced));
        assert_eq!(notes.list(), ["x", "y"]);
    }
}
