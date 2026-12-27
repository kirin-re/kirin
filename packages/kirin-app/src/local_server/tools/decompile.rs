//! Decompilation, stack frames, constant displays, local splits, union overrides, and language settings.

use std::collections::BTreeMap;

use kirin_core::decompiler::{Constant, DisplayAs, OutputLanguage as CoreOutputLanguage, Split};
use kirin_core::types::TypeKind;
use kirin_extension_protocol::{
    Call, Return,
    decompiler::{
        Call as DecompilerCall, DecompileError, DecompileOptions,
        OutputLanguage as ExtOutputLanguage, Return as DecompilerReturn,
    },
};
use serde_json::{Value, json};

use crate::decompile::{DecompileRequest, LocalSplit};

use super::super::{ProgramSnapshot, ServerState};
use super::{
    ToolError, hex, make_session, parse_numeric_optional, required_str, resolve_function_start,
    resolve_optional_address, resolve_required_address, snapshot, tool,
};

pub(super) fn descriptors(program_id_prop: &Value, addr_schema: &Value) -> Vec<Value> {
    vec![
        tool(
            "decompile",
            "Decompile the function at an address into C, Rust, or Go pseudocode, returning code, local variables, call sites, and recovered types.",
            true,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "address": addr_schema,
                    "language": { "type": "string", "enum": ["c", "rust", "go"] },
                    "include_line_map": { "type": "boolean", "default": false }
                },
                "required": ["address"]
            }),
        ),
        tool(
            "get_stack_frame",
            "Inspect the sorted stack frame layout of a function (stack offsets, variable names, selectors, sizes, types, and gaps between slots).",
            true,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "address": addr_schema
                },
                "required": ["address"]
            }),
        ),
        tool(
            "list_constant_displays",
            "List saved constant display overrides in a function and optionally enumerate integer constant tokens available in its decompilation.",
            true,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "address": addr_schema,
                    "include_candidates": { "type": "boolean", "default": true, "description": "Decompile the function to include available constant tokens." }
                },
                "required": ["address"]
            }),
        ),
        tool(
            "set_constant_display",
            "Set or clear how an integer constant is displayed in a function's decompilation (hex, decimal, octal, binary, char, enum, or null to clear). Undoable (requires write mode).",
            false,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "address": addr_schema,
                    "constant_address": addr_schema,
                    "value": { "description": "Constant integer value (hex string or integer)." },
                    "size": { "type": "integer", "minimum": 1, "maximum": 16, "default": 4 },
                    "format": { "type": ["string", "null"], "enum": ["hex", "decimal", "octal", "binary", "char", "enum", null], "description": "Display format, or null to restore default." },
                    "enum_name": { "type": "string", "description": "Required when `format` is \"enum\"." }
                },
                "required": ["address", "constant_address", "value"]
            }),
        ),
        tool(
            "list_local_splits",
            "List saved variable splits in a function and optionally enumerate splittable variable tokens from its decompilation.",
            true,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "address": addr_schema,
                    "include_candidates": { "type": "boolean", "default": true }
                },
                "required": ["address"]
            }),
        ),
        tool(
            "split_local",
            "Split a merged decompiler variable into a separate local at a splittable token site (from `list_local_splits`). Undoable (requires write mode).",
            false,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "address": addr_schema,
                    "split_address": addr_schema,
                    "hash": { "description": "Data-flow hash of the split candidate (hex string or integer from `list_local_splits`)." },
                    "size": { "type": "integer", "minimum": 1 },
                    "at": addr_schema
                },
                "required": ["address", "split_address", "hash", "size"]
            }),
        ),
        tool(
            "list_union_fields",
            "List forced union field overrides in a function and optionally enumerate union access edges from its decompilation.",
            true,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "address": addr_schema,
                    "include_candidates": { "type": "boolean", "default": true }
                },
                "required": ["address"]
            }),
        ),
        tool(
            "force_union_field",
            "Force or clear which field of a union is read at a union access edge (from `list_union_fields`). Pass `field: null` to clear. Undoable (requires write mode).",
            false,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "address": addr_schema,
                    "edge_address": addr_schema,
                    "hash": { "description": "Data-flow hash of the union access edge (hex string or integer from `list_union_fields`)." },
                    "field": {
                        "oneOf": [
                            { "type": "string", "description": "Union field name." },
                            { "type": "integer", "minimum": 0, "description": "0-based field index." },
                            { "type": "null", "description": "Clear forced field." }
                        ]
                    }
                },
                "required": ["address", "edge_address", "hash"]
            }),
        ),
        tool(
            "set_decompiler_language",
            "Persist the preferred decompiler output language (`c`, `rust`, `go`, or `null` for automatic) for a function in project knowledge. Undoable (requires write mode).",
            false,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "address": addr_schema,
                    "language": { "type": ["string", "null"], "enum": ["c", "rust", "go", null] }
                },
                "required": ["address"]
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
        "decompile" => snapshot(args, state).and_then(|s| handle_decompile(args, &s)),
        "get_stack_frame" => snapshot(args, state).and_then(|s| handle_get_stack_frame(args, &s)),
        "list_constant_displays" => {
            snapshot(args, state).and_then(|s| handle_list_constant_displays(args, &s))
        }
        "set_constant_display" => handle_set_constant_display(args, state),
        "list_local_splits" => {
            snapshot(args, state).and_then(|s| handle_list_local_splits(args, &s))
        }
        "split_local" => handle_split_local(args, state),
        "list_union_fields" => {
            snapshot(args, state).and_then(|s| handle_list_union_fields(args, &s))
        }
        "force_union_field" => handle_force_union_field(args, state),
        "set_decompiler_language" => handle_set_decompiler_language(args, state),
        _ => return None,
    };
    Some(res)
}

fn handle_decompile(args: &Value, snap: &ProgramSnapshot) -> Result<Value, ToolError> {
    let address = resolve_required_address(args, "address", snap)?;
    let include_line_map = args
        .get("include_line_map")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let language = match args.get("language").and_then(Value::as_str) {
        None => None,
        Some("c" | "C") => Some(ExtOutputLanguage::C),
        Some("rust" | "Rust") => Some(ExtOutputLanguage::Rust),
        Some("go" | "Go") => Some(ExtOutputLanguage::Go),
        Some(other) => {
            return Err(ToolError::InvalidParams(format!(
                "unsupported decompiler language `{other}` (expected c, rust, or go)"
            )));
        }
    };
    let mut session = make_session(snap, false);
    let Return::Decompiler(DecompilerReturn::Decompiled(result)) =
        session.answer(Call::Decompiler(DecompilerCall::Decompile {
            entry: address,
            options: DecompileOptions {
                language,
                include_tokens: true,
            },
        }))
    else {
        return Err(ToolError::Failed("unexpected decompiler response".into()));
    };

    let decomp = result.map_err(|err| match err {
        DecompileError::NotAFunction => {
            ToolError::Failed(format!("no function at {}", hex(address)))
        }
        DecompileError::Unavailable(msg) | DecompileError::Failed(msg) => ToolError::Failed(msg),
    })?;

    let mut call_sites_map: BTreeMap<u64, Value> = BTreeMap::new();
    for tok in &decomp.tokens {
        if let Some(call) = &tok.call {
            call_sites_map.entry(call.address).or_insert_with(|| {
                json!({
                    "address": hex(call.address),
                    "callee": tok.callee.map(hex),
                    "prototype": call.prototype,
                })
            });
        }
    }

    let mut out = json!({
        "program_id": snap.program_id,
        "entry": hex(decomp.entry),
        "name": decomp.name,
        "language": match decomp.language {
            ExtOutputLanguage::C => "c",
            ExtOutputLanguage::Rust => "rust",
            ExtOutputLanguage::Go => "go",
        },
        "code": decomp.code,
        "variables": decomp.variables.into_iter().map(|v| json!({
            "selector": v.selector,
            "name": v.name,
            "kind": v.kind,
            "type_name": v.type_name,
            "size": v.size,
            "arg_index": v.arg_index,
            "stack_offset": v.stack_offset,
        })).collect::<Vec<_>>(),
        "call_sites": call_sites_map.into_values().collect::<Vec<_>>(),
        "recovered_types": decomp.recovered_types,
        "warnings": decomp.warnings,
    });

    if include_line_map {
        out["line_mappings"] = json!(
            decomp
                .line_mappings
                .into_iter()
                .map(|m| json!({
                    "line": m.line,
                    "addresses": m.addresses.into_iter().map(hex).collect::<Vec<_>>(),
                }))
                .collect::<Vec<_>>()
        );
    }

    Ok(out)
}

fn decompile_for_inspection(
    snap: &ProgramSnapshot,
    function_start: u64,
) -> Result<kirin_core::decompiler::DecompilerOutput, ToolError> {
    let source = snap.source.as_deref().ok_or_else(|| {
        ToolError::Failed("binary source path is unavailable for decompilation".into())
    })?;
    let request = DecompileRequest::default();
    let decomp = request
        .run_with_knowledge(source, &snap.program, function_start, Some(&snap.knowledge))
        .map_err(ToolError::Failed)?;
    Ok(decomp.display)
}

fn handle_get_stack_frame(args: &Value, snap: &ProgramSnapshot) -> Result<Value, ToolError> {
    let func_start = resolve_function_start(args, snap)?;
    let output = decompile_for_inspection(snap, func_start)?;

    let mut slots: Vec<(i64, u64, &kirin_core::decompiler::Variable)> = output
        .variables
        .iter()
        .filter_map(|v| Some((v.stack_offset?, v.size, v)))
        .collect();
    slots.sort_by_key(|(offset, _, _)| *offset);

    let mut out_slots = Vec::with_capacity(slots.len());
    let mut prev_end: Option<i64> = None;
    for (offset, size, var) in &slots {
        let gap_before = prev_end.and_then(|end| (*offset > end).then_some(*offset - end));
        out_slots.push(json!({
            "offset": offset,
            "offset_hex": if *offset < 0 {
                format!("-0x{:x}", offset.unsigned_abs())
            } else {
                format!("+0x{:x}", *offset)
            },
            "size": size,
            "name": var.name,
            "kind": var.kind,
            "type": var.ty,
            "arg_index": var.arg_index,
            "is_parameter": var.arg_index.is_some(),
            "gap_before": gap_before,
        }));
        prev_end = offset.checked_add(*size as i64);
    }

    Ok(json!({
        "program_id": snap.program_id,
        "function": hex(func_start),
        "name": output.name,
        "slots_count": out_slots.len(),
        "slots": out_slots,
    }))
}

fn display_as_json(display: &DisplayAs, snap: &ProgramSnapshot) -> Value {
    match display {
        DisplayAs::Hex => json!({ "format": "hex" }),
        DisplayAs::Decimal => json!({ "format": "decimal" }),
        DisplayAs::Octal => json!({ "format": "octal" }),
        DisplayAs::Binary => json!({ "format": "binary" }),
        DisplayAs::Character => json!({ "format": "char" }),
        DisplayAs::Enumeration(id) => {
            let name = snap
                .knowledge
                .types(&snap.program)
                .get(*id)
                .map(|d| d.name.clone());
            json!({ "format": "enum", "enum_name": name })
        }
    }
}

fn handle_list_constant_displays(args: &Value, snap: &ProgramSnapshot) -> Result<Value, ToolError> {
    let func_start = resolve_function_start(args, snap)?;
    let location = snap.program.location(func_start);
    let saved: Vec<Value> = snap
        .knowledge
        .constant_displays(&location)
        .into_iter()
        .map(|(c, d)| {
            json!({
                "constant_address": hex(c.address),
                "value": hex(c.value),
                "value_dec": c.value,
                "size": c.size,
                "display": display_as_json(&d, snap),
            })
        })
        .collect();

    let include_candidates = args
        .get("include_candidates")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let candidates = if include_candidates && snap.source.is_some() {
        let output = decompile_for_inspection(snap, func_start)?;
        let mut seen = std::collections::BTreeSet::new();
        let mut items = Vec::new();
        for tok in &output.tokens {
            if let Some(c) = tok.constant
                && seen.insert(c)
            {
                let text = output.code.get(tok.range.clone()).unwrap_or("");
                items.push(json!({
                    "constant_address": hex(c.address),
                    "value": hex(c.value),
                    "value_dec": c.value,
                    "size": c.size,
                    "printed": text,
                }));
            }
        }
        Some(items)
    } else {
        None
    };

    Ok(json!({
        "program_id": snap.program_id,
        "function": hex(func_start),
        "saved": saved,
        "candidates": candidates,
    }))
}

fn handle_set_constant_display(args: &Value, state: &ServerState) -> Result<Value, ToolError> {
    if state.is_read_only() {
        return Err(ToolError::ReadOnly);
    }
    let snap = snapshot(args, state)?;
    let func_start = resolve_function_start(args, &snap)?;
    let const_addr = resolve_required_address(args, "constant_address", &snap)?;
    let value = parse_numeric_optional(args, "value")?
        .ok_or_else(|| ToolError::InvalidParams("missing required `value`".into()))?;
    let size = args.get("size").and_then(Value::as_u64).unwrap_or(4) as u32;
    let constant = Constant {
        address: const_addr,
        value,
        size,
    };

    let display = match args.get("format") {
        None | Some(Value::Null) => None,
        Some(Value::String(fmt)) => match fmt.as_str() {
            "hex" => Some(DisplayAs::Hex),
            "decimal" => Some(DisplayAs::Decimal),
            "octal" => Some(DisplayAs::Octal),
            "binary" => Some(DisplayAs::Binary),
            "char" => Some(DisplayAs::Character),
            "enum" => {
                let enum_name = required_str(args, "enum_name")?;
                let table = snap.knowledge.types(&snap.program);
                let id = table.by_name(enum_name).ok_or_else(|| {
                    ToolError::InvalidParams(format!("unknown enum type `{enum_name}`"))
                })?;
                let def = table.get(id).ok_or_else(|| {
                    ToolError::InvalidParams(format!("unknown enum type `{enum_name}`"))
                })?;
                if !matches!(def.kind, TypeKind::Enum { .. }) {
                    return Err(ToolError::InvalidParams(format!(
                        "`{enum_name}` is not an enum type"
                    )));
                }
                Some(DisplayAs::Enumeration(id))
            }
            other => {
                return Err(ToolError::InvalidParams(format!(
                    "unknown format `{other}`"
                )));
            }
        },
        Some(_) => {
            return Err(ToolError::InvalidParams(
                "`format` must be a string or null".into(),
            ));
        }
    };

    let cleared = display.is_none();
    let revision = state
        .bridge
        .edit_knowledge(
            &snap.program_id,
            Box::new(move |knowledge, program, _source| {
                let expected = knowledge.revision();
                let location = program.location(func_start);
                knowledge.display_constant(expected, &program, &location, constant, display)
            }),
        )
        .map_err(ToolError::Failed)?;

    Ok(json!({
        "program_id": snap.program_id,
        "function": hex(func_start),
        "constant_address": hex(const_addr),
        "value": hex(value),
        "cleared": cleared,
        "revision": revision,
    }))
}

fn handle_list_local_splits(args: &Value, snap: &ProgramSnapshot) -> Result<Value, ToolError> {
    let func_start = resolve_function_start(args, snap)?;
    let location = snap.program.location(func_start);
    let saved: Vec<Value> = snap
        .knowledge
        .local_splits(&location)
        .into_iter()
        .map(|s| {
            json!({
                "split_address": hex(s.address),
                "hash": hex(s.hash),
                "size": s.size,
            })
        })
        .collect();

    let include_candidates = args
        .get("include_candidates")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let candidates = if include_candidates && snap.source.is_some() {
        let output = decompile_for_inspection(snap, func_start)?;
        let mut seen = std::collections::BTreeSet::new();
        let mut items = Vec::new();
        for tok in &output.tokens {
            if let Some(split) = tok.split
                && seen.insert((split, tok.address))
            {
                let var = tok.variable.and_then(|idx| output.variables.get(idx));
                items.push(json!({
                    "split_address": hex(split.address),
                    "hash": hex(split.hash),
                    "size": split.size,
                    "at": hex(tok.address.unwrap_or(split.address)),
                    "variable": var.map(|v| &v.name),
                    "name": var.map(|v| &v.name),
                }));
            }
        }
        Some(items)
    } else {
        None
    };

    Ok(json!({
        "program_id": snap.program_id,
        "function": hex(func_start),
        "saved": saved,
        "candidates": candidates,
    }))
}

fn handle_split_local(args: &Value, state: &ServerState) -> Result<Value, ToolError> {
    if state.is_read_only() {
        return Err(ToolError::ReadOnly);
    }
    let snap = snapshot(args, state)?;
    let func_start = resolve_function_start(args, &snap)?;
    let split_address = resolve_required_address(args, "split_address", &snap)?;
    let hash = parse_numeric_optional(args, "hash")?
        .ok_or_else(|| ToolError::InvalidParams("missing required `hash`".into()))?;
    let size = args
        .get("size")
        .and_then(Value::as_u64)
        .ok_or_else(|| ToolError::InvalidParams("missing required integer `size`".into()))?
        as u32;
    let at = resolve_optional_address(args, "at", &snap)?.unwrap_or(split_address);
    let split = Split {
        address: split_address,
        hash,
        size,
    };

    let revision = state
        .bridge
        .edit_knowledge(
            &snap.program_id,
            Box::new(move |knowledge, program, source| {
                let source = source.as_deref().ok_or_else(|| {
                    "binary source path is unavailable for variable splitting".to_owned()
                })?;
                let request = DecompileRequest::default();
                let baseline = request
                    .run_with_knowledge(source, &program, func_start, Some(&knowledge))?
                    .baseline;
                let (next, _) = request.split_local(
                    source,
                    &program,
                    &knowledge,
                    LocalSplit {
                        baseline: &baseline,
                        split,
                        at,
                    },
                )?;
                Ok(next)
            }),
        )
        .map_err(ToolError::Failed)?;

    Ok(json!({
        "program_id": snap.program_id,
        "function": hex(func_start),
        "split_address": hex(split_address),
        "hash": hex(hash),
        "revision": revision,
    }))
}

fn handle_list_union_fields(args: &Value, snap: &ProgramSnapshot) -> Result<Value, ToolError> {
    let func_start = resolve_function_start(args, snap)?;
    let location = snap.program.location(func_start);
    let saved: Vec<Value> = snap
        .knowledge
        .union_fields(&location)
        .into_iter()
        .map(|f| {
            json!({
                "edge_address": hex(f.address),
                "hash": hex(f.hash),
                "union": f.union,
                "field_index": f.field,
            })
        })
        .collect();

    let include_candidates = args
        .get("include_candidates")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let candidates = if include_candidates && snap.source.is_some() {
        let output = decompile_for_inspection(snap, func_start)?;
        let mut seen = std::collections::BTreeSet::new();
        let mut items = Vec::new();
        for tok in &output.tokens {
            if let Some(edge) = &tok.union_edge
                && seen.insert((edge.address, edge.hash))
            {
                items.push(json!({
                    "edge_address": hex(edge.address),
                    "hash": hex(edge.hash),
                    "union": edge.union,
                    "fields": edge.fields,
                }));
            }
        }
        Some(items)
    } else {
        None
    };

    Ok(json!({
        "program_id": snap.program_id,
        "function": hex(func_start),
        "saved": saved,
        "candidates": candidates,
    }))
}

fn handle_force_union_field(args: &Value, state: &ServerState) -> Result<Value, ToolError> {
    if state.is_read_only() {
        return Err(ToolError::ReadOnly);
    }
    let snap = snapshot(args, state)?;
    let func_start = resolve_function_start(args, &snap)?;
    let edge_address = resolve_required_address(args, "edge_address", &snap)?;
    let hash = parse_numeric_optional(args, "hash")?
        .ok_or_else(|| ToolError::InvalidParams("missing required `hash`".into()))?;

    let field_arg = args.get("field").cloned();
    let revision = state
        .bridge
        .edit_knowledge(
            &snap.program_id,
            Box::new(move |knowledge, program, source| {
                let source = source.as_deref().ok_or_else(|| {
                    "binary source path is unavailable for union field inspection".to_owned()
                })?;
                let output = DecompileRequest::default()
                    .run_with_knowledge(source, &program, func_start, Some(&knowledge))?
                    .display;
                let edge = output
                    .tokens
                    .iter()
                    .find_map(|tok| {
                        tok.union_edge
                            .as_ref()
                            .filter(|e| e.address == edge_address && e.hash == hash)
                            .cloned()
                    })
                    .ok_or_else(|| {
                        format!(
                            "No union access edge found at {} with hash {}",
                            hex(edge_address),
                            hex(hash)
                        )
                    })?;

                let forced = match field_arg {
                    None | Some(Value::Null) => None,
                    Some(Value::Number(n)) => {
                        let idx = n.as_u64().ok_or_else(|| {
                            "union `field` index must be a non-negative integer".to_owned()
                        })? as usize;
                        if idx >= edge.fields.len() {
                            return Err(format!(
                                "union `{}` has {} fields (requested index {idx})",
                                edge.union,
                                edge.fields.len()
                            ));
                        }
                        Some(edge.force(idx))
                    }
                    Some(Value::String(name)) => {
                        let idx = edge.fields.iter().position(|f| f == &name).ok_or_else(|| {
                            format!(
                                "union `{}` has no field `{name}` (available: {})",
                                edge.union,
                                edge.fields.join(", ")
                            )
                        })?;
                        Some(edge.force(idx))
                    }
                    Some(_) => {
                        return Err("`field` must be a field name, index, or null".to_owned());
                    }
                };

                let expected = knowledge.revision();
                let location = program.location(func_start);
                knowledge.force_union_field(expected, &program, &location, &edge, forced)
            }),
        )
        .map_err(ToolError::Failed)?;

    Ok(json!({
        "program_id": snap.program_id,
        "function": hex(func_start),
        "edge_address": hex(edge_address),
        "hash": hex(hash),
        "revision": revision,
    }))
}

fn handle_set_decompiler_language(args: &Value, state: &ServerState) -> Result<Value, ToolError> {
    if state.is_read_only() {
        return Err(ToolError::ReadOnly);
    }
    let snap = snapshot(args, state)?;
    let func_start = resolve_function_start(args, &snap)?;
    let language = match args.get("language") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => match s.trim().to_ascii_lowercase().as_str() {
            "c" => Some(CoreOutputLanguage::C),
            "rust" => Some(CoreOutputLanguage::Rust),
            "go" => Some(CoreOutputLanguage::Go),
            other => {
                return Err(ToolError::InvalidParams(format!(
                    "unknown decompiler language `{other}` (use c, rust, go, or null)"
                )));
            }
        },
        Some(_) => {
            return Err(ToolError::InvalidParams(
                "`language` must be \"c\", \"rust\", \"go\", or null".into(),
            ));
        }
    };
    let lang_label = language.map(|l| l.id().to_owned());
    let revision = state
        .bridge
        .edit_knowledge(
            &snap.program_id,
            Box::new(move |knowledge, program, _source| {
                let expected = knowledge.revision();
                knowledge.edit_decompiler_language(expected, &program, func_start, language)
            }),
        )
        .map_err(ToolError::Failed)?;

    Ok(json!({
        "program_id": snap.program_id,
        "function": hex(func_start),
        "language": lang_label,
        "revision": revision,
    }))
}
