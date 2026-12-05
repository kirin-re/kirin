//! Tree-sitter parsing for decompiler output (C, Rust, Go).

use kirin_core::decompiler::DecompilerOutput;
use std::ops::Range;

/// Returns the root binding of a static reference path.
///
/// Calls, indexing and dereferences are excluded as receivers. Resolving the root keeps a
/// local receiver from becoming an external link.
pub(super) fn reference_root<'a>(
    language: &str,
    node: tree_sitter::Node<'a>,
) -> Option<tree_sitter::Node<'a>> {
    match (language, node.kind()) {
        (_, "identifier") => Some(node),
        ("rust", "scoped_identifier") => {
            if node.child_by_field_name("name")?.kind() != "identifier" {
                return None;
            }
            reference_root(language, node.child_by_field_name("path")?)
        }
        ("go", "selector_expression") => {
            if node.child_by_field_name("field")?.kind() != "field_identifier" {
                return None;
            }
            reference_root(language, node.child_by_field_name("operand")?)
        }
        _ => None,
    }
}

pub(super) fn parse<'a>(
    result: &DecompilerOutput,
    names: impl IntoIterator<Item = &'a str>,
) -> Result<tree_sitter::Tree, &'static str> {
    let language = match result.language.as_str() {
        "c" => tree_sitter_c::LANGUAGE.into(),
        "rust" => tree_sitter_rust::LANGUAGE.into(),
        "go" => tree_sitter_go::LANGUAGE.into(),
        _ => return Err("Identifier resolution is unavailable for this output language"),
    };
    let mut parser = tree_sitter::Parser::new();
    parser
        .set_language(&language)
        .map_err(|_| "Output parser unavailable")?;
    // Kuna's C printer can emit native linker names verbatim. Substitute only
    // known names in the parser input, preserving every UTF-8 byte offset. The
    // actual document and all identity comparisons retain the original spelling.
    let source = if result.language == "c" {
        let names: Vec<_> = names.into_iter().collect();
        project_c_names(
            &result.code,
            names
                .iter()
                .map(|name| &name[..])
                .chain([result.name.as_str()])
                .chain(
                    result
                        .variables
                        .iter()
                        .map(|variable| variable.name.as_str()),
                ),
        )
    } else {
        result.code.clone()
    };
    let tree = parser
        .parse(&source, None)
        .ok_or("Could not parse the decompiler output")?;
    if tree.root_node().has_error() {
        return Err("DecompilerOutput syntax is unresolved");
    }
    Ok(tree)
}

pub(super) fn project_c_names<'a>(code: &str, names: impl IntoIterator<Item = &'a str>) -> String {
    let mut names: Vec<_> = names
        .into_iter()
        .filter(|name| {
            let mut chars = name.chars();
            !name.is_empty()
                && !name.chars().any(char::is_control)
                && (!chars
                    .next()
                    .is_some_and(|c| c == '_' || c.is_ascii_alphabetic())
                    || !chars.all(|c| c == '_' || c.is_ascii_alphanumeric()))
        })
        .collect();
    names.sort_unstable();
    names.dedup();

    // Names by their first `PREFIX` bytes (shorter ones whole), so each
    // position compares only the names that can start there: a large
    // program has 100k names, most of them not identifiers (Go's
    // `net/http.(*conn).serve`), and comparing each at every position of a
    // long function's text took seconds.
    const PREFIX: usize = 8;
    let mut by_prefix: std::collections::HashMap<&[u8], Vec<&str>> =
        std::collections::HashMap::with_capacity(names.len());

    for name in &names {
        let key = &name.as_bytes()[..name.len().min(PREFIX)];
        by_prefix.entry(key).or_default().push(name);
    }

    let bytes = code.as_bytes();
    let mut output = bytes.to_vec();
    let mut at = 0;
    let boundary = |c: char| c == '_' || c.is_alphanumeric();

    while at < bytes.len() {
        if code[at..].starts_with("//") {
            at += code[at..].find('\n').unwrap_or(bytes.len() - at);
            continue;
        }
        if code[at..].starts_with("/*") {
            at += code[at + 2..]
                .find("*/")
                .map_or(bytes.len() - at, |end| end + 4);
            continue;
        }
        if matches!(bytes[at], b'\'' | b'"') {
            let quote = bytes[at];
            at += 1;

            while at < bytes.len() {
                if bytes[at] == b'\\' {
                    at = (at + 2).min(bytes.len());
                } else if bytes[at] == quote {
                    at += 1;
                    break;
                } else {
                    at += 1;
                }
            }
            continue;
        }

        // The longest name here between word boundaries: two that match
        // and are equally long are the same name.
        let candidate = if code[..at].chars().next_back().is_some_and(boundary) {
            None
        } else {
            (1..=PREFIX.min(bytes.len() - at))
                .filter_map(|length| by_prefix.get(&bytes[at..at + length]))
                .flatten()
                .filter(|name| {
                    code[at..].starts_with(**name)
                        && !code[at + name.len()..].chars().next().is_some_and(boundary)
                })
                .max_by_key(|name| name.len())
        };
        if let Some(name) = candidate {
            output[at..at + name.len()].fill(b'_');
            at += name.len();
        } else {
            at += code[at..].chars().next().unwrap().len_utf8();
        }
    }

    String::from_utf8(output).expect("Only complete names were projected")
}

pub(super) fn function<'a>(
    result: &DecompilerOutput,
    tree: &'a tree_sitter::Tree,
) -> Result<tree_sitter::Node<'a>, &'static str> {
    let kind = match result.language.as_str() {
        "c" => "function_definition",
        "rust" => "function_item",
        "go" => "function_declaration",
        _ => return Err("Unsupported output language"),
    };
    let root = tree.root_node();
    let mut cursor = root.walk();
    let mut functions = root
        .named_children(&mut cursor)
        .filter(|node| node.kind() == kind);
    let function = functions.next().ok_or("Missing function declaration")?;
    if functions.next().is_some() {
        return Err("Expected one function definition");
    }
    Ok(function)
}

pub(super) fn declaration(
    result: &DecompilerOutput,
    tree: &tree_sitter::Tree,
) -> Result<Range<usize>, &'static str> {
    let function = function(result, tree)?;
    let mut name = if result.language == "c" {
        function.child_by_field_name("declarator")
    } else {
        function.child_by_field_name("name")
    }
    .ok_or("Missing function name")?;

    while name.kind() != "identifier" {
        name = name
            .child_by_field_name("declarator")
            .ok_or("Function name could not be resolved")?;
    }
    let range = name.byte_range();

    // Rust/Go printers change linker spellings. Their sole definition is tied to
    // the function address in the response, not required to repeat its raw name.
    if result.language == "c" && result.code[range.clone()] != result.name {
        return Err("Printed function name differs from engine identity");
    }
    Ok(range)
}

pub(super) fn c_identifier(mut node: tree_sitter::Node<'_>) -> Option<tree_sitter::Node<'_>> {
    loop {
        if node.kind() == "identifier" {
            return Some(node);
        }
        node = if node.kind() == "parenthesized_declarator" {
            node.named_child(0)?
        } else {
            node.child_by_field_name("declarator")?
        };
    }
}

fn binding_names<'a>(language: &str, node: tree_sitter::Node<'a>) -> Vec<tree_sitter::Node<'a>> {
    match (language, node.kind()) {
        ("c", "declaration" | "parameter_declaration") => {
            let mut cursor = node.walk();
            node.children_by_field_name("declarator", &mut cursor)
                .filter_map(c_identifier)
                .collect()
        }
        ("rust", "parameter" | "let_declaration") => node
            .child_by_field_name("pattern")
            .filter(|node| node.kind() == "identifier")
            .into_iter()
            .collect(),
        ("go", "parameter_declaration" | "var_spec") => {
            let mut cursor = node.walk();
            node.children_by_field_name("name", &mut cursor).collect()
        }
        ("go", "short_var_declaration") => node
            .child_by_field_name("left")
            .map(|left| {
                let mut cursor = left.walk();
                left.named_children(&mut cursor)
                    .filter(|node| node.kind() == "identifier")
                    .collect()
            })
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

pub(super) fn parameters<'a>(
    result: &DecompilerOutput,
    function: tree_sitter::Node<'a>,
) -> Result<Vec<Option<tree_sitter::Node<'a>>>, &'static str> {
    let mut declarator = function;
    if result.language == "c" {
        declarator = function
            .child_by_field_name("declarator")
            .ok_or("Function declaration unavailable")?;
        while declarator.kind() != "function_declarator" {
            declarator = declarator
                .child_by_field_name("declarator")
                .ok_or("Function parameters unavailable")?;
        }
    }
    let mut arguments = Vec::new();
    if let Some(parameters) = declarator.child_by_field_name("parameters") {
        let mut cursor = parameters.walk();

        for parameter in parameters.named_children(&mut cursor) {
            if !matches!(
                parameter.kind(),
                "parameter_declaration"
                    | "parameter"
                    | "self_parameter"
                    | "variadic_parameter"
                    | "variadic_parameter_declaration"
            ) {
                continue;
            }
            let names = binding_names(&result.language, parameter);
            if names.is_empty() {
                arguments.push(None);
            } else {
                arguments.extend(names.into_iter().map(Some));
            }
        }
    }
    Ok(arguments)
}

pub(super) fn locals<'a>(
    result: &DecompilerOutput,
    node: tree_sitter::Node<'a>,
) -> Vec<tree_sitter::Node<'a>> {
    if matches!(node.kind(), "parameter" | "parameter_declaration") {
        return Vec::new();
    }
    binding_names(&result.language, node)
}

pub(super) fn bindings(
    result: &DecompilerOutput,
    tree: &tree_sitter::Tree,
) -> std::collections::BTreeSet<String> {
    let mut bindings = std::collections::BTreeSet::new();
    let mut nodes = vec![tree.root_node()];

    while let Some(node) = nodes.pop() {
        bindings.extend(
            binding_names(&result.language, node)
                .into_iter()
                .map(|name| result.code[name.byte_range()].to_owned()),
        );
        let mut cursor = node.walk();
        nodes.extend(node.named_children(&mut cursor));
    }
    bindings
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn kuna_c_rust_and_go_declarations_and_locals_use_native_identity() {
        for (json, expected, local) in [
            (
                include_str!("../../tests/fixtures/identifiers/c-read_line.part.0.json"),
                "read_line.part.0",
                "v1",
            ),
            (
                include_str!("../../tests/fixtures/identifiers/rust-read_line.part.0.json"),
                "read_line_part_0",
                "v1",
            ),
            (
                include_str!("../../tests/fixtures/identifiers/go-read_line.part.0.json"),
                "_kuna_ident_30",
                "v1",
            ),
            (
                include_str!("../../tests/fixtures/identifiers/c-helper.json"),
                "helper",
                "a0",
            ),
            (
                include_str!("../../tests/fixtures/identifiers/rust-helper.json"),
                "helper",
                "a0",
            ),
            (
                include_str!("../../tests/fixtures/identifiers/go-helper.json"),
                "helper",
                "a0",
            ),
        ] {
            let response: serde_json::Value = serde_json::from_str(json).unwrap();
            let function = &response["functions"][0];
            let program = kirin_core::program::sample();
            let mut result = DecompilerOutput {
                tokens: Vec::new(),
                rejected: Vec::new(),
                types: Vec::new(),
                function: program.location(function["address"].as_u64().unwrap()),
                revision: program.revision,
                name: function["name"].as_str().unwrap().into(),
                language: response["language"]
                    .as_str()
                    .unwrap()
                    .trim_end_matches("-language")
                    .into(),
                code: function["code"].as_str().unwrap().into(),
                variables: serde_json::from_value(function["variables"].clone()).unwrap(),
                mappings: Vec::new(),
                comments: Vec::new(),
                warnings: Vec::new(),
                body: Vec::new(),
                identifiers: Default::default(),
            };
            let tree = parse(&result, []).unwrap();
            assert_eq!(&result.code[declaration(&result, &tree).unwrap()], expected);
            assert!(super::super::labels::matches_declaration_name(
                &result, expected
            ));
            let fields = super::super::fields::local_fields(&result).unwrap();
            assert_eq!(fields.len(), 2, "{}", result.language);
            assert!(
                fields
                    .iter()
                    .all(|field| &result.code[field.range.clone()] == local && field.variable == 0)
            );
            let references = super::super::references::resolve(&result, &program, None);
            assert_eq!(references.len(), 1);
            assert_eq!(
                references[0].target,
                super::super::references::Target::Declaration(fields[0].range.clone())
            );
            assert!(
                super::super::calls::resolve(&result, &program, |_| None)
                    .bindings
                    .contains(local)
            );
            super::super::labels::rename_declaration(&mut result, "pkg::読み込み.cold").unwrap();
            let renamed = super::super::fields::local_fields(&result).unwrap();
            assert_eq!(renamed.len(), fields.len());
            assert!(
                renamed
                    .iter()
                    .all(|field| field.variable == 0 && &result.code[field.range.clone()] == local)
            );
        }
    }

    #[test]
    fn c_projection_matches_the_longest_name_between_boundaries() {
        // The former projection: every name, longest first, at every position.
        fn reference(code: &str, names: &[&str]) -> String {
            let mut names: Vec<_> = names
                .iter()
                .copied()
                .filter(|name| !name.is_empty() && !name.chars().any(char::is_control))
                .filter(|name| {
                    let mut chars = name.chars();
                    !chars
                        .next()
                        .is_some_and(|c| c == '_' || c.is_ascii_alphabetic())
                        || !chars.all(|c| c == '_' || c.is_ascii_alphanumeric())
                })
                .collect();
            names.sort_by_key(|name| std::cmp::Reverse(name.len()));
            let boundary = |c: char| c == '_' || c.is_alphanumeric();
            let mut output = code.as_bytes().to_vec();
            let mut at = 0;

            while at < code.len() {
                if code[at..].starts_with("//") {
                    at += code[at..].find('\n').unwrap_or(code.len() - at);
                    continue;
                }
                if code[at..].starts_with("/*") {
                    at += code[at + 2..]
                        .find("*/")
                        .map_or(code.len() - at, |end| end + 4);
                    continue;
                }
                if matches!(code.as_bytes()[at], b'\'' | b'"') {
                    let quote = code.as_bytes()[at];
                    at += 1;

                    while at < code.len() {
                        if code.as_bytes()[at] == b'\\' {
                            at = (at + 2).min(code.len());
                        } else if code.as_bytes()[at] == quote {
                            at += 1;
                            break;
                        } else {
                            at += 1;
                        }
                    }
                    continue;
                }
                let candidate = names.iter().find(|name| {
                    code[at..].starts_with(**name)
                        && !code[..at].chars().next_back().is_some_and(boundary)
                        && !code[at + name.len()..].chars().next().is_some_and(boundary)
                });
                if let Some(name) = candidate {
                    output[at..at + name.len()].fill(b'_');
                    at += name.len();
                } else {
                    at += code[at..].chars().next().unwrap().len_utf8();
                }
            }

            String::from_utf8(output).unwrap()
        }

        let names = [
            "a.b",
            "a.bc",
            "a.b.c",
            "x",
            "é.f",
            "runtime.gopanic",
            "runtime.gopanicky",
            "runtime.go",
            "net/http.(*conn).serve",
            "net/http.(*conn).serveX",
            "github.com/moby/moby/v2/daemon.(*Daemon).start",
            "github.com/moby/moby/v2/daemon.(*Daemon).stop",
            "github.com/moby/moby/v2/daemon.(*Daemon).start.func1",
            "plain_identifier",
            "q.",
            ".q",
        ];
        let code = "void f(){ a.b(); a.bc(); a.b.c(); a.bcd(); xa.b(); é.f(); \
            runtime.gopanic(); runtime.gopanicky(1); runtime.gopanic_x(); runtime.go; \
            net/http.(*conn).serve(c); net/http.(*conn).serveXY(c); \
            github.com/moby/moby/v2/daemon.(*Daemon).start.func1(); \
            github.com/moby/moby/v2/daemon.(*Daemon).start(); \
            github.com/moby/moby/v2/daemon.(*Daemon).stop(); q..q; .q q. \
            /* a.b */ \"a.b\" 'a' // a.b\n a.b }";
        assert_eq!(project_c_names(code, names), reference(code, &names));

        for end in 0..code.len() {
            if code.is_char_boundary(end) {
                assert_eq!(
                    project_c_names(&code[..end], names),
                    reference(&code[..end], &names),
                    "{end}"
                );
            }
        }
    }

    #[test]
    fn c_projection_preserves_offsets_and_ignores_comments_strings_and_longer_names() {
        let code = "int read.part.0() { /* read.part.0 */ const char *s = \"read.part.0\"; return read.part.0() + unread.part.0(); }";
        let projected = project_c_names(code, ["read.part.0"]);
        assert_eq!(projected.len(), code.len());
        assert!(projected.starts_with("int ___________()"));
        assert!(projected.contains("/* read.part.0 */"));
        assert!(projected.contains("\"read.part.0\""));
        assert!(projected.contains("unread.part.0()"));
    }
}
