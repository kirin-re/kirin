//! The sticky function heading, drawn as a decoration of the listing's
//! uniform list so it is computed from the same scroll offset and row
//! geometry as the rows in every frame, whatever caused the scroll.
use gpui_kit::*;
use kirin_application::branch_arrows::Arrow;
use kirin_domain::program::{Listing, Program};
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

pub(super) type RenderRow = Rc<dyn Fn(usize, &Rc<Vec<Arrow>>, bool, &mut App) -> AnyElement>;

pub(super) struct Heading {
    pub program: Arc<Program>,
    pub listing: Arc<Listing>,
    pub render: RenderRow,
}

impl UniformListDecoration for Heading {
    fn compute(
        &self,
        _visible: Range<usize>,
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
        let pinned = (scroll_top > 0. && height > 0.)
            .then(|| {
                let top = (scroll_top / height).floor() as u64;
                kirin_application::sticky::heading(&self.program, &self.listing, top)
            })
            .flatten();
        let Some((heading, end)) = pinned else {
            return div().into_any_element();
        };
        // Pinned to the viewport top, pushed up as the section's last row
        // scrolls past it, like CSS `position: sticky`.
        let y = scroll_top + (end as f64 * height - scroll_top - height).min(0.);
        let width = bounds.size.width + scroll_offset.x.abs();
        div()
            .child(
                div()
                    .id("sticky-function-heading")
                    .absolute()
                    .top(px(y as f32))
                    .left_0()
                    .w(width)
                    .h(item_height)
                    // Clicks belong to the heading, not the row beneath it;
                    // the wheel still scrolls the list.
                    .block_mouse_except_scroll()
                    .child((self.render)(
                        heading as usize,
                        &Default::default(),
                        true,
                        cx,
                    )),
            )
            .into_any_element()
    }
}
