//! Appearance page of Preferences.
//!
//! There, the user chooses the language, the color theme, and the interface and code fonts. The page also has a
//! button that opens the themes folder.

use crate::state::App;
use crate::theme::{self, FOLLOW_SYSTEM};
use crate::widgets::{IconProps, icons};
use kirin_app::assembly::{self, Kind};
use zgui::prelude::*;
use zgui::reactive::UnsyncCallback;
use zgui_ui::prelude::*;

use super::fonts;
use super::parts::*;
use crate::widgets::controls::ErrorLineProps;
use crate::widgets::settings::SettingsCardProps;

/// Returns the choices of the theme select. They are Follow system, every loaded theme, and the
/// chosen theme if it is missing from the catalog.
fn theme_choices() -> Vec<(String, String)> {
    let app = App::get();
    let current = app.prefs.values.with(|v| v.theme.clone());
    let mut choices = vec![(FOLLOW_SYSTEM.to_owned(), tr!("follow-system"))];
    app.themes.catalog.with(|catalog| {
        choices.extend(
            catalog
                .themes
                .iter()
                .map(|t| (t.id.clone(), t.name.clone())),
        );
        if current != FOLLOW_SYSTEM && catalog.get(&current).is_none() {
            choices.push((
                current.clone(),
                tr!("unavailable-suffix", name = current.as_str()),
            ));
        }
    });
    choices
}

/// Returns the problems with the theme files and a notice when the chosen theme is missing.
///
/// The notice states which theme is used instead.
fn theme_problems() -> Vec<String> {
    let app = App::get();
    let current = app.prefs.values.with(|v| v.theme.clone());
    app.themes.catalog.with(|catalog| {
        let mut problems = catalog.errors.clone();
        if current != FOLLOW_SYSTEM && catalog.get(&current).is_none() {
            let fallback = catalog
                .get(theme::DEFAULT_DARK)
                .map_or_else(|| theme::DEFAULT_DARK.to_owned(), |t| t.name.clone());
            problems.push(tr!(
                "preferences-theme-unavailable",
                theme = current.as_str(),
                fallback = fallback
            ));
        }
        problems
    })
}

// Value of the language choice that follows the operating system. No locale tag has this form.
const SYSTEM_LANGUAGE: &str = "system";

/// Returns the choices of the language select: the system language, then each shipped locale.
///
/// A debug build also offers the pseudo-locale.
fn language_choices() -> Vec<(String, String)> {
    let catalog = &crate::i18n::CATALOG;
    let mut choices = vec![(SYSTEM_LANGUAGE.to_owned(), tr!("language-system"))];
    choices.extend(
        catalog
            .locales()
            .into_iter()
            .filter(|locale| cfg!(debug_assertions) || *locale != kirin_app::i18n::PSEUDO_LOCALE)
            .map(|locale| (locale.to_owned(), catalog.language_name(locale))),
    );
    choices
}

#[component]
pub fn AppearancePane() -> impl IntoView {
    let app = App::get();
    let folder_error = RwSignal::new_local(None::<String>);
    let open_folder = move |_: &mut EventCx<'_, events::Click>| {
        folder_error.set(None);
        spawn_local(async move {
            let folder = theme::directory();
            let path = folder.display().to_string();
            let result = zgui::reactive::blocking(move || {
                if let Err(err) = std::fs::create_dir_all(&folder) {
                    return Err(tr!(
                        "desktop-themes-folder-create-failed",
                        path = path,
                        cause = err.to_string()
                    ));
                }
                opener::open(&folder).map_err(|err| {
                    tr!(
                        "desktop-themes-folder-open-failed",
                        path = path,
                        cause = err.to_string()
                    )
                })
            })
            .await;
            if let Err(message) = result {
                folder_error.try_set(Some(message));
            }
        });
    };
    let choose_language = UnsyncCallback::new(move |tag: String| {
        app.prefs
            .edit(|values| values.language = (tag != SYSTEM_LANGUAGE).then_some(tag));
    });
    let choose_theme = UnsyncCallback::new(move |id: String| {
        app.prefs.edit(|values| values.theme = id);
    });
    let folder = theme::directory().display().to_string();
    view! {
        PaneHeading(title = tr!("preferences-appearance"), description = tr!("preferences-appearance-description"))
        SettingsCard(title = tr!("preferences-language")) {
            SettingsItem(label = tr!("preferences-language"), description = tr!("preferences-language-description")) {
                Choice(
                    choices = Signal::derive_local(move || language_choices()),
                    value = Signal::derive_local(move || app.prefs.values.with(|v| v.language.clone().unwrap_or_else(|| SYSTEM_LANGUAGE.to_owned()))),
                    on_choose = choose_language
                )
            }
        }
        SettingsCard(title = tr!("preferences-theme")) {
            SettingsItem(label = tr!("preferences-color-theme"), description = tr!("preferences-color-theme-description")) {
                Choice(
                    choices = Signal::derive_local(move || theme_choices()),
                    value = Signal::derive_local(move || app.prefs.values.with(|v| v.theme.clone())),
                    on_choose = choose_theme
                )
            }
            SettingsItem(label = tr!("preferences-theme-files"), description = tr!("preferences-theme-files-description")) {
                row(class = "kirin-prefs__buttons") {
                    Tooltip {
                        TooltipTrigger {
                            Button(variant = ButtonVariant::Outline, size = ButtonSize::Sm, on:click = open_folder) {
                                Icon(icon = icons::FOLDER_OPEN)
                                text {{tr!("open-folder")}}
                            }
                        }
                        TooltipContent {{folder.clone()}}
                    }
                    Tooltip {
                        TooltipTrigger {
                            Button(
                                variant = ButtonVariant::Outline,
                                size = ButtonSize::IconSm,
                                a11y:label = tr!("preferences-reload-themes"),
                                on:click = move |_| app.themes.reload()
                            ) {
                                Icon(icon = icons::REFRESH_CW)
                            }
                        }
                        TooltipContent {{tr!("preferences-reload-themes")}}
                    }
                }
            }
            ErrorLine(error = folder_error)
            for problem in move || theme_problems(), key = |problem: &String| problem.clone() {
                text(class = "kirin-warning") {{problem.clone()}}
            }
        }
        SettingsCard(title = tr!("preferences-fonts")) {
            FontItem(monospace = false)
            FontItem(monospace = true)
            column(class = "kirin-prefs__preview") {
                text {{tr!("preferences-font-sample")}}
                CodePreview()
            }
            text(class = "kirin-hint") {{tr!("preferences-fonts-hint")}}
        }
    }
}

/// Shows the interface or code font picker.
#[component]
fn FontItem(monospace: bool) -> impl IntoView {
    let app = App::get();
    let current = move || {
        app.prefs.values.with(|v| {
            if monospace {
                v.mono_font.clone()
            } else {
                v.ui_font.clone()
            }
        })
    };
    let choices = Signal::derive_local(move || {
        app.themes.fonts.with_value(|f| {
            let system = if monospace { &f.mono } else { &f.sans };
            fonts::options(monospace, &current(), &f.families, system)
        })
    });
    let value = Signal::derive_local(move || fonts::selected(&current(), monospace));
    let choose = UnsyncCallback::new(move |value: String| {
        let choice = fonts::choice(&value);
        app.prefs.edit(|values| {
            if monospace {
                values.mono_font = choice;
            } else {
                values.ui_font = choice;
            }
        });
    });
    let (label, description) = if monospace {
        (
            tr!("preferences-code-font"),
            tr!("preferences-code-font-description"),
        )
    } else {
        (
            tr!("preferences-interface-font"),
            tr!("preferences-interface-font-description"),
        )
    };
    view! {
        SettingsItem(label = label, description = description) {
            Choice(choices = choices, value = value, on_choose = choose)
        }
    }
}

/// Shows one listing line in the code font, colored as in the listing.
#[component]
fn CodePreview() -> impl IntoView {
    let line = assembly::Line {
        text: "mov rax, [rbp + 0x10]  // 0O 1Il".to_owned(),
        tokens: vec![
            (0..3, Kind::Mnemonic),
            (4..7, Kind::Register),
            (7..8, Kind::Punctuation),
            (9..10, Kind::Punctuation),
            (10..13, Kind::Register),
            (14..15, Kind::Punctuation),
            (16..20, Kind::Number),
            (20..21, Kind::Punctuation),
            (23..32, Kind::Comment),
        ],
    };
    // Text between tokens is joined to the token after it. zgui drops a run that consists only of
    // spaces, as well as spaces at the end of a run, so a gap never stands alone.
    let mut spans: Vec<(String, Option<Kind>)> = Vec::new();
    let mut gap = String::new();
    let mut at = 0;
    for (range, kind) in &line.tokens {
        gap.push_str(&line.text[at..range.start]);
        spans.push((
            std::mem::take(&mut gap) + &line.text[range.clone()],
            Some(*kind),
        ));
        at = range.end;
    }
    if at < line.text.len() {
        spans.push((line.text[at..].to_owned(), None));
    }
    let spans: Vec<_> = spans
        .into_iter()
        .map(|(text, kind)| {
            let text = text.replace(' ', "\u{a0}");
            view! { text(class = "kirin-prefs__token", attr:data-kind = kind.map(|kind| token_class(kind).to_owned())) {{text}} }
                .into_view()
        })
        .collect();
    view! {
        row(class = "kirin-prefs__code kirin-mono") {
            text(class = "kirin-prefs__address") {"00401000"}
            row {{spans}}
        }
    }
}

/// Returns the syntax color class that the listing uses for a token kind.
fn token_class(kind: Kind) -> &'static str {
    match kind {
        Kind::Mnemonic => "keyword",
        Kind::Register => "register",
        Kind::Number => "number",
        Kind::String => "string",
        Kind::Symbol => "function",
        Kind::Punctuation => "punctuation",
        Kind::Keyword => "type",
        Kind::Comment => "comment",
        Kind::Address => "address",
        Kind::Type | Kind::Index => "muted",
        Kind::Guide => "guide",
    }
}
