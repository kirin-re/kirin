//! Answers to calls of the `decompiler` interface.

use crate::{
    decompile::{Decompilation as AppDecompilation, DecompileRequest},
    extensions::Session,
};
use kirin_core::decompiler::{
    Declaration as CoreDeclaration, DecompilerOutput, OutputLanguage as CoreOutputLanguage,
    TokenKind as CoreTokenKind, Variable as CoreVariable,
};
use kirin_extension_protocol::{
    CallError, Permission,
    decompiler::{
        Call, CallSite, ConstantValue, DeclarationKind, Decompilation, DecompileError,
        DecompileOptions, LineMapping, OutputLanguage, RecoveredType, Return, Token, TokenKind,
        Variable,
    },
};

/// Maximum distinct uncached decompilations permitted in a single extension run.
pub const MAX_DECOMPILES_PER_RUN: usize = 128;

fn lang_to_core(l: OutputLanguage) -> CoreOutputLanguage {
    match l {
        OutputLanguage::C => CoreOutputLanguage::C,
        OutputLanguage::Rust => CoreOutputLanguage::Rust,
        OutputLanguage::Go => CoreOutputLanguage::Go,
    }
}

fn lang_from_core(l: CoreOutputLanguage) -> OutputLanguage {
    match l {
        CoreOutputLanguage::C => OutputLanguage::C,
        CoreOutputLanguage::Rust => OutputLanguage::Rust,
        CoreOutputLanguage::Go => OutputLanguage::Go,
    }
}

fn lang_from_id(id: &str) -> OutputLanguage {
    CoreOutputLanguage::parse(id)
        .map(lang_from_core)
        .unwrap_or(OutputLanguage::C)
}

fn lang_cache_key(language: Option<CoreOutputLanguage>) -> u8 {
    match language {
        None => 0,
        Some(CoreOutputLanguage::C) => 1,
        Some(CoreOutputLanguage::Rust) => 2,
        Some(CoreOutputLanguage::Go) => 3,
    }
}

fn token_kind_from_core(k: CoreTokenKind) -> TokenKind {
    match k {
        CoreTokenKind::Syntax => TokenKind::Syntax,
        CoreTokenKind::Variable => TokenKind::Variable,
        CoreTokenKind::Op => TokenKind::Op,
        CoreTokenKind::Function => TokenKind::Function,
        CoreTokenKind::Type => TokenKind::TypeName,
        CoreTokenKind::Field => TokenKind::Field,
        CoreTokenKind::Comment => TokenKind::Comment,
        CoreTokenKind::Label => TokenKind::Label,
        CoreTokenKind::Value => TokenKind::Value,
    }
}

fn decl_kind_from_core(d: CoreDeclaration) -> DeclarationKind {
    match d {
        CoreDeclaration::Local => DeclarationKind::Local,
        CoreDeclaration::Param => DeclarationKind::Param,
        CoreDeclaration::Return => DeclarationKind::ReturnValue,
        CoreDeclaration::Function => DeclarationKind::Function,
    }
}

fn var_evidence(v: &CoreVariable) -> (&str, Option<u64>, Option<i64>, u64) {
    (v.kind.as_str(), v.arg_index, v.stack_offset, v.size)
}

fn resolve_selector(baseline: &DecompilerOutput, display_var: &CoreVariable) -> String {
    let ev = var_evidence(display_var);
    let mut matches = baseline.variables.iter().filter(|b| var_evidence(b) == ev);
    if let Some(first) = matches.next()
        && matches.next().is_none()
    {
        return first.name.clone();
    }
    if baseline
        .variables
        .iter()
        .any(|b| b.name == display_var.name)
    {
        return display_var.name.clone();
    }
    display_var.name.clone()
}

fn to_proto_decompilation(decomp: &AppDecompilation, include_tokens: bool) -> Decompilation {
    let display = &decomp.display;
    let baseline = &decomp.baseline;
    Decompilation {
        entry: display.function.virtual_address,
        name: display.name.clone(),
        language: lang_from_id(&display.language),
        code: display.code.clone(),
        body: display.body.clone(),
        line_mappings: display
            .mappings
            .iter()
            .map(|m| LineMapping {
                line: m.line as u32,
                addresses: m.addresses.clone(),
            })
            .collect(),
        variables: display
            .variables
            .iter()
            .map(|v| Variable {
                selector: resolve_selector(baseline, v),
                name: v.name.clone(),
                kind: v.kind.clone(),
                arg_index: v.arg_index,
                stack_offset: v.stack_offset,
                size: v.size,
                line_numbers: v.line_numbers.iter().map(|&n| n as u32).collect(),
                addresses: v.addresses.clone(),
                type_name: v.ty.clone(),
            })
            .collect(),
        tokens: if include_tokens {
            display
                .tokens
                .iter()
                .map(|t| Token {
                    start: t.range.start as u32,
                    end: t.range.end as u32,
                    kind: token_kind_from_core(t.kind),
                    address: t.address,
                    callee: t.callee,
                    variable: t.variable.map(|i| i as u32),
                    declaration: t.declaration.map(decl_kind_from_core),
                    type_name: t.ty.clone(),
                    field: t.field,
                    global: t.global,
                    constant: t.constant.map(|c| ConstantValue {
                        address: c.address,
                        value: c.value,
                        size: c.size,
                    }),
                    call: t.call.as_ref().map(|c| CallSite {
                        address: c.address,
                        prototype: c.prototype.clone(),
                    }),
                })
                .collect()
        } else {
            Vec::new()
        },
        recovered_types: display
            .types
            .iter()
            .map(|rt| RecoveredType {
                name: rt.name.clone(),
                definition: rt.definition.clone(),
                size: rt.size,
            })
            .collect(),
        warnings: display.warnings.clone(),
    }
}

impl Session<'_> {
    fn get_or_decompile(
        &mut self,
        entry: u64,
        language: Option<CoreOutputLanguage>,
    ) -> Result<&AppDecompilation, DecompileError> {
        if self.program.functions.starting_at(entry).is_none() {
            return Err(DecompileError::NotAFunction);
        }
        let key = (entry, lang_cache_key(language));
        if !self.decompile_cache.contains_key(&key) {
            if self.decompile_count >= MAX_DECOMPILES_PER_RUN {
                return Err(DecompileError::Failed(format!(
                    "exceeded per-run decompilation limit ({MAX_DECOMPILES_PER_RUN})"
                )));
            }
            let result = self.run_decompile(entry, language)?;
            self.decompile_count += 1;
            self.decompile_cache.insert(key, result);
        }
        Ok(self.decompile_cache.get(&key).expect("just inserted"))
    }

    fn run_decompile(
        &self,
        entry: u64,
        language: Option<CoreOutputLanguage>,
    ) -> Result<AppDecompilation, DecompileError> {
        #[cfg(test)]
        if let Some(provider) = &self.test_decompiler {
            return provider(entry, language).map_err(DecompileError::Failed);
        }
        let Some(source) = self.source else {
            return Err(DecompileError::Unavailable(
                "binary source file is not available for decompilation".into(),
            ));
        };
        let request =
            DecompileRequest::with_cancellation(self.cancel.clone()).in_language(language);
        request
            .run_with_knowledge(source, self.program, entry, Some(self.knowledge))
            .map_err(DecompileError::Failed)
    }

    fn baseline_variable(
        &mut self,
        entry: u64,
        selector: &str,
    ) -> Result<(DecompilerOutput, CoreVariable), CallError> {
        let decomp = self
            .get_or_decompile(entry, None)
            .map_err(|err| match err {
                DecompileError::NotAFunction => {
                    CallError::Invalid(format!("no function starts at 0x{entry:x}"))
                }
                DecompileError::Unavailable(msg) | DecompileError::Failed(msg) => {
                    CallError::Invalid(msg)
                }
            })?;
        let variable = decomp
            .baseline
            .variables
            .iter()
            .find(|v| v.name == selector)
            .cloned()
            .ok_or_else(|| {
                CallError::Invalid(format!(
                    "no local variable with selector '{selector}' in function 0x{entry:x}"
                ))
            })?;
        Ok((decomp.baseline.clone(), variable))
    }

    pub(crate) fn answer_decompiler(&mut self, call: Call) -> Return {
        match call {
            Call::Decompile {
                entry,
                options:
                    DecompileOptions {
                        language,
                        include_tokens,
                    },
            } => {
                let lang = language.map(lang_to_core);
                let result = self
                    .get_or_decompile(entry, lang)
                    .map(|decomp| to_proto_decompilation(decomp, include_tokens));
                Return::Decompiled(result)
            }
            Call::Language(entry) => {
                let loc = self.program.location(entry);
                let lang = self
                    .knowledge
                    .decompiler_language_with_batch(&loc, &self.batch)
                    .map(lang_from_core);
                Return::Language(lang)
            }
            Call::RenameLocal {
                entry,
                selector,
                name,
            } => {
                if !self.has_permission(Permission::EditProject) {
                    return Return::Edited(Err(CallError::Denied(Permission::EditProject)));
                }
                let (baseline, variable) = match self.baseline_variable(entry, &selector) {
                    Ok(pair) => pair,
                    Err(err) => return Return::Edited(Err(err)),
                };
                let result = self
                    .knowledge
                    .batch_local_name(
                        &mut self.batch,
                        self.program,
                        &baseline,
                        &variable,
                        &selector,
                        &name,
                    )
                    .map_err(CallError::Invalid);
                Return::Edited(result)
            }
            Call::SetLocalType {
                entry,
                selector,
                c_type,
            } => {
                if !self.has_permission(Permission::EditProject) {
                    return Return::Edited(Err(CallError::Denied(Permission::EditProject)));
                }
                let (baseline, variable) = match self.baseline_variable(entry, &selector) {
                    Ok(pair) => pair,
                    Err(err) => return Return::Edited(Err(err)),
                };
                let parsed = match c_type {
                    Some(text) => {
                        let table = self.knowledge.types_with_batch(self.program, &self.batch);
                        match crate::types::c::parse_type(&text, &table, self.program.layout) {
                            Ok(ty) => Some(ty),
                            Err(err) => return Return::Edited(Err(CallError::Invalid(err))),
                        }
                    }
                    None => None,
                };
                let result = self
                    .knowledge
                    .batch_local_type(
                        &mut self.batch,
                        self.program,
                        &baseline,
                        &variable,
                        &selector,
                        parsed.as_ref(),
                    )
                    .map_err(CallError::Invalid);
                Return::Edited(result)
            }
            Call::SetLocalComment {
                entry,
                selector,
                comment,
            } => {
                if !self.has_permission(Permission::EditProject) {
                    return Return::Edited(Err(CallError::Denied(Permission::EditProject)));
                }
                let (baseline, variable) = match self.baseline_variable(entry, &selector) {
                    Ok(pair) => pair,
                    Err(err) => return Return::Edited(Err(err)),
                };
                let result = self
                    .knowledge
                    .batch_local_comment(
                        &mut self.batch,
                        self.program,
                        &baseline,
                        &variable,
                        &selector,
                        &comment,
                    )
                    .map_err(CallError::Invalid);
                Return::Edited(result)
            }
            Call::SetCallSignature {
                entry,
                call_address,
                prototype,
            } => {
                if !self.has_permission(Permission::EditProject) {
                    return Return::Edited(Err(CallError::Denied(Permission::EditProject)));
                }
                let parsed = match prototype {
                    Some(text) => {
                        let table = self.knowledge.types_with_batch(self.program, &self.batch);
                        match crate::types::c::parse_prototype(
                            &text,
                            "call",
                            &table,
                            self.program.layout,
                        ) {
                            Ok(sig) => Some(sig),
                            Err(err) => return Return::Edited(Err(CallError::Invalid(err))),
                        }
                    }
                    None => None,
                };
                let result = self
                    .knowledge
                    .batch_call_signature(
                        &mut self.batch,
                        self.program,
                        entry,
                        call_address,
                        parsed.as_ref(),
                    )
                    .map_err(CallError::Invalid);
                Return::Edited(result)
            }
            Call::SetLanguage { entry, language } => {
                if !self.has_permission(Permission::EditProject) {
                    return Return::Edited(Err(CallError::Denied(Permission::EditProject)));
                }
                let result = self
                    .knowledge
                    .batch_decompiler_language(
                        &mut self.batch,
                        self.program,
                        entry,
                        language.map(lang_to_core),
                    )
                    .map_err(CallError::Invalid);
                Return::Edited(result)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        knowledge::{Knowledge, action::Action, types::TypeEdit},
        references::Index,
    };
    use kirin_core::{
        decompiler::{
            CallSite as CoreCallSite, Constant as CoreConstant, Declaration as CoreDeclaration,
            EngineType as CoreEngineType, LineMapping as CoreLineMapping, Token as CoreToken,
            identifiers::Identifiers as CoreIdentifiers,
        },
        program::{Function as CoreFunction, Program},
    };
    use kirin_extension_protocol::{
        Call as ProtoCall, Return as ProtoReturn,
        decompiler::{
            Call as DecompCall, DecompileOptions, OutputLanguage, Return as DecompReturn,
        },
        types::{Call as TypeCall, Return as TypeReturn},
    };
    use std::{
        collections::BTreeMap,
        sync::atomic::{AtomicUsize, Ordering},
    };

    struct TempDir(std::path::PathBuf);
    impl TempDir {
        fn new(label: &str) -> Self {
            let unique = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "kirin-rfc0014-test-{label}-{}-{unique}",
                std::process::id()
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
        fn path(&self) -> &std::path::Path {
            &self.0
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn fixtures(label: &str) -> (Program, Index, Knowledge, TempDir) {
        let dir = TempDir::new(label);
        let program = kirin_core::program::sample();
        let references = Index::new(&program);
        let knowledge = Knowledge::load_at(&program, None, dir.path().join("test.kirin")).unwrap();
        (program, references, knowledge, dir)
    }

    fn edit_session<'a>(
        program: &'a Program,
        references: &'a Index,
        knowledge: &'a Knowledge,
        dir: &TempDir,
        granted: &[Permission],
    ) -> Session<'a> {
        Session::new(
            program,
            references,
            knowledge,
            "test.rfc0014",
            &[Permission::EditProject],
            granted,
            BTreeMap::new(),
            dir.path(),
        )
    }

    fn default_opts() -> DecompileOptions {
        DecompileOptions {
            language: None,
            include_tokens: true,
        }
    }

    fn sample_decompilation(
        program: &Program,
        entry: u64,
        language: Option<CoreOutputLanguage>,
    ) -> AppDecompilation {
        let lang_id = match language.unwrap_or(CoreOutputLanguage::C) {
            CoreOutputLanguage::C => "c",
            CoreOutputLanguage::Rust => "rust",
            CoreOutputLanguage::Go => "go",
        };
        let baseline_var0 = CoreVariable {
            name: "param_1".into(),
            kind: "param".into(),
            arg_index: Some(0),
            stack_offset: None,
            size: 8,
            line_numbers: vec![1, 3],
            addresses: vec![entry],
            ty: Some("void *".into()),
        };
        let baseline_var1 = CoreVariable {
            name: "var_1".into(),
            kind: "stack".into(),
            arg_index: None,
            stack_offset: Some(-16),
            size: 4,
            line_numbers: vec![2, 3],
            addresses: vec![entry + 4],
            ty: Some("int".into()),
        };
        let baseline = DecompilerOutput {
            function: program.location(entry),
            revision: program.revision,
            name: format!("sub_{entry:x}"),
            language: lang_id.into(),
            code: "int sub_1000(void *param_1) {\n  int var_1 = 42;\n  return callee(param_1, var_1);\n}".into(),
            body: std::iter::once(entry..entry + 0x20).collect(),
            mappings: vec![
                CoreLineMapping {
                    line: 2,
                    addresses: vec![entry + 4],
                },
                CoreLineMapping {
                    line: 3,
                    addresses: vec![entry + 8],
                },
            ],
            variables: vec![baseline_var0.clone(), baseline_var1.clone()],
            tokens: vec![CoreToken {
                range: 36..41,
                kind: CoreTokenKind::Variable,
                address: Some(entry + 4),
                callee: None,
                variable: Some(1),
                declaration: Some(CoreDeclaration::Local),
                ty: Some("int".into()),
                field: None,
                global: None,
                split: None,
                union_edge: None,
                constant: None,
                call: None,
            }],
            comments: Vec::new(),
            identifiers: CoreIdentifiers::default(),
            types: Vec::new(),
            rejected: Vec::new(),
            warnings: Vec::new(),
        };

        let mut display_var1 = baseline_var1;
        display_var1.name = "count".into();
        let display = DecompilerOutput {
            function: program.location(entry),
            revision: program.revision,
            name: "main_renamed".into(),
            language: lang_id.into(),
            code: "int main_renamed(void *param_1) {\n  int count = 42;\n  return callee(param_1, count);\n}".into(),
            body: std::iter::once(entry..entry + 0x20).collect(),
            mappings: vec![
                CoreLineMapping {
                    line: 2,
                    addresses: vec![entry + 4],
                },
                CoreLineMapping {
                    line: 3,
                    addresses: vec![entry + 8],
                },
            ],
            variables: vec![baseline_var0, display_var1],
            tokens: vec![
                CoreToken {
                    range: 36..41,
                    kind: CoreTokenKind::Variable,
                    address: Some(entry + 4),
                    callee: None,
                    variable: Some(1),
                    declaration: Some(CoreDeclaration::Local),
                    ty: Some("int".into()),
                    field: None,
                    global: None,
                    split: None,
                    union_edge: None,
                    constant: None,
                    call: None,
                },
                CoreToken {
                    range: 44..46,
                    kind: CoreTokenKind::Value,
                    address: Some(entry + 4),
                    callee: None,
                    variable: None,
                    declaration: None,
                    ty: None,
                    field: None,
                    global: None,
                    split: None,
                    union_edge: None,
                    constant: Some(CoreConstant {
                        address: entry + 4,
                        value: 42,
                        size: 4,
                    }),
                    call: None,
                },
                CoreToken {
                    range: 57..63,
                    kind: CoreTokenKind::Function,
                    address: Some(entry + 8),
                    callee: Some(0x2000),
                    variable: None,
                    declaration: None,
                    ty: None,
                    field: None,
                    global: None,
                    split: None,
                    union_edge: None,
                    constant: None,
                    call: Some(CoreCallSite {
                        address: entry + 8,
                        prototype: "int callee(void *, int)".into(),
                    }),
                },
                CoreToken {
                    range: 4..16,
                    kind: CoreTokenKind::Field,
                    address: Some(entry),
                    callee: None,
                    variable: None,
                    declaration: Some(CoreDeclaration::Function),
                    ty: None,
                    field: Some(8),
                    global: Some(0x4000),
                    split: None,
                    union_edge: None,
                    constant: None,
                    call: None,
                },
            ],
            comments: Vec::new(),
            identifiers: CoreIdentifiers::default(),
            types: vec![CoreEngineType {
                name: "struct_1".into(),
                definition: "struct struct_1 { int a; };".into(),
                size: 4,
            }],
            rejected: Vec::new(),
            warnings: vec!["inferred indirect call".into()],
        };
        AppDecompilation { baseline, display }
    }

    #[test]
    fn decompile_converts_output_respects_include_tokens_and_caches() {
        let (program, references, knowledge, dir) = fixtures("read");
        let entry = program.functions.iter().next().unwrap().start;
        let invocations = AtomicUsize::new(0);
        let provider = |addr: u64, lang: Option<CoreOutputLanguage>| {
            invocations.fetch_add(1, Ordering::SeqCst);
            Ok(sample_decompilation(&program, addr, lang))
        };

        let mut session = edit_session(&program, &references, &knowledge, &dir, &[])
            .with_test_decompiler(&provider);

        // Full read with tokens included (requires no permission).
        let decomp = match session.answer(ProtoCall::Decompiler(DecompCall::Decompile {
            entry,
            options: default_opts(),
        })) {
            ProtoReturn::Decompiler(DecompReturn::Decompiled(Ok(d))) => d,
            other => panic!("expected Decompiled(Ok), got {other:?}"),
        };
        assert_eq!(invocations.load(Ordering::SeqCst), 1);
        assert_eq!(decomp.entry, entry);
        assert_eq!(decomp.name, "main_renamed");
        assert_eq!(decomp.language, OutputLanguage::C);
        assert_eq!(decomp.body, vec![entry..entry + 0x20]);
        assert_eq!(decomp.line_mappings.len(), 2);
        assert_eq!(decomp.line_mappings[0].line, 2);
        assert_eq!(decomp.line_mappings[0].addresses, vec![entry + 4]);

        // Variable 1 has baseline selector "var_1" and displayed name "count".
        assert_eq!(decomp.variables.len(), 2);
        assert_eq!(decomp.variables[0].selector, "param_1");
        assert_eq!(decomp.variables[0].name, "param_1");
        assert_eq!(decomp.variables[1].selector, "var_1");
        assert_eq!(decomp.variables[1].name, "count");
        assert_eq!(decomp.variables[1].stack_offset, Some(-16));

        // Tokens, constants, call sites, fields, globals, recovered types, warnings.
        assert_eq!(decomp.tokens.len(), 4);
        assert_eq!(decomp.tokens[0].kind, TokenKind::Variable);
        assert_eq!(decomp.tokens[0].variable, Some(1));
        assert_eq!(decomp.tokens[0].declaration, Some(DeclarationKind::Local));
        assert_eq!(decomp.tokens[1].constant.unwrap().value, 42);
        assert_eq!(decomp.tokens[2].callee, Some(0x2000));
        assert_eq!(
            decomp.tokens[2].call.as_ref().unwrap().prototype,
            "int callee(void *, int)"
        );
        assert_eq!(decomp.tokens[3].field, Some(8));
        assert_eq!(decomp.tokens[3].global, Some(0x4000));
        assert_eq!(decomp.recovered_types.len(), 1);
        assert_eq!(decomp.recovered_types[0].name, "struct_1");
        assert_eq!(decomp.warnings, vec!["inferred indirect call"]);

        // Second call with same (entry, None) hits cache; include_tokens: false strips tokens.
        let stripped = match session.answer(ProtoCall::Decompiler(DecompCall::Decompile {
            entry,
            options: DecompileOptions {
                language: None,
                include_tokens: false,
            },
        })) {
            ProtoReturn::Decompiler(DecompReturn::Decompiled(Ok(d))) => d,
            other => panic!("expected cached Decompiled(Ok), got {other:?}"),
        };
        assert_eq!(invocations.load(Ordering::SeqCst), 1);
        assert!(stripped.tokens.is_empty());
        assert_eq!(stripped.variables.len(), 2);

        // Requesting a different language misses cache and invokes provider again.
        let rust_decomp = match session.answer(ProtoCall::Decompiler(DecompCall::Decompile {
            entry,
            options: DecompileOptions {
                language: Some(OutputLanguage::Rust),
                include_tokens: false,
            },
        })) {
            ProtoReturn::Decompiler(DecompReturn::Decompiled(Ok(d))) => d,
            other => panic!("expected Rust Decompiled(Ok), got {other:?}"),
        };
        assert_eq!(invocations.load(Ordering::SeqCst), 2);
        assert_eq!(rust_decomp.language, OutputLanguage::Rust);
    }

    #[test]
    fn decompile_errors_not_a_function_unavailable_and_cap() {
        let (mut program, references, knowledge, dir) = fixtures("errors");
        let entry = program.functions.iter().next().unwrap().start;

        // 1. NotAFunction for an address where no function starts.
        {
            let mut session = edit_session(&program, &references, &knowledge, &dir, &[]);
            assert_eq!(
                session.answer(ProtoCall::Decompiler(DecompCall::Decompile {
                    entry: 0xdead_beef,
                    options: default_opts(),
                })),
                ProtoReturn::Decompiler(DecompReturn::Decompiled(Err(
                    DecompileError::NotAFunction
                )))
            );

            // 2. Unavailable when source is None and no test provider is set.
            match session.answer(ProtoCall::Decompiler(DecompCall::Decompile {
                entry,
                options: default_opts(),
            })) {
                ProtoReturn::Decompiler(DecompReturn::Decompiled(Err(
                    DecompileError::Unavailable(_),
                ))) => {}
                other => panic!("expected Unavailable, got {other:?}"),
            }
        }

        // 3. Per-run cap of MAX_DECOMPILES_PER_RUN (128) distinct uncached decompilations.
        let mut funcs = Vec::new();
        for i in 0..=(MAX_DECOMPILES_PER_RUN as u64) {
            let start = 0x10_0000 + i * 0x10;
            funcs.push(CoreFunction {
                start,
                end: start + 0x10,
                name: format!("f_{i}"),
                noreturn: false,
                blocks: Vec::new(),
                isa: None,
                name_source: kirin_core::program::NameSource::Generated,
            });
        }
        for f in &funcs {
            program.functions.push(f.clone());
        }
        program.functions.sort_by_key(|f| f.start);
        let references = Index::new(&program);
        let provider = |addr: u64, lang: Option<CoreOutputLanguage>| {
            Ok(sample_decompilation(&program, addr, lang))
        };
        let mut session = edit_session(&program, &references, &knowledge, &dir, &[])
            .with_test_decompiler(&provider);

        for f in &funcs[..MAX_DECOMPILES_PER_RUN] {
            match session.answer(ProtoCall::Decompiler(DecompCall::Decompile {
                entry: f.start,
                options: default_opts(),
            })) {
                ProtoReturn::Decompiler(DecompReturn::Decompiled(Ok(_))) => {}
                other => panic!("expected Ok within cap, got {other:?}"),
            }
        }
        // Cached hit still succeeds even at the cap.
        match session.answer(ProtoCall::Decompiler(DecompCall::Decompile {
            entry: funcs[0].start,
            options: default_opts(),
        })) {
            ProtoReturn::Decompiler(DecompReturn::Decompiled(Ok(_))) => {}
            other => panic!("expected cached hit to succeed at cap, got {other:?}"),
        }
        // 129th distinct uncached call is rejected.
        match session.answer(ProtoCall::Decompiler(DecompCall::Decompile {
            entry: funcs[MAX_DECOMPILES_PER_RUN].start,
            options: default_opts(),
        })) {
            ProtoReturn::Decompiler(DecompReturn::Decompiled(Err(DecompileError::Failed(msg)))) => {
                assert!(msg.contains("128"), "expected cap message, got: {msg}");
            }
            other => panic!("expected Failed on 129th uncached decompile, got {other:?}"),
        }
    }

    #[test]
    fn writes_require_edit_project_permission() {
        let (program, references, knowledge, dir) = fixtures("perms");
        let entry = program.functions.iter().next().unwrap().start;
        let provider = |addr: u64, lang: Option<CoreOutputLanguage>| {
            Ok(sample_decompilation(&program, addr, lang))
        };
        let mut session = edit_session(&program, &references, &knowledge, &dir, &[])
            .with_test_decompiler(&provider);

        let denied = ProtoReturn::Decompiler(DecompReturn::Edited(Err(CallError::Denied(
            Permission::EditProject,
        ))));
        assert_eq!(
            session.answer(ProtoCall::Decompiler(DecompCall::RenameLocal {
                entry,
                selector: "var_1".into(),
                name: "counter".into(),
            })),
            denied
        );
        assert_eq!(
            session.answer(ProtoCall::Decompiler(DecompCall::SetLocalType {
                entry,
                selector: "var_1".into(),
                c_type: Some("uint32_t".into()),
            })),
            denied
        );
        assert_eq!(
            session.answer(ProtoCall::Decompiler(DecompCall::SetLocalComment {
                entry,
                selector: "var_1".into(),
                comment: "loop index".into(),
            })),
            denied
        );
        assert_eq!(
            session.answer(ProtoCall::Decompiler(DecompCall::SetCallSignature {
                entry,
                call_address: entry + 8,
                prototype: Some("int (void *, int)".into()),
            })),
            denied
        );
        assert_eq!(
            session.answer(ProtoCall::Decompiler(DecompCall::SetLanguage {
                entry,
                language: Some(OutputLanguage::Rust),
            })),
            denied
        );
    }

    #[test]
    fn writes_compose_with_batch_types_commit_and_undo_atomically() {
        let (program, references, knowledge, dir) = fixtures("writes");
        let entry = program.functions.iter().next().unwrap().start;
        let loc = program.location(entry);
        let base_rev = knowledge.revision();
        let provider = |addr: u64, lang: Option<CoreOutputLanguage>| {
            Ok(sample_decompilation(&program, addr, lang))
        };

        let batch = {
            let mut session = edit_session(
                &program,
                &references,
                &knowledge,
                &dir,
                &[Permission::EditProject],
            )
            .with_test_decompiler(&provider);

            // 1. Define a struct in the same run via types::define-types.
            match session.answer(ProtoCall::Types(TypeCall::DefineTypes(
                "struct Packet { int len; };".into(),
            ))) {
                ProtoReturn::Types(TypeReturn::Defined(Ok(names))) => {
                    assert!(names.contains(&"Packet".to_string()));
                }
                other => panic!("expected Defined(Ok), got {other:?}"),
            }

            // 2. Rename local, retype local using the newly staged struct, comment local.
            assert_eq!(
                session.answer(ProtoCall::Decompiler(DecompCall::RenameLocal {
                    entry,
                    selector: "var_1".into(),
                    name: "pkt".into(),
                })),
                ProtoReturn::Decompiler(DecompReturn::Edited(Ok(())))
            );
            assert_eq!(
                session.answer(ProtoCall::Decompiler(DecompCall::SetLocalType {
                    entry,
                    selector: "var_1".into(),
                    c_type: Some("struct Packet *".into()),
                })),
                ProtoReturn::Decompiler(DecompReturn::Edited(Ok(())))
            );
            assert_eq!(
                session.answer(ProtoCall::Decompiler(DecompCall::SetLocalComment {
                    entry,
                    selector: "var_1".into(),
                    comment: "incoming packet".into(),
                })),
                ProtoReturn::Decompiler(DecompReturn::Edited(Ok(())))
            );

            // 3. Override indirect call signature referencing the newly staged struct.
            assert_eq!(
                session.answer(ProtoCall::Decompiler(DecompCall::SetCallSignature {
                    entry,
                    call_address: entry + 8,
                    prototype: Some("int (struct Packet *, int)".into()),
                })),
                ProtoReturn::Decompiler(DecompReturn::Edited(Ok(())))
            );

            // 4. Set output language and read it back via batch-over-snapshot overlay.
            assert_eq!(
                session.answer(ProtoCall::Decompiler(DecompCall::Language(entry))),
                ProtoReturn::Decompiler(DecompReturn::Language(None))
            );
            assert_eq!(
                session.answer(ProtoCall::Decompiler(DecompCall::SetLanguage {
                    entry,
                    language: Some(OutputLanguage::Go),
                })),
                ProtoReturn::Decompiler(DecompReturn::Edited(Ok(())))
            );
            assert_eq!(
                session.answer(ProtoCall::Decompiler(DecompCall::Language(entry))),
                ProtoReturn::Decompiler(DecompReturn::Language(Some(OutputLanguage::Go)))
            );

            let (batch, _storage) = session.into_staged();
            batch
        };

        // Commit atomically.
        let committed = knowledge
            .commit_batch_merging(
                base_rev,
                Action::RunExtension {
                    extension: "AutoLabeler".into(),
                    command: "Annotate".into(),
                },
                batch,
            )
            .expect("atomic commit should succeed");

        assert_eq!(committed.local_names(&loc).unwrap().len(), 1);
        assert_eq!(committed.local_names(&loc).unwrap()[0].name, "pkt");
        assert_eq!(committed.local_types(&loc).len(), 1);
        assert_eq!(committed.local_comments(&loc).unwrap().len(), 1);
        assert_eq!(
            committed.local_comments(&loc).unwrap()[0].text,
            "incoming packet"
        );
        assert!(committed.call_signature(&loc, entry + 8).is_some());
        assert_eq!(
            committed.decompiler_language(&loc),
            Some(CoreOutputLanguage::Go)
        );

        // Single undo reverts everything cleanly.
        let undone = committed
            .undo(committed.revision())
            .expect("undo should succeed");
        assert!(undone.local_names(&loc).unwrap().is_empty());
        assert!(undone.local_types(&loc).is_empty());
        assert!(undone.local_comments(&loc).unwrap().is_empty());
        assert!(undone.call_signature(&loc, entry + 8).is_none());
        assert_eq!(undone.decompiler_language(&loc), None);
    }

    #[test]
    fn dangling_type_reference_rejected_on_commit_conflict() {
        let (program, references, knowledge, dir) = fixtures("conflict");
        let entry = program.functions.iter().next().unwrap().start;
        let provider = |addr: u64, lang: Option<CoreOutputLanguage>| {
            Ok(sample_decompilation(&program, addr, lang))
        };

        // Commit `struct Packet` before the extension runs.
        let table = knowledge.types(&program);
        let parsed = crate::types::c::parse(
            "struct Packet { int len; };",
            &table,
            program.layout,
            kirin_core::types::Provenance::User,
        )
        .unwrap();
        let (pkt_id, pkt_def) = parsed.types.into_iter().next().unwrap();
        let knowledge = knowledge
            .edit_types(
                knowledge.revision(),
                &program,
                Action::CreateType {
                    name: "Packet".into(),
                },
                &[TypeEdit::Set(pkt_id, pkt_def)],
            )
            .unwrap();
        let base_rev = knowledge.revision();

        // Extension stages set-local-type referencing `struct Packet`.
        let batch = {
            let mut session = edit_session(
                &program,
                &references,
                &knowledge,
                &dir,
                &[Permission::EditProject],
            )
            .with_test_decompiler(&provider);
            assert_eq!(
                session.answer(ProtoCall::Decompiler(DecompCall::SetLocalType {
                    entry,
                    selector: "var_1".into(),
                    c_type: Some("struct Packet *".into()),
                })),
                ProtoReturn::Decompiler(DecompReturn::Edited(Ok(())))
            );
            session.into_staged().0
        };

        // Meanwhile, user deletes `struct Packet`.
        let newer = knowledge
            .edit_types(
                knowledge.revision(),
                &program,
                Action::DeleteType {
                    name: "Packet".into(),
                    untyped: 0,
                },
                &[TypeEdit::Remove(pkt_id)],
            )
            .unwrap();

        // Committing the batch must fail due to dangling type reference.
        let err = match newer.commit_batch_merging(
            base_rev,
            Action::RunExtension {
                extension: "AutoLabeler".into(),
                command: "Retype".into(),
            },
            batch,
        ) {
            Ok(_) => panic!("commit referencing concurrently deleted type must fail"),
            Err(err) => err,
        };
        assert!(
            err.to_lowercase().contains("type") || err.to_lowercase().contains("conflict"),
            "unexpected conflict message: {err}"
        );
    }
}
