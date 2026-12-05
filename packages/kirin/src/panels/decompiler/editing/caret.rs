//! Preserves the caret or selection inside an identifier when the decompiler text refreshes.

use std::ops::Range;

/// Selection endpoint inside an identifier, counted in characters from its start.
///
/// `End` stays at the end of the identifier even when the name changes length.
#[derive(Clone, Copy)]
enum Boundary {
    Character(usize),
    End,
}

pub(super) struct Selection {
    start: Boundary,
    end: Boundary,
    pub reversed: bool,
}

impl Selection {
    /// Captures `selection` relative to the identifier `name` that spans `field`.
    ///
    /// # Returns
    ///
    /// Returns `None` if the selection leaves the field or splits a character.
    pub fn capture(
        name: &str,
        field: Range<usize>,
        selection: Range<usize>,
        reversed: bool,
    ) -> Option<Self> {
        if selection.start < field.start
            || selection.end > field.end
            || selection.start > selection.end
        {
            return None;
        }
        let boundary = |position: usize| {
            let offset = position.checked_sub(field.start)?;

            if offset == name.len() {
                Some(Boundary::End)
            } else {
                Some(Boundary::Character(name.get(..offset)?.chars().count()))
            }
        };
        Some(Self {
            start: boundary(selection.start)?,
            end: boundary(selection.end)?,
            reversed: reversed && !selection.is_empty(),
        })
    }

    /// Returns the byte range of the captured selection in the identifier at `field`.
    ///
    /// Character offsets past the end of a shortened name clamp to its end.
    pub fn restore(&self, document: &str, field: Range<usize>) -> Option<Range<usize>> {
        let name = document.get(field.clone())?;
        let position = |boundary| {
            field.start
                + match boundary {
                    Boundary::End => name.len(),
                    Boundary::Character(index) => name
                        .char_indices()
                        .nth(index)
                        .map_or(name.len(), |(at, _)| at),
                }
        };
        Some(position(self.start)..position(self.end))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn end_caret_follows_the_renamed_identifier_when_declarations_move() {
        let selection = Selection::capture("z_last", 10..16, 16..16, false).unwrap();
        let output = "long other;\nlong z_last;";
        let start = output.find("z_last").unwrap();
        assert_eq!(
            selection.restore(output, start..start + 6),
            Some(start + 6..start + 6)
        );
    }

    #[test]
    fn middle_selection_preserves_unicode_character_offsets_and_direction() {
        let selection = Selection::capture("α日本tail", 20..32, 22..28, true).unwrap();
        let output = "fn pkg::読み込み()";
        let start = output.find("pkg::").unwrap();

        // The selected second through third characters remain relative to the
        // new token, regardless of changed UTF-8 widths or document position.
        assert_eq!(
            selection.restore(output, start..output.len() - 2),
            Some(start + 1..start + 3)
        );
        assert!(selection.reversed);
    }

    #[test]
    fn printer_shortening_clamps_without_splitting_unicode_or_selecting_code() {
        let middle = Selection::capture("long_name", 0..9, 6..6, false).unwrap();
        assert_eq!(middle.restore("λ()", 0..2), Some(2..2));
        let end = Selection::capture("name", 10..14, 14..14, false).unwrap();
        assert_eq!(end.restore("name_1()", 0..6), Some(6..6));
        assert!(Selection::capture("name", 10..14, 9..12, false).is_none());
        assert!(Selection::capture("λ", 0..2, 1..1, false).is_none());
    }
}
