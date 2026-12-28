//! Directives about a function that a decompile request passes to the engine.
//!
//! The directives contain the saved comments, types, splits, union fields, and display formats of
//! the function. The types include the prototypes of called functions and the types of globals that
//! the function reads. This module also chooses the type set that the engine is loaded with.

use super::fields;
use kirin_core::{decompiler::DecompilerOutput, program::Program};
use kirin_engine_protocol::EngineTypes;

//
// MARK: Knowledge directives
//

// Builds the engine directives for the saved knowledge about `baseline`'s function. Returns
// the directives and warnings for knowledge that could not be applied.
pub(super) fn prepare_annotations(
    program: &Program,
    knowledge: &crate::knowledge::Knowledge,
    baseline: &DecompilerOutput,
) -> Result<(Vec<kirin_core::decompiler::Annotation>, Vec<String>), String> {
    use crate::knowledge::Property;
    use kirin_core::decompiler::Annotation;
    let resolved = knowledge.resolve_local_names(baseline)?;
    let mut annotations = Vec::new();
    let mut warnings: Vec<_> = resolved
        .unresolved
        .iter()
        .map(|name| {
            tr!(
                "decompile-saved-name-unidentified",
                name = name.name.as_str()
            )
        })
        .collect();
    let mapped: std::collections::BTreeSet<_> = baseline
        .mappings
        .iter()
        .flat_map(|mapping| mapping.addresses.iter().copied())
        .collect();
    for (location, property, value) in knowledge.annotations(program) {
        if property != Property::Comment
            || !(baseline.contains_address(location.virtual_address)
                || (baseline.body.is_empty()
                    && program
                        .function_at(location.virtual_address)
                        .is_some_and(|f| f.start == baseline.function.virtual_address)))
        {
            continue;
        }
        if mapped.contains(&location.virtual_address) {
            annotations.push(Annotation::Comment {
                address: location.virtual_address,
                text: value.into(),
            });
        } else {
            warnings.push(tr!(
                "decompile-comment-unplaced",
                address = format!("0x{:x}", location.virtual_address)
            ));
        }
    }
    let (types, notes) = type_annotations(program, knowledge, baseline);
    annotations.extend(types);
    warnings.extend(notes);
    annotations.extend(
        knowledge
            .local_splits(&baseline.function)
            .into_iter()
            .map(Annotation::Split),
    );
    annotations.extend(
        knowledge
            .union_fields(&baseline.function)
            .into_iter()
            .map(Annotation::UnionField),
    );
    let displays = knowledge.constant_displays(&baseline.function);
    if !displays.is_empty() {
        let types = knowledge.types(program);

        for (constant, display) in displays {
            match display.display(&types, &constant) {
                Some(display) => annotations.push(Annotation::DisplayAs { constant, display }),
                None => warnings.push(tr!(
                    "decompile-constant-member-missing",
                    value = format!("0x{:x}", constant.value),
                    address = format!("0x{:x}", constant.address)
                )),
            }
        }
    }
    Ok((annotations, warnings))
}

//
// MARK: Type directives
//

// Builds type directives for `baseline`'s function:
//
// - The saved signature and local types.
// - The saved signatures of callees and call sites.
// - `data` types for the typed globals and byte strings that the function uses.
// - For C debug info, the types that Kirin reads from it. These rank below the user's knowledge.
//
// Records are declared in the subset of C that the engine understands. The returned notes list the
// layouts that the engine can only approximate.
fn type_annotations(
    program: &Program,
    knowledge: &crate::knowledge::Knowledge,
    baseline: &DecompilerOutput,
) -> (Vec<kirin_core::decompiler::Annotation>, Vec<String>) {
    use kirin_core::{
        data::DataType,
        decompiler::{Annotation, identifiers::Target},
        types::Spelling,
    };

    // The project table is used instead of the program table, because a type edit is applied to the
    // project before the recomposed program is built.
    let table = knowledge.types(program);
    let types = &table;

    // Saved signature of the function and saved types of its locals.
    let signature = knowledge.signature(&baseline.function);
    let (locals, unresolved) = knowledge.resolve_local_types(baseline);
    let mut notes: Vec<String> = unresolved
        .iter()
        .map(|record| {
            tr!(
                "decompile-saved-type-unidentified",
                name = record.selector.as_str()
            )
        })
        .collect();
    let mut annotations = Vec::new();
    let mut roots = Vec::new();

    // A directive uses the name that the output prints (`a0`), which can differ from the name in
    // the variable inventory (`param_1`).
    let printed = if locals.is_empty() {
        Vec::new()
    } else {
        fields::local_fields(baseline).unwrap_or_default()
    };

    for record in &locals {
        let Some(index) = baseline
            .variables
            .iter()
            .position(|v| crate::knowledge::locals::evidence(v) == record.evidence)
        else {
            continue;
        };

        // A saved signature already specifies parameter types and can rename them.
        if let (Some(signature), Some(argument)) = (&signature, baseline.variables[index].arg_index)
            && (argument as usize) < signature.params.len()
        {
            continue;
        }
        let Some(selector) = printed
            .iter()
            .find(|field| field.variable == index)
            .map(|field| field.selector.clone())
        else {
            notes.push(tr!(
                "decompile-saved-type-not-shown",
                name = record.selector.as_str()
            ));
            continue;
        };
        roots.extend(crate::knowledge::signatures::named_types(&record.ty));
        annotations.push(Annotation::Retype {
            selector,
            declaration: types.declare(&record.ty, "", Spelling::Engine),
            advisory: false,
        });
    }

    // Debug-info types are used for stack locals that nothing else types.
    if program.debug.from_kirin()
        && let Some(debug) = program.debug.locals.get(&baseline.function.virtual_address)
    {
        let printed = fields::local_fields(baseline).unwrap_or_default();

        for (index, variable) in baseline.variables.iter().enumerate() {
            let Some(local) = debug_local(debug, baseline, variable) else {
                continue;
            };

            // A saved local type is preferred.
            if locals
                .iter()
                .any(|r| crate::knowledge::locals::evidence(variable) == r.evidence)
            {
                continue;
            }
            let Some(selector) = printed
                .iter()
                .find(|field| field.variable == index)
                .map(|field| field.selector.clone())
            else {
                continue;
            };

            // A record or an array of non-pointers may differ in size from the variable. Any other
            // type must match the size of the variable. Other arrays (arrays of pointers, for
            // example) are skipped.
            let resolved = types.resolve(&local.ty);
            let aggregate = match resolved {
                kirin_core::types::TypeExpr::Array(element, count) => {
                    *count > 0
                        && !matches!(
                            types.resolve(element),
                            kirin_core::types::TypeExpr::Pointer(_)
                        )
                }
                kirin_core::types::TypeExpr::Named(id) => matches!(
                    types.get(*id).map(|d| &d.kind),
                    Some(
                        kirin_core::types::TypeKind::Struct { .. }
                            | kirin_core::types::TypeKind::Union { .. }
                    )
                ),
                _ => false,
            };
            if !aggregate && types.size_of(&local.ty, program.layout).ok() != Some(variable.size) {
                continue;
            }
            if matches!(resolved, kirin_core::types::TypeExpr::Array(..)) && !aggregate {
                continue;
            }
            let declaration = types.declare(&local.ty, "", Spelling::Engine);

            // The variable already has this type, so a retype would change nothing.
            if variable.ty.as_deref() == Some(declaration.as_str()) {
                continue;
            }
            roots.extend(crate::knowledge::signatures::named_types(&local.ty));
            annotations.push(Annotation::Retype {
                selector,
                declaration,
                advisory: true,
            });
        }
    }
    let own_signature = signature.is_some();
    if let Some(signature) = signature {
        let ty = kirin_core::types::TypeExpr::Function(Box::new(signature));
        roots.extend(crate::knowledge::signatures::named_types(&ty));
        let name = if kirin_core::types::identifier(&baseline.name) {
            baseline.name.clone()
        } else {
            format!("fun_{:x}", baseline.function.virtual_address)
        };
        annotations.push(Annotation::Prototype {
            declaration: types.declare(&ty, &name, Spelling::Engine),
        });
    }
    let typed: std::collections::BTreeMap<u64, (kirin_core::types::TypeId, u32)> = program
        .data
        .iter()
        .filter_map(|data| match data.kind {
            DataType::Typed { id, count } => Some((data.address, (id, count))),
            _ => None,
        })
        .collect();
    let function = baseline.function.virtual_address;
    let mut used = referenced(program, function);
    if let Some(references) = &baseline.identifiers.references {
        used.extend(references.iter().filter_map(|r| match r.target {
            Target::Address(address) => Some(address),
            _ => None,
        }));
    }
    used.extend(baseline.tokens.iter().filter_map(|token| token.global));
    let globals: Vec<_> = used
        .iter()
        .filter_map(|address| typed.get(address).map(|t| (*address, *t)))
        .collect();
    roots.extend(globals.iter().map(|(_, (id, _))| *id));

    // Saved signatures of callees give the engine the types of the arguments and return values at
    // each call. A local with a saved type is typed by its own directive, which is preferred.
    let mut callees: std::collections::BTreeSet<u64> = baseline
        .tokens
        .iter()
        .filter_map(|token| token.callee)
        .collect();
    callees.extend(used.iter().copied());
    let mut prototyped = std::collections::BTreeSet::new();

    for address in callees {
        if address == function || program.functions.starting_at(address).is_none() {
            continue;
        }
        let Some(signature) = knowledge.signature(&program.location(address)) else {
            continue;
        };
        let ty = kirin_core::types::TypeExpr::Function(Box::new(signature));
        let named = crate::knowledge::signatures::named_types(&ty);

        // A signature that uses a type missing from `types` is skipped, because its declaration
        // would refer to a type that the engine does not have.
        if !types
            .closure(&named)
            .iter()
            .chain(&named)
            .all(|id| types.get(*id).is_some())
        {
            notes.push(tr!(
                "decompile-signature-type-deleted",
                function = callee_name(program, knowledge, address)
            ));
            continue;
        }
        roots.extend(named);
        let name = callee_name(program, knowledge, address);
        annotations.push(Annotation::PrototypeAt {
            address,
            declaration: types.declare(&ty, &name, Spelling::Engine),
        });
        prototyped.insert(address);
    }

    // A call signature is the prototype used to read a single call. Its declaration is named
    // `call`, which is only a placeholder.
    for (address, signature) in knowledge.call_signatures(&program.location(function)) {
        let ty = kirin_core::types::TypeExpr::Function(Box::new(signature));
        let named = crate::knowledge::signatures::named_types(&ty);
        if !types
            .closure(&named)
            .iter()
            .chain(&named)
            .all(|id| types.get(*id).is_some())
        {
            notes.push(tr!(
                "decompile-call-signature-type-deleted",
                address = format!("0x{address:x}")
            ));
            continue;
        }
        roots.extend(named);
        annotations.push(Annotation::CallSignature {
            address,
            declaration: types.declare(&ty, "call", Spelling::Engine),
        });
    }

    // The debug-info directives rank below the user's knowledge, so user signatures and typed
    // globals are preferred.
    let debug = if program.debug.from_kirin() {
        debug_directives(
            program,
            types,
            function,
            &used,
            |address| {
                (address == function && own_signature)
                    || prototyped.contains(&address)
                    || typed.contains_key(&address)
            },
            |address| {
                crate::symbols::user_name(program, Some(knowledge), address)
                    .filter(|name| kirin_core::types::identifier(name))
                    .map(str::to_owned)
            },
        )
    } else {
        // The engine reads debug info that Kirin does not supply, so its debug types are left out
        // of `roots`.
        roots.retain(|id| program.debug.types.get(*id).is_none());
        (Vec::new(), Vec::new())
    };
    roots.extend(debug.1);

    // Byte strings referenced by the function are given an array type so that the engine prints them
    // as text. Strings with a debug-info type are skipped.
    let strings: Vec<_> = used
        .iter()
        .filter(|address| !program.debug.globals.contains_key(address))
        .filter_map(|address| {
            let index = program
                .data
                .binary_search_by_key(address, |data| data.address)
                .ok()?;
            let data = &program.data[index];
            let DataType::String(encoding) = data.kind else {
                return None;
            };

            // Only byte strings are typed here. The engine prints wide text only with its own
            // `wchar_t`. The width of that type comes from its compiler spec. That width can
            // differ from the width in the program (e.g. 2 bytes where the program uses 4),
            // and `DataLayout` does not contain it. An integer array would stop the engine from
            // printing the literal that it finds itself.
            if !matches!(
                encoding,
                kirin_core::data::Encoding::Ascii | kirin_core::data::Encoding::Utf8
            ) {
                return None;
            }
            let element = kirin_core::types::TypeExpr::Char;
            let count = u32::try_from(data.bytes.len()).ok()?;
            (count > 0).then(|| {
                (
                    *address,
                    kirin_core::types::TypeExpr::Array(Box::new(element), count),
                )
            })
        })
        .collect();
    let global_names: Vec<_> = used
        .iter()
        .copied()
        .filter(|&address| {
            !typed.contains_key(&address)
                && !strings
                    .iter()
                    .any(|(string_addr, _)| *string_addr == address)
                && !(program.debug.from_kirin() && program.debug.globals.contains_key(&address))
                && program.functions.starting_at(address).is_none()
        })
        .filter_map(|address| {
            let name = crate::symbols::user_name(program, Some(knowledge), address)
                .filter(|name| kirin_core::types::identifier(name))?;
            Some((address, name.to_owned()))
        })
        .collect();
    if annotations.is_empty()
        && roots.is_empty()
        && debug.0.is_empty()
        && strings.is_empty()
        && global_names.is_empty()
    {
        return (Vec::new(), notes);
    }

    // The engine is loaded with every type in `engine_types`. Notes about approximated layouts are
    // given only for the types referenced by this function's directives.
    let (_, approximated) =
        EngineTypes::build(types, &roots, program.layout, &engine_has(program, types));
    let mut annotations: Vec<_> = annotations.into_iter().chain(debug.0).collect();

    for (address, (id, count)) in globals {
        let name = crate::symbols::name(program, Some(knowledge), address)
            .filter(|name| kirin_core::types::identifier(name))
            .map_or_else(|| format!("dat_{address:x}"), str::to_owned);
        let ty = kirin_core::types::TypeExpr::Named(id);
        let ty = if count > 1 {
            kirin_core::types::TypeExpr::Array(Box::new(ty), count)
        } else {
            ty
        };
        annotations.push(Annotation::GlobalType {
            address,
            // The engine reads a `data` declaration without a trailing semicolon.
            declaration: types.declare(&ty, &name, Spelling::Engine),
        });
    }
    for (address, ty) in strings {
        let name = crate::symbols::name(program, Some(knowledge), address)
            .filter(|name| kirin_core::types::identifier(name))
            .map_or_else(|| format!("str_{address:x}"), str::to_owned);
        annotations.push(Annotation::GlobalType {
            address,
            declaration: types.declare(&ty, &name, Spelling::Engine),
        });
    }
    for (address, name) in global_names {
        annotations.push(Annotation::GlobalName { address, name });
    }
    notes.extend(
        approximated
            .into_iter()
            .map(|(id, reason)| approximated_text(types, id, &reason)),
    );
    (annotations, notes)
}

// Returns the warning that the type `id` of `table` could only be approximated for the engine.
fn approximated_text(
    table: &kirin_core::types::TypeTable,
    id: kirin_core::types::TypeId,
    reason: &str,
) -> String {
    let name = &table
        .get(id)
        .expect("approximated types are types of the table")
        .name;
    tr!(
        "decompile-type-approximated",
        name = name.as_str(),
        reason = reason
    )
}

// Returns the name to declare for a callee prototype. The name of the callee is used if it is a C
// identifier, and `fun_<address>` otherwise.
fn callee_name(program: &Program, knowledge: &crate::knowledge::Knowledge, address: u64) -> String {
    crate::symbols::name(program, Some(knowledge), address)
        .filter(|name| kirin_core::types::identifier(name))
        .map_or_else(|| format!("fun_{address:x}"), str::to_owned)
}

//
// MARK: Debug layer
//

// Builds debug-info directives for decompiling `function` without user knowledge. The directives
// give the signatures of the function and its callees and the types of globals that it uses.
// Returns nothing unless Kirin supplies the debug info to the decompiler (C).
pub(super) fn debug_baseline(
    program: &Program,
    function: u64,
) -> (Vec<kirin_core::decompiler::Annotation>, Vec<String>) {
    if !program.debug.from_kirin() {
        return (Vec::new(), Vec::new());
    }
    let table = &program.debug.types;
    let used = referenced(program, function);
    let (directives, roots) =
        debug_directives(program, table, function, &used, |_| false, |_| None);
    let (_, approximated) =
        EngineTypes::build(table, &roots, program.layout, &engine_has(program, table));
    let notes = approximated
        .into_iter()
        .map(|(id, reason)| approximated_text(table, id, &reason))
        .collect();
    (directives, notes)
}

/// Returns the types that the engine is loaded with when it decompiles `program` with `table`.
///
/// For C debug info, which Kirin supplies, this is the whole table. Otherwise, the types that come
/// from debug info are excluded, because the engine reads that debug info itself. Results of the
/// four most recent calls are cached by image, debug-info mode, and table.
pub fn engine_types(program: &Program, table: &kirin_core::types::TypeTable) -> EngineTypes {
    use kirin_core::types::TypeTable;
    use std::sync::Mutex;

    // Every decompilation needs these types, while the table rarely changes. Comparing two tables
    // costs far less than building the engine types.
    type Entry = (String, bool, TypeTable, EngineTypes);
    static CACHE: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
    let own = program.debug.from_kirin() && program.debug.files.is_empty();
    if let Some((.., types)) = CACHE
        .lock()
        .unwrap()
        .iter()
        .find(|(image, from, cached, _)| *image == program.id && *from == own && cached == table)
    {
        return types.clone();
    }
    let ids: Vec<_> = table
        .iter()
        .map(|(id, _)| id)
        .filter(|id| program.debug.from_kirin() || program.debug.types.get(*id).is_none())
        .collect();
    let types = EngineTypes::build(table, &ids, program.layout, &engine_has(program, table)).0;
    let mut cache = CACHE.lock().unwrap();
    if cache.len() >= 4 {
        cache.remove(0);
    }
    cache.push((program.id.clone(), own, table.clone(), types.clone()));
    types
}

// Returns the engine types for decompiling with `knowledge` and whether they equal the baseline
// types. When they do, a function without annotations can reuse the baseline.
pub(super) fn display_types(
    program: &Program,
    knowledge: &crate::knowledge::Knowledge,
) -> (EngineTypes, bool) {
    let types = engine_types(program, &knowledge.types(program));
    let same = if program.debug.from_kirin() {
        engine_types(program, &program.debug.types) == types
    } else {
        types == Default::default()
    };
    (types, same)
}

// Returns the debug-info stack local that matches `variable`.
//
// The variable must not be a parameter. No other engine local may have the same stack offset, and
// exactly one debug-info local must be at that offset.
pub(super) fn debug_local<'a>(
    locals: &'a [kirin_core::types::DebugLocal],
    output: &DecompilerOutput,
    variable: &kirin_core::decompiler::Variable,
) -> Option<&'a kirin_core::types::DebugLocal> {
    let offset = variable.stack_offset?;
    if variable.arg_index.is_some()
        || output
            .variables
            .iter()
            .filter(|other| other.stack_offset == Some(offset))
            .count()
            != 1
    {
        return None;
    }
    let mut found = locals.iter().filter(|local| local.offset == offset);

    match (found.next(), found.next()) {
        (Some(local), None) => Some(local),
        _ => None,
    }
}

// Returns a predicate that is true for the records that the engine already has in the exact form
// stored in `table`.
//
// These are unedited records from the program's own DWARF, which the engine interns even with its
// debug-info pass off. Kirin can only approximate some layouts. The engine's own copy of those
// records has the exact form. PDB records never match, because the engine reads only names and
// procedure extents from a PDB.
fn engine_has<'a>(
    program: &'a Program,
    table: &'a kirin_core::types::TypeTable,
) -> impl Fn(kirin_core::types::TypeId) -> bool + 'a {
    move |id| {
        program.debug.from_kirin()
            && program.debug.files.is_empty()
            && program
                .debug
                .types
                .get(id)
                .is_some_and(|derived| table.get(id) == Some(derived))
    }
}

// Returns the addresses referenced by the code of `function`. These are call and jump targets and
// memory operands.
fn referenced(program: &Program, function: u64) -> std::collections::BTreeSet<u64> {
    let mut used = std::collections::BTreeSet::new();
    let Some(found) = program.functions.starting_at(function) else {
        return used;
    };

    let ranges: Vec<std::ops::Range<u64>> = if found.blocks.is_empty() {
        std::iter::once(found.start..found.end).collect()
    } else {
        found.blocks.iter().map(|b| b.start..b.end).collect()
    };

    for range in ranges {
        let first = program
            .instructions
            .partition_point(|i| i.address < range.start);
        for instruction in program.instructions[first..]
            .iter()
            .take_while(|i| i.address < range.end)
        {
            used.extend(instruction.target);
            used.extend(instruction.memory_references.iter().map(|r| r.address));
        }
    }

    used
}

// Builds debug-info signature and global type directives for decompiling `function`. Returns the
// directives and any types that they refer to.
//
// `taken` reports the addresses that the user already typed, and `label` returns the saved name of an
// address. A signature or global that uses a type missing from `table` (e.g. a type that the user
// deleted) is skipped.
fn debug_directives(
    program: &Program,
    table: &kirin_core::types::TypeTable,
    function: u64,
    used: &std::collections::BTreeSet<u64>,
    taken: impl Fn(u64) -> bool,
    label: impl Fn(u64) -> Option<String>,
) -> (
    Vec<kirin_core::decompiler::Annotation>,
    Vec<kirin_core::types::TypeId>,
) {
    use kirin_core::{
        decompiler::Annotation,
        types::{Spelling, TypeExpr},
    };
    let debug = &program.debug;
    let mut annotations = Vec::new();
    let mut roots = Vec::new();
    let complete = |ty: &TypeExpr| {
        let named = crate::knowledge::signatures::named_types(ty);
        table
            .closure(&named)
            .iter()
            .all(|id| table.get(*id).is_some())
            && named.iter().all(|id| table.get(*id).is_some())
    };

    // The function itself and every function that it calls or jumps to.
    let mut functions: Vec<u64> = vec![function];
    functions.extend(
        used.iter()
            .copied()
            .filter(|address| *address != function && debug.functions.contains_key(address)),
    );

    for address in functions {
        let Some(signature) = debug.functions.get(&address) else {
            continue;
        };
        if taken(address) {
            continue;
        }
        let Some(name) = program
            .function_at(address)
            .filter(|f| f.start == address)
            .map(|f| f.name.as_str())
            .filter(|name| kirin_core::types::identifier(name))
        else {
            continue;
        };
        let ty = TypeExpr::Function(Box::new(signature.clone()));
        if !complete(&ty) {
            continue;
        }
        roots.extend(crate::knowledge::signatures::named_types(&ty));
        let declaration = table.declare(&ty, name, Spelling::Engine);
        annotations.push(if address == function {
            Annotation::Prototype { declaration }
        } else {
            Annotation::PrototypeAt {
                address,
                declaration,
            }
        });
    }

    // Finds the globals that the code uses. These are globals that the code refers to directly,
    // globals that contain an address that the code uses, and globals that pointers in data read by
    // the code point to (e.g. a literal pool).
    let layout = program.layout;
    let containing = |address: u64| {
        let (&start, (_, ty)) = debug.globals.range(..=address).next_back()?;
        let size = table.size_of(ty, layout).unwrap_or(1).max(1);
        (address < start.saturating_add(size)).then_some(start)
    };
    let mut globals = std::collections::BTreeSet::new();

    for &address in used {
        globals.extend(containing(address));

        // A block of merged globals (clang `.L_MergedGlobals`) is named at its start and read at
        // offsets into it.
        let index = program
            .evidence
            .symbols
            .partition_point(|s| s.address < address);
        if let Some(block) = program.evidence.symbols[index..]
            .iter()
            .take_while(|s| s.address == address)
            .map(|s| s.size)
            .max()
            .filter(|size| *size > 0)
        {
            globals.extend(
                debug
                    .globals
                    .range(address..address.saturating_add(block))
                    .map(|(start, _)| *start),
            );
        }
        let index = program.data.partition_point(|d| d.address < address);
        if let Some(data) = program.data.get(index).filter(|d| d.address == address)
            && data.kind == kirin_core::data::DataType::Scalar(kirin_core::data::Scalar::Pointer)
            && data.bytes.len() == layout.pointer_bytes as usize
            && data.bytes.len() <= 8
        {
            let mut word = [0u8; 8];
            let value = if layout.big_endian {
                word[8 - data.bytes.len()..].copy_from_slice(&data.bytes);
                u64::from_be_bytes(word)
            } else {
                word[..data.bytes.len()].copy_from_slice(&data.bytes);
                u64::from_le_bytes(word)
            };
            globals.extend(containing(value));
        }
    }
    for address in globals {
        if taken(address) {
            continue;
        }
        let (name, ty) = &debug.globals[&address];

        // Zero-length arrays are skipped (e.g. an extern `t[]` whose storage is elsewhere).
        if !complete(ty) || matches!(table.resolve(ty), TypeExpr::Array(_, 0)) {
            continue;
        }
        roots.extend(crate::knowledge::signatures::named_types(ty));

        // A saved label is preferred over the debug-info name.
        let name = label(address).unwrap_or_else(|| name.clone());
        annotations.push(Annotation::GlobalType {
            address,
            declaration: table.declare(ty, &name, Spelling::Engine),
        });
    }
    (annotations, roots)
}

#[cfg(test)]
mod tests {
    use kirin_core::{
        decompiler::{DecompilerOutput, LineMapping},
        program::sample,
    };
    #[test]
    fn comments_apply_only_to_mapped_statements_in_the_selected_function() {
        use crate::knowledge::{Knowledge, Property};
        use kirin_core::decompiler::Annotation;
        let program = sample();
        let path = std::env::temp_dir().join(format!(
            "kirin-comment-plan-{}.kirin",
            crate::scratch::unique()
        ));
        let mut knowledge = Knowledge::load_at(&program, None, path.clone()).unwrap();

        for (address, text) in [
            (0x1001, "mapped"),
            (0x1002, "unmapped"),
            (0x1040, "other function"),
        ] {
            knowledge = knowledge
                .edit(
                    knowledge.revision(),
                    &program,
                    program.location(address),
                    Property::Comment,
                    text.into(),
                )
                .unwrap();
        }

        let baseline = DecompilerOutput {
            tokens: Vec::new(),
            rejected: Vec::new(),
            types: Vec::new(),
            body: Vec::new(),
            identifiers: Default::default(),
            function: program.location(0x1000),
            revision: program.revision,
            name: "main".into(),
            language: "c".into(),
            code: "call();".into(),
            variables: vec![],
            warnings: vec![],
            comments: vec![],
            mappings: vec![LineMapping {
                line: 1,
                addresses: vec![0x1001],
            }],
        };
        let (annotations, warnings) =
            super::prepare_annotations(&program, &knowledge, &baseline).unwrap();
        assert_eq!(
            annotations,
            vec![Annotation::Comment {
                address: 0x1001,
                text: "mapped".into()
            }]
        );
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("0x1002"));
        assert_eq!(
            knowledge.value(&program.location(0x1002), Property::Comment),
            Some("unmapped")
        );

        let mut split = baseline.clone();
        split.body = vec![0x1000..0x1010, 0x1040..0x1041];
        split.mappings[0].addresses.push(0x1040);
        let (annotations, _) = super::prepare_annotations(&program, &knowledge, &split).unwrap();
        assert!(annotations.contains(&Annotation::Comment {
            address: 0x1040,
            text: "other function".into(),
        }));

        let _ = std::fs::remove_file(path);
    }
}
