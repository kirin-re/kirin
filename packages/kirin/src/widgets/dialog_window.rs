//! Forms in their own small windows instead of modals over the workspace, so
//! the program stays visible and usable beside them.
//!
//! A frame gives every form the same chrome: a title bar to drag, a close
//! button, Escape to close, and an optional footer. While the form reports
//! itself busy (saving), it cannot be closed, so a save always finishes in a
//! live window. One window per key: opening the same form again raises it.
use gpui_kit::{
    component::{
        ActiveTheme, Disableable, IconName, Sizable, TitleBar,
        button::{Button, ButtonVariants},
    },
    *,
};
use std::collections::BTreeMap;

actions!(dialog_window, [CloseDialogWindow]);

#[derive(Default)]
struct Open(BTreeMap<String, AnyWindowHandle>);
impl Global for Open {}

pub fn init(cx: &mut App) {
    cx.set_global(Open::default());
    cx.bind_keys([KeyBinding::new(
        "escape",
        CloseDialogWindow,
        Some("DialogWindow"),
    )]);
}

type Footer = Box<dyn Fn(&mut Window, &mut App) -> AnyElement>;
type Busy = Box<dyn Fn(&App) -> bool>;

/// What a form puts in its window.
pub struct Content {
    view: AnyView,
    /// Buttons along the bottom, rebuilt each frame.
    footer: Option<Footer>,
    /// True while the window must stay open (a save in flight).
    busy: Option<Busy>,
}

impl Content {
    pub fn new(view: impl Into<AnyView>) -> Self {
        Self {
            view: view.into(),
            footer: None,
            busy: None,
        }
    }
    pub fn footer(
        mut self,
        footer: impl Fn(&mut Window, &mut App) -> AnyElement + 'static,
    ) -> Self {
        self.footer = Some(Box::new(footer));
        self
    }
    pub fn busy(mut self, busy: impl Fn(&App) -> bool + 'static) -> Self {
        self.busy = Some(Box::new(busy));
        self
    }
}

/// Open a form window titled `title`, about `size`, centred over `parent`.
/// `key` names the form: an open window with the same key is raised instead.
/// `build` makes the form and focuses its first field.
pub fn open(
    key: impl Into<String>,
    title: impl Into<SharedString>,
    size: Size<Pixels>,
    parent: &Window,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut App) -> Content + 'static,
) {
    let key = key.into();
    if let Some(handle) = cx.global::<Open>().0.get(&key).copied()
        && handle
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
    {
        return;
    }
    let title = title.into();
    let over = parent.bounds();
    let origin = point(
        over.origin.x + (over.size.width - size.width) / 2.,
        over.origin.y + (over.size.height - size.height) / 3.,
    );
    // Opened once the current update ends: the window renders its first
    // frame at once, and the caller (often a panel) may still be updating
    // what the form reads.
    cx.defer(move |cx| {
        let result = gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(origin, size))),
                window_min_size: Some(gpui_kit::size(px(320.), px(160.))),
                kind: WindowKind::Dialog,
                focus: true,
                is_minimizable: false,
                titlebar: None,
                window_decorations: Some(WindowDecorations::Client),
                window_background: WindowBackgroundAppearance::Transparent,
                ..TitleBar::window_options()
            },
            cx,
            {
                let title = title.clone();
                move |window, cx| {
                    window.set_window_title(&title);
                    let content = build(window, cx);
                    cx.new(|cx| Frame {
                        title,
                        focus: cx.focus_handle(),
                        content,
                    })
                }
            },
        );
        match result {
            Ok((handle, frame)) => {
                cx.global_mut::<Open>().0.insert(key.clone(), handle);
                let _ = handle.update(cx, |_, window, cx| {
                    let frame = frame.clone();
                    window.on_window_should_close(cx, move |_, cx| !frame.read(cx).busy(cx));
                });
                cx.observe_release(&frame, move |_, cx| {
                    let open = &mut cx.global_mut::<Open>().0;
                    if open.get(&key) == Some(&handle) {
                        open.remove(&key);
                    }
                })
                .detach();
            }
            Err(error) => log::warn!(target: "kirin::ui", "Could not open {title}: {error}"),
        }
    });
}

struct Frame {
    title: SharedString,
    focus: FocusHandle,
    content: Content,
}

impl Frame {
    fn busy(&self, cx: &App) -> bool {
        self.content.busy.as_ref().is_some_and(|busy| busy(cx))
    }
}

impl Render for Frame {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let radii = gpui_kit::component::window_corner_radii(window, cx);
        let busy = self.busy(cx);
        let footer = self
            .content
            .footer
            .as_ref()
            .map(|footer| footer(window, cx));
        div()
            .key_context("DialogWindow")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.background)
            .text_color(theme.foreground)
            .rounded_tl(radii.top_left)
            .rounded_tr(radii.top_right)
            .rounded_bl(radii.bottom_left)
            .rounded_br(radii.bottom_right)
            .on_action(cx.listener(|this, _: &CloseDialogWindow, window, cx| {
                if !this.busy(cx) {
                    window.remove_window();
                }
            }))
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .h_8()
                    .pl_3()
                    .pr_1()
                    .border_b_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .id("dialog-window-title")
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .items_center()
                            .text_sm()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(self.title.clone())
                            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                                window.start_window_move();
                                cx.stop_propagation();
                            }),
                    )
                    .child(
                        Button::new("dialog-window-close")
                            .small()
                            .ghost()
                            .icon(IconName::Close)
                            .tooltip("Close (Esc)")
                            .disabled(busy)
                            .on_click(|_, window, _| window.remove_window()),
                    ),
            )
            .child(
                div()
                    .id("dialog-window-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_4()
                    .child(self.content.view.clone()),
            )
            .children(footer.map(|footer| {
                div()
                    .flex()
                    .flex_shrink_0()
                    .justify_end()
                    .gap_2()
                    .px_4()
                    .py_3()
                    .border_t_1()
                    .border_color(theme.border)
                    .child(footer)
            }))
    }
}
