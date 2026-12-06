//! Lists the themes Kirin can use. The bundled themes come first, followed by those in the user's
//! themes folder.

use std::path::{Path, PathBuf};

use crate::theme::{Mode, Origin, ThemeSource};

mod bundled {
    include!(concat!(env!("OUT_DIR"), "/bundled_themes.rs"));
}

/// The largest theme file read from the themes folder.
const LIMIT: u64 = 1024 * 1024;

/// Returns the folder that the user's own themes are read from.
pub fn directory() -> PathBuf {
    kirin_app::preferences::path().with_file_name("themes")
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Catalog {
    /// Bundled themes first, then the user's, each in file order.
    pub themes: Vec<ThemeSource>,
    /// Files that could not be read, and why.
    pub errors: Vec<String>,
}

impl Catalog {
    /// Loads the bundled themes and those in [`directory`].
    pub fn load() -> Self {
        let mut catalog = Self::default();
        for (id, text) in bundled::BUNDLED {
            match ThemeSource::parse(id, text, Origin::Bundled) {
                Ok(theme) => catalog.themes.push(theme),
                Err(error) => catalog.errors.push(format!("Bundled theme {id}: {error}")),
            }
        }
        catalog.load_folder(&directory());
        catalog
    }

    fn load_folder(&mut self, folder: &Path) {
        let entries = match std::fs::read_dir(folder) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
            Err(error) => {
                self.errors.push(format!("{}: {error}", folder.display()));
                return;
            }
        };
        let mut paths: Vec<_> = entries
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|e| e == "css"))
            .collect();
        paths.sort();
        for path in paths {
            let id = path
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            let result = std::fs::metadata(&path)
                .map_err(|e| e.to_string())
                .and_then(|m| {
                    if m.len() > LIMIT {
                        Err("Theme file exceeds 1 MiB".to_owned())
                    } else {
                        std::fs::read_to_string(&path).map_err(|e| e.to_string())
                    }
                })
                .and_then(|text| ThemeSource::parse(&id, &text, Origin::File(path.clone())));
            match result {
                Ok(theme) if self.get(&theme.id).is_some() => self.errors.push(format!(
                    "{}: a theme named {id} exists already",
                    path.display()
                )),
                Ok(theme) => self.themes.push(theme),
                Err(error) => self.errors.push(format!("{}: {error}", path.display())),
            }
        }
    }

    pub fn get(&self, id: &str) -> Option<&ThemeSource> {
        self.themes.iter().find(|t| t.id == id)
    }

    /// Returns the theme for `mode` when the chosen id names no theme.
    pub fn fallback(&self, mode: Mode) -> Option<&ThemeSource> {
        let id = match mode {
            Mode::Light => super::DEFAULT_LIGHT,
            Mode::Dark => super::DEFAULT_DARK,
        };
        self.get(id)
            .or_else(|| self.themes.iter().find(|t| t.mode == mode))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_bundled_theme_reads() {
        let catalog = Catalog::load();
        assert!(
            catalog.errors.iter().all(|e| !e.starts_with("Bundled")),
            "{:?}",
            catalog.errors
        );
    }

    /// Tokens that every bundled theme declares: all Kirin tokens and the core zgui-ui colours.
    const REQUIRED: &[&str] = &[
        "--zui-color-background",
        "--zui-color-foreground",
        "--zui-color-primary",
        "--zui-color-primary-foreground",
        "--zui-color-muted",
        "--zui-color-muted-foreground",
        "--zui-color-border",
        "--zui-color-accent",
        "--zui-color-destructive",
        "--zui-color-card",
        "--zui-color-popover",
        "--zui-color-ring",
        "--kirin-chrome",
        "--kirin-chrome-border",
        "--kirin-panel",
        "--kirin-sidebar",
        "--kirin-tab-bar",
        "--kirin-tab-active",
        "--kirin-hover",
        "--kirin-selection",
        "--kirin-selection-inactive",
        "--kirin-cursor-line",
        "--kirin-drop-target",
        "--kirin-syntax-keyword",
        "--kirin-syntax-type",
        "--kirin-syntax-function",
        "--kirin-syntax-variable",
        "--kirin-syntax-register",
        "--kirin-syntax-property",
        "--kirin-syntax-constant",
        "--kirin-syntax-number",
        "--kirin-syntax-string",
        "--kirin-syntax-comment",
        "--kirin-syntax-operator",
        "--kirin-syntax-punctuation",
        "--kirin-syntax-label",
        "--kirin-syntax-attribute",
        "--kirin-syntax-address",
        "--kirin-import",
        "--kirin-link",
        "--kirin-bytes",
        "--kirin-arrow",
        "--kirin-arrow-active",
        "--kirin-heading",
        "--kirin-graph-background",
        "--kirin-graph-block",
        "--kirin-graph-block-border",
        "--kirin-graph-edge",
        "--kirin-graph-edge-true",
        "--kirin-graph-edge-false",
        "--kirin-map-code",
        "--kirin-map-data",
        "--kirin-map-viewport",
    ];

    #[test]
    fn every_bundled_theme_declares_every_token() {
        for (id, text) in bundled::BUNDLED {
            let theme = ThemeSource::parse(id, text, Origin::Bundled).unwrap();
            // Whole names: `--kirin-arrow` must not be found in `--kirin-arrow-active`.
            let declared: Vec<&str> = theme
                .css
                .lines()
                .filter_map(|line| line.split_once(':'))
                .map(|(name, _)| name.trim())
                .collect();
            let missing: Vec<&str> = REQUIRED
                .iter()
                .copied()
                .filter(|token| !declared.contains(token))
                .collect();
            assert!(missing.is_empty(), "Bundled theme {id} lacks {missing:?}");
        }
        let catalog = Catalog::load();
        assert_eq!(
            catalog.get(crate::theme::DEFAULT_LIGHT).map(|t| t.mode),
            Some(Mode::Light)
        );
        assert_eq!(
            catalog.get(crate::theme::DEFAULT_DARK).map(|t| t.mode),
            Some(Mode::Dark)
        );
    }

    #[test]
    fn a_folder_theme_does_not_replace_another() {
        let folder =
            std::env::temp_dir().join(format!("kirin-themes-{}", kirin_app::scratch::unique()));
        std::fs::create_dir(&folder).unwrap();
        let theme = "/* name: Custom\n mode: dark */ --zui-color-background: #102030;";
        std::fs::write(folder.join("custom.css"), theme).unwrap();
        std::fs::write(folder.join("broken.css"), "--zui-color-background: red;").unwrap();
        let mut catalog = Catalog::default();
        catalog.load_folder(&folder);
        catalog.load_folder(&folder);
        assert_eq!(catalog.themes.len(), 1);
        assert_eq!(catalog.errors.len(), 3);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
