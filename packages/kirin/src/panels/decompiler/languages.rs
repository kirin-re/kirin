//! Tree-sitter syntax highlighting for the code editor.
//!
//! The code editor highlights syntax with the tree-sitter grammars that `kirin_app::decompile`
//! parses the output with. This module registers them under the language IDs of the engine.

use zgui_editor::{LanguageConfig, LanguageRegistry};

thread_local! {
    static REGISTRY: LanguageRegistry = {
        let registry = LanguageRegistry::new();
        for (name, language, query, extension) in [
            ("c", tree_sitter_c::LANGUAGE.into(), tree_sitter_c::HIGHLIGHT_QUERY, "c"),
            ("rust", tree_sitter_rust::LANGUAGE.into(), tree_sitter_rust::HIGHLIGHTS_QUERY, "rs"),
            ("go", tree_sitter_go::LANGUAGE.into(), tree_sitter_go::HIGHLIGHTS_QUERY, "go"),
        ] {
            registry.register(LanguageConfig {
                name: name.to_owned(),
                language,
                highlight_query: query.to_owned(),
                injections_query: None,
                extensions: vec![extension.to_owned()],
            });
        }
        registry
    };
}

/// Returns the highlighting registry that the decompiler editors on this thread use.
pub fn registry() -> LanguageRegistry {
    REGISTRY.with(LanguageRegistry::clone)
}

/// Returns the registry name of an output language that the engine reported.
///
/// Languages other than Rust and Go are registered as `c`.
pub fn name(language: &str) -> &'static str {
    match language {
        "rust" => "rust",
        "go" => "go",
        _ => "c",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_output_language_highlights() {
        for (name, code) in [
            ("c", "int main(void) { return 0; }"),
            ("rust", "fn main() -> i32 { 0 }"),
            ("go", "func main() int { return 0 }"),
        ] {
            let config = registry().by_name(name).expect("registered");
            let spans = zgui_editor::highlight(&config, code).expect("the query compiles");
            assert!(!spans.lines[0].is_empty(), "{name} has no highlights");
        }
    }
}
