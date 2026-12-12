//! Appearance page of Preferences.
//!
//! On the Appearance page of Preferences, the user chooses the color theme and the interface and
//! code fonts. The page also has a button that opens the themes folder.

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
    let mut choices = vec![(FOLLOW_SYSTEM.to_owned(), "Follow system".to_owned())];
    app.themes.catalog.with(|catalog| {
        choices.extend(
            catalog
                .themes
                .iter()
                .map(|t| (t.id.clone(), t.name.clone())),
        );
        if current != FOLLOW_SYSTEM && catalog.get(&current).is_none() {
            choices.push((current.clone(), format!("{current} (unavailable)")));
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
            problems.push(format!(
                "Theme {current} is unavailable; using {fallback} until it is restored."
            ));
        }
        problems
    })
}

#[component]
pub fn AppearancePane() -> impl IntoView {
    let app = App::get();
    let folder_error = RwSignal::new_local(None::<String>);
    let open_folder = move |_: &mut EventCx<'_, events::Click>| {
        folder_error.set(None);
        spawn_local(async move {
            let folder = theme::directory();
            if let Err(failure) = crate::desktop::open_folder(folder.clone()).await {
                folder_error.try_set(Some(failure.describe("themes folder", &folder)));
            }
        });
    };
    let choose_theme = UnsyncCallback::new(move |id: String| {
        app.prefs.edit(|values| values.theme = id);
    });
    let folder = theme::directory().display().to_string();
    view! {
        PaneHeading(title = "Appearance", description = "Choose colors and fonts for all windows.")
        SettingsCard(title = "Theme") {
            SettingsItem(label = "Color theme", description = "Colors for the interface and syntax highlighting.") {
                Choice(
                    choices = Signal::derive_local(move || theme_choices()),
                    value = Signal::derive_local(move || app.prefs.values.with(|v| v.theme.clone())),
                    on_choose = choose_theme
                )
            }
            SettingsItem(label = "Theme files", description = "Add CSS theme files to the themes folder, then reload them.") {
                row(class = "kirin-prefs__buttons") {
                    Tooltip {
                        TooltipTrigger {
                            Button(variant = ButtonVariant::Outline, size = ButtonSize::Sm, on:click = open_folder) {
                                Icon(icon = icons::FOLDER_OPEN)
                                text {"Open folder"}
                            }
                        }
                        TooltipContent {{folder.clone()}}
                    }
                    Tooltip {
                        TooltipTrigger {
                            Button(
                                variant = ButtonVariant::Outline,
                                size = ButtonSize::IconSm,
                                a11y:label = "Reload themes",
                                on:click = move |_| app.themes.reload()
                            ) {
                                Icon(icon = icons::REFRESH_CW)
                            }
                        }
                        TooltipContent {"Reload themes"}
                    }
                }
            }
            ErrorLine(error = folder_error)
            for problem in move || theme_problems(), key = |problem: &String| problem.clone() {
                text(class = "kirin-warning") {{problem.clone()}}
            }
        }
        SettingsCard(title = "Fonts") {
            FontItem(monospace = false)
            FontItem(monospace = true)
            column(class = "kirin-prefs__preview") {
                text {"The quick brown fox jumps over the lazy dog."}
                CodePreview()
            }
            text(class = "kirin-hint") {
                "Installed fonts are listed at startup. Restart Kirin after installing a font."
            }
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
            "Code font",
            "Listings, graphs, addresses and the decompiler.",
        )
    } else {
        ("Interface font", "Menus, buttons and panel titles.")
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
    let line = assembly::instruction("x86_64", "mov", "rax, [rbp + 0x10]  // 0O 1Il", false);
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
