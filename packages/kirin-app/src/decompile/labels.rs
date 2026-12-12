//! Project labels shown in decompiler output in place of the names from the engine.
//!

use crate::knowledge::{Knowledge, Property};
use kirin_core::{
    decompiler::{Declaration, DecompilerOutput, TokenKind},
    program::Program,
};
use std::ops::Range;

/// Applies the saved names of the function and its symbols to `result`.
///
/// If a saved function name cannot be applied to the declaration, a warning is added to `result`.
pub(super) fn apply(result: &mut DecompilerOutput, program: &Program, knowledge: &Knowledge) {
    super::symbols::apply(result, program, knowledge, None);
    if let Some(name) = knowledge.value(&result.function, Property::Name)
        && name != result.name
        && let Err(error) = super::symbols::validate(
            result,
            program,
            knowledge,
            result.function.virtual_address,
            name,
        )
        .and_then(|_| rename_declaration(result, name))
    {
        result.warnings.push(name_warning(&error));
    }

    // Without a saved name, the name that analysis gave the address replaces the engine's
    // placeholder. If the rename fails, the placeholder is used and no warning is raised.
    if knowledge.value(&result.function, Property::Name).is_none()
        && super::symbols::placeholder(&result.name)
        && let Some(name) = super::symbols::analysis_name(program, result.function.virtual_address)
        && super::symbols::validate(
            result,
            program,
            knowledge,
            result.function.virtual_address,
            name,
        )
        .is_ok()
    {
        let _ = rename_declaration(result, name);
    }
}

// Returns the warning that `apply` adds when the saved function name cannot be applied.
fn name_warning(error: &str) -> String {
    tr!("decompile-saved-function-name-not-applied", error = error)
}

/// Returns `true` if `warning` is the warning that [`apply`] adds when the saved function name
/// cannot be applied.
pub(super) fn is_name_warning(warning: &str) -> bool {
    super::is_message(warning, &name_warning(super::ARGUMENT))
}

/// Returns the range of the function name in its own definition.
///
/// The range is the token that the engine marks as the function declaration. In C, that token must
/// be the engine name. Other languages print the function under their own spelling, so the printed
/// name can differ from the engine name. Rust, for example, prints `read_line.part.0` as
/// `read_line_part_0`.
///
/// # Errors
///
/// Returns an error in these cases:
///
/// - The engine did not mark a single function name.
/// - The output is C, and the printed name differs from the engine identity.
pub fn declaration_name(result: &DecompilerOutput) -> Result<Range<usize>, &'static str> {
    if let Some(range) = &result.identifiers.declaration {
        return Ok(range.clone());
    }
    let mut names = result.tokens.iter().filter(|token| {
        token.kind == TokenKind::Function && token.declaration == Some(Declaration::Function)
    });
    let (Some(name), None) = (names.next(), names.next()) else {
        return Err("The engine marked no single function name");
    };
    if result.language == "c" && result.code[name.range.clone()] != result.name {
        return Err("Printed function name differs from engine identity");
    }
    Ok(name.range.clone())
}

pub(super) fn matches_declaration_name(result: &DecompilerOutput, name: &str) -> bool {
    result.name == name
        || declaration_name(result)
            .ok()
            .is_some_and(|range| result.code.get(range) == Some(name))
}

/// Checks that `name` is a valid function label.
///
/// Project labels are presentation text, so they are not checked against the identifier rules of
/// the source language.
///
/// # Errors
///
/// Returns an error in these cases:
///
/// - The label is empty, has surrounding whitespace, or contains a control character.
/// - The label has more than 128 characters.
pub(crate) fn validate_label(name: &str) -> Result<(), String> {
    if name.is_empty() || name.trim() != name || name.chars().any(char::is_control) {
        return Err(tr!("decompile-function-name-invalid"));
    }
    if name.chars().count() > 128 {
        return Err(tr!("name-too-long"));
    }
    Ok(())
}

/// Checks that `name` is a valid local-variable name.
///
/// # Errors
///
/// Returns an error in these cases:
///
/// - The name is empty, or contains whitespace or a control character.
/// - The name has more than 128 characters.
pub(crate) fn validate_local_label(name: &str) -> Result<(), String> {
    if name.is_empty() || name.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(tr!("decompile-local-name-invalid"));
    }
    if name.chars().count() > 128 {
        return Err(tr!("name-too-long"));
    }
    Ok(())
}

/// Renames the function declaration in `result` to `name`.
///
/// The rest of the code and its line mappings stay in place. Comments after the name move with it,
/// and a comment that overlaps the name makes the rename fail. On error, `result` is unchanged.
///
/// # Errors
///
/// Returns an error in these cases:
///
/// - `name` is not a valid function label.
/// - The declaration name cannot be found.
/// - A comment overlaps the name.
pub(super) fn rename_declaration(result: &mut DecompilerOutput, name: &str) -> Result<(), String> {
    validate_label(name)?;
    let range = declaration_name(result)?;
    let mut renamed = result.clone();
    renamed.identifiers.declaration = Some(range.clone());
    renamed.identifiers.locals = super::fields::local_fields(result).ok();
    renamed.identifiers.replace(range.clone(), name.len());
    renamed.shift_tokens(range.clone(), name.len());
    renamed.code.replace_range(range.clone(), name);
    renamed.name = name.into();

    // Checks that the renamed output still resolves its declaration before `result` changes.
    declaration_name(&renamed)?;

    for comment in &mut renamed.comments {
        if comment.range.start >= range.end {
            comment.range = comment.range.start - range.len() + name.len()
                ..comment.range.end - range.len() + name.len();
        } else if comment.range.end > range.start {
            return Err("Comment overlaps the function declaration name".into());
        }
    }
    *result = renamed;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kirin_core::decompiler::{CommentSpan, LineMapping};

    #[test]
    fn invalid_identifier_messages_match_for_labels_and_drafts() {
        for name in ["", "two words", "bad\nname", "bad\0name"] {
            assert_eq!(
                validate_local_label(name),
                Err(tr!("decompile-local-name-invalid"))
            );
        }
        assert_eq!(
            validate_local_label(&"a".repeat(129)),
            Err(tr!("name-too-long"))
        );
        assert!(validate_local_label("valid_name2").is_ok());
    }

    fn fixture() -> DecompilerOutput {
        let code =
            "/* helper */\nint *helper(int value) {\n  /* α note */\n  return helper(value);\n}";
        let start = code.find("α note").unwrap();
        crate::decompile::fixtures::c_tokens(DecompilerOutput {
            tokens: Vec::new(),
            rejected: Vec::new(),
            types: Vec::new(),
            body: Vec::new(),
            identifiers: Default::default(),
            function: kirin_core::program::sample().location(0x1000),
            revision: 0,
            name: "helper".into(),
            language: "c".into(),
            code: code.into(),
            mappings: vec![LineMapping {
                line: 4,
                addresses: vec![0x1000],
            }],
            comments: vec![CommentSpan {
                address: 0x1000,
                kind: Default::default(),
                range: start..start + "α note".len(),
            }],
            variables: vec![],
            warnings: vec![],
        })
    }

    #[test]
    fn declaration_label_preserves_engine_text_elsewhere_and_comment_anchors() {
        let mut result = fixture();
        let mapping = result.mappings.clone();
        rename_declaration(&mut result, "compute_value").unwrap();
        assert!(result.code.contains("int *compute_value(int value)"));
        assert!(result.code.contains("/* helper */"));
        assert!(result.code.contains("return helper(value)"));
        assert_eq!(&result.code[result.comments[0].range.clone()], "α note");
        assert_eq!(
            serde_json::to_value(&result.mappings).unwrap(),
            serde_json::to_value(mapping).unwrap()
        );
        rename_declaration(&mut result, "f").unwrap();
        assert_eq!(&result.code[result.comments[0].range.clone()], "α note");
    }

    #[test]
    fn labels_preserve_the_resolved_declaration_across_non_c_spellings() {
        let mut result = fixture();

        for name in [
            "read_line.part.0",
            "module::read",
            "pkg.Read",
            "λ_read",
            "int",
            "operator new",
        ] {
            rename_declaration(&mut result, name).unwrap();
            let range = declaration_name(&result).unwrap();
            assert_eq!(&result.code[range], name);
            assert_eq!(&result.code[result.comments[0].range.clone()], "α note");
        }
    }

    #[test]
    fn invalid_or_unresolved_labels_never_mutate_output() {
        for name in ["x\n", "", " x", "x\0"] {
            let mut result = fixture();
            let original = result.clone();
            assert!(rename_declaration(&mut result, name).is_err(), "{name}");
            assert_eq!(
                serde_json::to_value(result).unwrap(),
                serde_json::to_value(original).unwrap()
            );
        }
        let mut result = fixture();
        result.name = "another".into();
        assert!(declaration_name(&result).is_err());
        result.name = "helper".into();
        result.tokens.clear();
        assert!(declaration_name(&result).is_err());
    }
}
