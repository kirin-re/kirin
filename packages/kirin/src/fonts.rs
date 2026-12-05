//! Bundled fonts and installed family choices, shared by all windows.
use gpui_kit::{
    component::{ActiveTheme, Theme},
    *,
};
use kirin_application::preferences::FontChoice;
use std::borrow::Cow;

const SYSTEM_UI: &str = ".SystemUIFont";
const MONO: &str = "Lilex";

struct Fonts {
    families: Vec<String>,
    system_ui: SharedString,
    system_mono: SharedString,
}
impl Global for Fonts {}

pub fn init(cx: &mut App) {
    // Resolve before registering the bundle: GPUI's fallback stack includes
    // Lilex, which would otherwise replace a missing platform font.
    let text = cx.text_system();
    let system_ui = if text.all_font_names().is_empty() {
        SYSTEM_UI.into()
    } else {
        text.get_font_for_id(text.resolve_font(&font(SYSTEM_UI)))
            .map(|font| font.family)
            .unwrap_or_else(|| SYSTEM_UI.into())
    };
    let system_mono = cx.theme().mono_font_family.clone();
    text.add_fonts(vec![
        Cow::Borrowed(include_bytes!("../fonts/lilex/Lilex-Regular.ttf")),
        Cow::Borrowed(include_bytes!("../fonts/lilex/Lilex-Italic.ttf")),
        Cow::Borrowed(include_bytes!("../fonts/lilex/Lilex-Medium.ttf")),
        Cow::Borrowed(include_bytes!("../fonts/lilex/Lilex-MediumItalic.ttf")),
        Cow::Borrowed(include_bytes!("../fonts/lilex/Lilex-SemiBold.ttf")),
        Cow::Borrowed(include_bytes!("../fonts/lilex/Lilex-SemiBoldItalic.ttf")),
        Cow::Borrowed(include_bytes!("../fonts/lilex/Lilex-Bold.ttf")),
        Cow::Borrowed(include_bytes!("../fonts/lilex/Lilex-BoldItalic.ttf")),
    ])
    .expect("valid bundled fonts");
    let mut families = text.all_font_names();
    families.sort_unstable();
    families.dedup();
    let system_mono = if families.contains(&system_mono.to_string()) {
        system_mono
    } else {
        MONO.into()
    };
    cx.set_global(Fonts {
        families,
        system_ui,
        system_mono,
    });
}

fn resolve(
    choice: &FontChoice,
    fallback: &str,
    system: &SharedString,
    families: &[String],
) -> SharedString {
    match choice {
        FontChoice::Bundled => fallback.to_owned().into(),
        FontChoice::System => system.clone(),
        FontChoice::Family(name) if families.contains(name) => name.clone().into(),
        FontChoice::Family(_) => fallback.to_owned().into(),
    }
}

/// Font preferences take precedence over color themes, including reloads.
pub fn apply(cx: &mut App) {
    let values = crate::windows::preferences::values(cx);
    let fonts = cx.global::<Fonts>();
    let sans = resolve(
        &values.ui_font,
        &fonts.system_ui,
        &fonts.system_ui,
        &fonts.families,
    );
    let mono = resolve(&values.mono_font, MONO, &fonts.system_mono, &fonts.families);
    Theme::update(cx, |theme| {
        theme.font_family = sans;
        theme.mono_font_family = mono;
    });
    cx.refresh_windows();
}

pub fn selected(choice: &FontChoice, monospace: bool) -> SharedString {
    match choice {
        FontChoice::Bundled if monospace => "bundled".into(),
        FontChoice::Bundled => "system".into(),
        FontChoice::System => "system".into(),
        FontChoice::Family(name) => format!("family:{name}").into(),
    }
}

pub fn choice(value: &str) -> FontChoice {
    match value {
        "bundled" => FontChoice::Bundled,
        "system" => FontChoice::System,
        _ => value
            .strip_prefix("family:")
            .map(|name| FontChoice::Family(name.into()))
            .unwrap_or_default(),
    }
}

pub fn options(
    monospace: bool,
    current: &FontChoice,
    cx: &App,
) -> Vec<(SharedString, SharedString)> {
    let fonts = cx.global::<Fonts>();
    let fallback = if monospace { MONO } else { &fonts.system_ui };
    let system = if monospace {
        &fonts.system_mono
    } else {
        &fonts.system_ui
    };
    let mut options = Vec::new();
    if monospace {
        options.push(("bundled".into(), format!("{MONO} (bundled)").into()));
    }
    options.push(("system".into(), format!("System default ({system})").into()));
    options.extend(
        fonts
            .families
            .iter()
            .map(|name| (format!("family:{name}").into(), name.clone().into())),
    );
    if let FontChoice::Family(name) = current
        && !fonts.families.contains(name)
    {
        options.push((
            selected(current, monospace),
            format!("{name} (unavailable; using {fallback})").into(),
        ));
    }
    options
}

#[cfg(test)]
mod tests {
    use super::*;

    #[core::prelude::v1::test]
    fn missing_family_uses_bundle_without_losing_the_choice() {
        let choice = FontChoice::Family("Missing".into());
        assert_eq!(resolve(&choice, MONO, &"System mono".into(), &[]), MONO);
        assert_eq!(super::choice(&selected(&choice, true)), choice);
    }

    #[core::prelude::v1::test]
    fn installed_and_system_choices_are_distinct() {
        let families = vec!["Custom".into()];
        let system = "System mono".into();
        assert_eq!(
            resolve(&FontChoice::System, MONO, &system, &families),
            system
        );
        assert_eq!(
            resolve(
                &FontChoice::Family("Custom".into()),
                MONO,
                &system,
                &families
            ),
            "Custom"
        );
        assert_eq!(
            resolve(&FontChoice::Bundled, MONO, &system, &families),
            MONO
        );
    }
}
