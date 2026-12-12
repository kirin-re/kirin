//! Translated text of the desktop.
//!
//! The messages are in `locales/<locale>/*.ftl`, which `build.rs` embeds. The catalog also contains
//! the messages of `kirin-app`, so that `tr!` can look up a message of either crate. Selecting the
//! language and falling back to English happen in `kirin_app::i18n`.

use kirin_app::i18n::{Catalog, Resource};

static RESOURCES: &[Resource] = include!(concat!(env!("OUT_DIR"), "/locales.rs"));

/// Messages of the desktop and of `kirin-app`.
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
