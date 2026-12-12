//! Inline edits of one field in decompiler output.
//!
//! A draft is an inline edit of one field in an immutable decompiler document.
//!
//! The field is a name, label, comment, or declaration. Each draft has its own undo history.

mod history;

use std::ops::Range;

/// Kind of field that a draft edits.
///
/// `Draft::validate_commit` checks the field text according to its kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldKind {
    /// Local variable name.
    Name,

    /// Symbol label. It need not be a C identifier.
    Label,

    /// Comment text. It may have several lines.
    Comment,

    /// Prototype or local declaration, in which types and names are edited together.
    Declaration,
}

/// Edit in progress on a single field of a decompiler document.
///
/// The draft does not change the text before or after the field.
#[derive(Clone, Debug)]
pub struct Draft {
    kind: FieldKind,
    prefix: String,
    suffix: String,
    original: String,
    value: String,
    history: history::History,
}

impl Draft {
    /// Starts a draft of the `field` byte range in `document`.
    ///
    /// # Errors
    ///
    /// Returns an error if `field` is out of bounds or not on character boundaries.
    pub fn new(document: &str, field: Range<usize>, kind: FieldKind) -> Result<Self, &'static str> {
        let original = document
            .get(field.clone())
            .ok_or("Invalid editable field")?;
        Ok(Self {
            kind,
            prefix: document[..field.start].into(),
            suffix: document[field.end..].into(),
            original: original.into(),
            value: original.into(),
            history: Default::default(),
        })
    }

    /// Returns the byte range of the field in the current draft document.
    pub fn range(&self) -> Range<usize> {
        self.prefix.len()..self.prefix.len() + self.value.len()
    }

    /// Returns the field text as it was when this draft began.
    pub fn original_value(&self) -> &str {
        &self.original
    }

    /// Returns the current field text.
    pub fn value(&self) -> &str {
        &self.value
    }

    /// Returns the byte lengths of the text before and after the field.
    ///
    /// Edits never change these lengths.
    pub fn fixed_lengths(&self) -> (usize, usize) {
        (self.prefix.len(), self.suffix.len())
    }

    /// Returns `true` if the field text differs from the original.
    pub fn changed(&self) -> bool {
        self.original != self.value
    }

    /// Translates a protected span from the original document into the draft document.
    ///
    /// # Returns
    ///
    /// Returns `None` in these cases:
    ///
    /// - The span overlaps the field.
    /// - The span is out of bounds.
    /// - The span does not fall on character boundaries.
    pub fn unchanged_range(&self, range: Range<usize>) -> Option<Range<usize>> {
        if range.start > range.end {
            return None;
        }
        let start = self.prefix.len();
        let end = start + self.original.len();
        if range.end <= start {
            self.prefix.get(range.clone()).map(|_| range)
        } else if range.start >= end {
            let suffix = range.start - end..range.end - end;
            self.suffix.get(suffix.clone())?;
            let shifted = self.range().end;
            Some(shifted + suffix.start..shifted + suffix.end)
        } else {
            None
        }
    }

    /// Returns the full document with the current field text.
    pub fn document(&self) -> String {
        format!("{}{}{}", self.prefix, self.value, self.suffix)
    }

    /// Returns `true` if `selection` in the proposed `document` lies inside the field.
    ///
    /// Checking the proposed text alone cannot always show whether an edit is at a boundary or
    /// inside the field. When the text next to the field is the same whitespace, deleting one
    /// space gives the same document either way. The check then uses the caret position to tell
    /// the two cases apart.
    pub fn contains_proposed_selection(&self, document: &str, selection: Range<usize>) -> bool {
        let Some(value) = document
            .strip_prefix(&self.prefix)
            .and_then(|text| text.strip_suffix(&self.suffix))
        else {
            return false;
        };
        let start = self.prefix.len();
        let end = start + value.len();
        selection.start <= selection.end
            && selection.start >= start
            && selection.end <= end
            && document.is_char_boundary(selection.start)
            && document.is_char_boundary(selection.end)
    }

    /// Accepts a proposed document if it changes only this field.
    ///
    /// Whole-document proposals come from typing, pasting, IME replacement, and native undo.
    ///
    /// # Errors
    ///
    /// Returns an error in these cases:
    ///
    /// - The proposal changes text outside the field.
    /// - The field would be longer than 64 KiB.
    /// - The proposal puts a control character into a field other than a comment.
    ///
    /// A rejected proposal leaves the draft unchanged. The UI must restore or reject its buffer
    /// edit.
    pub fn accept_document(&mut self, document: &str) -> Result<(), &'static str> {
        let value = document
            .strip_prefix(&self.prefix)
            .and_then(|s| s.strip_suffix(&self.suffix))
            .ok_or("Only the active name, comment or declaration can be edited")?;
        if value.len() > 65536 {
            return Err("Annotation exceeds 64 KiB");
        }
        if self.kind != FieldKind::Comment && value.chars().any(char::is_control) {
            return Err("A name must stay on one line");
        }
        self.history.record(&self.value, value);
        self.value = value.into();
        Ok(())
    }

    /// Undoes the last field transaction.
    ///
    /// Returns the range to select in document offsets, or `None` if there is nothing to
    /// undo.
    pub fn undo(&mut self) -> Option<Range<usize>> {
        let (value, selection) = self.history.undo()?;
        self.value = value;
        Some(self.prefix.len() + selection.start..self.prefix.len() + selection.end)
    }

    /// Redoes the last undone field transaction.
    ///
    /// Returns the caret position in document offsets, or `None` if there is nothing to
    /// redo.
    pub fn redo(&mut self) -> Option<Range<usize>> {
        let (value, selection) = self.history.redo()?;
        self.value = value;
        Some(self.prefix.len() + selection.start..self.prefix.len() + selection.end)
    }

    /// Checks that the field text can be committed.
    ///
    /// Invalid text is not discarded, so the user can repair it after a failed check. The engine
    /// can still reject a name that passes this check.
    ///
    /// # Errors
    ///
    /// Returns a user-facing message that explains why the text cannot be committed.
    pub fn validate_commit(&self) -> Result<(), &'static str> {
        match self.kind {
            FieldKind::Name => super::labels::validate_local_label(&self.value)?,
            FieldKind::Label => super::labels::validate_label(&self.value)?,
            FieldKind::Comment => {}
            FieldKind::Declaration => {
                if self.value.trim().is_empty() {
                    return Err("Write a declaration, such as struct Node *list");
                }
            }
        }
        Ok(())
    }

    /// Returns the original document and discards the edit.
    pub fn cancel(&self) -> String {
        format!("{}{}{}", self.prefix, self.original, self.suffix)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbol_label_drafts_do_not_use_local_directive_syntax() {
        for label in [
            "read_line.part.0",
            "pkg::読み込み",
            "operator new",
            "return",
        ] {
            let mut draft = Draft::new("helper()", 0..6, FieldKind::Label).unwrap();
            draft.accept_document(&format!("{label}()")).unwrap();
            assert!(draft.validate_commit().is_ok());
            assert_eq!(draft.value(), label);
            draft.undo().unwrap();
            assert_eq!(draft.value(), "helper");
            draft.redo().unwrap();
            assert_eq!(draft.value(), label);
        }
        let mut draft = Draft::new("helper()", 0..6, FieldKind::Label).unwrap();
        assert!(draft.accept_document("bad\nlabel()").is_err());
        draft.accept_document("()").unwrap();
        assert!(draft.validate_commit().is_err());
    }

    #[test]
    fn draft_changes_one_occurrence_and_preserves_protected_text() {
        let code = "// λ\nvalue = value + 1;";
        let start = code.find("value").unwrap();
        let mut draft = Draft::new(code, start..start + 5, FieldKind::Name).unwrap();
        draft.accept_document("// λ\ncount = value + 1;").unwrap();
        assert_eq!(draft.value(), "count");
        assert_eq!(draft.original_value(), "value");
        assert!(draft.changed());
        assert!(draft.validate_commit().is_ok());
        assert!(draft.accept_document("// λ\ncount = count + 2;").is_err());
        assert_eq!(draft.document(), "// λ\ncount = value + 1;");
        assert_eq!(draft.cancel(), code);

        // Typing the original text back makes the draft unchanged again.
        draft.accept_document(code).unwrap();
        assert!(!draft.changed());
    }

    #[test]
    fn invalid_name_drafts_show_a_consistent_error_without_losing_text() {
        for name in ["", "two words", " leading", "trailing "] {
            let document = format!("return {name};");
            let mut draft = Draft::new("return value;", 7..12, FieldKind::Name).unwrap();
            draft.accept_document(&document).unwrap();
            assert_eq!(draft.validate_commit(), Err("Enter a valid identifier"));
            assert_eq!(draft.document(), document);
        }
    }

    #[test]
    fn invalid_drafts_survive_failed_commit_and_can_be_repaired() {
        let mut draft = Draft::new("return v1;", 7..9, FieldKind::Name).unwrap();
        draft.accept_document("return ;").unwrap();
        assert!(draft.validate_commit().is_err());
        assert_eq!(draft.document(), "return ;");
        draft.accept_document("return 2 words;").unwrap();
        assert!(draft.validate_commit().is_err());
        assert!(draft.accept_document("return text\ncode;").is_err());
        assert_eq!(draft.value(), "2 words");
        draft.accept_document("return result;").unwrap();
        assert!(draft.validate_commit().is_ok());
        assert_eq!(draft.range(), 7..13);
    }

    #[test]
    fn protected_edits_do_not_erase_undo_and_redo() {
        let mut draft = Draft::new("return value;", 7..12, FieldKind::Name).unwrap();
        draft.accept_document("return renamed;").unwrap();
        assert!(draft.accept_document("return renamed").is_err());
        assert_eq!(draft.undo(), Some(7..12));
        assert_eq!(draft.document(), "return value;");
        assert_eq!(draft.redo(), Some(14..14));
        assert_eq!(draft.document(), "return renamed;");
        draft.undo();
        draft.accept_document("return alternative;").unwrap();
        assert!(draft.redo().is_none());
        assert_eq!(draft.cancel(), "return value;");
    }

    #[test]
    fn multiline_comment_edit_preserves_utf8_and_rejects_cross_field_paste() {
        let code = "call(); /* old */\nreturn;";
        let mut draft = Draft::new(code, 11..14, FieldKind::Comment).unwrap();
        draft
            .accept_document("call(); /* α\nβ */\nreturn;")
            .unwrap();
        assert_eq!(draft.value(), "α\nβ");
        assert!(draft.validate_commit().is_ok());
        assert!(draft.accept_document("other(); /* α */\nreturn;").is_err());
        assert_eq!(draft.cancel(), code);
        assert!(Draft::new("λ", 1..2, FieldKind::Name).is_err());
    }

    #[test]
    fn unchanged_occurrences_follow_growing_shrinking_and_unicode_drafts() {
        let code = "v = v + v; // λ";
        let mut draft = Draft::new(code, 4..5, FieldKind::Name).unwrap();
        draft.accept_document("v = counter + v; // λ").unwrap();
        assert_eq!(draft.unchanged_range(0..1), Some(0..1));
        assert_eq!(draft.unchanged_range(8..9), Some(14..15));
        assert_eq!(draft.unchanged_range(4..5), None);
        assert_eq!(draft.unchanged_range(3..6), None);
        assert_eq!(draft.unchanged_range(14..15), None); // mid-codepoint
        assert_eq!(draft.unchanged_range(0..99), None);
        draft.accept_document("v =  + v; // λ").unwrap();
        assert_eq!(draft.unchanged_range(8..9), Some(7..8));
        let mut comment = Draft::new("/* x */ v", 3..4, FieldKind::Comment).unwrap();
        comment.accept_document("/* α\nβ */ v").unwrap();
        assert_eq!(comment.unchanged_range(8..9), Some(12..13));
    }

    #[test]
    fn repeated_deletion_cannot_move_into_identical_protected_whitespace() {
        let mut draft = Draft::new(
            "generated();  \n    note\nnext();",
            14..23,
            FieldKind::Comment,
        )
        .unwrap();

        while !draft.value().is_empty() {
            let mut proposed = draft.document();
            let end = draft.range().end;
            proposed.remove(end - 1);
            assert!(draft.contains_proposed_selection(&proposed, end - 1..end - 1));
            draft.accept_document(&proposed).unwrap();
        }

        let start = draft.range().start;

        for _ in 0..100 {
            let mut proposed = draft.document();
            proposed.remove(start - 1);
            assert!(!draft.contains_proposed_selection(&proposed, start - 1..start - 1));
            assert_eq!(draft.document(), "generated();  \nnext();");
        }

        let draft = Draft::new("prefix  note suffix", 7..12, FieldKind::Comment).unwrap();

        // Deleting a prefix space and deleting the identical first field space give the same
        // text, so the check needs the caret position.
        assert!(!draft.contains_proposed_selection("prefix note suffix", 6..6));
        assert!(draft.contains_proposed_selection("prefix note suffix", 7..7));
        let draft = Draft::new("a   z", 1..2, FieldKind::Comment).unwrap();
        assert!(!draft.contains_proposed_selection("a  z", 2..2));
        assert!(draft.contains_proposed_selection("a  z", 1..1));
    }
}
