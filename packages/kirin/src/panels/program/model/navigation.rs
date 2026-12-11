//! Navigation and selection in a program view.
//!
//! The model records where the view is, what it has selected, and the history for Back and Forward.

use kirin_app::context::ProgramContext;
use kirin_app::navigation::{Navigation, Presentation};
use kirin_app::program_view::Jump;
use kirin_app::program_view::linear::cursor::{Move, moved, span};
use kirin_core::Selection;
use zgui::prelude::*;

use super::ProgramModel;
use crate::panels::program::linear::viewport::{Position, Reveal};

/// A cursor key's motion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    Left,
    Right,
    Up,
    Down,
    RowStart,
    RowEnd,
    RegionStart,
    RegionEnd,
    PageUp,
    PageDown,
}

impl ProgramModel {
    /// Returns the navigation with the listing's scroll written into it.
    ///
    /// History and the session save this snapshot.
    pub fn snapshot(self) -> Navigation {
        let mut navigation = self.view.with_untracked(|v| v.navigation.clone());
        crate::panels::program::graph::host::write_camera(self, &mut navigation);
        if navigation.current.presentation == Presentation::Linear {
            if !self.left_pending.get_untracked() {
                navigation.current.viewport.linear_left = self.left.get_untracked().max(0.0);
            }
            let scroll = self.scroll.get_untracked();
            if !scroll.pending() {
                let address = self.view.with_untracked(|v| {
                    let top = scroll.top.row().min(v.listing.len().saturating_sub(1));
                    v.listing.row(top).map(|row| row.address())
                });
                if let Some(address) = address {
                    navigation.scroll_linear(address);
                }
            }
        }
        navigation
    }

    /// Scrolls to the view's saved top row exactly, or waits for the listing to hold it.
    pub fn restore_scroll(self) {
        self.scroll_motion.stop();
        self.left_pending.set(true);
        let row = self.view.with_untracked(|v| {
            v.listing
                .row_for_address(v.navigation.current.viewport.linear_top)
                .map(|row| {
                    kirin_app::program_view::linear::sticky::restored_top(
                        &v.program, &v.listing, row,
                    )
                })
        });
        match row {
            Some(row) => {
                let top = self.viewport_untracked().reveal(row, Reveal::Top);
                self.scroll.update(|s| s.set(top));
            }
            None => self.scroll.update(|s| s.wait_for_row()),
        }
    }

    /// Scrolls a navigation target to the top of the listing.
    ///
    /// When the function's sticky heading would cover the target, it goes one row lower. When the
    /// target starts a region, the region's heading is shown above it. Saved viewports use
    /// [`restore_scroll`](Self::restore_scroll) instead, which keeps their exact top row.
    pub fn reveal_top(self) {
        self.scroll_motion.stop();
        self.left_pending.set(true);
        let row = self.view.with_untracked(|v| {
            let address = v.navigation.current.viewport.linear_top;
            let row = v.listing.row_for_address(address)?;
            if let Some(heading) = v.listing.region_heading(address) {
                return Some(heading);
            }
            let covered =
                kirin_app::program_view::linear::sticky::heading(&v.program, &v.listing, row)
                    .is_some_and(|(heading, _)| heading < row);
            Some(row.saturating_sub(u64::from(covered)))
        });
        match row {
            Some(row) => {
                let top = self.viewport_untracked().reveal(row, Reveal::Top);
                self.scroll.update(|s| s.set(top));
            }
            None => self.scroll.update(|s| s.wait_for_row()),
        }
    }

    /// Gives up a waiting restore, as the user has moved on.
    fn cancel_scroll_restore(self) {
        if self.scroll.with_untracked(|s| s.pending()) {
            let navigation = self.snapshot();
            self.scroll.update(|s| {
                s.cancel_restore();
            });
            self.view.update(|v| v.navigation = navigation);
        }
    }

    /// Goes to `address` with a history entry, revealing it at the top.
    pub fn navigate(self, address: u64) {
        self.anchor.set(None);
        let navigation = self.snapshot();
        let mut moved = false;
        self.view.update(|v| {
            v.navigation = navigation;
            moved = v.navigate(address).is_ok();
        });
        if !moved {
            return;
        }
        self.reveal_top();
        if self.presentation.get_untracked() == Presentation::Graph {
            crate::panels::program::graph::host::center(self);
        }
        self.publish(true);
    }

    /// Goes where `jump` leads from the cursor, when it leads anywhere.
    pub fn jump(self, jump: Jump) {
        if let Ok(destination) = self.view.with_untracked(|v| v.destination(jump)) {
            self.navigate(destination);
        }
    }

    /// Moves back or forward through the view's history.
    ///
    /// It restores the selection, presentation and exact viewport.
    pub fn history(self, back: bool) {
        self.anchor.set(None);
        let navigation = self.snapshot();
        let mut changed = false;
        self.view.update(|v| {
            v.navigation = navigation;
            changed = if back {
                v.navigation.back()
            } else {
                v.navigation.forward()
            };
        });
        if changed {
            let camera = self
                .view
                .with_untracked(|v| crate::panels::program::graph::host::camera_of(&v.navigation));
            crate::panels::program::graph::host::set_camera(self, camera);
            self.restore_scroll();
            self.publish(true);
        }
    }

    /// Selects `address` alone.
    pub fn select_address(self, address: u64) {
        self.cancel_scroll_restore();
        self.anchor.set(None);
        let mut selected = false;
        self.view.update(|v| selected = v.select(address).is_ok());
        if selected {
            self.publish(true);
        }
    }

    /// Extends the selection from its anchor to `address`.
    pub fn extend_selection(self, address: u64) {
        self.cancel_scroll_restore();
        let anchor = self
            .anchor
            .get_untracked()
            .map_or_else(|| self.selected_address(), |(anchor, _)| anchor);
        let mut selected = false;
        self.view.update(|v| {
            let range = span(&v.program, anchor, address);
            selected = v.select_range(range).is_ok();
        });
        if selected {
            self.anchor.set(Some((anchor, address)));
            self.publish(true);
        }
    }

    /// Selects all the bytes of a heading or padding row.
    pub fn select_span(self, range: std::ops::Range<u64>) {
        self.cancel_scroll_restore();
        let start = range.start;
        let mut selected = false;
        self.view
            .update(|v| selected = v.select_range(range).is_ok());
        if selected {
            self.anchor.set(Some((start, start)));
            self.publish(true);
        }
    }

    /// Selects the function starting at `address` whole.
    pub fn select_function(self, address: u64) {
        let range = self.view.with_untracked(|v| {
            v.program
                .functions
                .starting_at(address)
                .map(|f| f.start..f.end)
        });
        if let Some(range) = range {
            self.select_span(range);
        }
    }

    /// Selects the basic block starting at `address`. Pressing a block's heading in the graph does
    /// this.
    pub fn select_block(self, address: u64) {
        self.cancel_scroll_restore();
        let mut selected = false;
        self.view
            .update(|v| selected = v.select_block(address).is_ok());
        if selected {
            self.anchor.set(Some((address, address)));
            self.publish(true);
        }
    }

    /// Applies a linked panel's selection, with no focus change and no history entry.
    pub fn sync_selection(self, selection: Selection) {
        let mut selected = false;
        self.view
            .update(|v| selected = v.select_selection(selection).is_ok());
        if !selected {
            return;
        }
        self.anchor.set(None);
        self.drag.set_value(None);
        self.text.clear();
        self.graph.text_selection().clear();
        self.reveal_pending.set(true);
        if self.presentation.get_untracked() == Presentation::Graph {
            crate::panels::program::graph::host::center(self);
        }
        self.publish(false);
    }

    /// Moves the cursor, or with `extend` the selection's free end.
    ///
    /// `extend` comes from the live Shift state: a held arrow repeats its first keystroke, so
    /// pressing or releasing Shift mid-repeat must still start or stop extending.
    pub fn move_cursor(self, motion: Motion, extend: bool) {
        let selected = self.selected_address();
        let (anchor, head) = self.anchor.get_untracked().unwrap_or((selected, selected));
        let page = self
            .viewport_untracked()
            .whole_rows()
            .saturating_sub(1)
            .max(1);
        let motion = match motion {
            Motion::Left => Move::Left,
            Motion::Right => Move::Right,
            Motion::Up => Move::Up,
            Motion::Down => Move::Down,
            Motion::RowStart => Move::RowStart,
            Motion::RowEnd => Move::RowEnd,
            Motion::RegionStart => Move::RegionStart,
            Motion::RegionEnd => Move::RegionEnd,
            Motion::PageUp => Move::PageUp(page),
            Motion::PageDown => Move::PageDown(page),
        };
        // At the start of a fold, Right expands it and Left collapses it, like a tree row.
        if matches!(motion, Move::Right | Move::Left) && !extend {
            let fold = self.view.with_untracked(|v| {
                v.listing
                    .row_for_address(head)
                    .and_then(|row| v.listing.fold(row))
            });
            if let Some(fold) = fold.filter(|fold| {
                if motion == Move::Left {
                    fold.expanded && fold.start == head
                } else {
                    !fold.expanded
                }
            }) {
                self.toggle_fold(fold.kind, fold.start);
                return;
            }
        }
        let Some(to) = self
            .view
            .with_untracked(|v| moved(&v.listing, &v.program, head, motion))
        else {
            return;
        };
        if extend {
            self.anchor.set(Some((anchor, head)));
            self.extend_selection(to);
        } else {
            self.select_address(to);
        }
        if self.presentation.get_untracked() == Presentation::Graph {
            crate::panels::program::graph::host::reveal_selection(self);
            return;
        }
        let row = self.view.with_untracked(|v| v.listing.row_for_address(to));
        if let Some(row) = row {
            // The sticky heading covers the top row's band: a cursor moving into it scrolls so
            // it lands just below the heading.
            let viewport = self.viewport_untracked();
            let under_heading = Position::at(row).distance_from(viewport.top) < 1.0
                && self.view.with_untracked(|v| {
                    kirin_app::program_view::linear::sticky::heading(&v.program, &v.listing, row)
                        .is_some_and(|(heading, _)| heading < row)
                });
            let top = if under_heading {
                viewport.reveal(row - 1, Reveal::Top)
            } else {
                viewport.reveal(row, Reveal::Nearest)
            };
            self.scroll_to(top);
        }
    }

    /// Switches between the listing and the graph.
    pub fn change_presentation(self, mode: Presentation) {
        if self.presentation.get_untracked() == mode {
            return;
        }
        crate::panels::program::linear::hover::dismiss(self);
        if mode == Presentation::Linear {
            self.reveal_pending.set(true);
            self.view
                .update(|v| v.navigation.current.presentation = Presentation::Linear);
            self.restore_scroll();
        } else {
            let navigation = self.snapshot();
            let mut changed = false;
            self.view.update(|v| {
                v.navigation = navigation;
                changed = v.set_presentation(mode).is_ok();
            });
            if !changed {
                return;
            }
            crate::panels::program::graph::host::presented(self);
        }
    }

    /// Follows the reference at `address`: one target is navigated to, several are listed.
    pub fn follow_at(self, address: u64) {
        let targets = self
            .view
            .with_untracked(|v| v.references.targets(&v.program, address));
        if targets.len() == 1 {
            self.navigate(targets[0].target);
        } else if !targets.is_empty() {
            crate::panels::sidebar::register::show_targets(
                crate::state::App::get(),
                self.context_at(address),
            );
        }
    }

    /// Shows the references to `address`.
    pub fn show_references(self, address: u64) {
        self.context_at(address);
        crate::panels::sidebar::register::show_references(
            crate::state::App::get(),
            self.id,
            address,
        );
    }

    /// Returns the context of `address`, which becomes the selection unless it is inside it.
    ///
    /// Menus and commands acting on a clicked address use it, so forms read it from `Hub::contexts`
    /// too.
    pub fn context_at(self, address: u64) -> ProgramContext {
        if !self.view.with_untracked(|v| v.selection_contains(address)) {
            self.select_address(address);
        } else {
            self.publish(true);
        }
        self.context()
    }

    /// Returns the view's context as published.
    pub fn context(self) -> ProgramContext {
        self.view.with_untracked(|v| ProgramContext {
            source: self.id,
            program: v.program.clone(),
            references: v.references.clone(),
            selection: v.navigation.current.selection.clone(),
        })
    }

    /// Follows the first edge of the cursor's block, for Ctrl+Enter.
    pub fn follow_edge(self) {
        let target = self.view.with_untracked(|v| {
            let at = v.selected_address();
            v.program
                .function_at(at)
                .and_then(|f| f.blocks.iter().find(|b| b.start <= at && at < b.end))
                .and_then(|b| b.edges.first())
                .map(|e| e.destination)
        });
        if let Some(target) = target {
            self.navigate(target);
        }
    }

    /// Handles Escape: a range selection shrinks to its cursor, and otherwise the view goes back.
    pub fn escape(self) {
        if self.selection.get_untracked().is_range() {
            self.select_address(self.cursor.get_untracked());
        } else {
            self.history(true);
        }
    }
}
