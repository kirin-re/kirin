//! Forms open as popovers, anchored at the item that they edit in the window that opens them.
//!
//! A window that can show forms mounts one [`FormHost`] inside its theme, next to its `ModalHost`.
//! [`show_form`] builds a form in that host under the owner of the host and inside a zgui-ui
//! `PopoverContent`. Components inside the form read its handle with [`Form::current`] and close it
//! with [`Form::close`]. A window shows at most one form, and opening another replaces it unless
//! the current one is saving.
//!
//! A context menu that opens a form passes the pointer position with [`anchor_at_pointer`].
//! Otherwise, the panel that has focus supplies the position of its cursor item through
//! [`provide_anchor`]. The form opens below that point, or above it when there is no room below.
//! Without either, it opens near the top of the window.
//!
//! Escape, a press outside the form, and Cancel all close the form unless it is saving. Focus then
//! returns to the panel from which the form was opened, if that panel provided an anchor.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use zgui::prelude::*;
use zgui::reactive::{Owner, RenderEffect};
use zgui_ui::overlay::OverlayState;
use zgui_ui::prelude::*;
use zgui_ui_primitives::{Align, Placement, Side};

/// Rectangle in the CSS pixels of a window. Pointer events use this space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    /// Returns the window box of `node` in CSS pixels.
    ///
    /// [`NodeRef::window_bounds`] is in device pixels.
    pub fn of(node: NodeRef) -> Option<Self> {
        let bounds = node.window_bounds()?;
        let scale = node.scale().max(f32::EPSILON);
        Some(Self {
            x: bounds.origin.x.0 / scale,
            y: bounds.origin.y.0 / scale,
            width: bounds.size.width.0 / scale,
            height: bounds.size.height.0 / scale,
        })
    }
}

/// Place where a form opens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Anchor {
    /// Box of the item being edited.
    ///
    /// The form opens below it, or above it when there is no room below.
    Item(Rect),
    /// Area of a panel that has no item to point at. The form opens centered near its top.
    Area(Rect),
}

/// Distance in CSS pixels from the top of an area anchor to the form.
const AREA_INSET: f32 = 48.0;

/// Time that a pointer anchor from [`anchor_at_pointer`] waits for a form to open.
const POINTER_LIFETIME: Duration = Duration::from_secs(2);

impl Anchor {
    /// Returns the box against which the popover is placed.
    fn placed(self) -> Rect {
        match self {
            Self::Item(item) => item,
            Self::Area(area) => Rect {
                x: area.x + area.width / 2.0,
                y: area.y + AREA_INSET,
                width: 0.0,
                height: 0.0,
            },
        }
    }
}

/// Form opened by [`show_form`].
#[derive(Copy, Clone)]
pub struct Form {
    open: RwSignal<bool, LocalStorage>,
    /// If true, the form is saving. A saving form stays open.
    busy: RwSignal<bool, LocalStorage>,
    /// Width of the form in CSS pixels.
    width: f32,
    /// Panel that gets focus back when the form closes, or `None` if no panel provided an anchor.
    restore: StoredValue<Option<NodeRef>, LocalStorage>,
}

impl Form {
    /// Returns the form that encloses the calling component, or `None` outside a form.
    pub fn current() -> Option<Self> {
        use_local_context::<Self>()
    }

    /// Closes the form unless it is saving. Closing returns focus to the panel from which the form
    /// came.
    pub fn close(self) {
        if self.busy.try_get_untracked() == Some(true) {
            return;
        }
        if self.open.try_get_untracked() == Some(true) {
            self.open.set(false);
        }
    }

    /// Clears the saving state and closes the form, even while it is saving. Call this after a
    /// save.
    pub fn finish(self) {
        self.busy.try_set(false);
        if self.open.try_get_untracked() == Some(true) {
            self.open.set(false);
        }
    }

    /// Marks the form as saving or not. A saving form stays open.
    pub fn set_busy(self, busy: bool) {
        if self.busy.try_get_untracked() != Some(busy) {
            self.busy.try_set(busy);
        }
    }

    /// Returns the width of the form in CSS pixels.
    pub fn width(self) -> f32 {
        self.width
    }

    fn restore_focus(self) {
        let Some(Some(node)) = self.restore.try_get_value() else {
            return;
        };
        // Focus moves after the focus handling of the popover itself has run.
        spawn_local(async move { node.focus() });
    }
}

type Build = Box<dyn FnOnce() -> AnyView>;

/// Form that a host shows, placed at its anchor. The view passed to `show_form` builds its
/// contents.
#[derive(Clone)]
struct Entry {
    id: u64,
    form: Form,
    anchor: Option<Anchor>,
    build: Rc<RefCell<Option<Build>>>,
}

/// Form state of one window. [`FormHost`] mounts it.
#[derive(Copy, Clone)]
struct Host {
    window: WindowId,
    focused: Signal<bool>,
    owner: StoredValue<Owner, LocalStorage>,
    entry: RwSignal<Option<Entry>, LocalStorage>,
    focused_node: Signal<Option<NodeId>, LocalStorage>,
}

/// Anchor of a panel, registered by [`provide_anchor`].
struct Provider {
    id: u64,
    root: NodeRef,
    anchor: Rc<dyn Fn() -> Option<Anchor>>,
}

thread_local! {
    /// Hosts of the windows that mount a [`FormHost`] in the order in which they were mounted.
    static HOSTS: RefCell<Vec<Host>> = const { RefCell::new(Vec::new()) };
    /// Anchors that panels provide, grouped by window.
    static PROVIDERS: RefCell<HashMap<WindowId, Vec<Provider>>> = RefCell::new(HashMap::new());
    /// Latest pointer anchor. The next form to open takes it, and only its window can use it.
    static POINTER: RefCell<Option<(WindowId, Rect, Instant)>> = const { RefCell::new(None) };
    /// ID that the next call to `next_id` returns.
    static NEXT: Cell<u64> = const { Cell::new(1) };
}

fn next_id() -> u64 {
    NEXT.with(|n| {
        let id = n.get();
        n.set(id + 1);
        id
    })
}

/// Registers `anchor` as the place where forms open while focus is inside `root`.
///
/// `anchor` is called each time a form opens so that it can read the current cursor item. Call this
/// from the component of a panel. The registration lasts as long as that component.
pub fn provide_anchor(root: NodeRef, anchor: impl Fn() -> Option<Anchor> + 'static) {
    let Some(window) = try_use_window() else {
        return;
    };
    let window = window.id();
    let id = next_id();
    let provider = Provider {
        id,
        root,
        anchor: Rc::new(anchor),
    };
    PROVIDERS.with(|p| p.borrow_mut().entry(window).or_default().push(provider));
    on_cleanup_local(move || {
        let _ = PROVIDERS.try_with(|p| {
            if let Some(list) = p.borrow_mut().get_mut(&window) {
                list.retain(|provider| provider.id != id);
            }
        });
    });
}

/// Anchors the next form opened in `window` at `x`, `y` in CSS pixels.
///
/// A menu item that opens a form calls this first so that the form appears where the menu opened.
/// The anchor expires after `POINTER_LIFETIME`.
pub fn anchor_at_pointer(window: WindowId, x: f32, y: f32) {
    let rect = Rect {
        x,
        y,
        width: 1.0,
        height: 16.0,
    };
    POINTER.with(|p| *p.borrow_mut() = Some((window, rect, Instant::now())));
}

/// Returns the anchor for a form in the window of `host`, with the panel that provided it.
///
/// A recent pointer anchor takes precedence over the anchor of the panel that has focus.
fn anchor_for(host: Host) -> (Option<Anchor>, Option<NodeRef>) {
    let pointer = POINTER
        .with(|p| p.borrow_mut().take())
        .and_then(|(window, rect, at)| {
            (window == host.window && at.elapsed() < POINTER_LIFETIME).then_some(rect)
        });
    let focused = host.focused_node.get_untracked();
    let provider = PROVIDERS.with(|p| {
        p.borrow().get(&host.window).and_then(|list| {
            // Providers are searched from the last one, so a nested panel registered later is
            // preferred.
            list.iter()
                .rev()
                .find(|provider| focused.is_some_and(|node| provider.root.contains(node)))
                .map(|provider| (provider.root, Rc::clone(&provider.anchor)))
        })
    });
    let restore = provider.as_ref().map(|(root, _)| *root);
    let anchor = match pointer {
        Some(rect) => Some(Anchor::Item(rect)),
        None => provider.and_then(|(_, anchor)| anchor()),
    };
    (anchor, restore)
}

/// Mounts the form popovers of a window.
///
/// Put one inside the theme root of each window.
#[component]
pub fn FormHost() -> AnyView {
    let Some(window) = try_use_window() else {
        return AnyView::new(view! { box(style = "display: none;") {} });
    };
    let owner = Owner::current().expect("a component has an owner");
    let host = Host {
        window: window.id(),
        focused: window.focused(),
        owner: StoredValue::new_local(owner),
        entry: RwSignal::new_local(None),
        focused_node: focused_node(),
    };
    HOSTS.with(|hosts| {
        let mut hosts = hosts.borrow_mut();
        hosts.retain(|h| h.window != host.window);
        hosts.push(host);
    });
    let id = host.window;
    on_cleanup_local(move || {
        let _ = HOSTS.try_with(|hosts| hosts.borrow_mut().retain(|h| h.window != id));
        let _ = PROVIDERS.try_with(|p| p.borrow_mut().remove(&id));
    });
    let entry = host.entry;
    AnyView::new(view! {
        box(style = "display: contents;") {
            for entry in move || entry.get().into_iter().collect::<Vec<_>>(), key = |entry: &Entry| entry.id {
                {form_view(entry)}
            }
        }
    })
}

fn form_view(entry: Entry) -> impl IntoView {
    let form = entry.form;
    provide_local_context(form);
    let anchor = NodeRef::new();
    let open = Binding::controlled(
        Signal::derive_local(move || form.open.get()),
        move |open: bool| {
            if !open {
                form.close();
            }
        },
    );
    let closed = RenderEffect::new(move |was: Option<bool>| {
        let now = form.open.get();
        if was == Some(true) && !now {
            form.restore_focus();
        }
        now
    });
    on_cleanup_local(move || drop(closed));
    OverlayState::new(open, false, None)
        .anchored_to(anchor)
        .provide();
    // The build runs when the popover first mounts its content. A closed form never reopens,
    // because the next `show_form` creates a new entry.
    let build = Rc::clone(&entry.build);
    let content = move || build.borrow_mut().take().map(|build| build());
    // The box of the item, or the point near the top of an area. Without an anchor, the form is
    // placed at the top fifth of the window.
    let placed = entry.anchor.map(Anchor::placed);
    let (left, top, width, height) = match placed {
        Some(rect) => (
            format!("{}px", rect.x),
            format!("{}px", rect.y),
            format!("{}px", rect.width),
            format!("{}px", rect.height),
        ),
        None => ("50%".into(), "20%".into(), "0px".into(), "0px".into()),
    };
    let placement = match entry.anchor {
        Some(Anchor::Item(_)) => Placement::new(Side::Bottom, Align::Start),
        _ => Placement::BOTTOM,
    };
    let busy = form.busy;
    view! {
        box(
            class = "kirin-form-anchor",
            node_ref = anchor,
            style:left = left,
            style:top = top,
            style:width = width,
            style:height = height
        ) {}
        PopoverContent(
            placement = placement,
            dismiss_on_outside_press = Signal::derive_local(move || !busy.get()),
            dismiss_on_escape = Signal::derive_local(move || !busy.get()),
            class = "kirin-form-popover"
        ) {
            {content()}
        }
    }
}

/// Shows a form that `view` builds, `width` CSS pixels wide.
///
/// The form opens in the host of `window` if that window has one. Otherwise, it opens in the host
/// of the focused window, or else in the host that registered last. `view` runs once under the
/// owner of the form with the [`struct@Form`] in context.
///
/// # Returns
///
/// Returns `None` if no window has a host, or if the chosen host has a form that is saving.
pub fn show_form<V: IntoView + 'static>(
    window: Option<WindowId>,
    width: f32,
    view: impl FnOnce() -> V + 'static,
) -> Option<Form> {
    let host = HOSTS.with(|hosts| {
        let hosts = hosts.borrow();
        window
            .and_then(|w| hosts.iter().find(|h| h.window == w))
            .or_else(|| hosts.iter().find(|h| h.focused.get_untracked()))
            .or_else(|| hosts.last())
            .copied()
    })?;
    if let Some(open) = host.entry.get_untracked()
        && open.form.open.try_get_untracked() == Some(true)
        && open.form.busy.try_get_untracked() == Some(true)
    {
        return None;
    }
    let (anchor, restore) = anchor_for(host);
    let owner = host.owner.try_get_value()?;
    let form = owner.with(|| Form {
        open: RwSignal::new_local(true),
        busy: RwSignal::new_local(false),
        width,
        restore: StoredValue::new_local(restore),
    });
    let build: Build = Box::new(move || AnyView::new(view()));
    host.entry.set(Some(Entry {
        id: next_id(),
        form,
        anchor,
        build: Rc::new(RefCell::new(Some(build))),
    }));
    Some(form)
}
