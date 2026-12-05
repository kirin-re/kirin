//! Shows the About Kirin window.

use gpui_kit::{
    component::{
        ActiveTheme, IconName, Sizable, TitleBar,
        button::{Button, ButtonVariants},
    },
    *,
};

actions!(about, [CloseAbout]);
#[derive(Default)]
struct AboutWindow(Option<AnyWindowHandle>);
impl Global for AboutWindow {}

/// Installs the window state and its close key.
pub fn init(cx: &mut App) {
    cx.set_global(AboutWindow::default());
    cx.bind_keys([KeyBinding::new("escape", CloseAbout, Some("AboutKirin"))]);
}

/// Opens the About window, or raises it when it is already open.
pub fn open(cx: &mut App) {
    if let Some(handle) = cx.global::<AboutWindow>().0
        && handle
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
    {
        return;
    }
    match gpui_kit::open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(360.), px(220.)),
                cx,
            ))),
            window_min_size: Some(size(px(360.), px(220.))),
            kind: WindowKind::Dialog,
            focus: true,
            is_resizable: false,
            is_minimizable: false,
            titlebar: None,
            window_decorations: Some(WindowDecorations::Client),
            window_background: WindowBackgroundAppearance::Transparent,
            ..TitleBar::window_options()
        },
        cx,
        |window, cx| {
            window.set_window_title("About Kirin");
            cx.new(|cx| {
                let focus = cx.focus_handle();
                window.focus(&focus, cx);
                About { focus }
            })
        },
    ) {
        Ok((handle, _)) => cx.global_mut::<AboutWindow>().0 = Some(handle),
        Err(error) => log::warn!(target: "kirin::ui", "Could not open About Kirin: {error}"),
    }
}
struct About {
    focus: FocusHandle,
}
impl Render for About {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let radii = gpui_kit::component::window_corner_radii(window, cx);
        div()
            .key_context("AboutKirin")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .rounded_tl(radii.top_left)
            .rounded_tr(radii.top_right)
            .rounded_bl(radii.bottom_left)
            .rounded_br(radii.bottom_right)
            .on_action(cx.listener(|_, _: &CloseAbout, window, _| window.remove_window()))
            .child(
                div()
                    .flex()
                    .items_center()
                    .h_8()
                    .px_2()
                    .border_b_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .id("about-title")
                            .flex_1()
                            .text_sm()
                            .child("About Kirin")
                            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                                window.start_window_move();
                                cx.stop_propagation();
                            }),
                    )
                    .child(
                        Button::new("close-about")
                            .small()
                            .ghost()
                            .icon(IconName::Close)
                            .tooltip("Close")
                            .on_click(|_, window, _| window.remove_window()),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .p_5()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap_3()
                            .child(
                                div()
                                    .text_xl()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child("KIRIN"),
                            )
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(cx.theme().muted_foreground)
                                    .child(format!("Version {}", env!("CARGO_PKG_VERSION"))),
                            ),
                    )
                    .child(
                        div()
                            .text_sm()
                            .child("Graphical static analysis & reverse-engineering workbench."),
                    )
                    .child(div().h_px().bg(cx.theme().border))
                    .child(
                        div()
                            .text_sm()
                            .text_color(cx.theme().muted_foreground)
                            .child(format!(
                                "Powered by Kuna {}",
                                kirin_app::analysis::open::SUPPORTED_ENGINE_VERSION
                            )),
                    ),
            )
    }
}
