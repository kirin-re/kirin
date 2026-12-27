//! User types, struct recovery from decompiler uses, debug files/PDBs, and debug types.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use kirin_core::types::{TypeDef, TypeExpr, TypeKind};
use kirin_extension_protocol::{
    Call, Return,
    types::{Call as TypeCall, Return as TypeReturn},
};
use serde_json::{Value, json};

use crate::decompile::DecompileRequest;
use crate::types::{debug, uses};

use super::super::{ProgramSnapshot, ServerState};
use super::{
    DEFAULT_LIST_LIMIT, MAX_LIST_LIMIT, ToolError, clamp_limit, hex, make_session, required_str,
    resolve_function_start, snapshot, tool,
};

pub(super) fn descriptors(program_id_prop: &Value, addr_schema: &Value) -> Vec<Value> {
    vec![
        tool(
            "list_types",
            "List user-defined types in alphabetical order with optional substring filter.",
            true,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "after": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": MAX_LIST_LIMIT },
                    "filter": { "type": "string" }
                }
            }),
        ),
        tool(
            "get_type",
            "Get the full definition and C source of a named type.",
            true,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "name": { "type": "string" }
                },
                "required": ["name"]
            }),
        ),
        tool(
            "analyze_type_uses",
            "Probe a pointer local or parameter in a function as `void *` and return all constant-offset field accesses observed by the decompiler.",
            true,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "address": addr_schema,
                    "selector": { "type": "string", "description": "Local variable or parameter selector from `decompile`." }
                },
                "required": ["address", "selector"]
            }),
        ),
        tool(
            "synthesize_struct",
            "Recover a C struct from pointer accesses on a local/parameter (creating a new struct or auto-filling an existing one) and optionally retype the variable to a pointer to it. Undoable (requires write mode).",
            false,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "address": addr_schema,
                    "selector": { "type": "string", "description": "Local variable or parameter selector from `decompile`." },
                    "name": { "type": "string", "description": "Optional struct name (defaults to an unused name based on the selector; if it matches an existing struct and `fill_existing` is true, fills new fields into it)." },
                    "fill_existing": { "type": "boolean", "default": false, "description": "Merge discovered fields into an existing struct with `name` instead of creating a new unique name." },
                    "retype_variable": { "type": "boolean", "default": true, "description": "Retype `selector` to `<struct> *` in the same transaction." }
                },
                "required": ["address", "selector"]
            }),
        ),
        tool(
            "find_type_uses",
            "Find all other types and typed data ranges referencing a named type.",
            true,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "name": { "type": "string" }
                },
                "required": ["name"]
            }),
        ),
        tool(
            "list_debug_files",
            "Inspect available embedded or external DWARF/PDB debug info for an open program.",
            true,
            false,
            json!({ "type": "object", "properties": { "program_id": program_id_prop } }),
        ),
        tool(
            "attach_debug_file",
            "Register a separate DWARF debug file (`.debug` / `.dSYM`) for an open ELF/Mach-O program (requires write mode). Re-run `analyze_program` with `reanalyze: true` to apply.",
            false,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "path": { "type": "string", "description": "Path to the separate DWARF debug file." }
                },
                "required": ["path"]
            }),
        ),
        tool(
            "attach_pdb",
            "Register a matching `.pdb` file for an open PE program (requires write mode). Re-run `analyze_program` with `reanalyze: true` to apply.",
            false,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "path": { "type": "string", "description": "Path to the `.pdb` file." }
                },
                "required": ["path"]
            }),
        ),
        tool(
            "list_debug_types",
            "List types loaded from DWARF/PDB debug info (separate from user-defined types) with optional substring filter.",
            true,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "filter": { "type": "string" },
                    "offset": { "type": "integer", "minimum": 0 },
                    "limit": { "type": "integer", "minimum": 1, "maximum": MAX_LIST_LIMIT }
                }
            }),
        ),
        tool(
            "adopt_debug_type",
            "Copy a named debug-info type into the editable user type table (requires write mode).",
            false,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "name": { "type": "string", "description": "Exact name of the debug type from `list_debug_types`." }
                },
                "required": ["name"]
            }),
        ),
    ]
}

pub(super) fn try_dispatch(
    name: &str,
    args: &Value,
    state: &ServerState,
) -> Option<Result<Value, ToolError>> {
    let res = match name {
        "list_types" => snapshot(args, state).and_then(|s| handle_list_types(args, &s)),
        "get_type" => snapshot(args, state).and_then(|s| handle_get_type(args, &s)),
        "analyze_type_uses" => {
            snapshot(args, state).and_then(|s| handle_analyze_type_uses(args, &s))
        }
        "synthesize_struct" => handle_synthesize_struct(args, state),
        "find_type_uses" => snapshot(args, state).and_then(|s| handle_find_type_uses(args, &s)),
        "list_debug_files" => snapshot(args, state).and_then(|s| handle_list_debug_files(&s)),
        "attach_debug_file" => handle_attach_debug_file(args, state, false),
        "attach_pdb" => handle_attach_debug_file(args, state, true),
        "list_debug_types" => snapshot(args, state).and_then(|s| handle_list_debug_types(args, &s)),
        "adopt_debug_type" => handle_adopt_debug_type(args, state),
        _ => return None,
    };
    Some(res)
}

fn handle_list_types(args: &Value, snap: &ProgramSnapshot) -> Result<Value, ToolError> {
    let after = args
        .get("after")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let limit = clamp_limit(args.get("limit"), DEFAULT_LIST_LIMIT);
    let filter = args
        .get("filter")
        .and_then(Value::as_str)
        .map(|s| s.to_lowercase());

    let mut session = make_session(snap, false);
    let Return::Types(TypeReturn::Types(all)) = session.answer(Call::Types(TypeCall::Types {
        after,
        limit: if filter.is_some() { 4096 } else { limit },
    })) else {
        return Err(ToolError::Failed("unexpected types response".into()));
    };

    let types: Vec<_> = all
        .into_iter()
        .filter(|t| {
            filter
                .as_ref()
                .is_none_or(|needle| t.name.to_lowercase().contains(needle))
        })
        .take(limit as usize)
        .collect();

    Ok(json!({
        "program_id": snap.program_id,
        "types": types,
    }))
}

fn handle_get_type(args: &Value, snap: &ProgramSnapshot) -> Result<Value, ToolError> {
    let name = args
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| ToolError::InvalidParams("`name` must be a string".into()))?;
    let mut session = make_session(snap, false);
    let Return::Types(TypeReturn::Type(found)) =
        session.answer(Call::Types(TypeCall::GetType(name.to_owned())))
    else {
        return Err(ToolError::Failed("unexpected get_type response".into()));
    };
    let Some(def) = found else {
        return Err(ToolError::Failed(format!("type not found: {name}")));
    };
    Ok(json!({
        "program_id": snap.program_id,
        "type": def,
    }))
}

fn handle_analyze_type_uses(args: &Value, snap: &ProgramSnapshot) -> Result<Value, ToolError> {
    let func_start = resolve_function_start(args, snap)?;
    let selector = required_str(args, "selector")?;
    let source = snap.source.as_deref().ok_or_else(|| {
        ToolError::Failed("binary source path is unavailable for struct recovery".into())
    })?;
    let request = DecompileRequest::default();
    let baseline = request
        .run_with_knowledge(source, &snap.program, func_start, Some(&snap.knowledge))
        .map_err(ToolError::Failed)?
        .baseline;
    let table = snap.knowledge.types(&snap.program);
    let accesses = uses::measure(&request, source, &snap.program, &baseline, selector, &table)
        .map_err(ToolError::Failed)?;

    let items: Vec<Value> = accesses
        .iter()
        .map(|a| {
            json!({
                "offset": a.offset,
                "offset_hex": hex(a.offset),
                "size": a.size,
                "type": table.declare(&a.ty, "", kirin_core::types::Spelling::Short),
                "self_link": a.link,
            })
        })
        .collect();

    Ok(json!({
        "program_id": snap.program_id,
        "function": hex(func_start),
        "selector": selector,
        "accesses_count": items.len(),
        "accesses": items,
    }))
}

fn handle_synthesize_struct(args: &Value, state: &ServerState) -> Result<Value, ToolError> {
    if state.is_read_only() {
        return Err(ToolError::ReadOnly);
    }
    let snap = snapshot(args, state)?;
    let func_start = resolve_function_start(args, &snap)?;
    let selector = required_str(args, "selector")?.to_owned();
    let requested_name = args.get("name").and_then(Value::as_str).map(str::to_owned);
    let fill_existing = args
        .get("fill_existing")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let retype_variable = args
        .get("retype_variable")
        .and_then(Value::as_bool)
        .unwrap_or(true);

    let result_info = Arc::new(Mutex::new(None::<Value>));
    let info_slot = Arc::clone(&result_info);

    let revision = state
        .bridge
        .edit_knowledge(
            &snap.program_id,
            Box::new(move |knowledge, program, source| {
                let source = source.as_deref().ok_or_else(|| {
                    "binary source path is unavailable for struct synthesis".to_owned()
                })?;
                let request = DecompileRequest::default();
                let baseline = request
                    .run_with_knowledge(source, &program, func_start, Some(&knowledge))?
                    .baseline;
                let variable = baseline
                    .variables
                    .iter()
                    .find(|v| v.name == selector)
                    .cloned()
                    .ok_or_else(|| format!("Variable `{selector}` not found in function"))?;
                let table = knowledge.types(&program);
                let found = uses::measure(
                    &request,
                    source,
                    &program,
                    &baseline,
                    &variable.name,
                    &table,
                )?;
                if found.is_empty() {
                    return Err(format!(
                        "No constant-offset field accesses observed through `{selector}`"
                    ));
                }

                let (id, def, added_fields, conflicts) = if fill_existing
                    && let Some(ref existing_name) = requested_name
                    && let Some(existing_id) = table.by_name(existing_name)
                {
                    let filled = uses::fill(existing_id, &found, &table, program.layout);
                    let def = filled.def.ok_or_else(|| {
                        if !filled.conflicts.is_empty() {
                            filled.conflicts.join("; ")
                        } else {
                            format!("No new fields to add to `{existing_name}`")
                        }
                    })?;
                    (existing_id, def, filled.added, filled.conflicts)
                } else {
                    let id = table.next_id();
                    let stem = requested_name.unwrap_or_else(|| format!("{}_t", variable.name));
                    let name = table.unused_name(&stem);
                    let def = uses::structure(&name, id, &found, &table, program.layout)
                        .ok_or_else(|| {
                            "Could not synthesize struct fields from accesses".to_owned()
                        })?;
                    let count = match &def.kind {
                        TypeKind::Struct { fields, .. } => fields.len(),
                        _ => 0,
                    };
                    (id, def, count, Vec::new())
                };

                let mut preview_table = (*table).clone();
                preview_table.insert(id, def.clone());
                let c_source = preview_table.to_c(id, program.layout, false);
                let struct_name = def.name.clone();

                let locals = if retype_variable {
                    vec![(
                        variable.clone(),
                        variable.name.clone(),
                        TypeExpr::Pointer(Box::new(TypeExpr::Named(id))),
                    )]
                } else {
                    Vec::new()
                };

                let expected = knowledge.revision();
                let next = knowledge.adopt_type(expected, &program, &baseline, id, def, &locals)?;
                *info_slot.lock().unwrap() = Some(json!({
                    "name": struct_name,
                    "added_fields": added_fields,
                    "conflicts": conflicts,
                    "retyped_variable": retype_variable,
                    "c_source": c_source,
                }));
                Ok(next)
            }),
        )
        .map_err(ToolError::Failed)?;

    let details = result_info.lock().unwrap().take().unwrap_or(Value::Null);
    Ok(json!({
        "program_id": snap.program_id,
        "function": hex(func_start),
        "revision": revision,
        "struct": details,
    }))
}

fn handle_find_type_uses(args: &Value, snap: &ProgramSnapshot) -> Result<Value, ToolError> {
    let name = required_str(args, "name")?;
    let table = snap.knowledge.types(&snap.program);
    let id = table
        .by_name(name)
        .ok_or_else(|| ToolError::Failed(format!("Type `{name}` not found")))?;
    let uses = snap
        .knowledge
        .type_uses(&snap.program, id)
        .map_err(ToolError::Failed)?;

    let referencing_types: Vec<String> = uses
        .types
        .iter()
        .filter_map(|uid| table.get(*uid).map(|d| d.name.clone()))
        .collect();
    let data_ranges: Vec<Value> = uses
        .data
        .iter()
        .map(|r| json!({ "start": hex(r.start), "end": hex(r.end) }))
        .collect();

    Ok(json!({
        "program_id": snap.program_id,
        "type": name,
        "referencing_types": referencing_types,
        "data_ranges": data_ranges,
    }))
}

fn handle_list_debug_files(snap: &ProgramSnapshot) -> Result<Value, ToolError> {
    let avail = snap
        .source
        .as_deref()
        .map(|src| debug::available(&snap.program, src))
        .unwrap_or_default();
    let fmt_debug_file = |f: Option<debug::DebugFile>| match f {
        None => json!({ "status": "none" }),
        Some(debug::DebugFile::Found(path)) => json!({
            "status": "found",
            "path": path.display().to_string(),
        }),
        Some(debug::DebugFile::Missing { name }) => json!({
            "status": "missing",
            "name": name,
        }),
    };
    let debug_file = fmt_debug_file(avail.dwarf_file);
    let pdb = fmt_debug_file(avail.pdb);
    Ok(json!({
        "program_id": snap.program_id,
        "embedded_dwarf": avail.dwarf,
        "debug_file": debug_file,
        "pdb_file": pdb,
        "debug_types_count": snap.program.debug.types.iter().count(),
        "loaded_files": snap.program.debug.files,
    }))
}

fn handle_attach_debug_file(
    args: &Value,
    state: &ServerState,
    is_pdb: bool,
) -> Result<Value, ToolError> {
    if state.is_read_only() {
        return Err(ToolError::ReadOnly);
    }
    let snap = snapshot(args, state)?;
    let source = snap.source.as_deref().ok_or_else(|| {
        ToolError::Failed("binary source path is unavailable for attaching debug info".into())
    })?;
    let path = PathBuf::from(required_str(args, "path")?);
    if !path.is_file() {
        return Err(ToolError::Failed(format!(
            "Debug file not found: {}",
            path.display()
        )));
    }
    if is_pdb {
        debug::choose_pdb(source, &path).map_err(ToolError::Failed)?;
    } else {
        debug::choose_debug_file(source, &path).map_err(ToolError::Failed)?;
    }
    Ok(json!({
        "program_id": snap.program_id,
        "kind": if is_pdb { "pdb" } else { "dwarf" },
        "path": path.display().to_string(),
        "attached": true,
        "note": "Call `analyze_program` with `reanalyze: true` to reload symbols and types from this debug file.",
    }))
}

fn handle_list_debug_types(args: &Value, snap: &ProgramSnapshot) -> Result<Value, ToolError> {
    let filter = args
        .get("filter")
        .and_then(Value::as_str)
        .map(|s| s.to_ascii_lowercase());
    let offset = args.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
    let limit = clamp_limit(args.get("limit"), DEFAULT_LIST_LIMIT) as usize;

    let table = &snap.program.debug.types;
    let mut all: Vec<(kirin_core::types::TypeId, &TypeDef)> = table
        .iter()
        .filter(|(_, def)| {
            filter
                .as_deref()
                .is_none_or(|f| def.name.to_ascii_lowercase().contains(f))
        })
        .collect();
    all.sort_unstable_by_key(|(_, def)| def.name.as_str());

    let total = all.len();
    let items: Vec<Value> = all
        .into_iter()
        .skip(offset)
        .take(limit)
        .map(|(id, def)| {
            let kind = match &def.kind {
                TypeKind::Struct { .. } => "struct",
                TypeKind::Union { .. } => "union",
                TypeKind::Enum { .. } => "enum",
                TypeKind::Typedef { .. } => "typedef",
                TypeKind::Function(_) => "function",
                TypeKind::Opaque { .. } => "opaque",
            };
            json!({
                "name": def.name,
                "kind": kind,
                "size": table.def_size(id, snap.program.layout).ok(),
                "c_source": table.to_c(id, snap.program.layout, false),
            })
        })
        .collect();

    Ok(json!({
        "program_id": snap.program_id,
        "total": total,
        "offset": offset,
        "truncated": offset + items.len() < total,
        "types": items,
    }))
}

fn handle_adopt_debug_type(args: &Value, state: &ServerState) -> Result<Value, ToolError> {
    if state.is_read_only() {
        return Err(ToolError::ReadOnly);
    }
    let snap = snapshot(args, state)?;
    let name = required_str(args, "name")?.to_owned();

    let id = snap
        .program
        .debug
        .types
        .by_name(&name)
        .ok_or_else(|| ToolError::Failed(format!("Debug type `{name}` not found")))?;
    let def = snap
        .program
        .debug
        .types
        .get(id)
        .cloned()
        .ok_or_else(|| ToolError::Failed(format!("Debug type `{name}` not found")))?;
    let c_source = snap
        .program
        .debug
        .types
        .to_c(id, snap.program.layout, false);

    let revision = state
        .bridge
        .edit_knowledge(
            &snap.program_id,
            Box::new(move |knowledge, program, _source| {
                let expected = knowledge.revision();
                let mut adopted = def;
                adopted.provenance = kirin_core::types::Provenance::User;
                knowledge.edit_types(
                    expected,
                    &program,
                    crate::knowledge::action::Action::RunExtension {
                        extension: "MCP".into(),
                        command: "adopt_debug_type".into(),
                    },
                    &[crate::knowledge::types::TypeEdit::Set(id, adopted)],
                )
            }),
        )
        .map_err(ToolError::Failed)?;

    Ok(json!({
        "program_id": snap.program_id,
        "name": name,
        "revision": revision,
        "c_source": c_source,
    }))
}
