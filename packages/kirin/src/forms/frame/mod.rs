//! Provides the frame that every form shares.
//!
//! A form opens either as a popover anchored at the item it edits ([`popover`]), or in a window
//! of its own, such as Preferences.
//!
//! [`FormFrame`] gives a form its title and closes it on Escape. It lays out the form's children,
//! usually a `FormBody` and a `FormFooter`. A form cannot be closed while it is saving, so a save
//! always finishes.

mod body;
mod keys;
mod submission;

pub use body::{FormBodyProps, FormFooterProps};
pub use keys::{autofocus, is_escape, on_enter};
pub use submission::{CancelButtonProps, SaveButtonProps, Submission};

use crate::widgets::dialogs::Form;
use zgui::prelude::*;
use zgui::reactive::{RenderEffect, UnsyncCallback};

use crate::forms::style;
use crate::widgets::window::{WindowBarProps, WindowFrameProps};

/// Opens the form `view` builds in a popover over `window`, or the focused window if none.
///
/// The popover is `width` CSS pixels wide. It sits at the item that the focused panel or the last
/// context menu marks.
pub fn popover<V: IntoView + 'static>(
    window: Option<WindowId>,
    width: f32,
    view: impl FnOnce() -> V + 'static,
) {
    if crate::widgets::dialogs::show_form(window, width, view).is_none() {
        log::info!(target: "kirin::ui", "A form is saving; the new one did not open");
    }
}

/// How the form that a component belongs to closes: its popover, or its window otherwise.
#[derive(Clone)]
pub enum Close {
    Popover(Form),
    Window(WindowHandle),
}

impl Close {
    /// Closes the form. A form calls it after a save and from its Cancel button.
    /// The Cancel button is disabled while a save runs.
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
    /// If true, a save is running, and the form cannot be closed until it finishes.
    #[prop(into, default = Signal::stored_local(false))]
    busy: Signal<bool, LocalStorage>,
    /// If true, focuses the window itself on open so that its keys, such as Escape, work at once.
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
    if let Some(form) = Form::current() {
        return popover_frame(form, title, busy, focus_window, children);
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
    // Keeps the window title in step with the form title, which can change while the form is open.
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
                keys::app_command(ev, &window);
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

/// Shows a form in a popover, with its title above the children.
///
/// Escape closes the popover, and app-wide keys still work in it.
fn popover_frame(
    form: Form,
    title: Signal<String, LocalStorage>,
    busy: Signal<bool, LocalStorage>,
    focus_window: bool,
    children: Children,
) -> AnyView {
    let saving = RenderEffect::new(move |_| form.set_busy(busy.get()));
    on_cleanup_local(move || drop(saving));
    let window = use_window();
    let on_key = move |ev: &mut EventCx<'_, events::KeyDown>| keys::app_command(ev, &window);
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
