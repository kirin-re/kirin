//! Sticky function heading for the linear listing.
//!
//! The heading is drawn as a decoration of the listing `uniform_list`. It therefore uses the
//! same scroll offset and row geometry as the rows in every frame, whatever caused the scroll.

use gpui_kit::*;
use kirin_app::program_view::branch_arrows::Arrow;
use kirin_core::program::{Listing, Program};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

pub(super) type RenderRow = Rc<dyn Fn(usize, &Rc<Vec<Arrow>>, bool, &mut App) -> AnyElement>;

pub(super) struct Heading {
    pub program: Arc<Program>,
    pub listing: Arc<Listing>,
    pub render: RenderRow,
    pub scroll: UniformListScrollHandle,
    pub origin: u64,
}

impl UniformListDecoration for Heading {
    fn compute(
        &self,
        visible: Range<usize>,
        bounds: Bounds<Pixels>,
        scroll_offset: Point<Pixels>,
        item_height: Pixels,
        _count: usize,
        _window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        // The decoration's origin is the content's top-left corner, exactly
        // where the list places row 0 (horizontal scroll included).
        let height = f64::from(f32::from(item_height));
        let scroll_top = -f64::from(f32::from(scroll_offset.y));
        let pinned = ((self.origin > 0 || scroll_top > 0.) && height > 0.)
            .then(|| {
                kirin_app::program_view::sticky::heading(
                    &self.program,
                    &self.listing,
                    self.origin + visible.start as u64,
                )
            })
            .flatten();
        let Some((heading, end)) = pinned else {
            return div().into_any_element();
        };

        // The heading is pinned to the viewport top and pushed up as the last row of its
        // section scrolls past, like CSS `position: sticky`.
        let push =
            ((i128::from(end) - i128::from(self.origin)) as f64 * height - scroll_top - height)
                .min(0.);
        let width = bounds.size.width + scroll_offset.x.abs();

        // Lay out at a small offset from the viewport. Adding a multi-million
        // pixel top in Taffy and subtracting the scroll loses pixel precision.
        let viewport = self.scroll.0.borrow().base_handle.bounds();
        Pinned {
            origin: point(
                viewport.origin.x + scroll_offset.x,
                viewport.origin.y + px(push as f32),
            ),
            child: div()
                .id("sticky-function-heading")
                .w(width)
                .h(item_height)
                // Clicks belong to the heading, not the row beneath it. The wheel still
                // scrolls the list.
                .block_mouse_except_scroll()
                .child((self.render)(
                    heading as usize,
                    &Default::default(),
                    true,
                    cx,
                ))
                .into_any_element(),
        }
        .into_any_element()
    }
}

struct Pinned {
    origin: Point<Pixels>,
    child: AnyElement,
}

impl Element for Pinned {
    type RequestLayoutState = ();
    type PrepaintState = ();
    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.prepaint_at(self.origin, window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}
