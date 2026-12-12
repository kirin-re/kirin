//! State that the mounted listing derives from its model.
//!
//! This covers the source of its rows, the viewport, the rows on screen, their columns and their
//! arrows. Each value is a memo, so scrolling within a row rebuilds nothing, and scrolling by one
//! row builds one row.

use crate::state::App;
use std::ops::Range;
use std::sync::Arc;

use crate::state::reactive::Shared;
use kirin_app::knowledge::Knowledge;
use zgui::prelude::*;

use super::arrows::{self, Piece};
use super::columns::Columns;
use super::content::{self, RowData, Source};
use super::viewport::{Viewport, row_height};
use crate::panels::program::model::ProgramModel;

/// The rows on screen, built from one source.
pub struct Rows {
    /// Bumped whenever the source changes, so rows of an old source are rebuilt.
    pub generation: u64,
    pub source: Shared<Source>,
    pub range: Range<u64>,
    pub rows: Vec<Arc<RowData>>,
}

impl Rows {
    pub fn get(&self, index: u64) -> Option<&Arc<RowData>> {
        index
            .checked_sub(self.range.start)
            .and_then(|slot| self.rows.get(slot as usize))
    }
}

#[derive(Copy, Clone)]
pub struct Listing {
    pub model: ProgramModel,
    pub source: Memo<Shared<Source>>,
    /// The viewport as shown, in on-screen CSS pixels.
    pub viewport: Memo<Viewport>,
    /// The viewport in the CSS pixels of the laid-out rows, which the zoom scales by `scale`.
    pub laid_out: Memo<Viewport>,
    /// The factor that the shown zoom scales the laid-out rows by.
    pub scale: Memo<f32>,
    pub window: Memo<Range<u64>>,
    pub rows: Memo<Shared<Rows>>,
    pub columns: Memo<Columns>,
    pub pieces: Memo<Shared<Vec<Piece>>>,
    /// The listing's box.
    pub node: NodeRef,
    /// The address a context menu was asked for.
    pub menu_address: RwSignal<Option<u64>, LocalStorage>,
    /// The field path of the row the menu was asked on, when it is a field of a typed item.
    pub menu_field: RwSignal<Option<String>, LocalStorage>,
    /// The pinned heading. It handles its own presses.
    pub sticky: NodeRef,
    /// Width of the content as shown. It is also the largest horizontal offset.
    pub content_width: Memo<f32>,
    /// Measured width of one character in the byte column and in the body at the layout zoom.
    pub chars: RwSignal<(f32, f32), LocalStorage>,
}

impl Listing {
    pub fn new(model: ProgramModel, node: NodeRef) -> Self {
        let app = App::get();
        let knowledge = Memo::new(move |_| {
            let image = model.program.with(|p| p.image.clone());
            app.hub.knowledge(&image).map(Shared::new)
        });
        let comments = Memo::new(move |_| app.prefs.values.with(|p| p.linear_comments));
        let source = Memo::new(move |_| {
            Shared::new(Arc::new(Source {
                program: model.program.get().0,
                listing: model.listing.get().0,
                references: model.references.get().0,
                knowledge: knowledge.get().map(|k: Shared<Knowledge>| k.0),
                comments: comments.get(),
            }))
        });
        let viewport = Memo::new(move |_| model.viewport());
        let scale = Memo::new(move |_| model.zoom.get() / model.layout_zoom.get());
        let laid_out = Memo::new(move |_| viewport.get().scaled(1.0 / scale.get()));
        let window = Memo::new(move |_| viewport.with(Viewport::window));
        let rows = Memo::new(move |previous: Option<&Shared<Rows>>| {
            let source = source.get();
            let range = window.get();
            let same = previous.filter(|p| p.source == source);
            let generation = match (same, previous) {
                (Some(p), _) => p.generation,
                (None, Some(p)) => p.generation + 1,
                (None, None) => 0,
            };
            let rows = range
                .clone()
                .map(|index| {
                    same.and_then(|p| p.get(index).cloned())
                        .unwrap_or_else(|| Arc::new(content::build(&source, index)))
                })
                .collect();
            Shared::new(Arc::new(Rows {
                generation,
                source,
                range,
                rows,
            }))
        });
        let width = Memo::new(move |_| model.geometry.with(|g| g.width));
        let chars = RwSignal::new_local((0.0f32, 0.0f32));
        let columns = Memo::new(move |_| {
            let (small_char, body_char) = chars.get();
            let (bytes, arrows) = app.prefs.values.with(|p| (p.linear_bytes, p.linear_arrows));
            let listing_width = width.get();
            let zoom = model.layout_zoom.get();
            Columns {
                zoom,
                row_height: row_height(zoom, model.geometry.with(|g| g.scale)),
                gutter: arrows
                    && (listing_width == 0.0 || listing_width >= arrows::MIN_LISTING_WIDTH),
                bytes,
                wide_addresses: model.view.with(|v| v.address_digits == 16),
                small_char,
                body_char,
            }
        });
        let pieces = Memo::new(move |_| {
            if !columns.with(|c| c.gutter) {
                return Shared::new(Arc::new(Vec::new()));
            }
            let cursor = model.cursor.get();
            let rows = rows.get();
            let pieces = arrows::pieces(&rows.source.references.branches, &rows.rows, cursor);
            Shared::new(Arc::new(pieces))
        });
        let content_width = Memo::new(move |_| {
            let columns = columns.get();
            let zoom = model.zoom.get();
            model
                .width
                .with(|w| w.pixels(zoom, columns.bytes, columns.gutter))
        });
        Self {
            model,
            source,
            viewport,
            laid_out,
            scale,
            window,
            rows,
            columns,
            pieces,
            node,
            menu_address: RwSignal::new_local(None),
            menu_field: RwSignal::new_local(None),
            sticky: NodeRef::new(),
            content_width,
            chars,
        }
    }

    /// Returns the row at window CSS position `(x, y)`, with its index.
    ///
    /// It also returns the content x the press is at, with horizontal scroll included, in the
    /// pixels of the laid-out rows that [`Columns`] measures in.
    pub fn hit(self, x: f32, y: f32) -> Option<(u64, f32)> {
        let bounds = self.node.window_bounds()?;
        let scale = self.node.scale().max(0.1);
        let local_x = (x - bounds.origin.x.0 / scale + self.model.left.get_untracked())
            / self.scale.get_untracked();
        let local_y = y - bounds.origin.y.0 / scale;
        let row = self.viewport.get_untracked().row_at(local_y)?;
        Some((row, local_x))
    }

    /// Returns row `index`'s data: the one on screen, or one built now.
    pub fn data(self, index: u64) -> Arc<RowData> {
        let rows = self.rows.get_untracked();
        rows.get(index)
            .cloned()
            .unwrap_or_else(|| Arc::new(content::build(&rows.source, index)))
    }

    /// Returns the listing's top edge in window CSS pixels, and its height.
    pub fn vertical_bounds(self) -> Option<(f32, f32)> {
        let bounds = self.node.window_bounds()?;
        let scale = self.node.scale().max(0.1);
        Some((bounds.origin.y.0 / scale, bounds.size.height.0 / scale))
    }
}
