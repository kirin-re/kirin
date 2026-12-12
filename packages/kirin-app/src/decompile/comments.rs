//! Comments in decompiler output.
//!
//! Kirin inserts the saved function and local comments into decompiler output.
//!
//! The engine places comments on instructions. Function and local comments are attached to the
//! function or to its locals instead, so Kirin places them itself.

use kirin_core::decompiler::{CommentKind, CommentSpan, DecompilerOutput};

// Inserts saved local comments after the declarations of their locals in `result`. Locals are
// matched through `baseline`. If a comment cannot be placed, a warning is added instead.
pub(super) fn apply_locals(
    result: &mut DecompilerOutput,
    baseline: &DecompilerOutput,
    knowledge: &crate::knowledge::Knowledge,
) -> Result<(), String> {
    let records = knowledge.local_comments(&baseline.function)?;
    if records.is_empty() {
        return Ok(());
    }
    let fields = super::fields::local_comment_fields(result).unwrap_or_default();
    let declarations = super::fields::local_fields(result).unwrap_or_default();
    let mut inserts = Vec::new();

    for record in records {
        let target = record.resolve(baseline).and_then(|index| {
            let original = &baseline.variables[index];
            let mut candidates = fields.iter().filter(|field| {
                let mut displayed =
                    crate::knowledge::locals::evidence(&result.variables[field.variable]);
                displayed.name = original.name.clone();
                displayed == crate::knowledge::locals::evidence(original)
            });
            let field = candidates.next()?;
            let declaration = declarations
                .iter()
                .find(|declaration| declaration.variable == field.variable)?;
            let (resolved, selector) =
                super::fields::original_local(baseline, result, declaration).ok()?;
            if resolved != *original || selector != record.selector {
                return None;
            }
            candidates.next().is_none().then_some((
                field.position,
                field.follows_line_comment,
                original,
            ))
        });
        if let Some((position, follows_line_comment, variable)) = target {
            let address = variable
                .addresses
                .first()
                .copied()
                .unwrap_or(baseline.function.virtual_address);
            inserts.push((position, follows_line_comment, address, record));
        } else {
            result.warnings.push(format!(
                "Saved comment for local {} could not be placed in this result",
                record.selector
            ));
        }
    }
    inserts.sort_by_key(|(position, _, _, _)| std::cmp::Reverse(*position));

    for (position, follows_line_comment, address, record) in inserts {
        let body = record.text.replace("*/", "* /").replace("/*", "/ *");
        let line_start = result.code[..position]
            .rfind('\n')
            .map_or(0, |index| index + 1);
        let indent: String = result.code[line_start..position]
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .collect();
        let (prefix, column) = if follows_line_comment && body.contains('\n') {
            (format!("\n{indent}/* "), indent.len())
        } else {
            (
                " /* ".to_owned(),
                result.code[line_start..position].chars().count() + 1,
            )
        };
        let body = super::fields::indent_comment(&body, column);
        let text = format!("{prefix}{body} */");
        let line = result.code[..position]
            .bytes()
            .filter(|byte| *byte == b'\n')
            .count()
            + 1;
        let lines = text.bytes().filter(|byte| *byte == b'\n').count();

        for mapping in &mut result.mappings {
            if mapping.line > line {
                mapping.line += lines;
            }
        }
        for variable in &mut result.variables {
            for used_line in &mut variable.line_numbers {
                if *used_line > line {
                    *used_line += lines;
                }
            }
        }
        for comment in &mut result.comments {
            if comment.range.start >= position {
                comment.range = comment.range.start + text.len()..comment.range.end + text.len();
            }
        }
        shift_warnings(result, line, lines);
        result.identifiers.replace(position..position, text.len());
        result.shift_tokens(position..position, text.len());
        result.code.insert_str(position, &text);
        result.comments.push(CommentSpan {
            address,
            range: position + prefix.len()..position + prefix.len() + body.len(),
            kind: CommentKind::Local {
                selector: record.selector,
            },
        });
    }
    result.comments.sort_by_key(|comment| comment.range.start);
    Ok(())
}

// Shifts the line numbers in located warnings (`… · line N · …`) for an insertion of `lines`
// lines after line `after`. Numbers greater than `after` increase by `lines`.
fn shift_warnings(result: &mut DecompilerOutput, after: usize, lines: usize) {
    for warning in &mut result.warnings {
        if let Some((prefix, rest)) = warning.rsplit_once(" · line ") {
            let end = rest.find(" · ").unwrap_or(rest.len());
            if let Ok(line) = rest[..end].parse::<usize>()
                && line > after
            {
                *warning = format!("{prefix} · line {}{}", line + lines, &rest[end..]);
            }
        }
    }
}

// Inserts `text` as a block comment above the function, unless it is blank.
pub(super) fn prepend_function(result: &mut DecompilerOutput, text: &str) {
    if text.trim().is_empty() {
        return;
    }

    let body = text.replace("*/", "* /").replace("/*", "/ *");
    let header = format!("/* {body} */\n");
    let lines = header.bytes().filter(|byte| *byte == b'\n').count();

    for mapping in &mut result.mappings {
        mapping.line += lines;
    }

    for variable in &mut result.variables {
        for line in &mut variable.line_numbers {
            *line += lines;
        }
    }

    for comment in &mut result.comments {
        comment.range = comment.range.start + header.len()..comment.range.end + header.len();
    }

    // The engine appends a `· line N` suffix to located warnings. Only that line number
    // moves. The address and message are unchanged.
    shift_warnings(result, 0, lines);
    result.identifiers.replace(0..0, header.len());
    result.shift_tokens(0..0, header.len());
    result.code.insert_str(0, &header);
    result.comments.insert(
        0,
        CommentSpan {
            address: result.function.virtual_address,
            range: 3..3 + body.len(),
            kind: CommentKind::Function,
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use kirin_core::decompiler::{LineMapping, Variable};
    #[test]
    fn local_comments_follow_renames_and_translate_display_locations() {
        let program = kirin_core::program::sample();
        let path = std::env::temp_dir().join(format!(
            "kirin-local-display-{}.kirin",
            crate::scratch::unique()
        ));
        let knowledge = crate::knowledge::Knowledge::load_at(&program, None, path.clone()).unwrap();
        let baseline = crate::decompile::fixtures::c_tokens(DecompilerOutput {
            tokens: Vec::new(),
            rejected: Vec::new(),
            types: Vec::new(),
            body: Vec::new(),
            identifiers: Default::default(),
            function: program.location(0x1000),
            revision: program.revision,
            name: "main".into(),
            language: "c".into(),
            code: "long main() {\nlong v1; /* rax */\nreturn v1;\n}".into(),
            mappings: vec![LineMapping {
                line: 3,
                addresses: vec![0x1001],
            }],
            warnings: vec!["detail · line 3 · 0x1001".into()],
            comments: vec![],
            variables: vec![Variable {
                ty: None,
                name: "v1".into(),
                kind: "register".into(),
                arg_index: None,
                stack_offset: None,
                size: 8,
                line_numbers: vec![2, 3],
                addresses: vec![0x1001],
            }],
        });
        let knowledge = knowledge
            .edit_local_comment(
                0,
                &program,
                &baseline,
                &baseline.variables[0],
                "v1",
                "Total\nλ",
            )
            .unwrap();
        let knowledge = knowledge
            .edit_local_name(
                1,
                &program,
                &baseline,
                &baseline.variables[0],
                "v1",
                "count",
            )
            .unwrap();

        // Returns the text that the editor reads back from the comment at `index`.
        let shown = |result: &DecompilerOutput, index: usize| {
            let range = result.comments[index].range.clone();
            let column = super::super::fields::comment_column(&result.code, range.clone());
            super::super::fields::unindent_comment(&result.code[range], column)
        };
        for storage in ["/* rax */", "// rax"] {
            let mut result = baseline.clone();
            result.code = result
                .code
                .replace("v1", "count")
                .replace("/* rax */", storage);
            result.variables[0].name = "count".into();
            let mut result = crate::decompile::fixtures::c_tokens(result);
            apply_locals(&mut result, &baseline, &knowledge).unwrap();
            assert!(result.code.contains(storage));
            assert_eq!(result.comments.len(), 1);
            assert_eq!(shown(&result, 0), "Total\nλ");
            assert_eq!(
                result.comments[0].kind,
                CommentKind::Local {
                    selector: "v1".into()
                }
            );
            let line = if storage.starts_with("//") { 5 } else { 4 };
            assert_eq!(result.mappings[0].line, line);
            assert_eq!(result.variables[0].line_numbers, [2, line]);
            assert_eq!(result.warnings[0], format!("detail · line {line} · 0x1001"));
            assert!(result.code[result.line_range(line).unwrap()].contains("return count"));
            assert!(
                !super::super::fields::local_fields(&result)
                    .unwrap()
                    .is_empty()
            );
            assert_eq!(
                super::super::fields::comment_field(
                    &result,
                    result.code.find("long count;").unwrap()
                ),
                Some(result.comments[0].range.clone())
            );
            prepend_function(&mut result, "Header");
            assert_eq!(shown(&result, 1), "Total\nλ");
        }

        let mut renumbered = baseline.clone();
        renumbered.code = renumbered.code.replace("v1", "v3");
        renumbered.variables[0].name = "v3".into();
        let mut renumbered = crate::decompile::fixtures::c_tokens(renumbered);
        apply_locals(&mut renumbered, &baseline, &knowledge).unwrap();
        assert_eq!(shown(&renumbered, 0), "Total\nλ");

        let mut changed = baseline.clone();
        changed.variables[0].addresses = vec![0x1040];
        let mut result = changed.clone();
        apply_locals(&mut result, &changed, &knowledge).unwrap();
        assert!(result.comments.is_empty());
        assert!(
            result
                .warnings
                .last()
                .unwrap()
                .contains("could not be placed")
        );

        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn header_comments_translate_all_display_locations_and_keep_anchors_distinct() {
        let mut result = crate::decompile::fixtures::c_tokens(DecompilerOutput {
            tokens: Vec::new(),
            rejected: Vec::new(),
            types: Vec::new(),
            body: Vec::new(),
            identifiers: Default::default(),
            function: kirin_core::program::sample().location(0x1000),
            revision: 0,
            name: "main".into(),
            language: "c".into(),
            code: "int main() {\n/* note */\nreturn 0;\n}".into(),
            mappings: vec![LineMapping {
                line: 3,
                addresses: vec![0x1000],
            }],
            comments: vec![CommentSpan {
                address: 0x1000,
                range: 16..20,
                kind: CommentKind::Statement,
            }],
            variables: vec![Variable {
                ty: None,
                name: "v".into(),
                kind: "register".into(),
                arg_index: None,
                stack_offset: None,
                size: 8,
                line_numbers: vec![3],
                addresses: vec![0x1000],
            }],
            warnings: vec!["issue: detail · line 3 · 0x1000".into()],
        });
        prepend_function(&mut result, "Header\nMore");
        assert_eq!(
            &result.code[result.comments[0].range.clone()],
            "Header\nMore"
        );
        assert_eq!(&result.code[result.comments[1].range.clone()], "note");
        assert_eq!(result.comments[0].kind, CommentKind::Function);
        assert_eq!(result.comments[1].kind, CommentKind::Statement);
        assert_eq!(result.mappings[0].line, 5);
        assert_eq!(result.variables[0].line_numbers, vec![5]);
        assert_eq!(result.warnings[0], "issue: detail · line 5 · 0x1000");
        assert!(result.code[result.line_range(5).unwrap()].contains("return 0"));
    }
}
