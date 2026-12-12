//! Themes and fonts.
//!
//! A theme is a CSS file that sets zgui-ui's `--zui-*` tokens and Kirin's `--kirin-*` tokens. Kirin
//! ships a set of themes and also reads any the user adds to their themes folder. The root of each
//! window applies the chosen theme, so switching themes restyles everything through CSS without
//! rebuilding views.

mod catalog;
mod fonts;
mod root;
mod source;

pub use catalog::{Catalog, directory};
pub use fonts::{Fonts, MONO_FAMILY};
pub use root::ThemeRootProps;
pub use source::{Mode, Origin, ThemeSource};

use zgui::prelude::*;

/// The preference value that follows the desktop's light or dark appearance, using the defaults.
pub const FOLLOW_SYSTEM: &str = "System";
/// The id of the default light theme.
pub const DEFAULT_LIGHT: &str = "default-light";
/// The id of the default dark theme.
pub const DEFAULT_DARK: &str = "default-dark";

/// The theme catalog and installed fonts, shared by every window.
#[derive(Copy, Clone)]
pub struct Themes {
    pub catalog: RwSignal<Catalog, LocalStorage>,
    pub fonts: StoredValue<Fonts, LocalStorage>,
}

impl Themes {
    /// Loads the bundled themes and the themes folder.
    pub fn load(fonts: Fonts) -> Self {
        Self {
            catalog: RwSignal::new_local(Catalog::load()),
            fonts: StoredValue::new_local(fonts),
        }
    }

    /// Reads the themes folder again. Preferences calls this from its Reload themes button.
    pub fn reload(self) {
        self.catalog.set(Catalog::load());
    }
}
