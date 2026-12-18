//! Embedded terminal page of Preferences.

use crate::state::App;
use kirin_app::preferences::TerminalCursorShape;
use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;
use zgui_ui::prelude::*;

use super::parts::*;
use crate::widgets::settings::SettingsCardProps;

const INHERIT_CODE_FONT: &str = "__kirin_code_font__";

#[component]
pub fn TerminalPane() -> impl IntoView {
    let app = App::get();

    // Shell path
    let shell_text = RwSignal::new_local(
        app.prefs
            .values
            .with_untracked(|p| p.terminal.shell.clone()),
    );
    let on_shell = UnsyncCallback::new(move |typed: String| {
        app.prefs.edit(|p| p.terminal.shell = typed);
    });

    // Font family (inherit code font or pick a specific installed family)
    let font_choices = Signal::derive_local(move || {
        let mut choices = vec![(
            INHERIT_CODE_FONT.to_owned(),
            tr!("preferences-terminal-font-inherit"),
        )];
        let current = app.prefs.values.with(|p| p.terminal.font_family.clone());
        app.themes.fonts.with_value(|f| {
            for family in &f.families {
                choices.push((family.clone(), family.clone()));
            }
        });
        if let Some(custom) = current
            && !custom.is_empty()
            && !choices.iter().any(|(v, _)| v == &custom)
        {
            choices.push((custom.clone(), custom));
        }
        choices
    });
    let font_value = Signal::derive_local(move || {
        app.prefs.values.with(|p| {
            p.terminal
                .font_family
                .clone()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| INHERIT_CODE_FONT.to_owned())
        })
    });
    let choose_font = UnsyncCallback::new(move |chosen: String| {
        app.prefs.edit(|p| {
            p.terminal.font_family = (chosen != INHERIT_CODE_FONT).then_some(chosen);
        });
    });

    // Font size & line height
    let initial_font_size = f64::from(app.prefs.values.with_untracked(|p| p.terminal.font_size));
    let on_font_size = UnsyncCallback::new(move |value: f64| {
        app.prefs
            .edit(|p| p.terminal.font_size = (value as f32).clamp(6.0, 72.0));
    });

    let initial_line_height =
        f64::from(app.prefs.values.with_untracked(|p| p.terminal.line_height));
    let on_line_height = UnsyncCallback::new(move |value: f64| {
        app.prefs
            .edit(|p| p.terminal.line_height = (value as f32).clamp(0.8, 2.5));
    });

    let ligatures = Binding::controlled(
        Signal::derive_local(move || app.prefs.values.with(|p| p.terminal.ligatures)),
        move |on: bool| app.prefs.edit(|p| p.terminal.ligatures = on),
    );
    let builtin_glyphs = Binding::controlled(
        Signal::derive_local(move || app.prefs.values.with(|p| p.terminal.builtin_glyphs)),
        move |on: bool| app.prefs.edit(|p| p.terminal.builtin_glyphs = on),
    );

    // Cursor settings
    let cursor_choices = Signal::derive_local(move || {
        vec![
            (
                TerminalCursorShape::Block.id().to_owned(),
                tr!("preferences-terminal-cursor-block"),
            ),
            (
                TerminalCursorShape::Underline.id().to_owned(),
                tr!("preferences-terminal-cursor-underline"),
            ),
            (
                TerminalCursorShape::Bar.id().to_owned(),
                tr!("preferences-terminal-cursor-bar"),
            ),
        ]
    });
    let cursor_value = Signal::derive_local(move || {
        app.prefs
            .values
            .with(|p| p.terminal.cursor_shape.id().to_owned())
    });
    let choose_cursor = UnsyncCallback::new(move |chosen: String| {
        if let Some(shape) = TerminalCursorShape::from_id(&chosen) {
            app.prefs.edit(|p| p.terminal.cursor_shape = shape);
        }
    });
    let blinking_cursor = Binding::controlled(
        Signal::derive_local(move || app.prefs.values.with(|p| p.terminal.blinking_cursor)),
        move |on: bool| app.prefs.edit(|p| p.terminal.blinking_cursor = on),
    );
    let hollow_cursor = Binding::controlled(
        Signal::derive_local(move || {
            app.prefs
                .values
                .with(|p| p.terminal.hollow_cursor_when_unfocused)
        }),
        move |on: bool| {
            app.prefs
                .edit(|p| p.terminal.hollow_cursor_when_unfocused = on)
        },
    );

    // Behavior settings
    let copy_on_select = Binding::controlled(
        Signal::derive_local(move || app.prefs.values.with(|p| p.terminal.copy_on_select)),
        move |on: bool| app.prefs.edit(|p| p.terminal.copy_on_select = on),
    );
    let option_as_meta = Binding::controlled(
        Signal::derive_local(move || app.prefs.values.with(|p| p.terminal.option_as_meta)),
        move |on: bool| app.prefs.edit(|p| p.terminal.option_as_meta = on),
    );
    let kitty_keyboard = Binding::controlled(
        Signal::derive_local(move || app.prefs.values.with(|p| p.terminal.kitty_keyboard)),
        move |on: bool| app.prefs.edit(|p| p.terminal.kitty_keyboard = on),
    );
    let initial_scrollback = app.prefs.values.with_untracked(|p| p.terminal.scrollback) as f64;
    let on_scrollback = UnsyncCallback::new(move |value: f64| {
        let lines = value.round().clamp(0.0, 100_000.0) as usize;
        app.prefs.edit(|p| p.terminal.scrollback = lines);
    });
    let scroll_on_input = Binding::controlled(
        Signal::derive_local(move || {
            app.prefs
                .values
                .with(|p| p.terminal.scroll_to_bottom_on_input)
        }),
        move |on: bool| {
            app.prefs
                .edit(|p| p.terminal.scroll_to_bottom_on_input = on)
        },
    );
    let scroll_on_output = Binding::controlled(
        Signal::derive_local(move || {
            app.prefs
                .values
                .with(|p| p.terminal.scroll_to_bottom_on_output)
        }),
        move |on: bool| {
            app.prefs
                .edit(|p| p.terminal.scroll_to_bottom_on_output = on)
        },
    );

    view! {
        PaneHeading(
            title = tr!("preferences-terminal"),
            description = tr!("preferences-terminal-description"),
        )
        SettingsCard(title = tr!("preferences-terminal-shell-section")) {
            SettingsItem(
                label = tr!("preferences-terminal-shell"),
                description = tr!("preferences-terminal-shell-description"),
            ) {
                Input(
                    value = shell_text,
                    placeholder = tr!("preferences-terminal-shell-placeholder"),
                    on_change = on_shell,
                    class = "kirin-prefs__control",
                    {..use_settings_item_attrs()}
                )
            }
        }
        SettingsCard(title = tr!("preferences-terminal-typography")) {
            SettingsItem(
                label = tr!("preferences-terminal-font-family"),
                description = tr!("preferences-terminal-font-family-description"),
            ) {
                Choice(choices = font_choices, value = font_value, on_choose = choose_font)
            }
            SettingsItem(
                label = tr!("preferences-terminal-font-size"),
                description = tr!("preferences-terminal-font-size-description"),
            ) {
                Number(
                    initial = initial_font_size,
                    min = 6.0,
                    max = 72.0,
                    whole = false,
                    on_change = on_font_size,
                )
            }
            SettingsItem(
                label = tr!("preferences-terminal-line-height"),
                description = tr!("preferences-terminal-line-height-description"),
            ) {
                Number(
                    initial = initial_line_height,
                    min = 0.8,
                    max = 2.5,
                    whole = false,
                    on_change = on_line_height,
                )
            }
            SettingsItem(
                label = tr!("preferences-terminal-ligatures"),
                description = tr!("preferences-terminal-ligatures-description"),
            ) {
                Switch(checked = ligatures, size = SwitchSize::Sm, {..use_settings_item_attrs()})
            }
            SettingsItem(
                label = tr!("preferences-terminal-builtin-glyphs"),
                description = tr!("preferences-terminal-builtin-glyphs-description"),
            ) {
                Switch(checked = builtin_glyphs, size = SwitchSize::Sm, {..use_settings_item_attrs()})
            }
        }
        SettingsCard(title = tr!("preferences-terminal-cursor")) {
            SettingsItem(
                label = tr!("preferences-terminal-cursor-shape"),
                description = tr!("preferences-terminal-cursor-shape-description"),
            ) {
                Choice(choices = cursor_choices, value = cursor_value, on_choose = choose_cursor)
            }
            SettingsItem(
                label = tr!("preferences-terminal-blinking-cursor"),
                description = tr!("preferences-terminal-blinking-cursor-description"),
            ) {
                Switch(checked = blinking_cursor, size = SwitchSize::Sm, {..use_settings_item_attrs()})
            }
            SettingsItem(
                label = tr!("preferences-terminal-hollow-cursor"),
                description = tr!("preferences-terminal-hollow-cursor-description"),
            ) {
                Switch(checked = hollow_cursor, size = SwitchSize::Sm, {..use_settings_item_attrs()})
            }
        }
        SettingsCard(title = tr!("preferences-terminal-behavior")) {
            SettingsItem(
                label = tr!("preferences-terminal-copy-on-select"),
                description = tr!("preferences-terminal-copy-on-select-description"),
            ) {
                Switch(checked = copy_on_select, size = SwitchSize::Sm, {..use_settings_item_attrs()})
            }
            SettingsItem(
                label = tr!("preferences-terminal-option-as-meta"),
                description = tr!("preferences-terminal-option-as-meta-description"),
            ) {
                Switch(checked = option_as_meta, size = SwitchSize::Sm, {..use_settings_item_attrs()})
            }
            SettingsItem(
                label = tr!("preferences-terminal-kitty-keyboard"),
                description = tr!("preferences-terminal-kitty-keyboard-description"),
            ) {
                Switch(checked = kitty_keyboard, size = SwitchSize::Sm, {..use_settings_item_attrs()})
            }
            SettingsItem(
                label = tr!("preferences-terminal-scrollback"),
                description = tr!("preferences-terminal-scrollback-description"),
            ) {
                Number(
                    initial = initial_scrollback,
                    min = 0.0,
                    max = 100_000.0,
                    whole = true,
                    on_change = on_scrollback,
                )
            }
            SettingsItem(
                label = tr!("preferences-terminal-scroll-on-input"),
                description = tr!("preferences-terminal-scroll-on-input-description"),
            ) {
                Switch(checked = scroll_on_input, size = SwitchSize::Sm, {..use_settings_item_attrs()})
            }
            SettingsItem(
                label = tr!("preferences-terminal-scroll-on-output"),
                description = tr!("preferences-terminal-scroll-on-output-description"),
            ) {
                Switch(checked = scroll_on_output, size = SwitchSize::Sm, {..use_settings_item_attrs()})
            }
        }
    }
}
