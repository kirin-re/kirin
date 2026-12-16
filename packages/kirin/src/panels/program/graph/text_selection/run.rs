//! Runs of selectable monospace text.
//!
//! A run is either a part of a listing row or a graph instruction.

use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use kirin_app::assembly::{Kind, Line};
use zgui::geom::{Css, CssPx, Device, DevicePx, Point, Rect, Size};
use zgui::prelude::*;

use super::{Caret, TextSelection, occurrences, token_at};
use crate::panels::program::graph::assembly_style;

const CSS: &str = include_str!("run.css");

/// Callback called with the target of a link under the pointer and its text bounds.
pub type Hover = Rc<dyn Fn(u64, Rect<CssPx, Css>)>;

/// Links within a run's text, each targeting an address.
#[derive(Clone)]
pub struct Links {
    /// Byte ranges of the text that link to an address, each with its target.
    pub ranges: Vec<(Range<usize>, u64)>,
    /// Callback called with the target of a link that the user follows by Ctrl/Cmd+click or
    /// double-click.
    pub follow: Rc<dyn Fn(u64)>,
    /// Callback invoked with the hovered target and its text bounds for previews.
    ///
    /// Bounds are in CSS pixels relative to the window's top-left corner.
    pub hover: Option<Hover>,
}

impl Links {
    fn at(&self, index: usize) -> Option<(Range<usize>, u64)> {
        self.ranges
            .iter()
            .find(|(range, _)| range.contains(&index))
            .cloned()
    }
}

/// Stretch of the run that is drawn in one style.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Segment {
    range: Range<usize>,
    kind: Option<Kind>,
    selected: bool,
    occurrence: bool,
    link: bool,
    /// If true, the stretch covers the stub or slot of an import.
    import: bool,
}

/// Part of a run under the pointer.
struct Hit {
    /// Byte offset of the nearest character boundary, where a caret goes.
    caret: usize,
    /// Byte offset of the character under the pointer, or `None` if the pointer is not over one.
    under: Option<usize>,
}

/// Returns the part of a `chars`-character run under the pointer.
///
/// `x` is in CSS pixels, `bounds` is the run's box in device pixels, and `scale` converts
/// between the two.
fn hit(text: &str, chars: usize, x: f32, bounds: Rect<DevicePx, Device>, scale: f32) -> Hit {
    let width = bounds.size.width.0 / scale;
    let advance = if chars == 0 {
        1.0
    } else {
        width / chars as f32
    };
    let local = x - bounds.origin.x.0 / scale;
    let column = local / advance;
    let byte = |column: usize| {
        text.char_indices()
            .nth(column)
            .map_or(text.len(), |(i, _)| i)
    };
    Hit {
        caret: byte(column.round().clamp(0.0, chars as f32) as usize),
        under: (column >= 0.0 && (column as usize) < chars).then(|| byte(column as usize)),
    }
}

/// Splits a run into uniformly styled segments by token, selection, match, and hovered link.
///
/// Neighbouring pieces that are drawn in the same style are merged.
fn segments(
    text: &str,
    base: &[(Range<usize>, Option<Kind>)],
    selected: Option<Range<usize>>,
    found: &[Range<usize>],
    link: Option<Range<usize>>,
    imported: &[Range<usize>],
) -> Vec<Segment> {
    let mut cuts: Vec<usize> = vec![0, text.len()];
    cuts.extend(base.iter().map(|(r, _)| r.start));
    for range in selected
        .iter()
        .chain(found)
        .chain(link.iter())
        .chain(imported)
    {
        cuts.extend([range.start, range.end]);
    }
    cuts.retain(|&cut| cut <= text.len() && text.is_char_boundary(cut));
    cuts.sort_unstable();
    cuts.dedup();
    let within =
        |range: &Option<Range<usize>>, at: usize| range.as_ref().is_some_and(|r| r.contains(&at));
    let mut out: Vec<Segment> = Vec::new();
    for pair in cuts.windows(2) {
        let (start, end) = (pair[0], pair[1]);
        let kind = base
            .iter()
            .find(|(r, _)| r.contains(&start))
            .and_then(|(_, kind)| *kind);
        let segment = Segment {
            range: start..end,
            kind,
            selected: within(&selected, start),
            occurrence: found.iter().any(|r| r.contains(&start)),
            link: within(&link, start),
            import: imported.iter().any(|r| r.contains(&start)),
        };
        match out.last_mut() {
            Some(last)
                if last.range.end == start
                    && (
                        last.kind,
                        last.selected,
                        last.occurrence,
                        last.link,
                        last.import,
                    ) == (
                        kind,
                        segment.selected,
                        segment.occurrence,
                        segment.link,
                        segment.import,
                    ) =>
            {
                last.range.end = end;
            }
            _ => out.push(segment),
        }
    }
    out
}

/// Shows a run of selectable monospace text colored by token.
///
/// `order` is `line`'s position in `selection`'s document. A press places a caret and picks the
/// token under the pointer, and a drag selects across runs. With `links`, Ctrl/Cmd+click or a
/// double-click follows a link.
#[component]
pub fn SelectableText(
    selection: TextSelection,
    order: u64,
    line: Line,
    #[prop(default = None)] links: Option<Links>,
    /// Byte ranges for an import stub or slot, drawn in the import color.
    #[prop(optional)]
    imported: Vec<Range<usize>>,
    /// If true, the instruction is filler (such as a `nop`) and is drawn at lower opacity.
    #[prop(default = false)]
    filler: bool,
) -> impl IntoView {
    assembly_style::install();
    install_stylesheet("kirin-selectable", CSS);
    let text: Arc<str> = line.text.as_str().into();
    let local: Rc<str> = line.text.as_str().into();
    selection.mount(order, local.clone());
    {
        let local = local.clone();
        on_cleanup_local(move || selection.unmount(order, &local));
    }
    let chars = text.chars().count();
    let base: Arc<Vec<_>> = Arc::new(assembly_style::runs(&line.text, &line.tokens));
    let link_ranges: Arc<Vec<Range<usize>>> = Arc::new(
        links
            .iter()
            .flat_map(|l| l.ranges.iter().map(|(r, _)| r.clone()))
            .collect(),
    );
    // Byte under the pointer while the pointer is over the run.
    let pointer = RwSignal::new_local(None::<usize>);
    let pieces = {
        let text = text.clone();
        Memo::new(move |_| {
            let selected = selection.range(order, text.len());
            let found = selection
                .token()
                .map(|token| occurrences(&text, &token))
                .unwrap_or_default();
            let link = if link_ranges.is_empty() || !selection.command_held() {
                None
            } else {
                pointer
                    .get()
                    .and_then(|at| link_ranges.iter().find(|r| r.contains(&at)).cloned())
            };
            segments(&text, &base, selected, &found, link, &imported)
        })
    };
    // Pointer events carry no box, so read the run's box from the node's last completed frame.
    let node = NodeRef::new();
    let scale = move || node.scale().max(0.1);
    let links = links.map(Rc::new);

    let down = {
        let (text, local, links) = (text.clone(), local.clone(), links.clone());
        move |ev: &mut EventCx<'_, events::PointerDown>| {
            if ev.button != Some(PointerButton::Primary) {
                return;
            }
            let held = ev.modifiers.held();
            selection.set_command(held.primary());
            let Some(bounds) = node.window_bounds() else {
                return;
            };
            let hit = hit(&text, chars, ev.position.x.0, bounds, scale());
            if held == Modifiers::PRIMARY
                && let Some(links) = &links
                && let Some((_, target)) = hit.under.and_then(|at| links.at(at))
            {
                ev.prevent_default();
                ev.stop_propagation();
                (links.follow)(target);
                return;
            }
            if !held.is_empty() && held != Modifiers::SHIFT {
                return;
            }
            let caret = Caret::new(order, hit.caret, local.clone());
            if held.shift() {
                selection.press(caret, true, selection.token.get_untracked());
            } else {
                let token = hit
                    .under
                    .and_then(|at| token_at(&text, at))
                    .map(str::to_owned);
                selection.press(caret, false, token);
            }
        }
    };
    let twice = {
        let (text, links) = (text.clone(), links.clone());
        move |ev: &mut EventCx<'_, events::DoubleClick>| {
            let (Some(links), Some(bounds)) = (&links, node.window_bounds()) else {
                return;
            };
            if !ev.modifiers.held().is_empty() {
                return;
            }
            let hit = hit(&text, chars, ev.position.x.0, bounds, scale());
            if let Some((_, target)) = hit.under.and_then(|at| links.at(at)) {
                ev.prevent_default();
                ev.stop_propagation();
                (links.follow)(target);
            }
        }
    };
    let moved = {
        let (text, local, links) = (text.clone(), local.clone(), links.clone());
        move |ev: &mut EventCx<'_, events::PointerMove>| {
            let Some(bounds) = node.window_bounds() else {
                return;
            };
            let scale = scale();
            let hit = hit(&text, chars, ev.position.x.0, bounds, scale);
            selection.set_command(ev.modifiers.held().primary());
            selection.drag(Caret::new(order, hit.caret, local.clone()));
            let Some(links) = &links else { return };
            if pointer.get_untracked() != hit.under {
                pointer.set(hit.under);
            }
            if let Some(hover) = &links.hover
                && let Some((range, target)) = hit.under.and_then(|at| links.at(at))
            {
                let advance = bounds.size.width.0 / scale / chars.max(1) as f32;
                let column = |byte: usize| text[..byte].chars().count() as f32;
                let left = bounds.origin.x.0 / scale + column(range.start) * advance;
                let rect = Rect::new(
                    Point::new(CssPx(left), CssPx(bounds.origin.y.0 / scale)),
                    Size::new(
                        CssPx((column(range.end) - column(range.start)) * advance),
                        CssPx(bounds.size.height.0 / scale),
                    ),
                );
                hover(target, rect);
            }
        }
    };
    let text_for_view = text.clone();
    view! {
        box(
            node_ref = node,
            class = "kirin-selectable kirin-asm",
            class:kirin-selectable-filler = filler,
            on:pointer_down = down,
            on:double_click = twice,
            on:pointer_move = moved,
            on:pointer_up = move |_| selection.end_drag(),
            on:pointer_leave = move |_| {
                if pointer.get_untracked().is_some() {
                    pointer.set(None);
                }
            }
        ) {
            for piece in move || pieces.get(), key = |s: &Segment| (s.range.start, s.range.end, s.kind.map(|k| k as usize), s.selected, s.occurrence, s.link, s.import) {
                text(
                    class = piece.kind.map_or("", assembly_style::class),
                    class:kirin-selectable__selected = piece.selected,
                    class:kirin-selectable__occurrence = piece.occurrence,
                    class:kirin-selectable__link = piece.link,
                    class:kirin-selectable__import = piece.import
                ) {{text_for_view[piece.range.clone()].to_owned()}}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segments_split_at_every_highlight_and_merge_alike_neighbours() {
        let text = "mov rax, rax";
        let base = assembly_style::runs(
            text,
            &[
                (0..3, Kind::Mnemonic),
                (4..7, Kind::Register),
                (9..12, Kind::Register),
            ],
        );
        let found = occurrences(text, "rax");
        let pieces = segments(text, &base, Some(5..10), &found, None, &[]);
        let shape: Vec<_> = pieces
            .iter()
            .map(|s| (s.range.clone(), s.kind, s.selected, s.occurrence))
            .collect();
        assert_eq!(
            shape,
            [
                (0..3, Some(Kind::Mnemonic), false, false),
                (3..4, None, false, false),
                (4..5, Some(Kind::Register), false, true),
                (5..7, Some(Kind::Register), true, true),
                (7..9, None, true, false),
                (9..10, Some(Kind::Register), true, true),
                (10..12, Some(Kind::Register), false, true),
            ]
        );
        let plain = segments("", &[], None, &[], None, &[]);
        assert!(plain.is_empty());
        let imported = [Range { start: 9, end: 12 }];
        let pieces = segments(text, &base, None, &[], None, &imported);
        assert_eq!(
            pieces
                .iter()
                .map(|s| (s.range.clone(), s.import))
                .collect::<Vec<_>>(),
            [
                (0..3, false),
                (3..4, false),
                (4..7, false),
                (7..9, false),
                (9..12, true)
            ]
        );
    }

    #[test]
    fn the_pointer_picks_the_character_under_it_and_the_nearest_boundary() {
        let bounds = Rect::new(
            Point::new(DevicePx(200.0), DevicePx(0.0)),
            Size::new(DevicePx(160.0), DevicePx(20.0)),
        );
        // The text is ten characters, 8 CSS pixels each at scale 2, starting at x = 100.
        let text = "éax, [rbx]";
        let at = hit(text, 10, 113.0, bounds, 2.0);
        assert_eq!(at.under, Some(2));
        assert_eq!(at.caret, 3);
        let past = hit(text, 10, 190.0, bounds, 2.0);
        assert_eq!((past.under, past.caret), (None, text.len()));
        let before = hit(text, 10, 90.0, bounds, 2.0);
        assert_eq!((before.under, before.caret), (None, 0));
    }
}
