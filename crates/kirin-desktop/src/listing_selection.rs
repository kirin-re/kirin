//! Retained selection participants for virtualized listing text.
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

struct Run {
    text: String,
    handle: TextSelectionHandle,
    bounds: Option<Bounds<Pixels>>,
    offset: Point<Pixels>,
    origin: Point<Pixels>,
    copied: Rc<RefCell<String>>,
}
#[derive(Default)]
struct State {
    runs: BTreeMap<u64, Run>,
    owners: HashSet<EntityId>,
    origin: Point<Pixels>,
}
#[derive(Clone, Default)]
pub struct ListingSelection(Rc<RefCell<State>>);
impl ListingSelection {
    pub fn owns_active_selection(&self, cx: &App) -> bool {
        let state = self.0.borrow();
        state
            .runs
            .keys()
            .any(|order| owns_selection(&state, *order, cx))
    }

    /// Reconstruct missing interior runs without allocating UI elements for them.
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

    pub fn text(
        &self,
        order: u64,
        text: String,
        styles: Vec<(std::ops::Range<usize>, HighlightStyle)>,
        scroll: UniformListScrollHandle,
        cx: &mut App,
    ) -> impl IntoElement + use<> {
        self.linked_text(order, text, styles, scroll, None, cx)
    }

    pub fn linked_text(
        &self,
        order: u64,
        text: String,
        styles: Vec<(std::ops::Range<usize>, HighlightStyle)>,
        scroll: UniformListScrollHandle,
        links: Option<Links>,
        cx: &mut App,
    ) -> impl IntoElement + use<> {
        let handle = {
            let mut state = self.0.borrow_mut();
            let run = state.runs.entry(order).or_insert_with(|| Run {
                text: text.clone(),
                handle: TextSelectionHandle::new(text.clone(), cx),
                bounds: None,
                offset: Point::default(),
                origin: Point::default(),
                copied: Default::default(),
            });
            if run.text != text {
                run.text = text.clone();
                run.handle = TextSelectionHandle::new(text.clone(), cx);
            }
            let copied = run.copied.clone();
            let owner = Rc::downgrade(&self.0);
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
                            run.offset = scroll.0.borrow().base_handle.offset();
                            run.origin = origin;
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
    }
    /// Register before the list: visible runs then replace these registrations with
    /// their normal text hitboxes. Selected offscreen runs keep their identity and
    /// cached copy projection, but no offscreen row elements need to survive.
    pub fn retain(&self, scroll: UniformListScrollHandle) -> impl IntoElement + use<> {
        let state = self.0.clone();
        canvas(
            move |bounds, window, cx| {
                let mut state = state.borrow_mut();
                state.origin = bounds.origin;
                let offset = scroll.0.borrow().base_handle.offset();
                state.runs.retain(|_, run| {
                    run.handle.snapshot(cx).is_some()
                        || run.bounds.is_none_or(|mut rect| {
                            rect.origin += offset - run.offset + bounds.origin - run.origin;
                            rect.intersects(&bounds)
                        })
                });
                state.owners = state
                    .runs
                    .values()
                    .map(|run| run.handle.entity_id())
                    .collect();
                for (order, run) in &state.runs {
                    let Some(mut text_bounds) = run.bounds else {
                        continue;
                    };
                    text_bounds.origin += offset - run.offset + bounds.origin - run.origin;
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

pub struct Links {
    pub ranges: Vec<(std::ops::Range<usize>, u64)>,
    pub follow: FollowReference,
}

fn control_only(modifiers: Modifiers) -> bool {
    modifiers.control && !modifiers.alt && !modifiers.shift && !modifiers.platform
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
    type RequestLayoutState = Subscription;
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
    ) -> (LayoutId, Subscription) {
        let (layout, ()) = self.styled.request_layout(id, inspector, window, cx);
        (layout, self.handle.refresh_window_on_change(window, cx))
    }
    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Subscription,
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
        _: &mut Subscription,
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
            window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, _| {
                if phase == DispatchPhase::Bubble && (hovered || hover_hitbox.is_hovered(window)) {
                    window.refresh();
                }
            });
            let follow = links.follow.clone();
            window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture
                    && event.button == MouseButton::Left
                    && control_only(event.modifiers)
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
