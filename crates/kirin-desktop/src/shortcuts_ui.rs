//! Help → Keyboard shortcuts: every command, by menu, with its keys, which
//! can be changed here. Changes save to `keybindings.json` and apply at once.
//!
//! Recording uses a keystroke interceptor, which runs before key bindings,
//! so the key being recorded never also runs its current command.
use crate::keybindings;
use gpui_kit::{
    component::{
        ActiveTheme, Disableable, IconName, Sizable,
        button::{Button, ButtonVariants},
        input::{Input, InputEvent, InputState},
        kbd::Kbd,
    },
    prelude::FluentBuilder,
    *,
};
use kirin_application::{commands, keybindings::display};

pub fn open(window: &mut Window, cx: &mut App) {
    crate::dialog_window::open(
        "shortcuts",
        "Keyboard shortcuts",
        size(px(680.), px(660.)),
        window,
        cx,
        move |window, cx| {
            let editor = cx.new(|cx| Editor::new(window, cx));
            let search = editor.read(cx).search.clone();
            search.update(cx, |search, cx| search.focus(window, cx));
            let footer = editor.downgrade();
            crate::dialog_window::Content::new(editor).footer(move |_, cx| {
                let customized = !keybindings::bindings(cx).overrides.is_empty();
                let footer = footer.clone();
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .w_full()
                    .gap_3()
                    .child(
                        div()
                            .min_w_0()
                            .text_xs()
                            .text_color(cx.theme().muted_foreground)
                            .text_ellipsis()
                            .child(format!(
                                "Saved to {}",
                                kirin_application::keybindings::path().display()
                            )),
                    )
                    .child(
                        Button::new("shortcuts-reset-all")
                            .label("Reset all")
                            .small()
                            .disabled(!customized)
                            .on_click(move |_, _, cx| {
                                keybindings::update(cx, |bindings| bindings.overrides.clear());
                                let _ = footer.update(cx, |editor, cx| {
                                    editor.notice = None;
                                    editor.recording = None;
                                    editor._intercept = None;
                                    cx.notify();
                                });
                            }),
                    )
                    .into_any_element()
            })
        },
    );
}

struct Editor {
    search: Entity<InputState>,
    /// The command whose next key is being recorded.
    recording: Option<String>,
    _intercept: Option<Subscription>,
    /// A note under one command's row after a change: (command, text).
    notice: Option<(String, String)>,
    _search: Subscription,
}

impl Editor {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search shortcuts…"));
        let subscription = cx.subscribe(&search, |_, _, _: &InputEvent, cx| cx.notify());
        Self {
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
            // Consume the key so it does not also run what it is bound to.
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
                let shown = kirin_application::keybindings::normalize(&key)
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

    fn row(
        &self,
        command: &kirin_application::registry::Command,
        cx: &mut Context<Self>,
    ) -> AnyElement {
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
}

impl Render for Editor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let query = self.search.read(cx).value().to_lowercase();
        let registry = commands::builtins();
        let matches = |command: &kirin_application::registry::Command, cx: &App| {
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
            .map(|menu| {
                (
                    menu.title,
                    menu.commands
                        .iter()
                        .copied()
                        .filter(|id| !id.is_empty())
                        .collect(),
                )
            })
            .collect();
        let in_menus: Vec<&str> = sections.iter().flat_map(|(_, ids)| ids.clone()).collect();
        let others: Vec<&str> = registry
            .commands
            .keys()
            .map(String::as_str)
            .filter(|id| !in_menus.contains(id))
            .collect();
        sections.push(("Other commands", others));

        // Bottom padding keeps the last section clear of the footer.
        let mut body = div().flex().flex_col().gap_4().pb_4();
        if let Some(problem) = keybindings::problem(cx) {
            body = body.child(crate::alerts::strip(
                crate::alerts::Tone::Warning,
                None,
                problem.to_owned(),
                crate::alerts::Density::Compact,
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
        let fixed: Vec<_> = commands::LISTING_KEYS
            .iter()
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
                            // Narrows with the window, so descriptions keep room to wrap.
                            div()
                                .w(relative(0.4))
                                .max_w(px(220.))
                                .flex_shrink_0()
                                .font_family("Noto Sans Mono")
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(*keys),
                        )
                        .child(div().flex_1().min_w_0().child(*what)),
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
}
