//! Editable local-variable spans and comment places in decompiler output.
//!
//! Strings, comments, struct fields, and globals are not editable.

use kirin_core::decompiler::{self, DecompilerOutput, TokenKind};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};

pub use kirin_core::decompiler::identifiers::LocalField;

//
// MARK: Baseline locals
//

/// Returns the baseline variable and engine selector for a field in `display`.
///
/// Kirin matches the variable by its evidence (`knowledge::locals::evidence`) without the name,
/// because a rename changes the printed name. A printed name is not a reliable key for a local,
/// since a rename can make the engine number other generated names differently.
///
/// # Errors
///
/// Returns an error in these cases:
///
/// - `baseline` and `display` belong to different functions or revisions.
/// - `field` has no variable in `display`.
/// - The variable is ambiguous in `display`.
/// - `baseline` has no single variable for it.
/// - `baseline` has more than one selector for that variable.
pub fn original_local(
    baseline: &DecompilerOutput,
    display: &DecompilerOutput,
    field: &LocalField,
) -> Result<(kirin_core::decompiler::Variable, String), String> {
    original_variable(baseline, display, field.variable)
}

/// Returns the `baseline` variable and selector corresponding to `display.variables[variable_index]`.
///
/// # Errors
///
/// Returns an error if the outputs differ, the index is missing, or the variable is ambiguous.
pub fn original_variable(
    baseline: &DecompilerOutput,
    display: &DecompilerOutput,
    variable_index: usize,
) -> Result<(kirin_core::decompiler::Variable, String), String> {
    if baseline.function != display.function || baseline.revision != display.revision {
        return Err(tr!("decompiled-function-changed"));
    }
    let displayed = display
        .variables
        .get(variable_index)
        .ok_or_else(|| tr!("variable-not-found"))?;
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
        return Err(tr!("variable-ambiguous"));
    }
    let index = unique(
        baseline
            .variables
            .iter()
            .enumerate()
            .filter(|(_, variable)| identity(variable) == wanted)
            .map(|(index, _)| index),
    )
    .ok_or_else(|| tr!("variable-not-found"))?;
    let fields = local_fields(baseline)?;
    let mut originals = fields.iter().filter(|field| field.variable == index);
    let selector = match originals.next() {
        Some(original) => {
            if originals.any(|field| field.selector != original.selector) {
                return Err(tr!("variable-ambiguous"));
            }
            original.selector.clone()
        }
        None => baseline.variables[index].name.clone(),
    };
    Ok((baseline.variables[index].clone(), selector))
}

//
// MARK: Comment places
//

/// Returns the range of a comment, widened to include the delimiters around its body.
///
/// The `/* ` and ` */` delimiters are included only when both are present in `result.code` so that
/// adjacent generated code is never part of the range.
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

/// Returns the column in `code` where the rendered comment for `body` starts.
///
/// The continuation lines of that comment are indented to this column.
pub fn comment_column(code: &str, body: Range<usize>) -> usize {
    let open = body.start.saturating_sub("/* ".len());
    let line_start = code[..open].rfind('\n').map_or(0, |index| index + 1);
    code[line_start..open].chars().count()
}

/// Returns `text` with each continuation line indented to `column`.
pub fn indent_comment(text: &str, column: usize) -> String {
    text.replace('\n', &format!("\n{}", " ".repeat(column)))
}

/// Returns a rendered comment's text with continuation-line indentation removed.
///
/// Removes up to `column` leading spaces from each continuation line. The first line is returned as
/// it is, and a line typed without an indent keeps its text.
pub fn unindent_comment(text: &str, column: usize) -> String {
    text.split('\n')
        .enumerate()
        .map(|(index, line)| {
            let spaces = line.len() - line.trim_start_matches(' ').len();
            if index == 0 {
                line
            } else {
                &line[spaces.min(column)..]
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Returns the body of a rendered block comment from its draft text.
///
/// The user may have deleted a delimiter from the draft. Each delimiter is stripped only
/// where it is still present, and saving renders the delimiters again.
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

/// Place after a local declaration where a comment on that local can be inserted.
///
/// A declaration that shares its line with another declarator or a statement has no such place,
/// because the comment would be ambiguous.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalCommentField {
    /// If true, a `//` comment follows the declaration on its line.
    pub follows_line_comment: bool,

    /// Index of the local's variable in the output.
    pub variable: usize,

    /// Engine selector of the local.
    pub selector: String,

    /// Byte offset at the end of the declaration line where the comment is inserted.
    pub position: usize,
}

/// Returns the places where a comment can be inserted after a local declaration.
///
/// A declaration is skipped when it declares several fields, or when a statement other than a
/// comment follows it on its line.
///
/// # Errors
///
/// Returns an error if `result` has neither resolved `identifiers.locals` nor a token map.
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

/// Returns the body range of the comment at `cursor`, or an empty range where a comment can start.
///
/// An existing comment body is preferred over the instruction mapping of its printed line.
///
/// # Returns
///
/// Returns `None` if `cursor` is not on a character boundary, or if no statement can have a
/// comment.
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

/// Returns the statement address that a new comment at `selection` belongs to.
///
/// - A position at the end of a line with code uses the lowest address mapped to that line.
/// - A position at the start of a line, or on a blank line, uses the first mapped statement from
///   there on in the same block. A closing brace or an unmapped statement ends that search, so the
///   comment never crosses into another block.
///
/// Returns `None` if `selection` is not empty, if the position is inside a line of code, or if it
/// is at the start of the first line.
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

    // Blank lines are passed over. A line that opens a block is passed over too, unless it has a
    // comment or a mapping. Any other line that has neither ends the search.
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

/// Returns the address of the comment started by an insertion at `selection`, or `None`.
///
/// Space or Enter opens a free-text draft at an eligible statement boundary. A slash still allows
/// direct `//` entry.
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

/// Returns the local comment field opened by `proposed` at `selection`, or `None`.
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

/// Returns the body of a new draft entered after Space or Enter, or with `//`.
///
/// Leading whitespace and a `//` marker with one space after it are removed.
pub fn new_comment_text(value: &str) -> &str {
    let value = value.trim_start_matches(char::is_whitespace);
    value
        .strip_prefix("//")
        .map_or(value, |body| body.strip_prefix(' ').unwrap_or(body))
}

//
// MARK: Local fields
//

fn unique(mut indices: impl Iterator<Item = usize>) -> Option<usize> {
    let first = indices.next()?;
    indices.next().is_none().then_some(first)
}

/// Returns the spellings of the parameters and locals that `result` declares.
///
/// Symbol validation and reference lookup treat these spellings as bound names.
pub(super) fn bindings(result: &DecompilerOutput) -> BTreeSet<String> {
    result
        .tokens
        .iter()
        .filter(|token| {
            token.kind == TokenKind::Variable
                && matches!(
                    token.declaration,
                    Some(decompiler::Declaration::Local | decompiler::Declaration::Param)
                )
        })
        .filter_map(|token| result.code.get(token.range.clone()))
        .map(str::to_owned)
        .collect()
}

/// Returns the editable local fields of `result`.
///
/// Each variable token that the engine ties to a parameter or local is a field, unless two
/// variables have the same spelling. A rename finds its variable by spelling, so such a spelling is
/// not editable. The parameter tokens of that spelling are still fields, because their argument
/// positions tell them apart.
///
/// # Errors
///
/// Returns an error if `result` has neither resolved `identifiers.locals` nor a token map.
pub fn local_fields(result: &DecompilerOutput) -> Result<Vec<LocalField>, &'static str> {
    if let Some(fields) = &result.identifiers.locals {
        return Ok(fields.clone());
    }
    if result.tokens.is_empty() {
        return Err("The engine gave no token map for this output");
    }
    let mut spellings: BTreeMap<&str, BTreeSet<usize>> = BTreeMap::new();

    for token in &result.tokens {
        if let Some(variable) = token.variable {
            spellings
                .entry(&result.code[token.range.clone()])
                .or_default()
                .insert(variable);
        }
    }
    let mut fields = Vec::new();

    for (index, token) in result.tokens.iter().enumerate() {
        let Some(variable) = token.variable else {
            continue;
        };
        let spelling = &result.code[token.range.clone()];
        let shared = spellings[spelling].len() > 1;
        let declaration = match token.declaration {
            Some(decompiler::Declaration::Local) if !shared => declaration(result, index),
            Some(decompiler::Declaration::Param) => None,
            _ if shared => continue,
            _ => None,
        };
        fields.push(LocalField {
            declaration,
            range: token.range.clone(),
            variable,
            selector: spelling.into(),
        });
    }
    Ok(fields)
}

// Returns the range of the statement that declares the local at token `index`, from its first token
// through the `;`. Returns `None` if the statement declares another variable too, or if no `;`
// follows on the same line.
fn declaration(result: &DecompilerOutput, index: usize) -> Option<Range<usize>> {
    let tokens = &result.tokens;
    let local =
        |token: &decompiler::Token| token.declaration == Some(decompiler::Declaration::Local);
    let joined = |a: &decompiler::Token, b: &decompiler::Token| {
        !result.code[a.range.end..b.range.start].contains('\n')
    };
    let mut first = index;
    while first > 0 && local(&tokens[first - 1]) && joined(&tokens[first - 1], &tokens[first]) {
        first -= 1;
    }
    let mut last = index;
    while last + 1 < tokens.len()
        && local(&tokens[last + 1])
        && joined(&tokens[last], &tokens[last + 1])
    {
        last += 1;
    }
    let declared = tokens[first..=last]
        .iter()
        .filter(|token| token.kind == TokenKind::Variable)
        .count();
    // The range runs through the `;`, so an array suffix such as `v1 [24]` is inside it.
    let end = tokens[last + 1..]
        .iter()
        .take_while(|token| !result.code[tokens[last].range.end..token.range.start].contains('\n'))
        .find(|token| result.code[token.range.clone()] == *";")?;
    (declared == 1).then(|| tokens[first].range.start..end.range.end)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decompile::draft::{Draft, FieldKind};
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

        // A later mapping is not evidence for an unmapped statement before it.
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

        // Without the generated comments, no address is found for the blank line.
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
        super::super::fixtures::c_tokens(DecompilerOutput {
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
        })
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
    fn spellings_that_name_two_variables_are_not_editable() {
        // The engine ties the inner `v1` to a variable of its own.
        let mut result =
            code("long test(long a0) { long v1 = 0; { long v1 = a0; use(v1); } return v1; }");
        result.variables.push(result.variables[1].clone());
        let inner = result.code.find("{ long v1").unwrap()..result.code.find("} return").unwrap();
        for token in &mut result.tokens {
            if token.variable == Some(1) && inner.contains(&token.range.start) {
                token.variable = Some(2);
            }
        }
        assert!(
            local_fields(&result)
                .unwrap()
                .iter()
                .all(|f| f.selector == "a0")
        );

        result.tokens.clear();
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
        let baseline = super::super::fixtures::c_tokens(baseline);
        let mut display = baseline.clone();
        display.code = "long test(long a1, long a1) { return a1 + a1; }".into();
        display.variables[0].name = "a1".into();
        let display = super::super::fixtures::c_tokens(display);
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
        let baseline = super::super::fixtures::c_tokens(baseline);
        let mut display = baseline.clone();
        display.code = "long test(long a0) { long v2; long v3; return v2 + v3; }".into();
        display.variables[1].name = "v2".into();
        display.variables[2].name = "v3".into();
        display.variables[2].line_numbers = vec![20];
        let mut display = super::super::fixtures::c_tokens(display);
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
    fn indented_comment_lines_read_back_as_their_saved_text() {
        let text = "Check input\n  nested\n\nλ last";
        let code = format!("  x = 1;\n    /* {} */\n", indent_comment(text, 4));
        let start = code.find("Check").unwrap();
        let body = start..code.find(" */").unwrap();
        assert_eq!(comment_column(&code, body.clone()), 4);
        assert_eq!(unindent_comment(&code[body], 4), text);

        // A line typed while editing has no indent, so its text is kept. Fewer spaces than the
        // indent are still removed as indent.
        assert_eq!(unindent_comment("a\nb\n  c", 4), "a\nb\nc");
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
