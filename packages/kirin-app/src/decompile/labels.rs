//! Applies user-defined project labels as display overrides in decompiler output.

use crate::knowledge::{Knowledge, Property};
use kirin_core::{
    decompiler::{Declaration, DecompilerOutput, TokenKind},
    program::Program,
};
use std::ops::Range;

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
        result.warnings.push(format!(
            "Saved function label was not applied to the declaration: {error}"
        ));
    }

    // Without a saved label, a name analysis has (an object's code label)
    // replaces the engine's placeholder quietly.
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

/// Returns the range of the function name in its own definition.
///
/// The range is the token that the engine marks as the function declaration. In C it
/// must also spell the engine name, while Rust and Go print a linker name in their own
/// spelling (`read_line_part_0`).
///
/// # Errors
///
/// Returns an error if the engine marked no single name, or the C name differs from the
/// engine identity.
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

/// Checks a project label for display.
///
/// Project labels are presentation text. Source-language keyword and identifier rules
/// apply only to engine local-name directives, not to these address-backed labels.
pub(crate) fn validate_label(name: &str) -> Result<(), &'static str> {
    if name.is_empty() || name.trim() != name || name.chars().any(char::is_control) {
        return Err("Enter a nonempty label without control characters");
    }
    if name.chars().count() > 128 {
        return Err("Names must be at most 128 characters");
    }
    Ok(())
}

pub(crate) fn validate_local_label(name: &str) -> Result<(), &'static str> {
    if name.is_empty() || name.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("Enter a valid identifier");
    }
    if name.chars().count() > 128 {
        return Err("Names must be at most 128 characters");
    }
    Ok(())
}

pub(super) fn rename_declaration(
    result: &mut DecompilerOutput,
    name: &str,
) -> Result<(), &'static str> {
    validate_label(name)?;
    let range = declaration_name(result)?;
    let mut renamed = result.clone();
    renamed.identifiers.declaration = Some(range.clone());
    renamed.identifiers.locals = super::fields::local_fields(result).ok();
    renamed.identifiers.replace(range.clone(), name.len());
    renamed.shift_tokens(range.clone(), name.len());
    renamed.code.replace_range(range.clone(), name);
    renamed.name = name.into();

    // Keep the renamed output structurally valid before publishing it.
    declaration_name(&renamed)?;

    for comment in &mut renamed.comments {
        if comment.range.start >= range.end {
            comment.range = comment.range.start - range.len() + name.len()
                ..comment.range.end - range.len() + name.len();
        } else if comment.range.end > range.start {
            return Err("Comment overlaps the function declaration name");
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
            assert_eq!(validate_local_label(name), Err("Enter a valid identifier"));
        }
        assert_eq!(
            validate_local_label(&"a".repeat(129)),
            Err("Names must be at most 128 characters")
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
