//! State that the mounted listing derives from its model.
//!
//! That state covers the source of its rows, the viewport, the rows on screen, their columns, and
//! their arrows. Each value is a memo. A scroll within one row rebuilds nothing, and a scroll by
//! one row builds only the row that comes into view.

use crate::state::App;
use std::ops::Range;
use std::sync::Arc;

use crate::state::reactive::Shared;
use kirin_app::knowledge::Knowledge;
use kirin_app::pcode::Representation;
use zgui::prelude::*;

use super::arrows::{self, Piece};
use super::columns::Columns;
use super::content::{self, RowData, Source};
use super::viewport::{Viewport, row_height};
use crate::panels::program::model::ProgramModel;

/// Rows on screen, built from one source.
pub struct Rows {
    /// Counter that increases whenever the source changes so that the keys of rows from the old
    /// source differ.
    pub generation: u64,
    /// Source used to build these rows.
    pub source: Shared<Source>,
    /// Indices of the rows on screen.
    pub range: Range<u64>,
    /// Row data for `range` in index order.
    pub rows: Vec<Arc<RowData>>,
}

impl Rows {
    /// Returns the data for row `index`, or `None` if `index` is outside `range`.
    pub fn get(&self, index: u64) -> Option<&Arc<RowData>> {
        index
            .checked_sub(self.range.start)
            .and_then(|slot| self.rows.get(slot as usize))
    }
}

/// Memos and signals that a mounted listing draws from its model.
#[derive(Copy, Clone)]
pub struct Listing {
    pub model: ProgramModel,
    /// Source used to build rows, recomputed whenever the program, listing, references, knowledge,
    /// or comments setting changes.
    pub source: Memo<Shared<Source>>,
    /// Viewport as shown, in on-screen CSS pixels.
    pub viewport: Memo<Viewport>,
    /// Viewport in laid-out row CSS pixels, scaled by `scale` to match the displayed zoom.
    pub laid_out: Memo<Viewport>,
    /// Factor that scales the laid-out rows to the zoom shown.
    pub scale: Memo<f32>,
    pub window: Memo<Range<u64>>,
    pub rows: Memo<Shared<Rows>>,
    pub columns: Memo<Columns>,
    pub pieces: Memo<Shared<Vec<Piece>>>,
    /// Box of the listing.
    pub node: NodeRef,
    /// Address where a context menu was requested.
    pub menu_address: RwSignal<Option<u64>, LocalStorage>,
    /// Field path for the row where the menu was requested, or `None` if not a typed-item field.
    pub menu_field: RwSignal<Option<String>, LocalStorage>,
    /// Box of the pinned heading. The listing ignores presses inside it.
    pub sticky: NodeRef,
    /// Width of the displayed content. Horizontal scroll reaches this width minus the visible width.
    pub content_width: Memo<f32>,
    /// Measured advance of one character at the layout zoom. The first value is for the small font
    /// of hex cells. The second is for the body font of text cells.
    pub chars: RwSignal<(f32, f32), LocalStorage>,
}

impl Listing {
    /// Creates the listing state for `model`, using `node` as its container.
    pub fn new(model: ProgramModel, node: NodeRef) -> Self {
        let app = App::get();
        let knowledge = Memo::new(move |_| {
            let image = model.program.with(|p| p.image.clone());
            app.hub.knowledge(&image).map(Shared::new)
        });
        let comments = Memo::new(move |_| app.prefs.values.with(|p| p.linear_comments));
        let pcode = Memo::new(move |_| {
            if model.representation.get() != Representation::Pcode {
                return None;
            }
            let program = model.program.get();
            app.hub
                .pcode_for(&program.image, program.revision)
                .map(Shared::new)
        });
        let source = Memo::new(move |_| {
            Shared::new(Arc::new(Source {
                program: model.program.get().0,
                listing: model.listing.get().0,
                references: model.references.get().0,
                knowledge: knowledge.get().map(|k: Shared<Knowledge>| k.0),
                comments: comments.get(),
                pcode: pcode.get().map(|p| p.0),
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

    /// Returns the row at window CSS position `(x, y)` along with the press's content x.
    ///
    /// Content x includes horizontal scroll and is in the laid-out row pixels measured by [`Columns`].
    pub fn hit(self, x: f32, y: f32) -> Option<(u64, f32)> {
        let bounds = self.node.window_bounds()?;
        let scale = self.node.scale().max(0.1);
        let local_x = (x - bounds.origin.x.0 / scale + self.model.left.get_untracked())
            / self.scale.get_untracked();
        let local_y = y - bounds.origin.y.0 / scale;
        let row = self.viewport.get_untracked().row_at(local_y)?;
        Some((row, local_x))
    }

    /// Returns the data for row `index`.
    ///
    /// Rows on screen are reused, and rows off screen are built on demand.
    pub fn data(self, index: u64) -> Arc<RowData> {
        let rows = self.rows.get_untracked();
        rows.get(index)
            .cloned()
            .unwrap_or_else(|| Arc::new(content::build(&rows.source, index)))
    }

    /// Returns the top edge of the listing in window CSS pixels and its height.
    pub fn vertical_bounds(self) -> Option<(f32, f32)> {
        let bounds = self.node.window_bounds()?;
        let scale = self.node.scale().max(0.1);
        Some((bounds.origin.y.0 / scale, bounds.size.height.0 / scale))
    }
}
