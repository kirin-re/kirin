//! Shows the Help → Keyboard shortcuts window, which lists every command by menu with its keys.
//!
//! Keys can be changed in the window. Changes are saved to `keybindings.json` and apply
//! immediately.
//!
//! Recording uses a keystroke interceptor, which runs before key bindings, so the key being
//! recorded never also runs its current command.

use crate::keybindings;
use gpui_kit::{
    component::{
        ActiveTheme, Disableable, IconName, Sizable, TitleBar,
        button::{Button, ButtonVariants},
        input::{Input, InputEvent, InputState},
        kbd::Kbd,
    },
    prelude::FluentBuilder,
    *,
};
use kirin_app::{commands, keybindings::display};

actions!(shortcuts, [CloseShortcuts]);

#[derive(Default)]
struct ShortcutsWindow(Option<AnyWindowHandle>);
impl Global for ShortcutsWindow {}

/// Installs the window state and its close key.
pub fn init(cx: &mut App) {
    cx.set_global(ShortcutsWindow::default());
    cx.bind_keys([KeyBinding::new(
        "escape",
        CloseShortcuts,
        Some("ShortcutsWindow"),
    )]);
}

/// Opens the Keyboard shortcuts window, or raises it when it is already open.
pub fn open(cx: &mut App) {
    if let Some(handle) = cx.global::<ShortcutsWindow>().0
        && handle
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
    {
        return;
    }
    let result = gpui_kit::open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(680.), px(660.)),
                cx,
            ))),
            window_min_size: Some(size(px(480.), px(320.))),
            kind: WindowKind::Dialog,
            focus: true,
            is_minimizable: false,
            titlebar: None,
            window_decorations: Some(WindowDecorations::Client),
            window_background: WindowBackgroundAppearance::Transparent,
            ..TitleBar::window_options()
        },
        cx,
        |window, cx| {
            window.set_window_title("Keyboard shortcuts");
            cx.new(|cx| {
                let editor = Editor::new(window, cx);
                editor
                    .search
                    .update(cx, |search, cx| search.focus(window, cx));
                editor
            })
        },
    );

    match result {
        Ok((handle, _)) => cx.global_mut::<ShortcutsWindow>().0 = Some(handle),
        Err(error) => {
            log::warn!(target: "kirin::ui", "Could not open Keyboard shortcuts: {error}")
        }
    }
}

struct Editor {
    focus: FocusHandle,
    search: Entity<InputState>,

    /// ID of the command whose next key is being recorded.
    recording: Option<String>,
    _intercept: Option<Subscription>,

    /// Note shown under the row of a command after a change, as `(command, text)`.
    notice: Option<(String, String)>,
    _search: Subscription,
}

impl Editor {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search shortcuts…"));
        let subscription = cx.subscribe(&search, |_, _, _: &InputEvent, cx| cx.notify());
        Self {
            focus: cx.focus_handle(),
            search,
            recording: None,
            _intercept: None,
            notice: None,
            _search: subscription,
        }
    }

    fn record(&mut self, command: String, cx: &mut Context<Self>) {
        let this = cx.entity().downgrade();
        self.notice = None;
        self.recording = Some(command);
        self._intercept = Some(cx.intercept_keystrokes(move |event, _, cx| {
            let stroke = &event.keystroke;
            if matches!(
                stroke.key.as_str(),
                "shift" | "control" | "alt" | "platform" | "function"
            ) {
                return;
            }

            // Consume the key so it does not also run the action it is bound to.
            cx.stop_propagation();
            let cancel = stroke.key == "escape" && !stroke.modifiers.modified();
            let key = stroke.unparse(cx.platform_info().os);
            let _ = this.update(cx, |editor, cx| editor.recorded(key, cancel, cx));
        }));
        cx.notify();
    }

    fn recorded(&mut self, key: String, cancel: bool, cx: &mut Context<Self>) {
        let Some(command) = self.recording.take() else {
            return;
        };
        self._intercept = None;

        if cancel {
            cx.notify();
            return;
        }
        let result = keybindings::update(cx, |bindings| bindings.assign(&command, &key));
        let mut notes = Vec::new();

        match result {
            Ok(taken) => {
                let registry = commands::builtins();
                let shown = kirin_app::keybindings::normalize(&key)
                    .map_or_else(|| key.clone(), |key| display(&key));
                for other in taken {
                    let label = registry
                        .commands
                        .get(&other)
                        .map_or(other.clone(), |c| c.label.trim_end_matches('…').into());
                    notes.push(format!("{shown} was removed from {label}."));
                }
                let fixed = keybindings::fixed_uses(&key, cx);

                if !fixed.is_empty() {
                    notes.push(format!(
                        "In program views {shown} also means {}; this shortcut takes precedence there.",
                        fixed.join(", ").to_lowercase()
                    ));
                }
            }
            Err(error) => notes.push(error),
        }
        self.notice = (!notes.is_empty()).then(|| (command, notes.join(" ")));
        cx.notify();
    }

    fn row(&self, command: &kirin_app::commands::Command, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let id = command.id.clone();
        let bindings = keybindings::bindings(cx);
        let keys = bindings.keys(&id);
        let customized = !bindings.is_default(&id);
        let recording = self.recording.as_deref() == Some(id.as_str());
        let mut chips = div().flex().flex_wrap().items_center().gap_1();

        for key in &keys {
            let Some(stroke) = keybindings::keystroke(key, cx) else {
                continue;
            };
            let (command, key) = (id.clone(), key.clone());
            chips = chips.child(
                div()
                    .id(SharedString::from(format!("{id}:{key}")))
                    .group("chip")
                    .flex()
                    .items_center()
                    .gap_0p5()
                    .child(Kbd::new(stroke))
                    .child(
                        Button::new(SharedString::from(format!("remove:{id}:{key}")))
                            .ghost()
                            .xsmall()
                            .icon(IconName::Close)
                            .tooltip(format!("Remove {}", display(&key)))
                            .on_click(cx.listener(move |editor, _, _, cx| {
                                keybindings::update(cx, |bindings| bindings.remove(&command, &key));
                                editor.notice = None;
                                cx.notify();
                            })),
                    ),
            );
        }
        if recording {
            chips = chips.child(
                div()
                    .px_2()
                    .py_0p5()
                    .rounded(theme.radius)
                    .border_1()
                    .border_color(theme.ring)
                    .text_xs()
                    .text_color(theme.foreground)
                    .child("Press a key… (Esc cancels)"),
            );
        } else if keys.is_empty() {
            chips = chips.child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child("No shortcut"),
            );
        }
        let notice = self
            .notice
            .as_ref()
            .filter(|(command, _)| *command == id)
            .map(|(_, text)| text.clone());
        let (add, reset) = (id.clone(), id.clone());
        div()
            .flex()
            .flex_col()
            .gap_1()
            .py_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .min_h(px(26.))
                    .child(
                        div()
                            .w(px(220.))
                            .flex_shrink_0()
                            .text_sm()
                            .when(customized, |label| label.font_weight(FontWeight::MEDIUM))
                            .child(command.label.trim_end_matches('…').to_owned()),
                    )
                    .child(div().flex_1().min_w_0().child(chips))
                    .child(
                        div()
                            .flex()
                            .flex_shrink_0()
                            .gap_1()
                            .child(
                                Button::new(SharedString::from(format!("add:{id}")))
                                    .ghost()
                                    .small()
                                    .icon(IconName::Plus)
                                    .tooltip("Add a shortcut")
                                    .disabled(recording)
                                    .on_click(cx.listener(move |editor, _, _, cx| {
                                        editor.record(add.clone(), cx)
                                    })),
                            )
                            .child(
                                Button::new(SharedString::from(format!("reset:{id}")))
                                    .ghost()
                                    .small()
                                    .icon(IconName::Undo)
                                    .tooltip("Restore the default shortcut")
                                    .disabled(!customized)
                                    .on_click(cx.listener(move |editor, _, _, cx| {
                                        keybindings::update(cx, |bindings| bindings.reset(&reset));
                                        editor.notice = None;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .children(notice.map(|text| {
                div()
                    .pl(px(232.))
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child(text)
            }))
            .into_any_element()
    }

    // Builds the searchable list of commands and their keys.
    fn list(&mut self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let query = self.search.read(cx).value().to_lowercase();
        let registry = commands::builtins();
        let matches = |command: &kirin_app::commands::Command, cx: &App| {
            query.is_empty()
                || command.label.to_lowercase().contains(&query)
                || command.description.to_lowercase().contains(&query)
                || keybindings::bindings(cx)
                    .keys(&command.id)
                    .iter()
                    .any(|key| display(key).to_lowercase().contains(&query))
        };
        let mut sections: Vec<(&str, Vec<&str>)> = commands::MENUS
            .iter()
            .map(|menu| (menu.title, menu.ids()))
            .collect();
        let in_menus: Vec<&str> = sections.iter().flat_map(|(_, ids)| ids.clone()).collect();
        let others: Vec<&str> = registry
            .commands
            .keys()
            .map(String::as_str)
            .filter(|id| !in_menus.contains(id))
            .collect();
        sections.push(("Other commands", others));

        let mut body = div().flex().flex_col().gap_4();

        if let Some(problem) = keybindings::problem(cx) {
            body = body.child(crate::widgets::alerts::strip(
                crate::widgets::alerts::Tone::Warning,
                None,
                problem.to_owned(),
                crate::widgets::alerts::Density::Compact,
                cx,
            ));
        }
        body = body.child(
            Input::new(&self.search)
                .small()
                .prefix(gpui_kit::component::Icon::new(IconName::Search).small()),
        );
        let mut shown = 0;

        for (title, ids) in sections {
            let commands: Vec<_> = ids
                .iter()
                .filter_map(|id| registry.commands.get(*id))
                .filter(|command| matches(command, cx))
                .collect();
            let rows: Vec<AnyElement> = commands
                .into_iter()
                .map(|command| self.row(command, cx))
                .collect();
            if rows.is_empty() {
                continue;
            }
            shown += rows.len();
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .pb_1()
                            .mb_1()
                            .border_b_1()
                            .border_color(theme.border)
                            .child(title.to_owned()),
                    )
                    .children(rows),
            );
        }
        let fixed: Vec<_> = commands::listing_keys()
            .into_iter()
            .filter(|(keys, what)| {
                query.is_empty()
                    || keys.to_lowercase().contains(&query)
                    || what.to_lowercase().contains(&query)
            })
            .collect();
        if !fixed.is_empty() {
            let mut section = div().flex().flex_col().gap_1().child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::MEDIUM)
                    .pb_1()
                    .mb_1()
                    .border_b_1()
                    .border_color(theme.border)
                    .child("Program listing (fixed)"),
            );

            for (keys, what) in fixed {
                section = section.child(
                    div()
                        .flex()
                        .gap_3()
                        .text_sm()
                        .child(
                            // Narrow with the window so descriptions keep room to wrap.
                            div()
                                .w(relative(0.4))
                                .max_w(px(220.))
                                .flex_shrink_0()
                                .font_family(cx.theme().mono_font_family.clone())
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(keys),
                        )
                        .child(div().flex_1().min_w_0().child(what)),
                );
            }
            body = body.child(section);
        } else if shown == 0 {
            body = body.child(
                div()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child("No command or key matches the search."),
            );
        }
        body
    }

    // Builds the footer with the bindings file and the Reset all button.
    fn footer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let customized = !keybindings::bindings(cx).overrides.is_empty();
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_between()
            .gap_3()
            .px_4()
            .py_3()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .min_w_0()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .text_ellipsis()
                    .child(format!(
                        "Saved to {}",
                        kirin_app::keybindings::path().display()
                    )),
            )
            .child(
                Button::new("shortcuts-reset-all")
                    .label("Reset all")
                    .small()
                    .disabled(!customized)
                    .on_click(cx.listener(|editor, _, _, cx| {
                        keybindings::update(cx, |bindings| bindings.overrides.clear());
                        editor.notice = None;
                        editor.recording = None;
                        editor._intercept = None;
                        cx.notify();
                    })),
            )
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let radii = gpui_kit::component::window_corner_radii(window, cx);
        div()
            .key_context("ShortcutsWindow")
            .track_focus(&self.focus)
            .on_action(|_: &CloseShortcuts, window, _| window.remove_window())
            .size_full()
            .flex()
            .flex_col()
            .rounded_tl(radii.top_left)
            .rounded_tr(radii.top_right)
            .rounded_bl(radii.bottom_left)
            .rounded_br(radii.bottom_right)
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(
                div()
                    .flex()
                    .items_center()
                    .h_8()
                    .flex_shrink_0()
                    .px_2()
                    .border_b_1()
                    .border_color(cx.theme().title_bar_border)
                    .child(
                        div()
                            .id("shortcuts-title")
                            .flex_1()
                            .h_full()
                            .flex()
                            .items_center()
                            .text_sm()
                            .child("Keyboard shortcuts")
                            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                                window.start_window_move();
                                cx.stop_propagation();
                            }),
                    )
                    .child(
                        Button::new("close-shortcuts")
                            .small()
                            .ghost()
                            .icon(IconName::Close)
                            .tooltip("Close (Esc)")
                            .on_click(|_, window, _| window.remove_window()),
                    ),
            )
            .child(
                div()
                    .id("shortcuts-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_4()
                    .child(self.list(cx)),
            )
            .child(self.footer(cx))
    }
}
