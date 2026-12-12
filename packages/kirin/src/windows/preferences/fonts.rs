//! Font pickers for the interface and code fonts.
//!
//! The font pickers offer the bundled code font, the system default, or an installed family.
//!
//! Each choice is given as one select value.

use crate::theme::MONO_FAMILY;
use kirin_app::preferences::FontChoice;

/// Returns the select value for `choice`.
///
/// The interface font has no bundled face, so a bundled choice there uses the system value.
pub fn selected(choice: &FontChoice, monospace: bool) -> String {
    match choice {
        FontChoice::Bundled if monospace => "bundled".into(),
        FontChoice::Bundled | FontChoice::System => "system".into(),
        FontChoice::Family(name) => format!("family:{name}"),
    }
}

/// Returns the choice that a select value stands for.
///
/// A value that matches no choice falls back to the default, which is the bundled font.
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

/// Returns every choice as a pair of value and label.
///
/// The bundled font is offered only for code. The system default has the value `system`. A
/// chosen family that is not installed is still listed, and its label shows which font is used
/// instead.
pub fn options(
    monospace: bool,
    current: &FontChoice,
    families: &[String],
    system: &str,
) -> Vec<(String, String)> {
    // macOS hides its interface family behind a leading dot (e.g. `.SF NS`).
    let shown = system.trim_start_matches('.');
    let fallback = if monospace { MONO_FAMILY } else { shown };
    let mut options = Vec::new();
    if monospace {
        options.push((
            "bundled".to_owned(),
            tr!("preferences-font-bundled", family = MONO_FAMILY),
        ));
    }
    options.push((
        "system".to_owned(),
        tr!("preferences-font-system", family = shown),
    ));
    options.extend(
        families
            .iter()
            .map(|name| (format!("family:{name}"), name.clone())),
    );
    if let FontChoice::Family(name) = current
        && !families.contains(name)
    {
        options.push((
            selected(current, monospace),
            tr!(
                "preferences-font-unavailable",
                family = name.as_str(),
                fallback = fallback
            ),
        ));
    }
    options
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_family_stays_chosen_and_says_what_is_used() {
        let choice = FontChoice::Family("Missing".into());
        assert_eq!(super::choice(&selected(&choice, true)), choice);
        let options = options(true, &choice, &[], "DejaVu Sans Mono");
        assert_eq!(
            options.last().unwrap().1,
            "Missing (unavailable, using JetBrains Mono)"
        );
    }

    #[test]
    fn installed_and_system_choices_are_distinct() {
        let families = vec!["Custom".to_owned()];
        let options = options(true, &FontChoice::Bundled, &families, "DejaVu Sans Mono");
        assert_eq!(
            options,
            vec![
                ("bundled".to_owned(), "JetBrains Mono (bundled)".to_owned()),
                (
                    "system".to_owned(),
                    "System default (DejaVu Sans Mono)".to_owned()
                ),
                ("family:Custom".to_owned(), "Custom".to_owned()),
            ]
        );
        assert_eq!(choice("family:Custom"), FontChoice::Family("Custom".into()));
        assert_eq!(choice("system"), FontChoice::System);
        assert_eq!(selected(&FontChoice::Bundled, false), "system");
    }
}
