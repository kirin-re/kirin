//! Navigation and selection.
//!
//! The user navigates and selects in a program view.
//!
//! The methods here move the view to other locations, change its selection, and step through the
//! history for Back and Forward.

use kirin_app::context::ProgramContext;
use kirin_app::navigation::{Navigation, Presentation};
use kirin_app::program_view::Jump;
use kirin_app::program_view::linear::cursor::{Move, moved, span};
use kirin_core::Selection;
use zgui::prelude::*;

use super::ProgramModel;
use crate::panels::program::linear::viewport::{Position, Reveal};

/// Cursor movement requested by a key. `move_cursor` resolves it against the listing.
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
    /// Returns the navigation with the scroll of the listing written into it.
    ///
    /// History entries and saved sessions are built from this snapshot.
    pub fn snapshot(self) -> Navigation {
        let mut navigation = self.view.with_untracked(|v| v.navigation.clone());
        self.write_camera(&mut navigation);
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

    /// Scrolls to the saved top row of the view exactly, or waits until the listing contains it.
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
    /// If a sticky heading would cover the target, the target is placed one row lower. If the
    /// target starts a region, the heading of the region is shown above it. Saved viewports use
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

    /// Cancels a restore that waits for the listing, because the user has moved on.
    fn cancel_scroll_restore(self) {
        if self.scroll.with_untracked(|s| s.pending()) {
            let navigation = self.snapshot();
            self.scroll.update(|s| {
                s.cancel_restore();
            });
            self.view.update(|v| v.navigation = navigation);
        }
    }

    /// Goes to `address` with a history entry and reveals it at the top.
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
            self.graph.center();
        }
        self.publish(true);
    }

    /// Goes to the destination of `jump` from the cursor, if it has one.
    pub fn jump(self, jump: Jump) {
        if let Ok(destination) = self.view.with_untracked(|v| v.destination(jump)) {
            self.navigate(destination);
        }
    }

    /// Moves back or forward through the history of the view.
    ///
    /// The selection, presentation, and exact viewport of the entry are restored.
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
                .with_untracked(|v| crate::panels::program::graph::Camera::of(&v.navigation));
            self.set_camera(camera);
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

    /// Selects the whole function that starts at `address`.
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

    /// Selects the basic block that starts at `address`.
    ///
    /// Pressing the heading of a block in the graph calls this.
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

    /// Applies the selection of a linked panel without a focus change or a history entry.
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
            self.graph.center();
        }
        self.publish(false);
    }

    /// Moves the cursor, or moves the free end of the selection if `extend` is true.
    ///
    /// Callers pass the live Shift state as `extend`. A held arrow repeats its first keystroke, and
    /// pressing or releasing Shift during the repeat must still start or stop extending.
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
            self.graph.reveal();
            return;
        }
        let row = self.view.with_untracked(|v| v.listing.row_for_address(to));
        if let Some(row) = row {
            // A sticky heading covers the top row. A cursor that moves under it scrolls so that the
            // row is just below the heading.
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

    /// Switches between listing and graph.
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
            self.graph.present();
        }
    }

    /// Follows the reference at `address`.
    ///
    /// A single target is navigated to. Several targets open the Follow target window.
    pub fn follow_at(self, address: u64) {
        let targets = self
            .view
            .with_untracked(|v| v.references.targets(&v.program, address));
        if targets.len() == 1 {
            self.navigate(targets[0].target);
        } else if !targets.is_empty() {
            crate::windows::targets::open(self.context_at(address));
        }
    }

    /// Shows the references to `address`.
    pub fn show_references(self, address: u64) {
        self.context_at(address);
        crate::panels::sidebar::register::show_references(self.id, address);
    }

    /// Returns the context of `address` and selects it unless the selection already contains it.
    ///
    /// Menus and commands that act on a clicked address call this. The context is also published to
    /// `Hub::contexts`, where forms read it.
    pub fn context_at(self, address: u64) -> ProgramContext {
        if !self.view.with_untracked(|v| v.selection_contains(address)) {
            self.select_address(address);
        } else {
            self.publish(true);
        }
        self.context()
    }

    /// Returns the context of the view as [`publish`](Self::publish) sends it.
    pub fn context(self) -> ProgramContext {
        self.view.with_untracked(|v| ProgramContext {
            source: self.id,
            program: v.program.clone(),
            references: v.references.clone(),
            selection: v.navigation.current.selection.clone(),
        })
    }

    /// Follows the first edge of the block at the cursor. The Ctrl+Enter key calls this.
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

    /// Handles Escape. A range selection shrinks to the cursor, and otherwise the view goes back.
    pub fn escape(self) {
        if self.selection.get_untracked().is_range() {
            self.select_address(self.cursor.get_untracked());
        } else {
            self.history(true);
        }
    }
}
