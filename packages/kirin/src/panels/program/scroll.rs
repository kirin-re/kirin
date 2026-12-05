//! Translates listing row identities to a bounded GPUI list window.

use gpui_kit::{component::scroll::ScrollbarHandle, *};
use kirin_app::program_view::linear::scroll::{Position, Window as RowWindow};
use std::{cell::Cell, rc::Rc};

#[derive(Clone)]
pub(crate) struct Scroll {
    pub local: UniformListScrollHandle,
    state: Rc<Cell<State>>,
}
#[derive(Clone, Copy, Default)]
struct State {
    window: RowWindow,
    rows: u64,
    height: f32,
    pending: Option<(u64, ScrollStrategy, bool)>,
    position: Option<Position>,
    waiting_for_row: bool,
}
impl std::ops::Deref for Scroll {
    type Target = UniformListScrollHandle;
    fn deref(&self) -> &Self::Target {
        &self.local
    }
}
impl Scroll {
    /// Creates an empty scroll state.
    pub fn new() -> Self {
        Self {
            local: UniformListScrollHandle::new(),
            state: Rc::default(),
        }
    }

    /// Returns the first address shown in the window.
    pub fn origin(&self) -> u64 {
        self.state.get().window.origin()
    }

    /// Returns the current row position of the window.
    pub fn position(&self) -> Position {
        let state = self.state.get();
        if let Some(position) = state.position {
            return position;
        }
        state
            .window
            .position(
                f32::from(-self.local.0.borrow().base_handle.offset().y),
                state.height,
            )
            .unwrap_or_default()
    }

    /// Returns `true` while a restore or scroll is waiting for layout.
    pub fn pending(&self) -> bool {
        let state = self.state.get();
        state.pending.is_some() || state.position.is_some() || state.waiting_for_row
    }

    /// Keeps the saved address until an asynchronously composed row map can resolve it.
    ///
    /// A temporary row-zero viewport is not a new saved position.
    pub fn wait_for_row(&self) {
        let mut state = self.state.get();
        state.waiting_for_row = true;
        state.pending = None;
        state.position = None;
        self.state.set(state);
    }

    /// Cancels a restore that is waiting for a row, returning whether one was waiting.
    pub fn cancel_restore(&self) -> bool {
        let mut state = self.state.get();
        let waiting = state.waiting_for_row;
        state.waiting_for_row = false;
        self.state.set(state);
        waiting
    }

    /// Queues a scroll to `row`.
    pub fn scroll_to_item(&self, row: usize, strategy: ScrollStrategy) {
        self.queue(row as u64, strategy, false);
    }

    /// Queues a scroll to `row` that also stops an in-progress restore.
    pub fn scroll_to_item_strict(&self, row: usize, strategy: ScrollStrategy) {
        self.queue(row as u64, strategy, true);
    }

    fn queue(&self, row: u64, strategy: ScrollStrategy, strict: bool) {
        let mut state = self.state.get();
        state.pending = Some((row, strategy, strict));
        state.position = None;
        state.waiting_for_row = false;
        self.state.set(state);
    }

    /// Restores `position` and cancels any pending scroll.
    pub fn set_position(&self, position: Position) {
        let mut state = self.state.get();
        state.position = Some(position);
        state.pending = None;
        state.waiting_for_row = false;
        self.state.set(state);
    }

    /// Handles a wheel event that would run past the local window.
    ///
    /// Returns `true` if the event was consumed. Ordinary events stay with GPUI, which keeps
    /// its touchpad axis filtering.
    pub fn overflow_scroll(&self, delta: f32, viewport: f32) -> bool {
        let state = self.state.get();
        if state.rows == 0 || state.height <= 0. || !delta.is_finite() {
            return false;
        }
        let top = self.position();
        if state.position.is_none()
            && let Some(local) = state.window.pixels(top, state.height)
            && local - delta >= 0.
            && local - delta <= state.window.len() as f32 * state.height - viewport
        {
            return false;
        }
        let next = top.advance(-f64::from(delta) / f64::from(state.height), state.rows);
        let last = Position::at(state.rows - 1).advance(
            1. - f64::from(viewport.max(0.)) / f64::from(state.height),
            state.rows,
        );
        self.set_position(if next.distance_from(last) > 0. {
            last
        } else {
            next
        });
        true
    }

    /// Applies pending navigation and geometry, and returns the local row count.
    pub fn configure(&self, rows: u64, height: f32, viewport: f32) -> usize {
        let mut top = self.position();
        let mut state = self.state.get();
        state.position = None;
        let visible = f64::from((viewport / height).max(1.));

        if let Some((row, strategy, strict)) = state.pending.take() {
            let target = Position::at(row.min(rows.saturating_sub(1)));
            let distance = target.distance_from(top);

            if strict || distance < 0. || distance + 1. > visible {
                let offset = match strategy {
                    ScrollStrategy::Top => 0.,
                    ScrollStrategy::Center => (visible - 1.) / 2.,
                    ScrollStrategy::Bottom => visible - 1.,
                    ScrollStrategy::Nearest if distance >= 0. => visible - 1.,
                    ScrollStrategy::Nearest => 0.,
                };
                top = target.advance(-offset, rows);
            }
        }
        top = top.advance(0., rows);
        state.window.rebase(top, rows);
        state.rows = rows;
        state.height = height;
        self.state.set(state);
        let handle = &self.local.0.borrow().base_handle;

        if let Some(pixels) = state.window.pixels(top, height) {
            handle.set_offset(point(handle.offset().x, px(-pixels)));
        }
        state.window.len()
    }
}

// Scrollbars represent the whole listing. Their coarse pixel-to-row mapping is
// separate from the exact local offset used for wheel and keyboard movement.
impl ScrollbarHandle for Scroll {
    fn viewport_bounds(&self) -> Bounds<Pixels> {
        self.local.viewport_bounds()
    }

    fn offset(&self) -> Point<Pixels> {
        let mut offset = self.local.offset();
        let state = self.state.get();
        let top = self.position();
        offset.y = px(-((top.row() as f64 + top.fraction()) * f64::from(state.height)) as f32);
        offset
    }

    fn set_offset(&self, offset: Point<Pixels>) {
        let handle = &self.local.0.borrow().base_handle;
        handle.set_offset(point(offset.x, handle.offset().y));

        // Horizontal scrolling must not round the vertical row through f32.
        if offset.y != ScrollbarHandle::offset(self).y {
            let state = self.state.get();
            let row = (f64::from(-offset.y) / f64::from(state.height)).max(0.) as u64;
            self.queue(row, ScrollStrategy::Top, true);
        }
    }

    fn content_size(&self) -> Size<Pixels> {
        let mut size = self.local.content_size();
        let state = self.state.get();
        size.height = px((state.rows as f64 * f64::from(state.height)) as f32);
        size
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn single_event_crosses_many_windows_and_accumulates_before_render() {
        let scroll = Scroll::new();
        let rows = 146_362_316;
        scroll.configure(rows, 24., 600.);
        assert!(scroll.overflow_scroll(-2_400_000., 600.));
        assert!(scroll.overflow_scroll(-24., 600.));
        scroll.configure(rows, 24., 600.);
        assert_eq!(scroll.position(), Position::at(100_001));
        assert!(!scroll.overflow_scroll(-24., 600.));
        assert!(scroll.overflow_scroll(f32::MAX, 600.));
        scroll.configure(rows, 24., 600.);
        assert_eq!(scroll.position(), Position::at(0));
        assert!(scroll.overflow_scroll(-f32::MAX, 600.));
        scroll.configure(rows, 24., 600.);
        assert_eq!(scroll.position(), Position::at(rows - 25));
    }

    #[core::prelude::v1::test]
    fn navigation_wheel_and_rebase_preserve_exact_rows() {
        let scroll = Scroll::new();
        let rows = 146_362_316;
        scroll.configure(rows, 24., 600.);
        scroll.scroll_to_item_strict(140_000_000, ScrollStrategy::Top);
        let count = scroll.configure(rows, 24., 600.);
        assert_eq!(count, RowWindow::CAPACITY as usize);
        assert_eq!(scroll.position(), Position::at(140_000_000));
        let handle = &scroll.local.0.borrow().base_handle;
        handle.set_offset(handle.offset() - point(px(0.), px(1.)));
        assert!(
            (scroll.position().distance_from(Position::at(140_000_000)) - 1. / 24.).abs() < 1e-9
        );
        let position = scroll.position().advance(3000., rows);
        scroll.set_position(position);
        let origin = scroll.origin();
        scroll.configure(rows, 24., 600.);
        assert!(scroll.origin() > origin);
        assert_eq!(scroll.position(), position);
    }

    #[core::prelude::v1::test]
    fn scale_and_nearest_reveal_keep_visible_selection_still() {
        let scroll = Scroll::new();
        let rows = u64::MAX;
        scroll.scroll_to_item_strict((rows - 50_000) as usize, ScrollStrategy::Top);
        scroll.configure(rows, 24., 600.);
        let top = scroll.position();
        scroll.scroll_to_item((top.row() + 5) as usize, ScrollStrategy::Nearest);
        scroll.configure(rows, 24., 600.);
        assert_eq!(scroll.position(), top);
        scroll.configure(rows, 36., 600.);
        assert_eq!(scroll.position(), top);
        scroll.scroll_to_item((top.row() - 1) as usize, ScrollStrategy::Nearest);
        scroll.configure(rows, 36., 600.);
        assert_eq!(scroll.position().row(), top.row() - 1);
    }
}

#[cfg(test)]
mod restore_tests {
    use super::*;

    #[core::prelude::v1::test]
    fn unresolved_restore_survives_provisional_frames_until_row_is_available() {
        let scroll = Scroll::new();
        scroll.wait_for_row();

        for _ in 0..3 {
            scroll.configure(100, 24., 600.);
            assert!(scroll.pending());
        }
        scroll.scroll_to_item_strict(140_000_000, ScrollStrategy::Top);
        scroll.configure(146_362_316, 24., 600.);
        assert!(!scroll.pending());
        assert_eq!(scroll.position(), Position::at(140_000_000));
    }

    #[core::prelude::v1::test]
    fn user_scroll_or_navigation_supersedes_unresolved_restore() {
        let scroll = Scroll::new();
        scroll.wait_for_row();
        scroll.configure(100, 24., 600.);
        assert!(scroll.cancel_restore());
        assert!(!scroll.pending());
        assert!(!scroll.cancel_restore());
        scroll.wait_for_row();
        scroll.set_position(Position::at(10));
        scroll.configure(100, 24., 600.);
        assert!(!scroll.pending());
        assert_eq!(scroll.position(), Position::at(10));
    }
}
