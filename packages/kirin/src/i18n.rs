//! Translated UI text for the desktop.
//!
//! The messages are in `locales/<locale>/*.ftl`, which `build.rs` embeds. The catalog also contains
//! `kirin-app`'s messages so that `tr!` can look up strings from either crate. Selecting the
//! language and falling back to English happen in `kirin_app::i18n`.

use kirin_app::i18n::{Catalog, Resource};

static RESOURCES: &[Resource] = include!(concat!(env!("OUT_DIR"), "/locales.rs"));

/// Combined message catalog for the desktop and `kirin-app`.
pub static CATALOG: Catalog = Catalog::new(&[kirin_app::i18n::RESOURCES, RESOURCES]);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_has_no_problems() {
        let crate_folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let sources = [
            crate_folder.join("src"),
            crate_folder.join("../kirin-app/src"),
        ];
        // Commands and menus build their message IDs from their own IDs. `kirin-app` tests them.
        let problems = CATALOG.problems(&sources, &["command-", "menu-"]);
        assert!(problems.is_empty(), "{}", problems.join("\n"));
    }
}
