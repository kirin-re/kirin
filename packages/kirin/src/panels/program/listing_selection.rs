//! Tracks text selection state across virtualized listing rows.

use gpui_kit::{
    base::{
        TextSelectionCoverage, TextSelectionHandle, TextSelectionRegistration, TextSelectionRun,
    },
    component::ActiveTheme,
    *,
};
use std::{
    cell::RefCell,
    collections::{BTreeMap, HashSet},
    rc::Rc,
};

#[derive(Clone, Copy, Default)]
struct ScrollPosition {
    offset: Point<Pixels>,
    row_origin: u64,
}

fn translated_bounds(
    mut bounds: Bounds<Pixels>,
    previous: ScrollPosition,
    current: ScrollPosition,
    viewport_delta: Point<Pixels>,
    row_height: f32,
) -> Bounds<Pixels> {
    // Subtract integer origins before converting to pixels. Keep the original
    // geometry so a far jump and return cannot accumulate rounding error.
    let rows = i128::from(previous.row_origin) - i128::from(current.row_origin);
    let y = rows as f64 * f64::from(row_height) + f64::from(f32::from(current.offset.y))
        - f64::from(f32::from(previous.offset.y));
    bounds.origin += point(current.offset.x - previous.offset.x, px(y as f32)) + viewport_delta;
    bounds
}

struct Run {
    text: String,
    handle: TextSelectionHandle,
    bounds: Option<Bounds<Pixels>>,
    offset: ScrollPosition,
    origin: Point<Pixels>,
    copied: Rc<RefCell<String>>,
    /// Subscription that repaints the window when the selection in this run changes.
    ///
    /// It must live as long as the run. If it is dropped after a frame, a drag inside a single
    /// run shows nothing until something else repaints the window.
    refresh: Option<Subscription>,
}
#[derive(Default)]
struct State {
    runs: BTreeMap<u64, Run>,
    owners: HashSet<EntityId>,
    origin: Point<Pixels>,
    /// Token last clicked, such as a register, name or constant.
    ///
    /// Its other occurrences in view are highlighted.
    token: Option<String>,
}

fn is_token_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '$' | '.' | '@')
}

/// Returns the token of `text` that contains byte `index`, if `index` lies on a token.
fn token_at(text: &str, index: usize) -> Option<&str> {
    let index = index.min(text.len());
    let start = text[..index]
        .char_indices()
        .rev()
        .take_while(|(_, c)| is_token_char(*c))
        .last()
        .map_or(index, |(i, _)| i);
    let end = text[index..]
        .char_indices()
        .find(|(_, c)| !is_token_char(*c))
        .map_or(text.len(), |(i, _)| index + i);
    let token = text[start..end].trim_matches('.');
    (!token.is_empty()).then_some(token)
}

/// Returns the byte ranges of whole-token occurrences of `token` in `text`.
fn occurrences(text: &str, token: &str) -> Vec<std::ops::Range<usize>> {
    text.match_indices(token)
        .map(|(start, _)| start..start + token.len())
        .filter(|range| {
            !text[..range.start].ends_with(is_token_char)
                && !text[range.end..].starts_with(is_token_char)
        })
        .collect()
}

/// Selection and clipboard state shared by the listing runs of a program view.
#[derive(Clone, Default)]
pub struct ListingSelection(Rc<RefCell<State>>);
impl ListingSelection {
    /// Returns `true` if one of this view's runs holds the active selection.
    pub fn owns_active_selection(&self, cx: &App) -> bool {
        let state = self.0.borrow();
        state
            .runs
            .keys()
            .any(|order| owns_selection(&state, *order, cx))
    }

    /// Returns the selected text across runs, one line per run.
    ///
    /// Interior runs that are not on screen are reconstructed through `missing` without
    /// allocating UI elements for them.
    ///
    /// # Returns
    ///
    /// Returns `Ok(None)` if this listing does not own the active selection.
    ///
    /// # Errors
    ///
    /// Returns `Err(())` if the selection spans too many rows or the text exceeds 1 MiB.
    pub fn copy_text(
        &self,
        mut missing: impl FnMut(u64) -> Option<String>,
        cx: &App,
    ) -> Result<Option<String>, ()> {
        let state = self.0.borrow();
        let Some(snapshot) = state.runs.iter().find_map(|(order, run)| {
            owns_selection(&state, *order, cx)
                .then(|| run.handle.snapshot(cx))
                .flatten()
        }) else {
            return Ok(None);
        };
        let order_of = |id| {
            state
                .runs
                .iter()
                .find(|(_, r)| Some(r.handle.entity_id()) == id)
                .map(|(order, _)| *order)
        };
        let (Some(anchor), Some(cursor)) = (
            order_of(snapshot.anchor().entity_id()),
            order_of(snapshot.cursor().entity_id()),
        ) else {
            return Ok(None);
        };
        let first = anchor.min(cursor);
        let last = anchor.max(cursor);

        if last - first >= 4096 * 3 {
            return Err(());
        }
        let mut text = String::new();

        for order in first..=last {
            let part = if let Some(run) = state.runs.get(&order) {
                if order == anchor || order == cursor {
                    Some(run.copied.borrow().clone())
                } else {
                    Some(run.text.clone())
                }
            } else {
                missing(order)
            };
            let Some(part) = part.filter(|part| !part.is_empty()) else {
                continue;
            };

            if text.len() + part.len() + 1 > 1024 * 1024 {
                return Err(());
            }
            if !text.is_empty() {
                text.push('\n');
            }
            text.push_str(&part);
        }
        Ok(Some(text))
    }

    /// Renders `text` with its links and queues it for the run at `order`.
    pub fn linked_text(
        &self,
        order: u64,
        text: String,
        styles: Vec<(std::ops::Range<usize>, HighlightStyle)>,
        scroll: (UniformListScrollHandle, u64),
        links: Option<Links>,
        cx: &mut App,
    ) -> impl IntoElement + use<> {
        let (scroll, row_origin) = scroll;
        let handle = {
            let mut state = self.0.borrow_mut();
            let mut created = false;
            let run = state.runs.entry(order).or_insert_with(|| {
                created = true;
                Run {
                    text: text.clone(),
                    handle: TextSelectionHandle::new(text.clone(), cx),
                    bounds: None,
                    offset: ScrollPosition::default(),
                    origin: Point::default(),
                    copied: Default::default(),
                    refresh: None,
                }
            });

            if run.text != text {
                run.text = text.clone();
                run.handle = TextSelectionHandle::new(text.clone(), cx);
                run.refresh = None;
                created = true;
            }
            let copied = run.copied.clone();
            let owner = Rc::downgrade(&self.0);

            // The callback depends only on the run, so it is installed once per new handle
            // rather than for every row on every frame.
            if created {
                run.handle.copy_with(
                    move |cx| {
                        let Some(owner) = owner.upgrade() else {
                            return String::new();
                        };
                        let owner = owner.borrow();

                        if !owns_selection(&owner, order, cx) {
                            return String::new();
                        }
                        let run = &owner.runs[&order];

                        if run
                            .handle
                            .snapshot(cx)
                            .is_some_and(|s| s.coverage() == TextSelectionCoverage::Full)
                        {
                            run.text.clone()
                        } else {
                            copied.borrow().clone()
                        }
                    },
                    cx,
                );
            }
            (run.handle.clone(), run.copied.clone())
        };
        let (handle, copied) = handle;
        self.0.borrow_mut().owners.insert(handle.entity_id());
        let state = self.0.clone();
        div()
            .relative()
            .flex_shrink_0()
            .whitespace_nowrap()
            .on_modifiers_changed(|_, window, _| window.refresh())
            .child(SelectionText {
                owner: self.0.clone(),
                order,
                handle,
                copied,
                text: text.clone().into(),
                styled: StyledText::new(text).with_highlights(styles),
                color: cx.theme().primary.opacity(0.3),
                links,
                hitbox: None,
            })
            .child(
                canvas(
                    move |bounds, _, _| {
                        let mut state = state.borrow_mut();
                        let origin = state.origin;

                        if let Some(run) = state.runs.get_mut(&order) {
                            run.bounds = Some(bounds);
                            run.offset = ScrollPosition {
                                offset: scroll.0.borrow().base_handle.offset(),
                                row_origin,
                            };
                            run.origin = origin;
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
    }

    /// Forgets runs that were not drawn this frame, unless they hold the selection.
    ///
    /// Views that draw rows at arbitrary positions use this instead of `retain`, which
    /// follows a scrolled list. Only the runs on screen are kept.
    pub fn retain_drawn(&self, drawn: &HashSet<u64>, cx: &App) {
        let mut state = self.0.borrow_mut();
        if state.runs.len() == drawn.len()
            && drawn.iter().all(|order| state.runs.contains_key(order))
        {
            return;
        }
        state
            .runs
            .retain(|order, run| drawn.contains(order) || run.handle.snapshot(cx).is_some());
        state.owners = state
            .runs
            .values()
            .map(|run| run.handle.entity_id())
            .collect();
    }

    /// Returns an element that drops runs scrolled out of view, except selected runs.
    ///
    /// Place it before the list. Visible runs then replace these registrations with their
    /// normal text hitboxes. Selected offscreen runs keep their identity and cached copy text,
    /// so no offscreen row elements need to survive.
    pub fn retain(
        &self,
        scroll: UniformListScrollHandle,
        row_origin: u64,
        row_height: f32,
    ) -> impl IntoElement + use<> {
        let state = self.0.clone();
        canvas(
            move |bounds, window, cx| {
                let mut state = state.borrow_mut();
                state.origin = bounds.origin;
                let offset = ScrollPosition {
                    offset: scroll.0.borrow().base_handle.offset(),
                    row_origin,
                };
                state.runs.retain(|_, run| {
                    run.handle.snapshot(cx).is_some()
                        || run.bounds.is_none_or(|rect| {
                            translated_bounds(
                                rect,
                                run.offset,
                                offset,
                                bounds.origin - run.origin,
                                row_height,
                            )
                            .intersects(&bounds)
                        })
                });
                state.owners = state
                    .runs
                    .values()
                    .map(|run| run.handle.entity_id())
                    .collect();
                for (order, run) in &state.runs {
                    let Some(text_bounds) = run.bounds else {
                        continue;
                    };
                    let text_bounds = translated_bounds(
                        text_bounds,
                        run.offset,
                        offset,
                        bounds.origin - run.origin,
                        row_height,
                    );
                    let hitbox = window.insert_hitbox(text_bounds, HitboxBehavior::Normal);
                    let registration = TextSelectionRegistration::new(hitbox, text_bounds)
                        .with_document_order(*order)
                        .with_text_bounds(vec![text_bounds])
                        .with_rendered_element(&run.handle, window, cx);
                    run.handle.register(registration, window, cx);
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full()
    }
}

fn owns_selection(state: &State, order: u64, cx: &App) -> bool {
    state
        .runs
        .get(&order)
        .and_then(|run| run.handle.snapshot(cx))
        .and_then(|snapshot| snapshot.anchor().entity_id())
        .is_some_and(|anchor| state.owners.contains(&anchor))
}

type FollowReference = Rc<dyn Fn(u64, &mut Window, &mut App)>;

/// Callback that receives the link target under the pointer and the bounds of its text.
type HoverReference = Rc<dyn Fn(u64, Bounds<Pixels>, &mut Window, &mut App)>;

/// Link targets in a piece of rendered listing text.
pub struct Links {
    pub ranges: Vec<(std::ops::Range<usize>, u64)>,
    pub follow: FollowReference,
    /// Callback that reports the target under the pointer for hover previews.
    pub hover: Option<HoverReference>,
}

/// Returns `true` if only the platform command key is held (Cmd on macOS, Ctrl elsewhere).
fn control_only(modifiers: Modifiers) -> bool {
    crate::keybindings::command_only(modifiers)
}

struct SelectionText {
    links: Option<Links>,
    hitbox: Option<Hitbox>,
    owner: Rc<RefCell<State>>,
    order: u64,
    handle: TextSelectionHandle,
    copied: Rc<RefCell<String>>,
    text: SharedString,
    styled: StyledText,
    color: Hsla,
}
impl Element for SelectionText {
    type RequestLayoutState = ();
    type PrepaintState = ();
    fn id(&self) -> Option<ElementId> {
        Some(("listing-selection-text", self.order).into())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let (layout, ()) = self.styled.request_layout(id, inspector, window, cx);
        if let Some(run) = self.owner.borrow_mut().runs.get_mut(&self.order)
            && run.refresh.is_none()
        {
            run.refresh = Some(self.handle.refresh_window_on_change(window, cx));
        }
        (layout, ())
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.styled
            .prepaint(id, inspector, bounds, &mut (), window, cx);
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        self.hitbox = Some(hitbox.clone());
        let registration = TextSelectionRegistration::new(hitbox, bounds)
            .with_document_order(self.order)
            .with_text_bounds(vec![bounds])
            .with_rendered_element(&self.handle, window, cx);
        self.handle.register(registration, window, cx);
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let layout = self.styled.layout().clone();
        let projection = self.handle.update_runs(
            &[
                TextSelectionRun::new(self.text.clone(), layout.clone(), bounds)
                    .with_document_order(self.order),
            ],
            cx,
        );
        let range = owns_selection(&self.owner.borrow(), self.order, cx)
            .then(|| {
                if self
                    .handle
                    .snapshot(cx)
                    .is_some_and(|s| s.coverage() == TextSelectionCoverage::Full)
                {
                    Some(0..self.text.len())
                } else {
                    projection.ranges().first().cloned().flatten()
                }
            })
            .flatten();
        *self.copied.borrow_mut() = range
            .as_ref()
            .map(|range| self.text[range.clone()].to_owned())
            .unwrap_or_default();
        if let Some(range) = range
            && let (Some(start), Some(end)) = (
                layout.position_for_index(range.start),
                layout.position_for_index(range.end),
            )
        {
            window.paint_quad(fill(
                Bounds::from_corners(start, point(end.x, end.y + layout.line_height())),
                self.color,
            ));
        }
        let token = self.owner.borrow().token.clone();

        if let Some(token) = &token {
            for range in occurrences(&self.text, token) {
                if let (Some(start), Some(end)) = (
                    layout.position_for_index(range.start),
                    layout.position_for_index(range.end),
                ) {
                    window.paint_quad(
                        fill(
                            Bounds::from_corners(start, point(end.x, end.y + layout.line_height())),
                            cx.theme().warning.opacity(0.22),
                        )
                        .corner_radii(px(2.)),
                    );
                }
            }
        }
        if let Some(hitbox) = self.hitbox.clone() {
            let owner = Rc::downgrade(&self.owner);
            let text = self.text.clone();
            let layout = layout.clone();
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, _| {
                if phase != DispatchPhase::Capture
                    || event.button != MouseButton::Left
                    || event.modifiers.modified()
                    || event.click_count != 1
                    || !hitbox.is_hovered(window)
                {
                    return;
                }
                let Some(owner) = owner.upgrade() else {
                    return;
                };
                let index = layout
                    .index_for_position(event.position)
                    .unwrap_or_else(|index| index);
                let token = layout
                    .index_for_position(event.position)
                    .ok()
                    .and(token_at(&text, index))
                    .map(str::to_owned);
                let mut owner = owner.borrow_mut();

                if owner.token != token {
                    owner.token = token;
                    window.refresh();
                }
            });
        }
        self.styled
            .paint(id, inspector, bounds, &mut (), &mut (), window, cx);
        if let Some(links) = &self.links {
            let hitbox = self.hitbox.clone().unwrap();
            let ranges: Vec<_> = links
                .ranges
                .iter()
                .filter_map(|(range, target)| {
                    let start = layout.position_for_index(range.start)?;
                    let end = layout.position_for_index(range.end)?;
                    Some((
                        Bounds::from_corners(start, point(end.x, end.y + layout.line_height())),
                        *target,
                    ))
                })
                .collect();
            let hovered = control_only(window.modifiers()) && hitbox.is_hovered(window);

            if hovered {
                for (rect, _) in &ranges {
                    if rect.contains(&window.mouse_position()) {
                        window.set_cursor_style(CursorStyle::PointingHand, &hitbox);
                        window.paint_quad(fill(
                            Bounds::new(
                                point(rect.left(), rect.bottom() - px(2.)),
                                size(rect.size.width, px(1.)),
                            ),
                            cx.theme().link,
                        ));
                    }
                }
            }
            let hover_hitbox = hitbox.clone();
            let hover = links.hover.clone();
            let hover_ranges = ranges.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase != DispatchPhase::Bubble || !hover_hitbox.is_hovered(window) {
                    return;
                }
                if let Some(hover) = &hover
                    && let Some((rect, target)) = hover_ranges
                        .iter()
                        .find(|(rect, _)| rect.contains(&event.position))
                {
                    hover(*target, *rect, window, cx);
                }
                if control_only(event.modifiers) || hovered {
                    window.refresh();
                }
            });
            let follow = links.follow.clone();
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                // A command-click or a double-click follows the link, as in IDA and Binary Ninja.
                if phase == DispatchPhase::Capture
                    && event.button == MouseButton::Left
                    && (control_only(event.modifiers)
                        || (!event.modifiers.modified() && event.click_count == 2))
                    && hitbox.is_hovered(window)
                    && let Some((_, target)) = ranges
                        .iter()
                        .find(|(rect, _)| rect.contains(&event.position))
                {
                    window.prevent_default();
                    cx.stop_propagation();
                    follow(*target, window, cx);
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[core::prelude::v1::test]
    fn selected_bounds_survive_far_jumps_and_return_without_rounding_drift() {
        let bounds = Bounds::new(point(px(500.), px(300.5)), size(px(100.), px(24.)));
        let original = ScrollPosition {
            offset: point(px(-20.), px(-96_001.25)),
            row_origin: u64::MAX - 100_000,
        };

        for row_origin in [0, 146_362_316, original.row_origin - 8192] {
            let away = ScrollPosition {
                offset: Point::default(),
                row_origin,
            };
            let moved = translated_bounds(bounds, original, away, Point::default(), 24.);
            assert!(moved.top() > px(100_000.));
            assert_eq!(
                translated_bounds(bounds, original, original, Point::default(), 24.),
                bounds
            );
        }
        let rebased = ScrollPosition {
            row_origin: original.row_origin + 3000,
            offset: original.offset + point(px(0.), px(72_000.)),
        };
        assert_eq!(
            translated_bounds(bounds, original, rebased, Point::default(), 24.),
            bounds
        );
        let scrolled = ScrollPosition {
            offset: rebased.offset - point(px(0.), px(1.)),
            ..rebased
        };
        assert_eq!(
            translated_bounds(bounds, original, scrolled, Point::default(), 24.).top(),
            px(299.5)
        );
    }

    #[core::prelude::v1::test]
    fn tokens_are_whole_words() {
        let line = "MOV        RAX,qword ptr [RAX + 0x10]";
        assert_eq!(token_at(line, 12), Some("RAX"));
        assert_eq!(token_at(line, 33), Some("0x10"));
        assert_eq!(token_at(line, 6), None);
        assert_eq!(occurrences(line, "RAX"), vec![11..14, 26..29]);
        assert!(occurrences("EAX,RAX", "AX").is_empty());
    }
}
