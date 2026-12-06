//! Vertical scroll state of the listing. It records the top of the listing, and whether a saved
//! position is still waiting for its row to exist.

use super::viewport::Position;

#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Scroll {
    /// The position at the top edge.
    pub top: Position,
    /// Controls whether a saved position waits for an address the listing does not hold yet.
    ///
    /// The map is still being composed, so the saved position is kept rather than saving row zero
    /// over it.
    waiting: bool,
}

impl Scroll {
    /// Returns true if a restore is waiting for its row.
    pub fn pending(&self) -> bool {
        self.waiting
    }

    /// Keeps the saved address until the listing can resolve it.
    pub fn wait_for_row(&mut self) {
        self.waiting = true;
    }

    /// Gives up a waiting restore, as the user scrolled or navigated.
    ///
    /// Returns true if a restore was waiting.
    pub fn cancel_restore(&mut self) -> bool {
        std::mem::take(&mut self.waiting)
    }

    /// Moves the top, ending any waiting restore.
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
