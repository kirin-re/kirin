//! The user can select text across rows of the listing and the graph.
//!
//! zgui selects text only in editable fields, so the rows implement selection themselves. A
//! selection consists of two carets. Each caret is a byte offset into a run of text. The *order* of
//! the run is its position in the document (a part of a listing row or the index of a graph
//! instruction, for example).
//!
//! The selection stores no geometry, so scrolling, long jumps, and runs leaving the screen do not
//! affect it. Copying rebuilds the runs that are not mounted from their orders.
//!
//! The click that starts a selection also picks the token under the pointer (a register, a name, or
//! a constant, for example). Every other whole occurrence of that token in view is highlighted.
//!
//! Each run is drawn with `SelectableText`, which uses monospace text. The column under the pointer
//! is therefore the width of the run divided by its number of characters.

mod run;

pub use run::{Links, SelectableTextProps};

use std::collections::BTreeMap;
use std::ops::Range;
use std::rc::Rc;

use zgui::prelude::*;

/// Position in the document, given as the byte `index` within the run at `order`.
///
/// The caret also stores the text of the run, from which copying cuts the selected part.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Caret {
    pub order: u64,
    pub index: usize,
    text: Rc<str>,
}

impl Caret {
    pub fn new(order: u64, index: usize, text: Rc<str>) -> Self {
        Self { order, index, text }
    }
}

/// Distance in orders between the first and last runs at which copying refuses a selection.
///
/// Each listing row has three runs, so this limit is 4,096 rows.
const COPY_RUNS: u64 = 4096 * 3;

/// Maximum text length in bytes that copying accepts.
const COPY_BYTES: usize = 1024 * 1024;

/// Error returned when a selection is too large to copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TooLarge;

/// Text selection of one view.
///
/// The type is `Copy`, and its signals live as long as the owner that created it.
#[derive(Clone, Copy)]
pub struct TextSelection {
    anchor: RwSignal<Option<Caret>, LocalStorage>,
    head: RwSignal<Option<Caret>, LocalStorage>,
    dragging: StoredValue<bool, LocalStorage>,
    /// Token last clicked.
    token: RwSignal<Option<String>, LocalStorage>,
    /// Controls whether the command key is held, which shows links under the pointer.
    command: RwSignal<bool, LocalStorage>,
    /// Text of every mounted run, keyed by order, for copying.
    mounted: StoredValue<BTreeMap<u64, Rc<str>>, LocalStorage>,
}

impl Default for TextSelection {
    fn default() -> Self {
        Self::new()
    }
}

impl TextSelection {
    pub fn new() -> Self {
        Self {
            anchor: RwSignal::new_local(None),
            head: RwSignal::new_local(None),
            dragging: StoredValue::new_local(false),
            token: RwSignal::new_local(None),
            command: RwSignal::new_local(false),
            mounted: StoredValue::new_local(BTreeMap::new()),
        }
    }

    /// Forgets the selection, the highlighted token, and any drag in progress.
    pub fn clear(self) {
        self.anchor.set(None);
        self.head.set(None);
        self.dragging.set_value(false);
        self.token.set(None);
    }

    /// Ends a drag that started in a run.
    ///
    /// Pointer moves carry no button state, so call this on every pointer release in the view and
    /// when the pointer leaves or is cancelled there. The release may land outside every run, or
    /// outside the view.
    pub fn end_drag(self) {
        self.dragging.set_value(false);
    }

    /// Sets whether the command key is held, which underlines the link under the pointer.
    ///
    /// Call this from the key handlers of the view. The pointer handlers of the runs also update
    /// it.
    pub fn set_command(self, held: bool) {
        if self.command.get_untracked() != held {
            self.command.set(held);
        }
    }

    /// Returns the token whose occurrences are highlighted.
    pub fn token(self) -> Option<String> {
        self.token.get()
    }

    /// Returns the selected byte range of run `order`, whose text is `len` bytes long.
    pub fn range(self, order: u64, len: usize) -> Option<Range<usize>> {
        let anchor = self.anchor.get()?;
        let head = self.head.get()?;
        selected_range(&anchor, &head, order, len)
    }

    /// Returns the selected text with runs joined by newlines.
    ///
    /// The first and last runs contribute only their selected parts. The runs between them come
    /// from the mounted runs, or from `missing(order)` when a run is not mounted.
    ///
    /// Returns `Ok(None)` if nothing is selected.
    ///
    /// # Errors
    ///
    /// Returns `TooLarge` if the selection spans [`COPY_RUNS`] runs or more, or if the text exceeds
    /// [`COPY_BYTES`].
    pub fn copy_text(
        self,
        mut missing: impl FnMut(u64) -> Option<String>,
    ) -> Result<Option<String>, TooLarge> {
        let (Some(anchor), Some(head)) = (self.anchor.get_untracked(), self.head.get_untracked())
        else {
            return Ok(None);
        };
        if anchor == head {
            return Ok(None);
        }
        let (first, last) = ordered(&anchor, &head);
        if last.order - first.order >= COPY_RUNS {
            return Err(TooLarge);
        }
        self.mounted.with_value(|mounted| {
            let mut text = String::new();
            for order in first.order..=last.order {
                let part = if order == first.order || order == last.order {
                    let source = if order == first.order {
                        &first.text
                    } else {
                        &last.text
                    };
                    selected_range(first, last, order, source.len())
                        .map(|range| source[range].to_owned())
                } else if let Some(run) = mounted.get(&order) {
                    Some(run.to_string())
                } else {
                    missing(order)
                };
                let Some(part) = part.filter(|part| !part.is_empty()) else {
                    continue;
                };
                if text.len() + part.len() + 1 > COPY_BYTES {
                    return Err(TooLarge);
                }
                if !text.is_empty() {
                    text.push('\n');
                }
                text.push_str(&part);
            }
            Ok(Some(text))
        })
    }

    fn mount(self, order: u64, text: Rc<str>) {
        self.mounted.update_value(|m| {
            m.insert(order, text);
        });
    }

    fn unmount(self, order: u64, text: &Rc<str>) {
        self.mounted.try_update_value(|m| {
            if m.get(&order).is_some_and(|t| Rc::ptr_eq(t, text)) {
                m.remove(&order);
            }
        });
    }

    fn press(self, caret: Caret, extend: bool, token: Option<String>) {
        if extend && self.anchor.get_untracked().is_some() {
            self.head.set(Some(caret));
        } else {
            self.anchor.set(Some(caret.clone()));
            self.head.set(Some(caret));
        }
        self.dragging.set_value(true);
        if self.token.get_untracked() != token {
            self.token.set(token);
        }
    }

    fn drag(self, caret: Caret) {
        if self.dragging.get_value() && self.head.with_untracked(|h| h.as_ref() != Some(&caret)) {
            self.head.set(Some(caret));
        }
    }

    fn command_held(self) -> bool {
        self.command.get()
    }
}

/// Returns the two carets in document order.
fn ordered<'a>(a: &'a Caret, b: &'a Caret) -> (&'a Caret, &'a Caret) {
    if (a.order, a.index) <= (b.order, b.index) {
        (a, b)
    } else {
        (b, a)
    }
}

/// Returns the bytes of run `order` between two carets. `len` is the length of the run.
fn selected_range(a: &Caret, b: &Caret, order: u64, len: usize) -> Option<Range<usize>> {
    let (first, last) = ordered(a, b);
    if order < first.order || order > last.order || first == last {
        return None;
    }
    let start = if order == first.order {
        first.index.min(len)
    } else {
        0
    };
    let end = if order == last.order {
        last.index.min(len)
    } else {
        len
    };
    (start < end).then_some(start..end)
}

fn is_token_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$' | '.' | '@')
}

/// Returns the token in `text` that contains byte `index`, or `None` if there is none.
pub fn token_at(text: &str, index: usize) -> Option<&str> {
    let index = index.min(text.len());
    let start = text[..index]
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_token_char(*c))
        .last()
        .map_or(index, |(i, _)| i);
    let end = text[index..]
        .char_indices()
        .find(|(_, c)| !is_token_char(*c))
        .map_or(text.len(), |(i, _)| index + i);
    let token = text[start..end].trim_matches('.');
    (!token.is_empty()).then_some(token)
}

/// Returns the whole-token occurrences of `token` in `text`.
pub fn occurrences(text: &str, token: &str) -> Vec<Range<usize>> {
    text.match_indices(token)
        .map(|(start, _)| start..start + token.len())
        .filter(|range| {
            !text[..range.start].ends_with(is_token_char)
                && !text[range.end..].starts_with(is_token_char)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_whole_words() {
        let line = "MOV        RAX,qword ptr [RAX + 0x10]";
        assert_eq!(token_at(line, 12), Some("RAX"));
        assert_eq!(token_at(line, 33), Some("0x10"));
        assert_eq!(token_at(line, 6), None);
        assert_eq!(occurrences(line, "RAX"), vec![11..14, 26..29]);
        assert!(occurrences("EAX,RAX", "AX").is_empty());
    }

    fn caret(order: u64, index: usize, text: &str) -> Caret {
        Caret::new(order, index, text.into())
    }

    #[test]
    fn carets_select_partial_ends_and_whole_runs_between() {
        let (a, b) = (caret(4, 6, "mov rax, rbx"), caret(2, 3, "push rbp"));
        assert_eq!(selected_range(&a, &b, 2, 8), Some(3..8));
        assert_eq!(selected_range(&a, &b, 3, 5), Some(0..5));
        assert_eq!(selected_range(&a, &b, 4, 12), Some(0..6));
        assert_eq!(selected_range(&a, &b, 5, 12), None);
        let (c, d) = (caret(7, 9, "x"), caret(7, 2, "x"));
        assert_eq!(selected_range(&c, &d, 7, 12), Some(2..9));
        assert_eq!(selected_range(&c, &c, 7, 12), None);
    }

    #[test]
    fn copying_rebuilds_runs_that_are_not_mounted() {
        let _ = zgui::reactive::install();
        let owner = zgui::reactive::Mounted::new();
        owner.with(|| {
            let selection = TextSelection::new();
            assert_eq!(selection.copy_text(|_| None), Ok(None));
            selection.mount(11, "mounted".into());
            selection.press(caret(10, 5, "push rbp"), false, None);
            selection.drag(caret(13, 3, "ret"));
            let text = selection.copy_text(|order| Some(format!("row {order}")));
            assert_eq!(text, Ok(Some("rbp\nmounted\nrow 12\nret".into())));
            selection.end_drag();
            selection.drag(caret(20_000, 0, "far"));
            assert_eq!(
                selection.copy_text(|_| None),
                Ok(Some("rbp\nmounted\nret".into()))
            );
            selection.press(caret(0, 0, "a"), true, None);
            selection.drag(caret(20_000, 1, "far"));
            assert_eq!(selection.copy_text(|_| None), Err(TooLarge));
            selection.clear();
            assert_eq!(selection.copy_text(|_| None), Ok(None));
        });
        owner.unmount();
    }
}
