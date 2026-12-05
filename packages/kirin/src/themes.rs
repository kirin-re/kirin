//! Loads and catalogs GPUI Kit themes.

use gpui_kit::{
    component::{Theme, ThemeConfig, ThemeRegistry, ThemeSet, theme::try_parse_color},
    *,
};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    rc::Rc,
};

// A file in `themes/` is bundled only when it is listed here. Each file holds
// a single theme in the format of a custom theme file.
const STARTERS: &[&str] = &[
    include_str!("../themes/ayu-dark.json"),
    include_str!("../themes/ayu-light.json"),
    include_str!("../themes/ayu-mirage.json"),
    include_str!("../themes/catppuccin-frappe.json"),
    include_str!("../themes/catppuccin-latte.json"),
    include_str!("../themes/catppuccin-macchiato.json"),
    include_str!("../themes/catppuccin-mocha.json"),
    include_str!("../themes/darcula.json"),
    include_str!("../themes/dracula.json"),
    include_str!("../themes/everforest-dark.json"),
    include_str!("../themes/everforest-light.json"),
    include_str!("../themes/github-dark.json"),
    include_str!("../themes/github-dark-dimmed.json"),
    include_str!("../themes/github-light.json"),
    include_str!("../themes/gruvbox-dark.json"),
    include_str!("../themes/gruvbox-light.json"),
    include_str!("../themes/jetbrains-dark.json"),
    include_str!("../themes/jetbrains-light.json"),
    include_str!("../themes/kanagawa-dragon.json"),
    include_str!("../themes/kanagawa-lotus.json"),
    include_str!("../themes/kanagawa-wave.json"),
    include_str!("../themes/lume.json"),
    include_str!("../themes/monokai-pro.json"),
    include_str!("../themes/nord.json"),
    include_str!("../themes/nord-light.json"),
    include_str!("../themes/one-dark.json"),
    include_str!("../themes/rose-pine.json"),
    include_str!("../themes/rose-pine-dawn.json"),
    include_str!("../themes/rose-pine-moon.json"),
    include_str!("../themes/solarized-dark.json"),
    include_str!("../themes/solarized-light.json"),
    include_str!("../themes/tokyo-night.json"),
    include_str!("../themes/vs-code-dark.json"),
    include_str!("../themes/vs-code-light.json"),
];

/// Registry of the themes available in Preferences.
///
/// Holds the GPUI Kit default themes, the bundled themes and the custom theme files, plus
/// the errors found while loading them.
pub struct Catalog {
    pub themes: BTreeMap<String, Rc<ThemeConfig>>,
    pub errors: Vec<String>,
    base: Theme,
}
impl Global for Catalog {}

/// Returns the folder that holds custom theme files, next to the preferences file.
pub fn directory() -> PathBuf {
    kirin_app::preferences::path().with_file_name("themes")
}

fn parse(content: &str) -> Result<ThemeSet, String> {
    let value: serde_json::Value = serde_json::from_str(content).map_err(|e| e.to_string())?;
    let set: ThemeSet = serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;

    if set.themes.is_empty() {
        return Err("Theme file has no themes".into());
    }
    for theme in &set.themes {
        if theme.name.trim().is_empty() || theme.name.as_ref() == "System" {
            return Err("Theme requires a non-empty name other than System".into());
        }
    }
    if let Some(themes) = value["themes"].as_array() {
        for theme in themes {
            if !matches!(theme["mode"].as_str(), Some("dark" | "light")) {
                return Err("Theme mode must be dark or light".into());
            }
            if let Some(colors) = theme["colors"].as_object() {
                for (key, value) in colors {
                    let color = value
                        .as_str()
                        .ok_or_else(|| format!("{key}: expected a color string"))?;
                    try_parse_color(color).map_err(|e| format!("{key}: {e}"))?;
                }
            }
        }
    }
    Ok(set)
}

fn add(catalog: &mut Catalog, set: ThemeSet, source: &str) {
    for theme in set.themes {
        let name = theme.name.to_string();

        match catalog.themes.entry(name) {
            std::collections::btree_map::Entry::Occupied(entry) => catalog
                .errors
                .push(format!("{source}: duplicate theme name {}", entry.key())),
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(Rc::new(theme));
            }
        }
    }
}

fn load_files(catalog: &mut Catalog, directory: &Path) {
    let entries = match std::fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
        Err(error) => {
            catalog
                .errors
                .push(format!("{}: {error}", directory.display()));
            return;
        }
    };
    let mut paths = Vec::new();

    for entry in entries {
        match entry {
            Ok(entry) if entry.path().extension().is_some_and(|ext| ext == "json") => {
                paths.push(entry.path())
            }
            Ok(_) => {}
            Err(error) => catalog.errors.push(error.to_string()),
        }
    }
    paths.sort();

    for path in paths {
        let result = (|| {
            if std::fs::metadata(&path).map_err(|e| e.to_string())?.len() > 1024 * 1024 {
                return Err("Theme file exceeds 1 MiB".to_owned());
            }
            parse(&std::fs::read_to_string(&path).map_err(|e| e.to_string())?)
        })();

        match result {
            Ok(set) => add(catalog, set, &path.display().to_string()),
            Err(error) => catalog.errors.push(format!("{}: {error}", path.display())),
        }
    }
}

/// Rebuilds the theme catalog from the default, bundled and custom themes and applies it.
pub fn reload(cx: &mut App) {
    let themes = ThemeRegistry::global(cx)
        .default_themes()
        .values()
        .map(|theme| (theme.name.to_string(), theme.clone()))
        .collect();
    let base = if cx.has_global::<Catalog>() {
        cx.global::<Catalog>().base.clone()
    } else {
        Theme::global(cx).clone()
    };
    let mut catalog = Catalog {
        themes,
        errors: Vec::new(),
        base,
    };

    for starter in STARTERS {
        add(
            &mut catalog,
            parse(starter).expect("valid embedded starter themes"),
            "Built-in themes",
        );
    }
    load_files(&mut catalog, &directory());
    cx.set_global(catalog);
    apply(None, cx);
    cx.refresh_windows();
}

fn overlay(base: &mut serde_json::Value, patch: serde_json::Value) {
    if patch.is_null() {
        return;
    }
    if let (Some(base), Some(patch)) = (base.as_object_mut(), patch.as_object()) {
        for (key, value) in patch {
            overlay(
                base.entry(key.clone()).or_insert(serde_json::Value::Null),
                value.clone(),
            );
        }
    } else {
        *base = patch;
    }
}

fn resolve(config: &ThemeConfig, defaults: &ThemeConfig) -> ThemeConfig {
    let mut value = serde_json::to_value(defaults).expect("theme serialization");
    overlay(
        &mut value,
        serde_json::to_value(config).expect("theme serialization"),
    );
    serde_json::from_value(value).expect("merged valid theme configurations")
}

/// Applies the theme selected in Preferences, then the font preferences.
///
/// `System` follows the system appearance. A theme name that is not in the catalog falls back
/// to the default dark theme. Missing colors in a custom theme come from the default theme of
/// the same mode.
pub fn apply(window: Option<&mut Window>, cx: &mut App) {
    let name = crate::windows::preferences::values(cx).theme;
    let base = cx.global::<Catalog>().base.clone();

    if name == "System" {
        let registry = ThemeRegistry::global(cx);
        let light = registry.default_light_theme().clone();
        let dark = registry.default_dark_theme().clone();
        Theme::update(cx, |theme| {
            *theme = base;
            theme.light_theme = light;
            theme.dark_theme = dark;
        });
        Theme::sync_system_appearance(window, cx);
    } else if let Some(config) = cx.global::<Catalog>().themes.get(&name).cloned() {
        let defaults = if config.mode.is_dark() {
            ThemeRegistry::global(cx).default_dark_theme()
        } else {
            ThemeRegistry::global(cx).default_light_theme()
        }
        .clone();
        let config = Rc::new(resolve(&config, &defaults));
        Theme::update(cx, |theme| {
            *theme = base;
            theme.apply_config(&config);
        });
    } else {
        let fallback = ThemeRegistry::global(cx).default_dark_theme().clone();
        Theme::update(cx, |theme| {
            *theme = base;
            theme.apply_config(&fallback);
        });
    }
    let registry = ThemeRegistry::global(cx);
    let stock = name == registry.default_dark_theme().name.as_ref()
        || name == registry.default_light_theme().name.as_ref();
    let radius = if stock {
        8
    } else {
        cx.global::<Catalog>()
            .themes
            .get(&name)
            .and_then(|config| config.window_radius)
            .unwrap_or(8)
    };
    Theme::update(cx, |theme| theme.window_radius = px(radius as f32));
    crate::fonts::apply(cx);
}
#[cfg(test)]
mod tests {
    use super::{Catalog, STARTERS, load_files, parse, resolve};

    // The active panel tab blends into its panel, so it uses the panel background color.
    // Inactive tabs use the tab bar background.
    #[test]
    fn starter_active_tabs_match_the_panel_background() {
        for starter in STARTERS {
            let set: serde_json::Value = serde_json::from_str(starter).unwrap();
            let theme = &set["themes"][0];
            let colors = &theme["colors"];
            assert_eq!(
                colors["tab.active.background"], colors["background"],
                "{}",
                theme["name"]
            );
            assert_eq!(
                colors["tab.background"], colors["tab_bar.background"],
                "{}",
                theme["name"]
            );
        }
    }
    #[test]
    fn every_theme_file_in_the_themes_folder_is_bundled() {
        let files = std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/themes"))
            .unwrap()
            .filter(|entry| {
                let path = entry.as_ref().unwrap().path();
                path.extension().is_some_and(|ext| ext == "json")
            })
            .count();
        assert_eq!(files, STARTERS.len());
    }
    #[test]
    fn reload_is_deterministic_and_removes_deleted_custom_themes() {
        let path =
            std::env::temp_dir().join(format!("kirin-themes-{}", kirin_app::scratch::unique()));
        std::fs::create_dir(&path).unwrap();
        std::fs::write(
            path.join("a.json"),
            r##"{"themes":[{"name":"Custom","mode":"dark","colors":{"background":"#102030"}}]}"##,
        )
        .unwrap();
        std::fs::write(
            path.join("b.json"),
            r##"{"themes":[{"name":"Custom","mode":"dark","colors":{"background":"#405060"}}]}"##,
        )
        .unwrap();
        std::fs::write(path.join("broken.json"), "{").unwrap();
        let fresh = || Catalog {
            themes: Default::default(),
            errors: Vec::new(),
            base: gpui_kit::component::Theme::default(),
        };
        let mut catalog = fresh();
        load_files(&mut catalog, &path);
        assert_eq!(catalog.themes.len(), 1);
        assert_eq!(catalog.errors.len(), 2);
        assert_eq!(
            serde_json::to_value(catalog.themes["Custom"].as_ref()).unwrap()["colors"]["background"],
            "#102030"
        );
        std::fs::remove_file(path.join("a.json")).unwrap();
        std::fs::remove_file(path.join("b.json")).unwrap();
        let mut reloaded = fresh();
        load_files(&mut reloaded, &path);
        assert!(reloaded.themes.is_empty());
        assert_eq!(reloaded.errors.len(), 1);
        std::fs::remove_dir_all(path).unwrap();
    }
    #[test]
    fn omitted_colors_and_syntax_inherit_from_the_matching_mode() {
        let defaults = parse(include_str!("../themes/catppuccin-mocha.json"))
            .unwrap()
            .themes
            .remove(0);
        let custom = parse(r##"{"themes":[{"name":"Custom","mode":"dark","colors":{"background":"#102030"},"highlight":{"syntax":{"keyword":{"color":"#ffcc00"}}}}]}"##).unwrap().themes.remove(0);
        let resolved = resolve(&custom, &defaults);
        let value = serde_json::to_value(resolved).unwrap();
        assert_eq!(value["colors"]["background"], "#102030");
        assert_eq!(value["colors"]["foreground"], "#cdd6f4");
        assert!(value["highlight"]["syntax"]["string"]["color"].is_string());
        assert_eq!(value["name"], "Custom");
    }
    #[test]
    fn starter_and_custom_themes_validate_without_silently_accepting_bad_colors() {
        for starter in STARTERS {
            assert_eq!(parse(starter).unwrap().themes.len(), 1);
        }
        assert!(parse(r##"{"themes":[{"name":"Custom","mode":"dark","colors":{"background":"#102030"}}]}"##).is_ok());
        assert!(
            parse(r#"{"themes":[{"name":"Custom","mode":"dark","colors":{"background":"oops"}}]}"#)
                .is_err()
        );
        assert!(parse(r#"{"themes":[{"name":"Custom","mode":"dork"}]}"#).is_err());
        assert!(parse(r#"{"themes":[]}"#).is_err());
    }
}
