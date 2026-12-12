//! Listing scroll position.
//!
//! The listing tracks its vertical scroll position.
//!
//! A saved position may refer to a row that the listing does not have yet, so the scroll state also
//! has a flag for whether a restore is still waiting for that row.

use super::viewport::Position;

/// Vertical scroll position of the listing. The position can be held while a restore waits for its
/// row.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Scroll {
    /// Position at the top edge.
    pub top: Position,
    /// If true, a restore is waiting for a row that the listing does not have yet.
    ///
    /// A newer listing is still being composed in the background. Until it arrives, the saved
    /// position is kept instead of being replaced with row zero.
    waiting: bool,
}

impl Scroll {
    /// Returns `true` if a restore is waiting for its row.
    pub fn pending(&self) -> bool {
        self.waiting
    }

    /// Marks a restore as waiting for its row. `top` keeps its value until then.
    pub fn wait_for_row(&mut self) {
        self.waiting = true;
    }

    /// Ends a waiting restore, as a user scroll or navigation does.
    ///
    /// Returns `true` if a restore was waiting.
    pub fn cancel_restore(&mut self) -> bool {
        std::mem::take(&mut self.waiting)
    }

    /// Moves the top and ends any waiting restore.
    pub fn set(&mut self, top: Position) {
        self.top = top;
        self.waiting = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unresolved_restore_survives_until_its_row_exists() {
        let mut scroll = Scroll::default();
        scroll.wait_for_row();
        for _ in 0..3 {
            assert!(scroll.pending());
        }
        scroll.set(Position::at(140_000_000));
        assert!(!scroll.pending());
        assert_eq!(scroll.top, Position::at(140_000_000));
    }

    #[test]
    fn user_scroll_or_navigation_supersedes_an_unresolved_restore() {
        let mut scroll = Scroll::default();
        scroll.wait_for_row();
        assert!(scroll.cancel_restore());
        assert!(!scroll.pending());
        assert!(!scroll.cancel_restore());
        scroll.wait_for_row();
        scroll.set(Position::at(10));
        assert!(!scroll.pending());
        assert_eq!(scroll.top, Position::at(10));
    }
}
