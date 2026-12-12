//! External symbols in decompiled code.
//!
//! Kirin resolves the editable external symbols in decompiled code to their native addresses.

use crate::knowledge::{Knowledge, Property};
use kirin_core::{decompiler::DecompilerOutput, program::Program};
use std::ops::Range;

/// External symbol in decompiled text, with the native address that it stands for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    /// Byte range of the symbol in the text.
    pub range: Range<usize>,

    /// Native address that the symbol stands for.
    pub address: u64,
}

/// Returns the references in `result` whose targets are native addresses.
pub fn fields(result: &DecompilerOutput, program: &Program) -> Vec<Field> {
    super::references::resolve(result, program)
        .into_iter()
        .filter_map(|reference| match reference.target {
            super::references::Target::Address(address) => Some(Field {
                range: reference.range,
                address,
            }),
            _ => None,
        })
        .collect()
}

/// Returns an error if the local `name` clashes with this function, or with a function or global
/// that `result` references.
pub(super) fn validate_local_reference_collisions(
    result: &DecompilerOutput,
    program: &Program,
    knowledge: &Knowledge,
    name: &str,
) -> Result<(), &'static str> {
    if super::labels::matches_declaration_name(result, name)
        || crate::symbols::user_name(program, Some(knowledge), result.function.virtual_address)
            == Some(name)
    {
        return Err("That name is already used by this function");
    }
    if fields(result, program).iter().any(|field| {
        &result.code[field.range.clone()] == name
            || crate::symbols::user_name(program, Some(knowledge), field.address) == Some(name)
    }) {
        return Err("That name is already used by a referenced function or global");
    }
    Ok(())
}

/// Returns an error if `name` cannot be used as the label of the reference at `address` in
/// `result`.
///
/// The function's own address stands for its declaration.
pub(super) fn validate(
    result: &DecompilerOutput,
    program: &Program,
    knowledge: &Knowledge,
    address: u64,
    name: &str,
) -> Result<(), &'static str> {
    let bindings = super::fields::bindings(result);
    let fields = fields(result, program);
    validate_fields(
        result, program, knowledge, address, name, &fields, &bindings,
    )
}

fn validate_fields(
    result: &DecompilerOutput,
    program: &Program,
    knowledge: &Knowledge,
    address: u64,
    name: &str,
    fields: &[Field],
    bindings: &std::collections::BTreeSet<String>,
) -> Result<(), &'static str> {
    super::labels::validate_label(name)?;
    if bindings.contains(name) {
        return Err("That name is already used by a local in this function");
    }
    if address != result.function.virtual_address
        && super::labels::matches_declaration_name(result, name)
    {
        return Err("That name is already used by this function");
    }
    let declaration = address == result.function.virtual_address
        && super::labels::declaration_name(result).is_ok();
    if !declaration && !fields.iter().any(|field| field.address == address) {
        return Err("This reference could not be resolved in the current function");
    }
    if fields.iter().any(|field| {
        field.address != address
            && (&result.code[field.range.clone()] == name
                || crate::symbols::user_name(program, Some(knowledge), field.address) == Some(name))
    }) {
        return Err("That name already identifies another reference in this function");
    }
    Ok(())
}

/// Replaces the referenced symbols in `result` with their names.
///
/// A name from `proposed` or from the user's knowledge is applied unless it collides. A collision
/// with a saved name adds a warning to `result`. A name that analysis derived is applied only when
/// it does not collide. Otherwise the engine's spelling is kept.
pub(super) fn apply(
    result: &mut DecompilerOutput,
    program: &Program,
    knowledge: &Knowledge,
    proposed: Option<(u64, &str)>,
) {
    // References are resolved against the engine text before a label changes the source spelling.
    if result.identifiers.references.is_none() {
        result.identifiers.references = Some(super::references::resolve(result, program));
    }
    if result.identifiers.locals.is_none() {
        result.identifiers.locals = super::fields::local_fields(result).ok();
    }
    if result.identifiers.declaration.is_none() {
        result.identifiers.declaration = super::labels::declaration_name(result).ok();
    }
    let fields = fields(result, program);
    let bindings = super::fields::bindings(result);
    let mut replacements = Vec::new();

    for field in &fields {
        let saved = proposed
            .filter(|(address, _)| *address == field.address)
            .map(|(_, name)| name)
            .or_else(|| knowledge.value(&program.location(field.address), Property::Name));
        let Some(name) = saved.or_else(|| derived_label(result, program, field)) else {
            continue;
        };
        if result.code[field.range.clone()] == *name {
            continue;
        }
        if let Err(error) = validate_fields(
            result,
            program,
            knowledge,
            field.address,
            name,
            &fields,
            &bindings,
        ) {
            // A name that analysis derived is only a better spelling. When it collides, the
            // engine's spelling is kept without a warning.
            if saved.is_none() {
                continue;
            }
            let warning = format!(
                "Saved symbol label at 0x{:x} was not applied: {error}",
                field.address
            );
            if !result.warnings.contains(&warning) {
                result.warnings.push(warning);
            }
            continue;
        }
        replacements.push((field.range.clone(), field.address, name.to_owned()));
    }
    replacements.sort_by_key(|(range, _, _)| range.start);

    for (range, address, name) in replacements.into_iter().rev() {
        if result
            .comments
            .iter()
            .any(|comment| comment.range.start < range.end && range.start < comment.range.end)
        {
            continue;
        }
        // A generated name such as `dat_2000` spells its address. After the rename, that address is
        // still the global of the token.
        for token in &mut result.tokens {
            if token.range == range && token.callee.is_none() {
                token.global.get_or_insert(address);
            }
        }
        result.identifiers.replace(range.clone(), name.len());
        result.shift_tokens(range.clone(), name.len());
        result.code.replace_range(range.clone(), &name);

        for comment in &mut result.comments {
            if comment.range.start >= range.end {
                comment.range = comment.range.start - range.len() + name.len()
                    ..comment.range.end - range.len() + name.len();
            }
        }
    }
}

// Returns Kirin's label for a function or data that the engine printed under a placeholder
// (`dat_7ee0`, `sub_402000`) when analysis gave it a real name.
//
// The names match the listing:
//
// - A call through the slot of an import reads as a call to the import (`write()`).
// - Any other use of a slot reads as the slot (`__imp_write`).
// - Any other address reads as the name that analysis gave it.
// - Kirin's own placeholders (`sub_…`, `dat_…`, `str_…`) are not names.
//
// Inside the stub of an import, a call to the import reads as the slot (`__imp_write`). If it were
// written as the name of the import, the stub would appear to call itself (`__cxa_throw` calling
// `__cxa_throw`).
fn derived_label<'a>(
    result: &DecompilerOutput,
    program: &'a Program,
    field: &Field,
) -> Option<&'a str> {
    let import = program
        .linkage
        .imports
        .iter()
        .find(|import| import.slot == Some(field.address));

    let Some(import) = import else {
        return placeholder(&result.code[field.range.clone()])
            .then(|| analysis_name(program, field.address))
            .flatten();
    };
    let call = result
        .tokens
        .iter()
        .any(|token| token.range == field.range && token.callee == Some(field.address));
    let stub = [import.name.as_str(), import.display()].contains(&result.name.as_str());

    if call && !stub {
        Some(import.display())
    } else {
        analysis_name(program, field.address)
    }
}

/// Returns the name that analysis gave `address`, unless it is a placeholder.
pub(super) fn analysis_name(program: &Program, address: u64) -> Option<&str> {
    crate::symbols::name(program, None, address)
        .filter(|label| !label.is_empty() && !placeholder(label))
}

/// Returns `true` if `name` is a generated name. A generated name is a placeholder prefix followed
/// by an address in hexadecimal.
pub(super) fn placeholder(name: &str) -> bool {
    ["dat_", "s_", "str_", "sub_", "fun_", "FUN_", "DAT_"]
        .iter()
        .any(|prefix| {
            name.strip_prefix(prefix)
                .is_some_and(|hex| !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit()))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kirin_core::{
        decompiler::{CommentKind, CommentSpan, LineMapping},
        program::{MemoryReference, ReferenceKind},
    };

    #[test]
    fn calls_through_an_import_slot_read_as_the_import_except_in_its_stub() {
        // A Mach-O stub jumps through its slot. The slot is named after the import, so a call to
        // the import inside the stub would appear to call itself.
        use kirin_core::{
            decompiler::{Token, TokenKind},
            linkage::{Import, SymbolKind},
        };

        let mut program = kirin_core::program::sample();
        program.linkage.imports.push(Import {
            name: "_write".into(),
            library: None,
            kind: SymbolKind::Function,
            slot: Some(0x2000),
            stub: Some(0x1040),
            demangled: Some("write".into()),
            address: None,
        });

        std::sync::Arc::make_mut(&mut program.data).retain(|data| data.address != 0x2000);
        std::sync::Arc::make_mut(&mut program.data).push(kirin_core::program::DefinedData {
            address: 0x2000,
            bytes: vec![0; 8],
            label: "__imp_write".into(),
            display: String::new(),
            kind: Default::default(),
        });

        std::sync::Arc::make_mut(&mut program.data).sort_by_key(|data| data.address);
        let path = std::env::temp_dir().join(format!(
            "kirin-symbol-slot-{}.kirin",
            crate::scratch::unique()
        ));
        let knowledge = Knowledge::load_at(&program, None, path.clone()).unwrap();
        let code = "long write(void) {\nreturn write();\n}";
        let call = code.rfind("write").unwrap();
        let mut result = DecompilerOutput {
            tokens: vec![Token {
                range: call..call + 5,
                kind: TokenKind::Function,
                address: None,
                callee: Some(0x2000),
                variable: None,
                declaration: None,
                ty: None,
                field: None,
                global: None,
                split: None,
                union_edge: None,
                constant: None,
                call: None,
            }],
            rejected: Vec::new(),
            types: Vec::new(),
            body: Vec::new(),
            identifiers: Default::default(),
            function: program.location(0x1040),
            revision: program.revision,
            name: "write".into(),
            language: "c".into(),
            code: code.into(),
            variables: vec![],
            mappings: vec![],
            warnings: vec![],
            comments: vec![],
        };
        let mut caller = result.clone();
        apply(&mut result, &program, &knowledge, None);
        assert_eq!(result.code, "long write(void) {\nreturn __imp_write();\n}");

        caller.name = "main".into();
        caller.code = caller.code.replacen("long write", "long main", 1);
        caller.function = program.location(0x1000);
        let call = caller.code.rfind("write").unwrap();
        caller.tokens[0].range = call..call + 5;
        caller.tokens[0].callee = Some(0x2000);
        let mut renamed = caller.clone();
        renamed.code.replace_range(call..call + 5, "__imp_write");
        renamed.tokens[0].range = call..call + "__imp_write".len();
        for mut caller in [caller, renamed] {
            apply(&mut caller, &program, &knowledge, None);
            assert_eq!(caller.code, "long main(void) {\nreturn write();\n}");
        }
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn call_and_global_labels_keep_native_identity_and_comment_offsets() {
        let mut program = kirin_core::program::sample();
        let instruction = program
            .instructions
            .iter_mut()
            .find(|instruction| instruction.address == 0x1009)
            .unwrap();
        instruction.memory_references.push(MemoryReference {
            address: 0x2000,
            kind: ReferenceKind::Read,
            size: 0,
        });

        let path = std::env::temp_dir().join(format!(
            "kirin-symbol-fields-{}.kirin",
            crate::scratch::unique()
        ));
        let knowledge = Knowledge::load_at(&program, None, path.clone()).unwrap();
        let code = "long main(long count) {\nreturn helper() + dat_2000; /* note */\n}";
        let start = code.find("note").unwrap();
        let mut helper = super::super::fixtures::word_tokens(
            code,
            "helper",
            kirin_core::decompiler::TokenKind::Function,
        );
        helper[0].callee = Some(0x1040);
        let mut count = super::super::fixtures::word_tokens(
            code,
            "count",
            kirin_core::decompiler::TokenKind::Variable,
        );
        count[0].declaration = Some(kirin_core::decompiler::Declaration::Param);
        let mut main = super::super::fixtures::word_tokens(
            code,
            "main",
            kirin_core::decompiler::TokenKind::Function,
        );
        main[0].declaration = Some(kirin_core::decompiler::Declaration::Function);
        let mut tokens = [
            main,
            count,
            helper,
            super::super::fixtures::word_tokens(
                code,
                "dat_2000",
                kirin_core::decompiler::TokenKind::Variable,
            ),
        ]
        .concat();
        tokens.sort_by_key(|token| token.range.start);
        let baseline = DecompilerOutput {
            tokens,
            rejected: Vec::new(),
            types: Vec::new(),
            body: Vec::new(),
            identifiers: Default::default(),
            function: program.location(0x1000),
            revision: program.revision,
            name: "main".into(),
            language: "c".into(),
            code: code.into(),
            variables: vec![],
            mappings: vec![LineMapping {
                line: 2,
                addresses: vec![0x1009],
            }],
            warnings: vec![],
            comments: vec![CommentSpan {
                address: 0x1009,
                range: start..start + 4,
                kind: CommentKind::Statement,
            }],
        };

        assert_eq!(
            fields(&baseline, &program)
                .iter()
                .map(|field| field.address)
                .collect::<Vec<_>>(),
            [0x1040, 0x2000]
        );
        assert!(validate(&baseline, &program, &knowledge, 0x1040, "count").is_err());
        assert!(validate(&baseline, &program, &knowledge, 0x1000, "count").is_err());
        assert!(validate(&baseline, &program, &knowledge, 0x1000, "helper").is_err());
        assert!(validate(&baseline, &program, &knowledge, 0x1000, "entry_point").is_ok());
        assert!(validate(&baseline, &program, &knowledge, 0x1040, "main").is_err());
        assert!(validate(&baseline, &program, &knowledge, 0x1040, "dat_2000").is_err());
        assert!(validate(&baseline, &program, &knowledge, 0x1040, "two\nwords").is_err());
        assert!(validate(&baseline, &program, &knowledge, 0x1050, "missing").is_err());
        assert!(
            validate_local_reference_collisions(&baseline, &program, &knowledge, "helper").is_err()
        );
        assert!(
            validate_local_reference_collisions(&baseline, &program, &knowledge, "dat_2000")
                .is_err()
        );
        assert!(
            validate_local_reference_collisions(&baseline, &program, &knowledge, "main").is_err()
        );
        assert!(
            validate_local_reference_collisions(&baseline, &program, &knowledge, "new_local")
                .is_ok()
        );

        let knowledge = knowledge
            .edit(
                0,
                &program,
                program.location(0x1040),
                Property::Name,
                "calculate".into(),
            )
            .unwrap()
            .edit(
                1,
                &program,
                program.location(0x2000),
                Property::Name,
                "message".into(),
            )
            .unwrap();
        let mut result = baseline.clone();
        apply(&mut result, &program, &knowledge, None);
        assert!(result.code.contains("calculate() + message"));

        // Without a saved name, a real label that analysis gave the data replaces the engine's
        // placeholder. Kirin's own placeholders do not replace it.
        let mut named = program.clone();
        let data = |label: &str| kirin_core::program::DefinedData {
            address: 0x2000,
            bytes: vec![0; 8],
            label: label.into(),
            display: String::new(),
            kind: Default::default(),
        };
        std::sync::Arc::make_mut(&mut named.data).retain(|data| data.address != 0x2000);
        std::sync::Arc::make_mut(&mut named.data).push(data("__imp_write"));
        std::sync::Arc::make_mut(&mut named.data).sort_by_key(|data| data.address);
        let plain = Knowledge::load_at(&named, None, path.with_extension("plain")).unwrap();
        let mut derived = baseline.clone();
        apply(&mut derived, &named, &plain, None);
        assert!(
            derived.code.contains("helper() + __imp_write"),
            "{}",
            derived.code
        );

        let index = named.data.iter().position(|d| d.address == 0x2000).unwrap();
        std::sync::Arc::make_mut(&mut named.data)[index] = data("dat_2000");
        let mut kept = baseline.clone();
        std::sync::Arc::make_mut(&mut named.data)[index].label = "str_2000".into();
        apply(&mut kept, &named, &plain, None);
        assert!(kept.code.contains("helper() + dat_2000"));
        assert_eq!(&result.code[result.comments[0].range.clone()], "note");
        assert_eq!(
            result
                .mappings
                .iter()
                .map(|mapping| (mapping.line, &mapping.addresses))
                .collect::<Vec<_>>(),
            baseline
                .mappings
                .iter()
                .map(|mapping| (mapping.line, &mapping.addresses))
                .collect::<Vec<_>>()
        );
        assert_eq!(fields(&result, &program).len(), 2);

        // Names are resolved by their tokens even when the result has no line mappings.
        result.mappings.clear();
        result.identifiers.references = None;
        assert_eq!(
            fields(&result, &program)
                .iter()
                .map(|field| field.address)
                .collect::<Vec<_>>(),
            [0x1040, 0x2000]
        );

        apply(
            &mut result,
            &program,
            &knowledge,
            Some((0x2000, "greeting_text")),
        );

        assert!(result.code.contains("calculate() + greeting_text"));
        assert_eq!(&result.code[result.comments[0].range.clone()], "note");
        let conflicting = knowledge
            .edit(
                knowledge.revision(),
                &program,
                program.location(0x1000),
                Property::Name,
                "count".into(),
            )
            .unwrap();
        let mut result = baseline.clone();
        super::super::labels::apply(&mut result, &program, &conflicting);
        assert_eq!(result.name, "main");
        assert!(
            result
                .warnings
                .iter()
                .any(|warning| warning.contains("already used by a local"))
        );

        let mut retained = baseline.clone();

        for name in [
            "read_line.part.0",
            "pkg::読み込み",
            "operator new",
            "helper.cold",
        ] {
            apply(&mut retained, &program, &knowledge, Some((0x1040, name)));
            let field = fields(&retained, &program)
                .into_iter()
                .find(|field| field.address == 0x1040)
                .unwrap();
            assert_eq!(&retained.code[field.range], name);
            assert!(validate(&retained, &program, &knowledge, 0x1040, "count").is_err());
            assert_eq!(
                &retained.code[retained.comments.last().unwrap().range.clone()],
                "note"
            );
            super::super::comments::prepend_function(&mut retained, "Header\nSecond line");
            assert!(fields(&retained, &program).iter().any(
                |field| field.address == 0x1040 && &retained.code[field.range.clone()] == name
            ));
        }

        std::fs::remove_file(path).unwrap();
    }
}
