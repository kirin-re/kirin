//! C syntax highlighting for zgui-editor, which does not include a C grammar.
//!
//! It uses tree-sitter-c and its highlight query, the same grammar `kirin_app` parses C with.

use std::sync::OnceLock;

use zgui_editor::{LanguageConfig, LanguageRegistry};

/// Name the C language is registered under. Pass it as an editor's `language`.
pub const C: &str = "c";

/// Returns a registry holding C, shared by every editor that shows C.
///
/// The Types window's C view and Import C page use it, and the decompiler may too.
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
