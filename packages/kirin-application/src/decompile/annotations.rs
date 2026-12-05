//! What a decompile request tells the engine about a function: its saved
//! names, types and comments, the prototypes of the functions it calls,
//! the types of the globals it reads, and the types the engine is loaded
//! with.
use super::fields;
use kirin_model::{decompiler::DecompilerOutput, program::Program};

pub(super) fn prepare_annotations(
    program: &Program,
    knowledge: &crate::knowledge::Knowledge,
    baseline: &DecompilerOutput,
) -> Result<(Vec<kirin_model::decompiler::Annotation>, Vec<String>), String> {
    use crate::knowledge::Property;
    use kirin_model::decompiler::Annotation;
    let resolved = knowledge.resolve_local_names(baseline)?;
    let mut annotations = Vec::new();
    let mut warnings: Vec<_> = resolved.unresolved.iter().map(|name| {
        format!("Saved local name ‘{}’ needs reconciliation; its original variable no longer matches uniquely.", name.name)
    }).collect();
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
            warnings.push(format!("Comment at 0x{:x} is retained in the project but has no mapped decompiler statement.", location.virtual_address));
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
                None => warnings.push(format!(
                    "The constant 0x{:x} at 0x{:x} is shown as a number: its enumeration no longer names it.",
                    constant.value, constant.address
                )),
            }
        }
    }
    Ok((annotations, warnings))
}

/// Declarations and `data` types for the typed globals the function uses,
/// the user's signature and local types, and (for C debug info, which Kirin
/// hands the decompiler) the debug info's knowledge under them. Records are
/// declared in the engine's subset; the notes say which layouts it can only
/// approximate.
fn type_annotations(
    program: &Program,
    knowledge: &crate::knowledge::Knowledge,
    baseline: &DecompilerOutput,
) -> (Vec<kirin_model::decompiler::Annotation>, Vec<String>) {
    use kirin_model::{
        data::DataType,
        decompiler::{Annotation, identifiers::Target},
        types::Spelling,
    };
    // The project's table, not the program's: a type edit reaches the
    // project before the recomposed program does.
    let table = knowledge.types(program);
    let types = &table;
    // The function's signature and its locals' types, as saved.
    let signature = knowledge.signature(&baseline.function);
    let (locals, unresolved) = knowledge.resolve_local_types(baseline);
    let mut notes: Vec<String> = unresolved
        .iter()
        .map(|record| {
            format!(
                "Saved type of local ‘{}’ needs reconciliation; its original variable no longer matches uniquely.",
                record.selector
            )
        })
        .collect();
    let mut annotations = Vec::new();
    let mut roots = Vec::new();
    // Directives name a local as the output prints it (`a0`), which can
    // differ from the inventory's spelling (`param_1`).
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
        // A saved signature types (and may rename) its parameters.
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
            notes.push(format!(
                "Saved type of local ‘{}’ was not applied; the variable is not printed.",
                record.selector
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
    // The debug info's types for stack locals nothing else types.
    if program.debug.from_kirin()
        && let Some(debug) = program.debug.locals.get(&baseline.function.virtual_address)
    {
        let printed = fields::local_fields(baseline).unwrap_or_default();
        for (index, variable) in baseline.variables.iter().enumerate() {
            let Some(local) = debug_local(debug, baseline, variable) else {
                continue;
            };
            // A saved local type takes precedence.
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
            // The engine changes a scalar local's width only to grow a
            // record or array over it, and reads no array of pointers.
            let resolved = types.resolve(&local.ty);
            let aggregate = match resolved {
                kirin_model::types::TypeExpr::Array(element, count) => {
                    *count > 0
                        && !matches!(
                            types.resolve(element),
                            kirin_model::types::TypeExpr::Pointer(_)
                        )
                }
                kirin_model::types::TypeExpr::Named(id) => matches!(
                    types.get(*id).map(|d| &d.kind),
                    Some(
                        kirin_model::types::TypeKind::Struct { .. }
                            | kirin_model::types::TypeKind::Union { .. }
                    )
                ),
                _ => false,
            };
            if !aggregate && types.size_of(&local.ty, program.layout).ok() != Some(variable.size) {
                continue;
            }
            if matches!(resolved, kirin_model::types::TypeExpr::Array(..)) && !aggregate {
                continue;
            }
            let declaration = types.declare(&local.ty, "", Spelling::Engine);
            // Already so: a retype would only meet the engine's storage checks.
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
        let ty = kirin_model::types::TypeExpr::Function(Box::new(signature));
        roots.extend(crate::knowledge::signatures::named_types(&ty));
        let name = if kirin_model::types::identifier(&baseline.name) {
            baseline.name.clone()
        } else {
            format!("fun_{:x}", baseline.function.virtual_address)
        };
        annotations.push(Annotation::Prototype {
            declaration: types.declare(&ty, &name, Spelling::Engine),
        });
    }
    let typed: std::collections::BTreeMap<u64, (kirin_model::types::TypeId, u32)> = program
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
    // The saved signatures of the functions it calls, so the engine types
    // what it passes them and what they return, as Ghidra propagates a
    // callee's prototype into its callers. Locals with a saved type keep
    // it: their own directives win.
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
        let ty = kirin_model::types::TypeExpr::Function(Box::new(signature));
        let named = crate::knowledge::signatures::named_types(&ty);
        // A signature naming a type since deleted would make the engine
        // refuse every annotation of this function, not only this one.
        if !types
            .closure(&named)
            .iter()
            .chain(&named)
            .all(|id| types.get(*id).is_some())
        {
            notes.push(format!(
                "The saved signature of {} names a type that no longer exists; calls to it are decompiled without it.",
                callee_name(program, knowledge, address)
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
    // Call signatures: the prototype one call is read with. The name in the
    // declaration is not the engine's concern.
    for (address, signature) in knowledge.call_signatures(&program.location(function)) {
        let ty = kirin_model::types::TypeExpr::Function(Box::new(signature));
        let named = crate::knowledge::signatures::named_types(&ty);
        if !types
            .closure(&named)
            .iter()
            .chain(&named)
            .all(|id| types.get(*id).is_some())
        {
            notes.push(format!(
                "The call signature at 0x{address:x} names a type that no longer exists; the call is decompiled without it."
            ));
            continue;
        }
        roots.extend(named);
        annotations.push(Annotation::CallSignature {
            address,
            declaration: types.declare(&ty, "call", Spelling::Engine),
        });
    }
    // What the debug info says beneath it: the user's signatures and typed
    // globals take precedence.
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
                    .filter(|name| kirin_model::types::identifier(name))
                    .map(str::to_owned)
            },
        )
    } else {
        // The engine reads the debug info itself and holds its types.
        roots.retain(|id| program.debug.types.get(*id).is_none());
        (Vec::new(), Vec::new())
    };
    roots.extend(debug.1);
    // Byte strings it refers to, so the engine reads them as text rather
    // than as numbers. Debug info's types take precedence.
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
            // Only byte strings: the engine prints wide text only as its
            // `wchar_t`, whose width its compiler spec decides (often 2 bytes
            // where the program's is 4) and Kirin cannot know, while an
            // integer array would stop it printing the literal it finds
            // itself.
            if !matches!(
                encoding,
                kirin_model::data::Encoding::Ascii | kirin_model::data::Encoding::Utf8
            ) {
                return None;
            }
            let element = kirin_model::types::TypeExpr::Char;
            let count = u32::try_from(data.bytes.len()).ok()?;
            (count > 0).then(|| {
                (
                    *address,
                    kirin_model::types::TypeExpr::Array(Box::new(element), count),
                )
            })
        })
        .collect();
    if annotations.is_empty() && roots.is_empty() && debug.0.is_empty() && strings.is_empty() {
        return (Vec::new(), notes);
    }
    // The engine holds every type (`engine_types`); these are the ones this
    // function's directives name, whose approximations are worth a note.
    let (_, approximated) =
        types.kuna_types_beside(&roots, program.layout, &engine_has(program, types));
    let mut annotations: Vec<_> = annotations.into_iter().chain(debug.0).collect();
    for (address, (id, count)) in globals {
        let name = crate::symbols::name(program, Some(knowledge), address)
            .filter(|name| kirin_model::types::identifier(name))
            .map_or_else(|| format!("dat_{address:x}"), str::to_owned);
        let ty = kirin_model::types::TypeExpr::Named(id);
        let ty = if count > 1 {
            kirin_model::types::TypeExpr::Array(Box::new(ty), count)
        } else {
            ty
        };
        annotations.push(Annotation::GlobalType {
            address,
            // The engine reads `data` declarations without a semicolon.
            declaration: types.declare(&ty, &name, Spelling::Engine),
        });
    }
    for (address, ty) in strings {
        let name = crate::symbols::name(program, Some(knowledge), address)
            .filter(|name| kirin_model::types::identifier(name))
            .map_or_else(|| format!("str_{address:x}"), str::to_owned);
        annotations.push(Annotation::GlobalType {
            address,
            declaration: types.declare(&ty, &name, Spelling::Engine),
        });
    }
    notes.extend(approximated.into_iter().map(|(id, reason)| {
        format!(
            "{} is approximated for the decompiler: {reason}",
            types.get(id).map_or("A type", |d| d.name.as_str())
        )
    }));
    (annotations, notes)
}

/// The name a callee's prototype directive declares: its name when that is
/// a C identifier, else one made from its address.
fn callee_name(program: &Program, knowledge: &crate::knowledge::Knowledge, address: u64) -> String {
    crate::symbols::name(program, Some(knowledge), address)
        .filter(|name| kirin_model::types::identifier(name))
        .map_or_else(|| format!("fun_{address:x}"), str::to_owned)
}

/// The debug info's knowledge for decompiling `function` without knowledge
/// of the user's: declarations, then its own and its callees' signatures and
/// the types of the globals it uses. Empty unless Kirin hands the
/// decompiler this program's debug info (C).
pub(super) fn debug_baseline(
    program: &Program,
    function: u64,
) -> (Vec<kirin_model::decompiler::Annotation>, Vec<String>) {
    if !program.debug.from_kirin() {
        return (Vec::new(), Vec::new());
    }
    let table = &program.debug.types;
    let used = referenced(program, function);
    let (directives, roots) =
        debug_directives(program, table, function, &used, |_| false, |_| None);
    let (_, approximated) =
        table.kuna_types_beside(&roots, program.layout, &engine_has(program, table));
    let notes = approximated
        .into_iter()
        .map(|(id, reason)| {
            format!(
                "{} is approximated for the decompiler: {reason}",
                table.get(id).map_or("A type", |d| d.name.as_str())
            )
        })
        .collect();
    (directives, notes)
}

/// Every type the engine is given for `program`'s decompiles with `table`:
/// all of it for C debug info (Kirin's own), else only the user's types,
/// since the engine reads other languages' debug info itself.
pub fn engine_types(
    program: &Program,
    table: &kirin_model::types::TypeTable,
) -> kirin_model::types::EngineTypes {
    use kirin_model::types::{EngineTypes, TypeTable};
    use std::sync::Mutex;
    // Every decompile asks for these, for a table that rarely changes; the
    // comparison costs far less than writing out every record.
    type Entry = (String, bool, TypeTable, EngineTypes);
    static CACHE: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
    let own = program.debug.from_kirin() && program.debug.files.is_empty();
    if let Some((.., types)) = CACHE
        .lock()
        .unwrap()
        .iter()
        .find(|(image, from, cached, _)| *image == program.image && *from == own && cached == table)
    {
        return types.clone();
    }
    let ids: Vec<_> = table
        .iter()
        .map(|(id, _)| id)
        .filter(|id| program.debug.from_kirin() || program.debug.types.get(*id).is_none())
        .collect();
    let types = table
        .kuna_types_beside(&ids, program.layout, &engine_has(program, table))
        .0;
    let mut cache = CACHE.lock().unwrap();
    if cache.len() >= 4 {
        cache.remove(0);
    }
    cache.push((program.image.clone(), own, table.clone(), types.clone()));
    types
}

/// The types for decompiling with `knowledge`, and whether they are the
/// baseline's (so a function without annotations reads the same).
pub(super) fn display_types(
    program: &Program,
    knowledge: &crate::knowledge::Knowledge,
) -> (kirin_model::types::EngineTypes, bool) {
    let types = engine_types(program, &knowledge.types(program));
    let same = if program.debug.from_kirin() {
        engine_types(program, &program.debug.types) == types
    } else {
        types == Default::default()
    };
    (types, same)
}

/// The debug info's stack local that `variable` is: a non-parameter that is
/// alone at its stack offset among the engine's locals and the debug info's.
pub(super) fn debug_local<'a>(
    locals: &'a [kirin_model::types::DebugLocal],
    output: &DecompilerOutput,
    variable: &kirin_model::decompiler::Variable,
) -> Option<&'a kirin_model::types::DebugLocal> {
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

/// Whether the engine holds a record exactly as `table` has it: an unedited
/// record of the program's own DWARF (it interns those layouts even with its
/// pass off), which it then keeps where Kirin could only approximate it. It
/// reads no PDB, so it holds none of a PDB's.
fn engine_has<'a>(
    program: &'a Program,
    table: &'a kirin_model::types::TypeTable,
) -> impl Fn(kirin_model::types::TypeId) -> bool + 'a {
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

/// Addresses `function`'s code refers to: call and jump targets and memory
/// operands.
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

/// Signatures and global types from the debug info for decompiling
/// `function` with `table`'s types, and the types they name. `taken` says
/// which addresses the user typed already. A signature or global naming a
/// type `table` no longer holds (one the user deleted) is left out.
fn debug_directives(
    program: &Program,
    table: &kirin_model::types::TypeTable,
    function: u64,
    used: &std::collections::BTreeSet<u64>,
    taken: impl Fn(u64) -> bool,
    label: impl Fn(u64) -> Option<String>,
) -> (
    Vec<kirin_model::decompiler::Annotation>,
    Vec<kirin_model::types::TypeId>,
) {
    use kirin_model::{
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
    // The function and every function it calls or jumps to.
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
            .filter(|name| kirin_model::types::identifier(name))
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
    // Globals the code names: directly, at a field inside one, or through a
    // pointer to one held in data it reads (a literal pool).
    let layout = program.layout;
    let containing = |address: u64| {
        let (&start, (_, ty)) = debug.globals.range(..=address).next_back()?;
        let size = table.size_of(ty, layout).unwrap_or(1).max(1);
        (address < start.saturating_add(size)).then_some(start)
    };
    let mut globals = std::collections::BTreeSet::new();
    for &address in used {
        globals.extend(containing(address));
        // A block of merged globals (clang's `.L_MergedGlobals`) is named
        // at its start and read at offsets into it.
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
            && data.kind == kirin_model::data::DataType::Scalar(kirin_model::data::Scalar::Pointer)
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
        // The engine reads no zero-length array (an extern `t[]` whose
        // storage is elsewhere).
        if !complete(ty) || matches!(table.resolve(ty), TypeExpr::Array(_, 0)) {
            continue;
        }
        roots.extend(crate::knowledge::signatures::named_types(ty));
        // A saved label renames it: the debug info's name is beneath.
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
    use kirin_model::{
        decompiler::{DecompilerOutput, LineMapping},
        program::sample,
    };
    #[test]
    fn comments_apply_only_to_mapped_statements_in_the_selected_function() {
        use crate::knowledge::{Knowledge, Property};
        use kirin_model::decompiler::Annotation;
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
