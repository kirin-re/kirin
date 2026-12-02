//! The branch-arrow gutter left of the addresses. Each visible row paints its
//! own piece of every arrow crossing it, so the gutter stays virtualized with
//! the listing; arrows whose far end is off screen simply run off its edge.
use super::ProgramPanel;
use gpui_kit::{component::ActiveTheme, prelude::FluentBuilder, *};
use kirin_application::branch_arrows::{self, Arrow, Branch, Segment};
use kirin_domain::program::{Listing, Program, Row};
use std::{cell::RefCell, collections::HashMap, ops::Range, rc::Rc};

pub(super) const LANES: usize = 6;
const LANE: f32 = 11.;
/// Below this listing width (in window pixels, whatever the zoom) the
/// gutter is hidden.
pub(super) const MIN_LISTING_WIDTH: f32 = 420.;

pub(super) fn width(scale: f32) -> Pixels {
    px((LANES as f32 * LANE + 18.) * scale)
}

/// Branches per function, valid for one program revision.
#[derive(Default)]
pub(super) struct Cache {
    key: Option<(String, u64)>,
    functions: HashMap<u64, Rc<Vec<Branch>>>,
}

/// The arrows crossing the rows `range` of `listing`.
pub(super) fn visible(
    cache: &RefCell<Cache>,
    program: &Program,
    listing: &Listing,
    range: &Range<usize>,
) -> Vec<Arrow> {
    let first = listing.row(range.start as u64);
    let last = (range.start..range.end)
        .rev()
        .find_map(|index| listing.row(index as u64));
    let (Some(first), Some(last)) = (first, last) else {
        return vec![];
    };
    let low = first.address();
    let high = last.address() + last.byte_len().saturating_sub(1);
    let mut cache = cache.borrow_mut();
    let key = (program.image.clone(), program.revision);
    if cache.key.as_ref() != Some(&key) {
        cache.key = Some(key);
        cache.functions.clear();
    }
    let functions = &program.functions;
    let upto = functions.partition_point(|f| f.start <= high);
    let mut branches = Vec::new();
    // Functions are sorted by start; only the last few before the window can
    // still extend into it.
    for function in functions[..upto]
        .iter()
        .rev()
        .take(256)
        .filter(|f| f.end > low)
    {
        let list = cache
            .functions
            .entry(function.start)
            .or_insert_with(|| Rc::new(branch_arrows::function_branches(program, function)));
        branches.extend(list.iter().copied());
    }
    branch_arrows::layout(branches, low, high, LANES)
}

#[derive(Clone, Copy)]
struct Colors {
    forward: Hsla,
    backward: Hsla,
    active: Hsla,
}
impl Colors {
    fn of(&self, arrow: &Arrow, active: bool) -> Hsla {
        if active {
            self.active
        } else if arrow.branch.backward() {
            self.backward
        } else {
            self.forward
        }
    }
}

/// The gutter cell for one row.
pub(super) fn cell(
    arrows: &Rc<Vec<Arrow>>,
    row: &Row,
    cursor: u64,
    row_top: f32,
    scale: f32,
    view: WeakEntity<ProgramPanel>,
    cx: &App,
) -> AnyElement {
    // Headings share their first row's address but sit above it, so an
    // arrow reaching that address passes through them; it must not end there
    // too (a region whose first byte starts a function would get two).
    let heading = matches!(
        row,
        Row::Function { .. } | Row::Region { .. } | Row::Gap { .. }
    );
    let address = row.address();
    let end = address + row.byte_len();
    let mut segments: Vec<(Arrow, Segment, bool)> = Vec::new();
    for arrow in arrows.iter() {
        let Some(segment) = branch_arrows::segment(&arrow.branch, address, end, heading) else {
            continue;
        };
        let active = arrow.branch.from == cursor || arrow.branch.to == cursor;
        // Branches past the last lane share it, so in a large function many
        // pass through a row on the same line (about three for each one
        // drawn, in dockerd's protobuf decoders). Paint each line once.
        let same_line = |(other, other_segment, other_active): &(Arrow, Segment, bool)| {
            matches!(other_segment, Segment::Through)
                && other.lane == arrow.lane
                && other.branch.conditional == arrow.branch.conditional
                && other.branch.backward() == arrow.branch.backward()
                && *other_active == active
        };
        if matches!(segment, Segment::Through) && segments.iter().any(same_line) {
            continue;
        }
        segments.push((*arrow, segment, active));
    }
    let colors = Colors {
        forward: cx.theme().muted_foreground.opacity(0.8),
        backward: cx.theme().info.opacity(0.75),
        active: cx.theme().primary,
    };
    // Clicking a branch's row follows it; clicking a target goes to the branch.
    let follow = segments
        .iter()
        .find_map(|(arrow, segment, _)| match segment {
            Segment::From { .. } => Some(arrow.branch.to),
            _ => None,
        });
    let back = segments
        .iter()
        .find_map(|(arrow, segment, _)| match segment {
            Segment::To { .. } => Some(arrow.branch.from),
            _ => None,
        });
    let target = follow.or(back);
    // The highlighted arrow's ends mark the gutter border in its colour, so
    // the rows it joins stand out.
    let endpoint = segments
        .iter()
        .find(|(_, segment, active)| *active && !matches!(segment, Segment::Through))
        .map(|(arrow, _, active)| colors.of(arrow, *active));
    let painted = segments.clone();
    div()
        .w(width(scale))
        .h_full()
        .flex_shrink_0()
        .relative()
        .mr(px(8. * scale))
        .map(|gutter| match endpoint {
            Some(color) => gutter.border_r_2().border_color(color),
            None => gutter.border_r_1().border_color(cx.theme().border),
        })
        .when_some(target, |gutter, target| {
            gutter
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    cx.stop_propagation();
                    let _ = view.update(cx, |panel, cx| {
                        window.focus(&panel.focus, cx);
                        panel.navigate(target, cx);
                    });
                })
        })
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| paint(&painted, bounds, row_top, scale, colors, window),
            )
            .absolute()
            .size_full(),
        )
        .into_any_element()
}

/// Paints with pixel-snapped quads rather than stroked paths: lines stay
/// crisp and identical row to row, and dashes take their phase from the
/// position in the whole listing (`row_top`), so they run on across rows.
fn paint(
    segments: &[(Arrow, Segment, bool)],
    bounds: Bounds<Pixels>,
    row_top: f32,
    scale: f32,
    colors: Colors,
    window: &mut Window,
) {
    let device = window.scale_factor();
    let snap = |value: f32| (value * device).round() / device;
    let pixel = 1. / device;
    let left = f32::from(bounds.origin.x);
    let top = snap(f32::from(bounds.origin.y));
    let bottom = snap(f32::from(bounds.origin.y + bounds.size.height));
    let middle = snap(f32::from(bounds.origin.y) + f32::from(bounds.size.height) / 2.);
    let right = snap(left + f32::from(bounds.size.width) - 4. * scale);
    let dash = (3. * scale).max(2.);
    let gap = (2. * scale).max(2.);
    let quad = |window: &mut Window, x: f32, y: f32, w: f32, h: f32, color: Hsla| {
        if w > 0. && h > 0. {
            window.paint_quad(fill(
                Bounds::new(point(px(x), px(y)), size(px(w), px(h))),
                color,
            ));
        }
    };
    // Inactive arrows first, so highlighted ones draw on top.
    let mut ordered: Vec<_> = segments.iter().collect();
    ordered.sort_by_key(|(_, _, active)| *active);
    for (arrow, segment, active) in ordered {
        let width = snap(if *active { 2. } else { 1. }).max(pixel);
        let x = snap(right - (10. + arrow.lane as f32 * LANE) * scale);
        let color = colors.of(arrow, *active);
        let vertical = |window: &mut Window, from: f32, to: f32| {
            let (from, to) = (from.min(to), from.max(to));
            if !arrow.branch.conditional {
                return quad(window, x, from, width, to - from, color);
            }
            // Dashes on the listing's own grid, continuous across rows.
            let period = dash + gap;
            let base = row_top - top;
            let mut y = from - (from + base).rem_euclid(period);
            while y < to {
                let start = snap(y.max(from));
                let end = snap((y + dash).min(to));
                quad(window, x, start, width, end - start, color);
                y += period;
            }
        };
        match *segment {
            Segment::Through => vertical(window, top, bottom),
            Segment::From { down } => {
                quad(window, x, middle, right - x, width, color);
                vertical(window, middle, if down { bottom } else { top });
            }
            Segment::To { from_above } => {
                vertical(
                    window,
                    if from_above { top } else { middle },
                    if from_above { middle + width } else { bottom },
                );
                quad(window, x, middle, right - x - pixel, width, color);
                // A pixel-column triangle pointing right.
                let half = snap((3. * scale).max(2.5));
                let columns = (half * 1.4 * device).round().max(2.) as i32;
                for column in 0..columns {
                    let t = column as f32 / columns as f32;
                    let h = snap(half * (1. - t)).max(pixel);
                    let cx = right - (columns - column) as f32 * pixel + pixel;
                    quad(window, cx, middle + width / 2. - h, pixel, h * 2., color);
                }
            }
        }
    }
}
