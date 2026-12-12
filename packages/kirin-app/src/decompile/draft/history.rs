//! Undo history of draft fields.
//!
//! Kirin records the undo and redo steps of a draft field separately from the UI text buffer.
//!
//! Consecutive single-character typing within a short pause is grouped into one change.

use std::{
    collections::VecDeque,
    ops::Range,
    time::{Duration, Instant},
};

// One edit of the field value, with the state that undo and redo need to restore it.
#[derive(Clone, Debug)]
struct Change {
    before: String,
    after: String,
    // Byte range in `before` that the change replaced. Undo selects it again.
    selection: Range<usize>,
    // Byte offset in `after` just past the inserted text. Redo places the caret there.
    cursor: usize,
    // If true, the change inserted a single typed character, so later typing can join it.
    typing: bool,
    at: Instant,
}

/// Undo and redo stacks of the changes made to one draft field.
#[derive(Clone, Debug, Default)]
pub(super) struct History {
    undo: VecDeque<Change>,
    redo: Vec<Change>,
}

impl History {
    /// Records a change of the field value from `before` to `after` and clears the redo steps.
    pub fn record(&mut self, before: &str, after: &str) {
        self.record_at(before, after, Instant::now());
    }

    fn record_at(&mut self, before: &str, after: &str, at: Instant) {
        if before == after {
            return;
        }

        let start = before
            .chars()
            .zip(after.chars())
            .take_while(|(a, b)| a == b)
            .map(|(c, _)| c.len_utf8())
            .sum::<usize>();
        let suffix = before[start..]
            .chars()
            .rev()
            .zip(after[start..].chars().rev())
            .take_while(|(a, b)| a == b)
            .map(|(c, _)| c.len_utf8())
            .sum::<usize>();
        let end = before.len() - suffix;
        let cursor = after.len() - suffix;
        let inserted = &after[start..cursor];
        let typing = inserted.chars().count() == 1 && !inserted.chars().any(char::is_control);

        self.redo.clear();
        if let Some(last) = self.undo.back_mut()
            && last.typing
            && typing
            && start == end
            && start == last.cursor
            && at.duration_since(last.at) < Duration::from_millis(750)
        {
            last.after = after.into();
            last.cursor = cursor;
            last.at = at;
        } else {
            self.undo.push_back(Change {
                before: before.into(),
                after: after.into(),
                selection: start..end,
                cursor,
                typing,
                at,
            });
        }

        // Cancel restores the original text from `Draft`, so the oldest entries are not needed.
        // The limits cap memory use when a user pastes maximum-size comments repeatedly.
        while self.undo.len() > 128
            || self
                .undo
                .iter()
                .map(|change| change.before.len() + change.after.len())
                .sum::<usize>()
                > 1024 * 1024
        {
            self.undo.pop_front();
        }
    }

    /// Returns the value before the last change, with the range to select in it.
    pub fn undo(&mut self) -> Option<(String, Range<usize>)> {
        let mut change = self.undo.pop_back()?;
        change.typing = false;
        let result = (change.before.clone(), change.selection.clone());
        self.redo.push(change);
        Some(result)
    }

    /// Returns the value after the last undone change, with the caret position in it.
    pub fn redo(&mut self) -> Option<(String, Range<usize>)> {
        let change = self.redo.pop()?;
        let result = (change.after.clone(), change.cursor..change.cursor);
        self.undo.push_back(change);
        Some(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_groups_but_paste_pause_and_branching_are_separate() {
        let mut history = History::default();
        let at = Instant::now();
        history.record_at("old", "n", at);
        history.record_at("n", "ne", at + Duration::from_millis(10));
        history.record_at("ne", "new", at + Duration::from_millis(20));
        history.record_at("new", "new_name", at + Duration::from_millis(30));
        assert_eq!(history.undo(), Some(("new".into(), 3..3)));
        assert_eq!(history.undo(), Some(("old".into(), 0..3)));
        assert_eq!(history.redo(), Some(("new".into(), 3..3)));
        history.record_at("new", "newX", at + Duration::from_secs(1));
        assert!(history.redo().is_none());
        assert_eq!(history.undo(), Some(("new".into(), 3..3)));
    }

    #[test]
    fn unicode_selections_and_history_storage_are_bounded() {
        let mut history = History::default();
        history.record("αβ", "αγ");
        assert_eq!(history.undo(), Some(("αβ".into(), 2..4)));
        assert_eq!(history.redo(), Some(("αγ".into(), 4..4)));
        let mut old = "a".repeat(65536);

        for _ in 0..150 {
            let next = if old.starts_with('a') { "b" } else { "a" }.repeat(65536);
            history.record(&old, &next);
            old = next;
        }
        assert!(
            history
                .undo
                .iter()
                .map(|c| c.before.len() + c.after.len())
                .sum::<usize>()
                <= 1024 * 1024
        );
    }
}
