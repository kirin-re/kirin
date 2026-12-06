//! Forms in popovers, anchored at the item they edit in the window that opens them.
//!
//! A window that can show forms mounts one [`FormHost`] inside its theme, next to its `ModalHost`.
//! [`show_form`] builds a form in that host, under the host's owner and inside a zgui-ui
//! `PopoverContent`. The form gets its handle from [`Form::current`] and closes itself with
//! [`Form::close`]. A window shows at most one form, and opening another replaces it unless the
//! current one is saving.
//!
//! A context menu that opens a form passes the pointer position with [`anchor_at_pointer`].
//! Otherwise, the focused panel says where its cursor item is with [`provide_anchor`]. The form
//! opens below that point, or above it if there is more room there. Without either, it opens near
//! the top of the window.
//!
//! Escape, a press outside the form and Cancel all close the form unless it is saving. Focus then
//! returns to the panel it was opened from.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use zgui::prelude::*;
use zgui::reactive::{Owner, RenderEffect};
use zgui_ui::overlay::OverlayState;
use zgui_ui::prelude::*;
use zgui_ui_primitives::{Align, Placement, Side};

/// A rectangle in a window's CSS pixels, the space pointer events report in.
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

/// Where a form opens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Anchor {
    /// The item being edited: the form opens below or above it.
    Item(Rect),
    /// A panel with no item to point at: the form opens near its top, centred.
    Area(Rect),
}

/// Distance from the top of an area anchor to the form.
const AREA_INSET: f32 = 48.0;

/// Time that a pointer anchor waits for the form it was named for.
const POINTER_LIFETIME: Duration = Duration::from_secs(2);

impl Anchor {
    /// Returns the box that the popover is placed against.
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

/// An open form.
#[derive(Copy, Clone)]
pub struct Form {
    open: RwSignal<bool, LocalStorage>,
    /// True while a save is running. The form stays open until it finishes.
    busy: RwSignal<bool, LocalStorage>,
    /// Its width in CSS pixels.
    width: f32,
    /// The panel focus returns to when the form closes.
    restore: StoredValue<Option<NodeRef>, LocalStorage>,
}

impl Form {
    /// Returns the form that the calling component is inside.
    pub fn current() -> Option<Self> {
        use_local_context::<Self>()
    }

    /// Closes the form unless it is saving, and returns focus to where it was.
    pub fn close(self) {
        if self.busy.try_get_untracked() == Some(true) {
            return;
        }
        if self.open.try_get_untracked() == Some(true) {
            self.open.set(false);
        }
    }

    /// Closes the form from inside it, as after a save, however busy it said it was.
    pub fn finish(self) {
        self.busy.try_set(false);
        if self.open.try_get_untracked() == Some(true) {
            self.open.set(false);
        }
    }

    /// Says whether the form is saving, which keeps it open.
    pub fn set_busy(self, busy: bool) {
        if self.busy.try_get_untracked() != Some(busy) {
            self.busy.try_set(busy);
        }
    }

    /// Its width in CSS pixels.
    pub fn width(self) -> f32 {
        self.width
    }

    fn restore_focus(self) {
        let Some(Some(node)) = self.restore.try_get_value() else {
            return;
        };
        // After the popover's own focus handling has run.
        spawn_local(async move { node.focus() });
    }
}

type Build = Box<dyn FnOnce() -> AnyView>;

#[derive(Clone)]
struct Entry {
    id: u64,
    form: Form,
    anchor: Option<Anchor>,
    build: Rc<RefCell<Option<Build>>>,
}

#[derive(Copy, Clone)]
struct Host {
    window: WindowId,
    focused: Signal<bool>,
    owner: StoredValue<Owner, LocalStorage>,
    entry: RwSignal<Option<Entry>, LocalStorage>,
    focused_node: Signal<Option<NodeId>, LocalStorage>,
}

struct Provider {
    id: u64,
    root: NodeRef,
    anchor: Rc<dyn Fn() -> Option<Anchor>>,
}

thread_local! {
    static HOSTS: RefCell<Vec<Host>> = const { RefCell::new(Vec::new()) };
    static PROVIDERS: RefCell<HashMap<WindowId, Vec<Provider>>> = RefCell::new(HashMap::new());
    static POINTER: RefCell<Option<(WindowId, Rect, Instant)>> = const { RefCell::new(None) };
    static NEXT: Cell<u64> = const { Cell::new(1) };
}

fn next_id() -> u64 {
    NEXT.with(|n| {
        let id = n.get();
        n.set(id + 1);
        id
    })
}

/// Sets where forms appear when they open while focus is inside `root`.
///
/// `anchor` is asked when a form opens. Call it from the component of a panel, in its window. It
/// lasts as long as the component.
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

/// Anchors the next form opened in `window` at the pointer, at `x`, `y` in CSS pixels.
///
/// A menu item that opens a form calls this first, so the form appears where the menu opened.
pub fn anchor_at_pointer(window: WindowId, x: f32, y: f32) {
    let rect = Rect {
        x,
        y,
        width: 1.0,
        height: 16.0,
    };
    POINTER.with(|p| *p.borrow_mut() = Some((window, rect, Instant::now())));
}

/// Returns where a form in the window of `host` opens.
///
/// A fresh pointer anchor wins over the anchor of the focused panel.
fn anchor_for(host: Host) -> (Option<Anchor>, Option<NodeRef>) {
    let pointer = POINTER
        .with(|p| p.borrow_mut().take())
        .and_then(|(window, rect, at)| {
            (window == host.window && at.elapsed() < POINTER_LIFETIME).then_some(rect)
        });
    let focused = host.focused_node.get_untracked();
    let provider = PROVIDERS.with(|p| {
        p.borrow().get(&host.window).and_then(|list| {
            // The innermost panel holding focus: a later provider inside an earlier one wins.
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
    // Built when the popover first mounts its content; a form never opens again once closed.
    let build = Rc::clone(&entry.build);
    let content = move || build.borrow_mut().take().map(|build| build());
    // The item's box, or the point under an area's top; the window's top fifth without one.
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

/// Shows the form that `view` builds, `width` CSS pixels wide.
///
/// The form opens in the host of `window`, otherwise of the focused window, and otherwise of the
/// window whose host registered last. `view` runs once, under the owner of the form, with the
/// [`struct@Form`] in context.
///
/// # Returns
///
/// Returns `None` if no window has a host or the form of the window is saving.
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
