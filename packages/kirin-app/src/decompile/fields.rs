//! Computes editable local-variable spans from syntax and engine variable evidence,
//! leaving strings, comments, struct fields, and globals non-editable.

use kirin_core::decompiler::DecompilerOutput;
use std::{collections::BTreeMap, ops::Range};
use tree_sitter::Node;

pub use kirin_core::decompiler::identifiers::LocalField;

/// Maps a printed field back to the original engine selector.
///
/// Renaming can make Kuna renumber other generated names, so display spelling is not
/// identity.
pub fn original_local(
    baseline: &DecompilerOutput,
    display: &DecompilerOutput,
    field: &LocalField,
) -> Result<(kirin_core::decompiler::Variable, String), &'static str> {
    if baseline.function != display.function || baseline.revision != display.revision {
        return Err("Local variable belongs to a different result");
    }
    let displayed = display
        .variables
        .get(field.variable)
        .ok_or("Local variable is unavailable")?;
    let identity = |variable: &kirin_core::decompiler::Variable| {
        let mut evidence = crate::knowledge::locals::evidence(variable);
        evidence.name.clear();
        evidence
    };
    let wanted = identity(displayed);
    if display
        .variables
        .iter()
        .filter(|variable| identity(variable) == wanted)
        .count()
        != 1
    {
        return Err("Local variable is ambiguous in this result");
    }
    let index = unique(
        baseline
            .variables
            .iter()
            .enumerate()
            .filter(|(_, variable)| identity(variable) == wanted)
            .map(|(index, _)| index),
    )
    .ok_or("Original local variable is absent or ambiguous")?;
    let fields = local_fields(baseline)?;
    let mut originals = fields.iter().filter(|field| field.variable == index);
    let original = originals
        .next()
        .ok_or("Original local selector is unavailable")?;
    if originals.any(|field| field.selector != original.selector) {
        return Err("Original local selector is ambiguous");
    }
    Ok((baseline.variables[index].clone(), original.selector.clone()))
}

/// Returns the range of a comment including its rendered delimiters.
///
/// Only the renderer's known delimiters are included, never adjacent generated code.
pub fn comment_edit_range(result: &DecompilerOutput, body: Range<usize>) -> Range<usize> {
    let Some(start) = body.start.checked_sub(3) else {
        return body;
    };
    let end = body.end.saturating_add(3);
    if result.code.get(start..body.start) == Some("/* ")
        && result.code.get(body.end..end) == Some(" */")
    {
        start..end
    } else {
        body
    }
}

/// Recovers the body when editing a rendered block comment.
///
/// A deleted delimiter stays deleted in the draft, and saving regenerates the
/// presentation delimiters.
pub fn block_comment_text(value: &str) -> &str {
    let value = value
        .strip_prefix("/* ")
        .or_else(|| value.strip_prefix("/*"))
        .or_else(|| value.strip_prefix("* "))
        .or_else(|| value.strip_prefix("/ "))
        .unwrap_or(value);
    value
        .strip_suffix(" */")
        .or_else(|| value.strip_suffix(" *"))
        .or_else(|| value.strip_suffix(" /"))
        .or_else(|| value.strip_suffix("*/"))
        .unwrap_or(value)
}

/// Comment following a declaration, anchored to its uniquely resolved local.
///
/// Multiple declarators or following statements on the same line are ambiguous.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalCommentField {
    pub follows_line_comment: bool,
    pub variable: usize,
    pub selector: String,
    pub position: usize,
}

/// Returns the fields where a local comment can be inserted.
pub fn local_comment_fields(
    result: &DecompilerOutput,
) -> Result<Vec<LocalCommentField>, &'static str> {
    let fields = local_fields(result)?;
    let mut output = Vec::new();

    for field in &fields {
        let Some(declaration) = &field.declaration else {
            continue;
        };
        if fields
            .iter()
            .filter(|other| other.declaration.as_ref() == Some(declaration))
            .count()
            != 1
        {
            continue;
        }
        let position = result.code[declaration.end..]
            .find('\n')
            .map_or(result.code.len(), |end| declaration.end + end);
        let mut tail = result.code[declaration.end..position].trim();

        while let Some(comment) = tail.strip_prefix("/*") {
            let Some(end) = comment.find("*/") else { break };
            tail = comment[end + 2..].trim();
        }
        if tail.is_empty() || tail.starts_with("//") {
            output.push(LocalCommentField {
                follows_line_comment: tail.starts_with("//"),
                variable: field.variable,
                selector: field.selector.clone(),
                position,
            });
        }
    }
    Ok(output)
}

/// Returns the range of the user comment for the caret's statement, or a place to start
/// one.
///
/// Existing comment bodies win over the instruction mapping of their printed line.
pub fn comment_field(result: &DecompilerOutput, cursor: usize) -> Option<Range<usize>> {
    if !result.code.is_char_boundary(cursor) {
        return None;
    }

    if let Some(comment) = result
        .comments
        .iter()
        .find(|comment| comment.range.start <= cursor && cursor <= comment.range.end)
    {
        return Some(comment.range.clone());
    }

    let line_end = result
        .code
        .get(cursor..)?
        .find('\n')
        .map_or(result.code.len(), |offset| cursor + offset);
    let header = result
        .comments
        .iter()
        .find(|comment| comment.kind == kirin_core::decompiler::CommentKind::Function);
    let declaration_start = header.map_or(0, |comment| comment.range.end + " */\n".len());
    if cursor >= declaration_start && !result.code[declaration_start..cursor].contains('\n') {
        return Some(header.map_or(0..0, |comment| comment.range.clone()));
    }

    let line_start = result.code[..cursor]
        .rfind('\n')
        .map_or(0, |offset| offset + 1);
    let local_declaration = local_fields(result).is_ok_and(|fields| {
        fields.iter().any(|field| {
            field.declaration.as_ref().is_some_and(|declaration| {
                declaration.start >= line_start && declaration.start <= line_end
            })
        })
    });

    if local_declaration {
        if let Some(comment) = result.comments.iter().find(|comment| {
            matches!(
                comment.kind,
                kirin_core::decompiler::CommentKind::Local { .. }
            ) && comment.range.start >= line_start
                && (comment.range.start <= line_end
                    || result
                        .code
                        .get(line_end..comment.range.start)
                        .is_some_and(|gap| gap.trim() == "/*"))
        }) {
            return Some(comment.range.clone());
        }
        if local_comment_fields(result)
            .is_ok_and(|fields| fields.iter().any(|field| field.position == line_end))
        {
            return Some(line_end..line_end);
        }
    }

    let (address, position) = new_comment_address(result, line_end..line_end)
        .map(|address| (address, line_end))
        .or_else(|| new_comment_address(result, cursor..cursor).map(|address| (address, cursor)))?;

    Some(
        result
            .comments
            .iter()
            .find(|comment| {
                comment.address == address
                    && comment.kind == kirin_core::decompiler::CommentKind::Statement
            })
            .map_or(position..position, |comment| comment.range.clone()),
    )
}

/// Returns the address where a new comment at `selection` belongs.
///
/// Trailing comments use their statement's native mapping. Blank lines and leading
/// indentation use the next mapped statement in the following block. Closing braces and
/// unmapped statements prevent crossing into another block.
pub fn new_comment_address(result: &DecompilerOutput, selection: Range<usize>) -> Option<u64> {
    if !selection.is_empty() || !result.code.is_char_boundary(selection.start) {
        return None;
    }

    let prefix = result.code.get(..selection.start)?;
    let line_number = prefix.bytes().filter(|byte| *byte == b'\n').count() + 1;
    let line = result.line_range(line_number)?;
    let leading = result
        .code
        .get(line.start..selection.start)?
        .trim()
        .is_empty();
    let trailing = result
        .code
        .get(selection.start..line.end)?
        .trim()
        .is_empty();
    let address_on_line = |line_number| {
        result
            .mappings
            .iter()
            .filter(|mapping| mapping.line == line_number)
            .flat_map(|mapping| mapping.addresses.iter())
            .copied()
            .min()
    };

    if trailing && !leading {
        return address_on_line(line_number);
    }

    if !leading || line_number == 1 {
        return None;
    }

    // Only skip whitespace and opening block headers, not arbitrary generated
    // statements, comments, literal continuations, or a closing scope boundary.
    for (offset, text) in result.code[line.start..].lines().enumerate() {
        let text = text.trim();
        if text.starts_with('}') {
            return None;
        }
        if text.is_empty() {
            continue;
        }
        let following_line = result.line_range(line_number + offset)?;
        if let Some(comment) = result.comments.iter().find(|comment| {
            comment.kind == kirin_core::decompiler::CommentKind::Statement
                && comment.range.start <= following_line.end
                && comment.range.end >= following_line.start
        }) {
            return Some(comment.address);
        }
        if let Some(address) = address_on_line(line_number + offset) {
            return Some(address);
        }
        if !text.ends_with('{') {
            return None;
        }
    }

    None
}

/// Returns the address of a comment that an insertion starts, if the insertion is at an
/// eligible statement boundary.
///
/// Space or Enter opens a free-text draft, and a slash also keeps direct `//` entry
/// working.
pub fn starts_comment(
    result: &DecompilerOutput,
    selection: Range<usize>,
    proposed: &str,
) -> Option<u64> {
    let address = new_comment_address(result, selection.clone())?;
    let inserted = proposed
        .strip_prefix(&result.code[..selection.start])?
        .strip_suffix(&result.code[selection.end..])?;
    (!inserted.is_empty()
        && (inserted.starts_with('/') || inserted.chars().all(char::is_whitespace)))
    .then_some(address)
}

/// Returns the local comment field that `proposed` opens at `selection`, if any.
pub fn starts_local_comment(
    result: &DecompilerOutput,
    selection: Range<usize>,
    proposed: &str,
) -> Option<LocalCommentField> {
    if !selection.is_empty() {
        return None;
    }
    let inserted = proposed
        .strip_prefix(result.code.get(..selection.start)?)?
        .strip_suffix(result.code.get(selection.end..)?)?;
    if inserted.is_empty()
        || !(inserted.starts_with('/') || inserted.chars().all(char::is_whitespace))
    {
        return None;
    }
    local_comment_fields(result)
        .ok()?
        .into_iter()
        .find(|field| field.position == selection.start)
}

/// Returns `true` if `proposed` opens a function comment at the start of the text.
pub fn starts_function_comment(
    result: &DecompilerOutput,
    selection: Range<usize>,
    proposed: &str,
) -> bool {
    if selection != (0..0) {
        return false;
    }
    proposed.strip_suffix(&result.code).is_some_and(|inserted| {
        !inserted.is_empty()
            && (inserted.starts_with('/') || inserted.chars().all(char::is_whitespace))
    })
}

/// Returns the body of a fresh draft entered after Space/Enter or with `//`.
pub fn new_comment_text(value: &str) -> &str {
    let value = value.trim_start_matches(char::is_whitespace);
    value
        .strip_prefix("//")
        .map_or(value, |body| body.strip_prefix(' ').unwrap_or(body))
}

//
// MARK: Local fields
//
struct Declaration {
    statement: Option<Range<usize>>,
    range: Range<usize>,
    scope: Range<usize>,
    variable: Option<usize>,
}

fn scope(mut node: Node<'_>, function: Range<usize>) -> Range<usize> {
    while let Some(parent) = node.parent() {
        if matches!(
            parent.kind(),
            "compound_statement" | "for_statement" | "block" | "for_expression"
        ) {
            return parent.byte_range();
        }
        node = parent;
    }
    function
}

fn unique(mut indices: impl Iterator<Item = usize>) -> Option<usize> {
    let first = indices.next()?;
    indices.next().is_none().then_some(first)
}

/// Returns the editable local fields of a result.
pub fn local_fields(result: &DecompilerOutput) -> Result<Vec<LocalField>, &'static str> {
    local_fields_with_names(result, [])
}

pub(super) fn local_fields_with_names<'a>(
    result: &DecompilerOutput,
    names: impl IntoIterator<Item = &'a str>,
) -> Result<Vec<LocalField>, &'static str> {
    if let Some(fields) = &result.identifiers.locals {
        return Ok(fields.clone());
    }
    let tree = super::syntax::parse(result, names)?;
    let function = super::syntax::function(result, &tree)?;
    let body = function
        .child_by_field_name("body")
        .ok_or("Function body unavailable")?;
    let mut declarations: BTreeMap<String, Vec<Declaration>> = BTreeMap::new();

    for (index, name) in super::syntax::parameters(result, function)?
        .into_iter()
        .enumerate()
    {
        let Some(name) = name else {
            continue;
        };
        let spelling = &result.code[name.byte_range()];
        let variable = unique(
            result
                .variables
                .iter()
                .enumerate()
                .filter(|(_, v)| v.kind == "arg" && v.arg_index == Some(index as u64))
                .map(|(i, _)| i),
        );
        declarations
            .entry(spelling.into())
            .or_default()
            .push(Declaration {
                statement: None,
                range: name.byte_range(),
                scope: function.byte_range(),
                variable,
            });
    }
    let mut nodes = vec![];
    let mut pending = vec![body];

    while let Some(node) = pending.pop() {
        nodes.push(node);
        let declarators = super::syntax::locals(result, node);
        if !declarators.is_empty() {
            let single = declarators.len() == 1;

            for name in declarators {
                let spelling = &result.code[name.byte_range()];
                let variable = unique(
                    result
                        .variables
                        .iter()
                        .enumerate()
                        .filter(|(_, v)| v.kind != "arg" && v.name == spelling)
                        .map(|(i, _)| i),
                );
                declarations
                    .entry(spelling.into())
                    .or_default()
                    .push(Declaration {
                        statement: single.then(|| node.byte_range()),
                        range: name.byte_range(),
                        scope: scope(node, function.byte_range()),
                        variable,
                    });
            }
        }
        let mut cursor = node.walk();
        pending.extend(node.named_children(&mut cursor));
    }

    // The wire inventory does not distinguish same-spelling lexical locals.
    // Keep those declarations protected instead of choosing one by spelling.
    let bindings: BTreeMap<_, _> = declarations
        .iter()
        .filter_map(|(spelling, declarations)| {
            if declarations.len() != 1 {
                return None;
            }
            let declaration = &declarations[0];
            declaration
                .variable
                .map(|variable| (spelling.as_str(), (declaration, variable)))
        })
        .collect();
    let mut fields: Vec<_> = bindings
        .iter()
        .map(|(spelling, (declaration, variable))| LocalField {
            declaration: declaration.statement.clone(),
            range: declaration.range.clone(),
            variable: *variable,
            selector: (*spelling).into(),
        })
        .collect();
    // Saved annotations can name two arguments the same. Their declaration
    // positions still identify distinct argument indices, so they can be repaired
    // without guessing which argument an ambiguous use refers to.
    for (spelling, declarations) in &declarations {
        if declarations.len() < 2 {
            continue;
        }
        for declaration in declarations {
            let Some(variable) = declaration.variable else {
                continue;
            };
            if declaration.statement.is_none()
                && result.variables[variable].kind == "arg"
                && declarations
                    .iter()
                    .filter(|other| other.variable == Some(variable))
                    .count()
                    == 1
            {
                fields.push(LocalField {
                    declaration: None,
                    range: declaration.range.clone(),
                    variable,
                    selector: spelling.clone(),
                });
            }
        }
    }
    for node in nodes {
        if node.kind() != "identifier" {
            continue;
        }
        let spelling = &result.code[node.byte_range()];
        let Some((declaration, variable)) = bindings.get(spelling) else {
            continue;
        };
        if node.byte_range() == declaration.range
            || node.start_byte() < declaration.range.end
            || !declaration.scope.contains(&node.start_byte())
        {
            continue;
        }

        // Named parameters inside a function-pointer prototype are declarations
        // in a separate scope, not uses of this function's variables.
        let mut parent = node.parent();
        let mut prototype_parameter = false;

        while let Some(ancestor) = parent {
            if ancestor.kind() == "parameter_declaration" {
                prototype_parameter = true;
                break;
            }
            parent = ancestor.parent();
        }
        if prototype_parameter {
            continue;
        }
        fields.push(LocalField {
            declaration: None,
            range: node.byte_range(),
            variable: *variable,
            selector: spelling.into(),
        });
    }
    fields.sort_by_key(|field| field.range.start);
    fields.dedup_by(|a, b| a.range == b.range);
    Ok(fields)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kirin_core::{decompiler::Variable, program::sample};
    #[test]
    fn new_comments_require_a_caret_at_a_mapped_line_end() {
        let mut result = code("long test(long a0) {\n  return a0;\n}\n");
        result.mappings = vec![kirin_core::decompiler::LineMapping {
            line: 2,
            addresses: vec![0x1008, 0x1001],
        }];

        let line = result.line_range(2).unwrap();
        assert_eq!(
            new_comment_address(&result, line.end..line.end),
            Some(0x1001)
        );
        assert_eq!(
            new_comment_address(&result, line.start..line.start),
            Some(0x1001)
        );
        assert_eq!(new_comment_address(&result, line.end - 1..line.end), None);
        assert_eq!(new_comment_address(&result, 0..0), None);
        assert_eq!(new_comment_address(&result, usize::MAX..usize::MAX), None);

        for inserted in [" ", "\n", "\n  ", "/", "// note"] {
            let mut proposed = result.code.clone();
            proposed.insert_str(line.end, inserted);
            assert_eq!(
                starts_comment(&result, line.end..line.end, &proposed),
                Some(0x1001)
            );
        }

        let mut changed_code = result.code.clone();
        changed_code.replace_range(line.start..line.end, "other(); // note");
        assert_eq!(
            starts_comment(&result, line.end..line.end, &changed_code),
            None
        );
        assert_eq!(new_comment_text("\n  Meaningful note"), "Meaningful note");
        assert_eq!(new_comment_text(" // Meaningful note"), "Meaningful note");
    }

    #[test]
    fn whitespace_comments_anchor_to_the_following_block_without_crossing_scopes() {
        let mut result =
            code("long test(long a0) {\n  \n\n  if (a0) {\n    return a0;\n  }\n  \n}\n");
        result.mappings = vec![kirin_core::decompiler::LineMapping {
            line: 5,
            addresses: vec![0x1008, 0x1001],
        }];

        for line_number in [2, 3, 4, 5] {
            let line = result.line_range(line_number).unwrap();
            let position = line.start;
            assert_eq!(
                new_comment_address(&result, position..position),
                Some(0x1001)
            );

            for inserted in [" ", "\n", "/", "// block note"] {
                let mut proposed = result.code.clone();
                proposed.insert_str(position, inserted);
                assert_eq!(
                    starts_comment(&result, position..position, &proposed),
                    Some(0x1001)
                );
            }
        }

        let blank = result.line_range(2).unwrap();
        assert_eq!(
            comment_field(&result, blank.start),
            Some(blank.end..blank.end)
        );

        for line_number in [6, 7, 8] {
            let position = result.line_range(line_number).unwrap().start;
            assert_eq!(new_comment_address(&result, position..position), None);
        }

        let inside_code = result.code.find("return").unwrap() + 2;
        assert_eq!(new_comment_address(&result, inside_code..inside_code), None);

        // A later mapping is not evidence for an intervening unmapped statement.
        result.code = result.code.replace("if (a0) {", "unmapped();");
        assert_eq!(new_comment_address(&result, blank.start..blank.start), None);
    }

    #[test]
    fn whitespace_comment_action_reopens_the_following_statement_comment() {
        let mut result = code("long test() {\n  \n  /* existing */\n  return 0;\n}\n");
        let start = result.code.find("existing").unwrap();
        result.comments.push(kirin_core::decompiler::CommentSpan {
            address: 0x1001,
            kind: Default::default(),
            range: start..start + 8,
        });
        result.mappings = vec![kirin_core::decompiler::LineMapping {
            line: 4,
            addresses: vec![0x1001],
        }];
        let blank = result.line_range(2).unwrap();
        assert_eq!(comment_field(&result, blank.start), Some(start..start + 8));

        // Generated comments do not provide a semantic anchor.
        result.comments.clear();
        assert_eq!(new_comment_address(&result, blank.start..blank.start), None);
    }

    #[test]
    fn comment_action_finds_existing_body_or_mapped_statement_end() {
        let mut result = code("/* α\nβ */\nreturn a0;\n}\n");
        let statement = result.line_range(3).unwrap();

        result.mappings = vec![kirin_core::decompiler::LineMapping {
            line: 3,
            addresses: vec![0x1008, 0x1001],
        }];

        assert_eq!(
            comment_field(&result, statement.start + 3),
            Some(statement.end..statement.end)
        );
        assert_eq!(comment_field(&result, 0), Some(0..0));
        assert_eq!(comment_field(&result, result.code.len()), None);
        assert_eq!(comment_field(&result, usize::MAX), None);
        result.comments.push(kirin_core::decompiler::CommentSpan {
            address: 0x1001,
            kind: Default::default(),
            range: 3..8,
        });

        assert_eq!(comment_field(&result, statement.start), Some(3..8));
        assert_eq!(comment_field(&result, 6), Some(3..8));
        assert_eq!(comment_field(&result, 4), None); // inside α
    }

    fn code(text: &str) -> DecompilerOutput {
        DecompilerOutput {
            tokens: Vec::new(),
            rejected: Vec::new(),
            types: Vec::new(),
            body: Vec::new(),
            identifiers: Default::default(),
            function: sample().location(0x1000),
            revision: 0,
            name: "test".into(),
            language: "c".into(),
            code: text.into(),
            mappings: vec![],
            warnings: vec![],
            comments: vec![],
            variables: vec![
                Variable {
                    ty: None,
                    name: "param_1".into(),
                    kind: "arg".into(),
                    arg_index: Some(0),
                    stack_offset: None,
                    size: 8,
                    line_numbers: vec![],
                    addresses: vec![0x1000],
                },
                Variable {
                    ty: None,
                    name: "v1".into(),
                    kind: "register".into(),
                    arg_index: None,
                    stack_offset: None,
                    size: 8,
                    line_numbers: vec![],
                    addresses: vec![0x1001],
                },
            ],
        }
    }

    #[test]
    fn syntax_and_inventory_protect_fields_strings_comments_and_calls() {
        let result = code(
            "long test(long a0) { long v1 = a0; obj->v1 = v1; puts(\"v1 λ\"); /* v1 */ return v1; }",
        );
        let fields = local_fields(&result).unwrap();
        let names: Vec<_> = fields
            .iter()
            .map(|f| &result.code[f.range.clone()])
            .collect();
        assert_eq!(names, ["a0", "v1", "a0", "v1", "v1"]);
        assert_eq!(fields[0].variable, 0);
        assert_eq!(fields[0].selector, "a0");
        assert!(
            fields
                .iter()
                .all(|f| result.code.is_char_boundary(f.range.start))
        );
    }

    #[test]
    fn shadowed_or_ambiguous_locals_are_not_resolved_by_spelling() {
        let result =
            code("long test(long a0) { long v1 = 0; { long v1 = a0; use(v1); } return v1; }");
        assert!(
            local_fields(&result)
                .unwrap()
                .iter()
                .all(|f| f.selector == "a0")
        );
        let mut result = code("long test(long a0) { long v1 = a0; return v1; }");
        result.variables.push(result.variables[1].clone());
        assert!(
            local_fields(&result)
                .unwrap()
                .iter()
                .all(|f| f.selector == "a0")
        );
        result.code = "long test( {".into();
        assert!(local_fields(&result).is_err());
    }

    #[test]
    fn postfix_comment_anchors_preserve_storage_notes_and_reject_ambiguous_lines() {
        for suffix in ["", " /* rax */", " // rax", " /* rax */ /* storage */"] {
            let result = code(&format!(
                "long test(long a0) {{\nlong v1;{suffix}\nreturn v1;\n}}"
            ));
            let fields = local_comment_fields(&result).unwrap();
            assert_eq!(fields.len(), 1);
            assert_eq!(fields[0].variable, 1);
            assert_eq!(fields[0].selector, "v1");
            assert_eq!(result.code.as_bytes()[fields[0].position], b'\n');
            assert!(result.code[..fields[0].position].ends_with(suffix));

            for inserted in [" ", "\n", "//"] {
                let mut proposed = result.code.clone();
                proposed.insert_str(fields[0].position, inserted);
                assert_eq!(
                    starts_local_comment(
                        &result,
                        fields[0].position..fields[0].position,
                        &proposed
                    ),
                    Some(fields[0].clone())
                );
            }
            assert!(
                starts_local_comment(
                    &result,
                    fields[0].position..fields[0].position,
                    "replaced generated code"
                )
                .is_none()
            );
        }

        for declaration in [
            "long v1; return v1;",
            "long v1, unknown;",
            "long v1; /* multiline\nnote */",
        ] {
            let result = code(&format!("long test(long a0) {{\n{declaration}\n}}"));
            assert!(local_comment_fields(&result).unwrap().is_empty());
        }
    }

    #[test]
    fn duplicate_arguments_can_be_repaired_at_their_declarations_only() {
        let mut baseline = code("long test(long a0, long a1) { return a0 + a1; }");
        baseline.variables[1].kind = "arg".into();
        baseline.variables[1].arg_index = Some(1);
        baseline.variables[1].name = "param_2".into();
        let mut display = baseline.clone();
        display.code = "long test(long a1, long a1) { return a1 + a1; }".into();
        display.variables[0].name = "a1".into();
        let fields = local_fields(&display).unwrap();
        assert_eq!(fields.len(), 2);
        assert_eq!(
            original_local(&baseline, &display, &fields[0]).unwrap().1,
            "a0"
        );
        assert_eq!(
            original_local(&baseline, &display, &fields[1]).unwrap().1,
            "a1"
        );
        assert!(
            fields
                .iter()
                .all(|field| field.range.start < display.code.find('{').unwrap())
        );
    }

    #[test]
    fn renamed_and_renumbered_locals_resolve_by_native_evidence() {
        let mut baseline = code("long test(long a0) { long v1; long v2; return v1 + v2; }");
        let mut second = baseline.variables[1].clone();
        second.name = "v2".into();
        second.addresses = vec![0x1002];
        baseline.variables.push(second);
        let mut display = baseline.clone();
        display.code = "long test(long a0) { long v2; long v3; return v2 + v3; }".into();
        display.variables[1].name = "v2".into();
        display.variables[2].name = "v3".into();
        display.variables[2].line_numbers = vec![20];
        let fields = local_fields(&display).unwrap();
        let renamed = fields.iter().find(|field| field.selector == "v2").unwrap();
        let renumbered = fields.iter().find(|field| field.selector == "v3").unwrap();

        assert_eq!(
            original_local(&baseline, &display, renamed).unwrap().1,
            "v1"
        );
        assert_eq!(
            original_local(&baseline, &display, renumbered).unwrap().1,
            "v2"
        );

        display.variables.push(display.variables[2].clone());
        assert!(original_local(&baseline, &display, renumbered).is_err());
    }

    #[test]
    fn declarations_respect_scopes_and_function_pointer_uses() {
        let mut result = code("long test(long a0) { { long v1 = a0; use(v1); } return v1; }");
        assert_eq!(
            local_fields(&result)
                .unwrap()
                .iter()
                .filter(|f| f.selector == "v1")
                .count(),
            2
        );
        result.code =
            "long test(long a0) { long (*v1)(long a0) = callback; return v1(a0); }".into();
        assert_eq!(
            local_fields(&result)
                .unwrap()
                .iter()
                .filter(|f| f.selector == "v1")
                .count(),
            2
        );
    }
}

#[cfg(test)]
mod comment_delimiter_tests {
    use super::*;
    use crate::decompile::draft::{Draft, FieldKind};

    #[test]
    fn deleting_delimiters_and_whole_comments_preserves_comment_body() {
        for (rendered, expected) in [
            ("/* note */", "note"),
            ("/* note *", "note"),
            ("* note */", "note"),
            ("/*note */", "note"),
            ("/* note", "note"),
            ("note", "note"),
            ("", ""),
            ("/* a * b\nmore */", "a * b\nmore"),
            ("/* pointer* */", "pointer*"),
        ] {
            assert_eq!(block_comment_text(rendered), expected);
        }
    }

    #[test]
    fn wrapper_edits_cannot_delete_adjacent_generated_code_and_can_be_undone() {
        let code = "return 1; /* note */\n}";
        let mut draft = Draft::new(code, 10..20, FieldKind::Comment).unwrap();
        draft.accept_document("return 1; /* note *\n}").unwrap();
        assert_eq!(block_comment_text(draft.value()), "note");
        assert!(draft.accept_document("return 1\n}").is_err());
        draft.undo().unwrap();
        assert_eq!(draft.document(), code);
        draft.accept_document("return 1; \n}").unwrap();
        assert_eq!(block_comment_text(draft.value()), "");
    }
}
