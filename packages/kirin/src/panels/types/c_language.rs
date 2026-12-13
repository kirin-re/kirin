//! C syntax highlighting for zgui-editor.
//!
//! zgui-editor does not include a C grammar.
//!
//! The highlighting uses tree-sitter-c and its highlight query. `kirin_app` parses C with the same
//! grammar.

use std::sync::OnceLock;

use zgui_editor::{LanguageConfig, LanguageRegistry};

/// Language name used to register C with an editor.
pub const C: &str = "c";

/// Returns the shared highlighting registry for C.
///
/// Used by the Types panel's C view and Import C page.
pub fn registry() -> LanguageRegistry {
    static REGISTRY: OnceLock<LanguageRegistry> = OnceLock::new();
    REGISTRY
        .get_or_init(|| {
            let registry = LanguageRegistry::new();
            registry.register(LanguageConfig {
                name: C.into(),
                language: tree_sitter_c::LANGUAGE.into(),
                highlight_query: tree_sitter_c::HIGHLIGHT_QUERY.into(),
                injections_query: None,
                extensions: vec!["c".into(), "h".into()],
            });
            registry
        })
        .clone()
}
