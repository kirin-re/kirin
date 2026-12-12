//! Themes and fonts.
//!
//! Kirin styles its interface with themes and fonts.
//!
//! A theme is a CSS file that sets zgui-ui's `--zui-*` tokens and Kirin's `--kirin-*` tokens. Kirin
//! ships a set of themes and also reads any themes that the user adds to their themes folder. The
//! root of each window applies the chosen theme, so switching themes restyles everything through
//! CSS without rebuilding views.

mod catalog;
mod fonts;
mod root;
mod source;

pub use catalog::{Catalog, directory};
pub use fonts::{Fonts, MONO_FAMILY};
pub use root::ThemeRootProps;
pub use source::{Mode, Origin, ThemeSource};

use zgui::prelude::*;

/// Preference value that follows the light or dark appearance of the desktop with the default
/// themes.
pub const FOLLOW_SYSTEM: &str = "System";
/// ID of the default light theme.
pub const DEFAULT_LIGHT: &str = "default-light";
/// ID of the default dark theme.
pub const DEFAULT_DARK: &str = "default-dark";

/// Theme catalog and installed fonts that every window shares.
#[derive(Copy, Clone)]
pub struct Themes {
    pub catalog: RwSignal<Catalog, LocalStorage>,
    pub fonts: StoredValue<Fonts, LocalStorage>,
}

impl Themes {
    /// Loads the bundled themes and the themes in the themes folder.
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
