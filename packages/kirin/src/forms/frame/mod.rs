//! The frame shared by every form.
//!
//! A form opens either as a popover anchored at the item it edits ([`popover`]), or as a small
//! window ([`open`]) so that the program stays visible beside it.
//!
//! [`FormFrame`] gives a form its title, closes it on Escape, and lays out a scrolling body and an
//! optional footer. A form cannot be closed while it is saving, so a save always finishes.

mod body;
mod keys;

pub use body::{FormBodyProps, FormFooterProps};
pub use keys::{autofocus, is_enter, is_escape};

use crate::state::App;
use crate::widgets::dialogs::Form;
use zgui::prelude::*;
use zgui::reactive::{RenderEffect, UnsyncCallback};

use crate::forms::style;
use crate::widgets::window::{WindowBarProps, WindowFrameProps};

/// The smallest a form window may be made.
const MIN_SIZE: (f32, f32) = (320.0, 160.0);

/// Opens the form window `key`, titled `title`, about `size` CSS pixels.
///
/// The window holds what `view` builds, a [`FormFrame`]. If it is open already, it is raised
/// instead.
pub fn open<F, V>(
    app: App,
    key: impl Into<String>,
    title: impl Into<String>,
    size: (f32, f32),
    view: F,
) where
    F: Fn() -> V + 'static,
    V: IntoView + 'static,
{
    let title = title.into();
    let options = crate::widgets::window::options(title.clone())
        .with_size(size.0, size.1)
        .with_min_size(MIN_SIZE.0, MIN_SIZE.1);
    if app.dialogs.open(key, options, view).is_none() {
        log::warn!(target: "kirin::ui", "Could not open {title}: no window is open yet");
    }
}

/// Opens the form `view` builds in a popover over `window`, or the focused window if none.
///
/// The popover is `width` CSS pixels wide and sits at the item the focused panel or the last
/// context menu names.
pub fn popover<V: IntoView + 'static>(
    window: Option<WindowId>,
    width: f32,
    view: impl FnOnce() -> V + 'static,
) {
    if crate::widgets::dialogs::show_form(window, width, view).is_none() {
        log::info!(target: "kirin::ui", "A form is saving; the new one did not open");
    }
}

/// Closes the form the calling component is in: its popover, or otherwise its window.
///
/// A form calls it after a save or from its Cancel button, which it disables while saving.
#[derive(Clone)]
pub enum Close {
    Popover(Form),
    Window(WindowHandle),
}

impl Close {
    pub fn close(&self) {
        match self {
            Self::Popover(form) => form.finish(),
            Self::Window(window) => window.close(),
        }
    }
}

/// Returns how the calling form closes.
pub fn use_close() -> Close {
    match Form::current() {
        Some(form) => Close::Popover(form),
        None => Close::Window(use_window()),
    }
}

/// Shows the frame of a form around `children`, which are usually `FormBody` and `FormFooter`.
#[component]
pub fn FormFrame(
    /// The title bar's text.
    #[prop(into)]
    title: Signal<String, LocalStorage>,
    /// If true, the window stays open while a save is in flight.
    #[prop(into, default = Signal::stored_local(false))]
    busy: Signal<bool, LocalStorage>,
    /// If true, focuses the window itself on open, so its keys such as Escape work at once.
    ///
    /// Set it for a window without a field to start in.
    #[prop(default = false)]
    focus_window: bool,
    /// If false, the window has no resize edges and no Maximize button. Match the window options.
    #[prop(default = true)]
    resizable: bool,
    children: Children,
) -> AnyView {
    style::install();
    let app = App::get();
    if let Some(form) = Form::current() {
        return popover_frame(app, form, title, busy, focus_window, children);
    }
    let window = use_window();
    let guard = on_close_request(move || {
        if busy.get_untracked() {
            CloseResponse::Veto
        } else {
            CloseResponse::Close
        }
    });
    on_cleanup_local(move || drop(guard));
    // The window's title follows the form's, as a renamed item would.
    let titled = {
        let window = window.clone();
        RenderEffect::new(move |_| window.set_title(title.get()))
    };
    on_cleanup_local(move || drop(titled));

    let close = {
        let window = window.clone();
        move || {
            if !busy.get_untracked() {
                window.close();
            }
        }
    };
    let on_key = {
        let close = close.clone();
        let window = window.clone();
        move |ev: &mut EventCx<'_, events::KeyDown>| {
            if is_escape(ev) {
                ev.stop_propagation();
                close();
            } else {
                keys::app_command(app, ev, &window);
            }
        }
    };
    let root = NodeRef::new();
    if focus_window {
        autofocus(root);
    }
    AnyView::new(view! {
        WindowFrame(resizable = resizable) {
            column(class = "kirin-window__body kirin-form", node_ref = root, tabindex = Focus::Programmatic, on:key_down = on_key) {
                WindowBar(title = title, on_close = UnsyncCallback::new(move |()| close()), close_disabled = busy) {}
                {children.into_view_once()}
            }
        }
    })
}

/// Shows the chrome of a form in a popover: its title over the children.
///
/// Escape closes the popover, and the window's app-wide keys still work.
fn popover_frame(
    app: App,
    form: Form,
    title: Signal<String, LocalStorage>,
    busy: Signal<bool, LocalStorage>,
    focus_window: bool,
    children: Children,
) -> AnyView {
    let saving = RenderEffect::new(move |_| form.set_busy(busy.get()));
    on_cleanup_local(move || drop(saving));
    let window = use_window();
    let on_key = move |ev: &mut EventCx<'_, events::KeyDown>| keys::app_command(app, ev, &window);
    let root = NodeRef::new();
    if focus_window {
        autofocus(root);
    }
    AnyView::new(view! {
        column(
            class = "kirin-form kirin-form--popover",
            node_ref = root,
            tabindex = Focus::Programmatic,
            style:width = format!("{}px", form.width()),
            on:key_down = on_key
        ) {
            text(class = "kirin-form__heading kirin-ellipsis") {{move || title.get()}}
            {children.into_view_once()}
        }
    })
}
