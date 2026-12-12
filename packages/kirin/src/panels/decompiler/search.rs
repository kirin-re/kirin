//! Find in decompiled text.
//!
//! The find bar searches the decompiled text for a query and steps between the matches.

use std::ops::Range;

use zgui::prelude::*;

use crate::panels::decompiler::model::Decompiler;

/// Maximum number of matches that [`matches()`] returns for one query.
const LIMIT: usize = 10_000;

/// Returns the byte ranges where `query` occurs in `text`. ASCII case is ignored.
pub(crate) fn matches(text: &str, query: &str) -> Vec<Range<usize>> {
    if query.is_empty() {
        return Vec::new();
    }
    let haystack = text.to_ascii_lowercase();
    let needle = query.to_ascii_lowercase();
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = haystack[from..].find(&needle) {
        let start = from + at;
        found.push(start..start + needle.len());
        if found.len() == LIMIT {
            break;
        }
        from = start + needle.len().max(1);
        while from < haystack.len() && !haystack.is_char_boundary(from) {
            from += 1;
        }
        if from >= haystack.len() {
            break;
        }
    }
    found
}

/// Returns the match to go to from `cursor`.
///
/// A forward step goes to the first match at or after `cursor`. A backward step goes to the last
/// match before it. Both wrap around the ends of `found`.
pub(crate) fn step(found: &[Range<usize>], cursor: usize, forward: bool) -> Option<usize> {
    if found.is_empty() {
        return None;
    }
    Some(if forward {
        found
            .iter()
            .position(|range| range.start >= cursor)
            .unwrap_or(0)
    } else {
        found
            .iter()
            .rposition(|range| range.start < cursor)
            .unwrap_or(found.len() - 1)
    })
}

impl Decompiler {
    /// Opens the find bar when the code has a result to search.
    ///
    /// The bar takes the keyboard focus when it appears.
    pub(crate) fn open_search(self) {
        if self.result.with_untracked(Option::is_some) {
            self.search_open.set(true);
        }
    }

    /// Closes the find bar and returns the keyboard focus to the code.
    pub(crate) fn close_search(self) {
        self.search_open.set(false);
        if let Some(handle) = self.editor.get_untracked() {
            handle.clear_decorations("kirin-search");
            handle.focus();
        }
    }

    /// Selects the next (`forward`) or previous match of the query.
    pub(crate) fn find(self, forward: bool) {
        let query = self.search_query.get_untracked();
        let found = matches(&self.text(), &query);
        let (selection, _) = self.selection.get_untracked();
        let from = if forward {
            selection.end
        } else {
            selection.start
        };
        if let Some(index) = step(&found, from, forward) {
            let range = found[index].clone();
            self.select_text(range, false, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_every_occurrence_ignoring_case() {
        assert_eq!(matches("Ab ab aB", "ab"), [0..2, 3..5, 6..8]);
        assert_eq!(matches("aaa", "aa"), vec![0..2_usize]);
        assert!(matches("abc", "").is_empty());
        assert_eq!(matches("é é", "é"), [0..2, 3..5]);
    }

    #[test]
    fn steps_wrap_around() {
        let found = [0..2, 5..7, 9..11];
        assert_eq!(step(&found, 3, true), Some(1));
        assert_eq!(step(&found, 10, true), Some(0));
        assert_eq!(step(&found, 5, false), Some(0));
        assert_eq!(step(&found, 0, false), Some(2));
        assert_eq!(step(&[], 0, true), None);
    }
}
