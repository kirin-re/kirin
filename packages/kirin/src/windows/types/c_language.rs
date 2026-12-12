//! C syntax highlighting.
//!
//! Kirin registers C syntax highlighting for zgui-editor, which does not include a C grammar.
//!
//! The highlighting uses tree-sitter-c and its highlight query. `kirin_app` parses C with the same
//! grammar.

use std::sync::OnceLock;

use zgui_editor::{LanguageConfig, LanguageRegistry};

/// Name under which C is registered. Pass it as the `language` of an editor.
pub const C: &str = "c";

/// Returns a registry that contains C. Every editor that shows C uses the same registry.
///
/// The C view of the Types window and its Import C page use it.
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
