//! Modal dialogs over a window.
//!
//! A command, a task, or a listener can open a modal dialog over a window.
//!
//! A window that can show modal dialogs mounts one [`ModalHost`] inside its `ThemeRoot`.
//! [`show_modal`] then builds a view inside a zgui-ui [`Dialog`] in that host under the owner of
//! the host. Any state that the view creates lives as long as the dialog. The view provides its own
//! `DialogContent` or `AlertDialog` parts and closes itself with [`Modal::close`].

use std::cell::RefCell;
use std::rc::Rc;

use zgui::prelude::*;
use zgui::reactive::{Owner, UnsyncCallback};
use zgui_ui::prelude::*;

/// Function that builds the content of a modal from the handle that closes it.
type Build = Box<dyn FnOnce(Modal) -> AnyView>;

/// Modal in a host. The view that builds its content runs when the modal first mounts.
#[derive(Clone)]
struct Entry {
    id: u64,
    modal: Modal,
    build: Rc<RefCell<Option<Build>>>,
}

/// Modal state of one window. [`ModalHost`] mounts it.
#[derive(Copy, Clone)]
struct Host {
    window: WindowId,
    owner: StoredValue<Owner, LocalStorage>,
    entries: RwSignal<Vec<Entry>, LocalStorage>,
}

thread_local! {
    /// Registered [`ModalHost`] instances, in mount order.
    static HOSTS: RefCell<Vec<Host>> = const { RefCell::new(Vec::new()) };
    /// ID of the next modal.
    static NEXT: std::cell::Cell<u64> = const { std::cell::Cell::new(1) };
}

/// Modal dialog that [`show_modal`] opened.
#[derive(Copy, Clone)]
pub struct Modal {
    /// Controls whether the dialog is open.
    open: RwSignal<bool, LocalStorage>,
    /// Callbacks that run once when the dialog closes.
    closed: StoredValue<Vec<Box<dyn FnOnce()>>, LocalStorage>,
}

impl Modal {
    /// Registers `callback` to run once when the dialog closes.
    pub fn on_close(self, callback: impl FnOnce() + 'static) {
        self.closed.update_value(|callbacks| {
            callbacks.push(Box::new(callback));
        });
    }

    /// Closes the dialog in the same way as Escape or its close button.
    pub fn close(self) {
        if self.open.try_get_untracked() == Some(true) {
            self.open.set(false);
        }
        self.closed_now();
    }

    fn closed_now(self) {
        let callbacks = self
            .closed
            .try_update_value(std::mem::take)
            .unwrap_or_default();
        for callback in callbacks {
            callback();
        }
    }
}

/// Mounts the modal dialogs of a window.
///
/// Put one inside the theme root of each window.
#[component]
pub fn ModalHost() -> AnyView {
    let Some(window) = try_use_window() else {
        return AnyView::new(view! { box(style = "display: none;") {} });
    };
    let owner = Owner::current().expect("a component has an owner");
    let host = Host {
        window: window.id(),
        owner: StoredValue::new_local(owner),
        entries: RwSignal::new_local(Vec::new()),
    };
    HOSTS.with(|hosts| {
        let mut hosts = hosts.borrow_mut();
        hosts.retain(|h| h.window != host.window);
        hosts.push(host);
    });
    let id = host.window;
    on_cleanup_local(move || {
        let _ = HOSTS.try_with(|hosts| hosts.borrow_mut().retain(|h| h.window != id));
    });
    let entries = host.entries;
    AnyView::new(view! {
        box(style = "display: contents;") {
            for entry in move || entries.get(), key = |entry: &Entry| entry.id {
                {modal_view(entry)}
            }
        }
    })
}

fn modal_view(entry: Entry) -> impl IntoView {
    let modal = entry.modal;
    let content = entry.build.borrow_mut().take().map(|build| build(modal));
    let changed = UnsyncCallback::new(move |open: bool| {
        if !open {
            modal.closed_now();
        }
    });
    view! {
        Dialog(open = modal.open, on_open_change = changed) {
            {content}
        }
    }
}

/// Shows `view` in a modal dialog over `window`.
///
/// The dialog opens over the host of `window` if that window has one. Otherwise, it opens over the
/// host that registered last. `view` runs once under the owner of the dialog.
///
/// # Returns
///
/// Returns `None` if no window has a host.
pub fn show_modal<V: IntoView + 'static>(
    window: Option<WindowId>,
    view: impl FnOnce(Modal) -> V + 'static,
) -> Option<Modal> {
    let host = HOSTS.with(|hosts| {
        let hosts = hosts.borrow();
        window
            .and_then(|w| hosts.iter().find(|h| h.window == w))
            .or_else(|| hosts.last())
            .copied()
    })?;
    let id = NEXT.with(|n| {
        let id = n.get();
        n.set(id + 1);
        id
    });
    let owner = host.owner.try_get_value()?;
    let modal = owner.with(|| Modal {
        open: RwSignal::new_local(true),
        closed: StoredValue::new_local(Vec::new()),
    });
    let build: Build = Box::new(move |modal| AnyView::new(view(modal)));
    // Closed dialogs are removed only when the next dialog opens so that their exit animation can
    // finish.
    host.entries.update(|entries| {
        entries.retain(|e| e.modal.open.try_get_untracked() == Some(true));
        entries.push(Entry {
            id,
            modal,
            build: Rc::new(RefCell::new(Some(build))),
        });
    });
    Some(modal)
}

/// Returns `true` if `window` shows a modal dialog. If `window` is `None`, checks every window.
pub fn modal_open(window: Option<WindowId>) -> bool {
    let hosts = HOSTS.with(|hosts| hosts.borrow().clone());
    hosts
        .iter()
        .filter(|h| window.is_none_or(|w| h.window == w))
        .any(|h| {
            h.entries
                .try_with(|e| e.iter().any(|e| e.modal.open.try_get().unwrap_or(false)))
                .unwrap_or(false)
        })
}
