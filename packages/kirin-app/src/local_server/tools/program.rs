//! Program metadata, functions, CFG, disassembly, xrefs, symbols, and session edits.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use kirin_extension_protocol::{
    Call, Return,
    annotations::{AnnotationKind, Call as AnnotationCall, Return as AnnotationReturn},
    data::{Call as DataCall, Classification, Return as DataReturn},
    decompiler::{Call as DecompilerCall, Return as DecompilerReturn},
    functions::{Call as FunctionCall, Return as FunctionReturn},
    instructions::{Call as InstructionCall, Return as InstructionReturn},
    program::{Call as ProgramCall, Return as ProgramReturn},
    references::{Call as ReferenceCall, Return as ReferenceReturn},
    types::{Call as TypeCall, Return as TypeReturn},
};
use serde_json::{Value, json};

use crate::extensions::Session;
use crate::knowledge::Prototype;
use crate::pcode::Pcode;
use crate::types::c;

use super::super::{ProgramSnapshot, ServerState};
use super::{
    DEFAULT_LIST_LIMIT, MAX_CALL_GRAPH_DEPTH, MAX_CALL_GRAPH_NODES, MAX_LIST_LIMIT, ToolError,
    call_error, clamp_limit, commit_session, hex, is_auto_function_name, make_session,
    parse_data_type, parse_numeric_optional, resolve_function_start, resolve_optional_address,
    resolve_required_address, snapshot, tool,
};

pub(super) fn descriptors(program_id_prop: &Value, addr_schema: &Value) -> Vec<Value> {
    vec![
        tool(
            "program_info",
            "Get program metadata (architecture, pointer size, endianness, entry point, counts) and mapped memory regions.",
            true,
            false,
            json!({ "type": "object", "properties": { "program_id": program_id_prop } }),
        ),
        tool(
            "list_imports",
            "List imported symbols with library names and resolved stub/slot addresses (ready for xrefs).",
            true,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "filter": { "type": "string", "description": "Optional substring filter on symbol name" },
                    "library": { "type": "string", "description": "Optional substring filter on library name" },
                    "offset": { "type": "integer", "minimum": 0 },
                    "limit": { "type": "integer", "minimum": 1, "maximum": MAX_LIST_LIMIT }
                }
            }),
        ),
        tool(
            "list_exports",
            "List exported symbols with addresses and symbol kinds.",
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
            "list_peripherals",
            "List memory-mapped peripheral registers (for firmware/embedded images).",
            true,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "filter": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": MAX_LIST_LIMIT }
                }
            }),
        ),
        tool(
            "list_functions",
            "List functions with optional name filter, unnamed-only filter, and sorting by address, size, or incoming xref count.",
            true,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "start": addr_schema,
                    "limit": { "type": "integer", "minimum": 1, "maximum": MAX_LIST_LIMIT },
                    "filter": { "type": "string", "description": "Optional substring filter on function name" },
                    "unnamed_only": { "type": "boolean", "description": "Only return functions with auto-generated placeholder names (FUN_/sub_)" },
                    "sort": { "type": "string", "enum": ["address", "size", "xrefs"], "default": "address" }
                }
            }),
        ),
        tool(
            "get_function",
            "Get details for the function containing an address: bounds, signature, noreturn flag, basic blocks, and comment.",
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
            "function_overview",
            "Compact triage summary of a function: signature, size, comment, direct callers, direct callees, and referenced strings/globals.",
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
            "get_cfg",
            "Return the full control-flow graph of a function: basic blocks, directed edges (with labels such as `true`, `false`, `jump`), and optional per-block disassembly.",
            true,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "address": addr_schema,
                    "include_instructions": { "type": "boolean", "default": false, "description": "Include decoded instructions inside each basic block." }
                },
                "required": ["address"]
            }),
        ),
        tool(
            "call_graph",
            "Explore multi-hop callers/callees around a function (up to depth 4) OR find a shortest call path from `address` to `target`.",
            true,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "address": addr_schema,
                    "target": addr_schema,
                    "direction": { "type": "string", "enum": ["both", "callers", "callees"], "default": "both" },
                    "depth": { "type": "integer", "minimum": 1, "maximum": MAX_CALL_GRAPH_DEPTH, "default": 2 }
                },
                "required": ["address"]
            }),
        ),
        tool(
            "disassemble",
            "Disassemble instructions starting at an address or for an entire function, with resolved symbol names, comments, and optional SLEIGH raw P-code.",
            true,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "function": addr_schema,
                    "start": addr_schema,
                    "limit": { "type": "integer", "minimum": 1, "maximum": MAX_LIST_LIMIT },
                    "include_pcode": { "type": "boolean", "description": "Include lifted SLEIGH raw P-code operations for each instruction" }
                }
            }),
        ),
        tool(
            "xrefs",
            "Get incoming and/or outgoing cross-references for an address or symbol with resolved names.",
            true,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "address": addr_schema,
                    "direction": { "type": "string", "enum": ["both", "to", "from"], "default": "both" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": MAX_LIST_LIMIT }
                },
                "required": ["address"]
            }),
        ),
        tool(
            "search_symbols",
            "Search functions, data items, labels, annotations, and mapped addresses.",
            true,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "query": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": MAX_LIST_LIMIT }
                },
                "required": ["query"]
            }),
        ),
        tool(
            "search_instructions",
            "Search decoded instructions by mnemonic, operand substring, or immediate constant (e.g. mnemonic=\"svc\" or immediate=\"0x67452301\").",
            true,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "mnemonic": { "type": "string" },
                    "operands": { "type": "string" },
                    "immediate": addr_schema,
                    "limit": { "type": "integer", "minimum": 1, "maximum": MAX_LIST_LIMIT }
                }
            }),
        ),
        tool(
            "list_annotations",
            "List user-created renames, address comments, and function comments in the project.",
            true,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "kind": { "type": "string", "enum": ["all", "name", "comment", "function_comment"], "default": "all" },
                    "filter": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": MAX_LIST_LIMIT }
                }
            }),
        ),
        tool(
            "edit_function",
            "Edit an existing function's extent (`end`), `noreturn` flag, `isa` (`arm`/`thumb`), `name`, or C `prototype` in one atomic undoable step (requires write mode).",
            false,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "address": addr_schema,
                    "end": { "description": "New exclusive end address (hex string or integer), or null to clear override." },
                    "noreturn": { "type": ["boolean", "null"] },
                    "isa": { "type": ["string", "null"], "enum": ["arm", "thumb", null] },
                    "name": { "type": "string" },
                    "prototype": { "type": ["string", "null"], "description": "C prototype string, or null to clear saved signature." }
                },
                "required": ["address"]
            }),
        ),
        tool(
            "rename",
            "Rename a symbol/function at an address, or rename a decompiler local variable (when `selector` is provided). Undoable with Ctrl+Z.",
            false,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "address": addr_schema,
                    "name": { "type": "string", "description": "New name (empty string clears a user rename)" },
                    "selector": { "type": "string", "description": "Optional decompiler variable selector (from decompile output) to rename a local/parameter in the function at `address`" }
                },
                "required": ["address", "name"]
            }),
        ),
        tool(
            "set_comment",
            "Set or clear a comment at an address, on a function header, or on a decompiler local variable.",
            false,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "address": addr_schema,
                    "comment": { "type": "string" },
                    "kind": { "type": "string", "enum": ["address", "function", "local"], "default": "address" },
                    "selector": { "type": "string", "description": "Required when kind is \"local\"" }
                },
                "required": ["address", "comment"]
            }),
        ),
        tool(
            "set_signature",
            "Set a C function prototype/signature for the function at `address` (e.g. \"int parse(const char *buf, size_t len)\").",
            false,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "address": addr_schema,
                    "prototype": { "type": "string" }
                },
                "required": ["address", "prototype"]
            }),
        ),
        tool(
            "set_call_signature",
            "Override or clear the C prototype at a specific call site inside a function (useful for indirect calls, vtables, and variadic functions).",
            false,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "address": addr_schema,
                    "call_address": addr_schema,
                    "prototype": { "type": ["string", "null"], "description": "C prototype string, or null to clear" }
                },
                "required": ["address", "call_address"]
            }),
        ),
        tool(
            "set_noreturn",
            "Mark or unmark the function at `address` as never returning (fixes CFG and decompilation for callers of abort/panic/exit wrappers).",
            false,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "address": addr_schema,
                    "noreturn": { "type": "boolean" }
                },
                "required": ["address", "noreturn"]
            }),
        ),
        tool(
            "set_local_type",
            "Set or clear the C type of a decompiler local variable or parameter in the function at `address`.",
            false,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "address": addr_schema,
                    "selector": { "type": "string" },
                    "c_type": { "type": ["string", "null"], "description": "C type string, or null to clear" }
                },
                "required": ["address", "selector"]
            }),
        ),
        tool(
            "define_types",
            "Parse and define C struct, union, enum, or typedef declarations in the project type table.",
            false,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "c_source": { "type": "string" }
                },
                "required": ["c_source"]
            }),
        ),
        tool(
            "remove_type",
            "Remove a named user type from the project type table (fails if still referenced).",
            false,
            true,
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
            "classify_data",
            "Define typed data at an address (u8/u16/u32/u64/i8/i16/i32/i64/f32/f64/ptr/ascii/utf8/utf16/utf32 or a named struct type), or classify a range as code/undefined.",
            false,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "address": addr_schema,
                    "kind": { "type": "string" },
                    "count": { "type": "integer", "minimum": 1 },
                    "length": { "type": "integer", "minimum": 1 }
                },
                "required": ["address", "kind"]
            }),
        ),
        tool(
            "create_function",
            "Create a function starting at `address` with an optional end address and name.",
            false,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "address": addr_schema,
                    "end": addr_schema,
                    "name": { "type": "string" }
                },
                "required": ["address"]
            }),
        ),
        tool(
            "delete_function",
            "Delete the function starting at `address`.",
            false,
            true,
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
            "batch_edit",
            "Apply multiple write operations (rename, set_comment, set_signature, set_call_signature, set_noreturn, set_local_type, define_types, remove_type, classify_data, create_function, delete_function) atomically as a single undoable transaction.",
            false,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "operations": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": { "op": { "type": "string" } },
                            "required": ["op"]
                        }
                    }
                },
                "required": ["operations"]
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
        "program_info" => snapshot(args, state).and_then(|s| handle_program_info(&s)),
        "list_imports" => snapshot(args, state).and_then(|s| handle_list_imports(args, &s)),
        "list_exports" => snapshot(args, state).and_then(|s| handle_list_exports(args, &s)),
        "list_peripherals" => snapshot(args, state).and_then(|s| handle_list_peripherals(args, &s)),
        "list_functions" => snapshot(args, state).and_then(|s| handle_list_functions(args, &s)),
        "get_function" => snapshot(args, state).and_then(|s| handle_get_function(args, &s)),
        "function_overview" => {
            snapshot(args, state).and_then(|s| handle_function_overview(args, &s))
        }
        "get_cfg" => snapshot(args, state).and_then(|s| handle_get_cfg(args, &s)),
        "call_graph" => snapshot(args, state).and_then(|s| handle_call_graph(args, &s)),
        "disassemble" => snapshot(args, state).and_then(|s| handle_disassemble(args, &s, state)),
        "xrefs" => snapshot(args, state).and_then(|s| handle_xrefs(args, &s)),
        "search_symbols" => snapshot(args, state).and_then(|s| handle_search_symbols(args, &s)),
        "search_instructions" => {
            snapshot(args, state).and_then(|s| handle_search_instructions(args, &s))
        }
        "list_annotations" => snapshot(args, state).and_then(|s| handle_list_annotations(args, &s)),
        "edit_function" => handle_edit_function(args, state),
        "rename" | "set_comment" | "set_signature" | "set_call_signature" | "set_noreturn"
        | "set_local_type" | "define_types" | "remove_type" | "classify_data"
        | "create_function" | "delete_function" => {
            if state.is_read_only() {
                return Some(Err(ToolError::ReadOnly));
            }
            snapshot(args, state).and_then(|snap| {
                let mut session = make_session(&snap, true);
                let outcome = apply_write_op(name, args, &snap, &mut session)?;
                commit_session(&snap.program_id, session, outcome, state)
            })
        }
        "batch_edit" => {
            if state.is_read_only() {
                return Some(Err(ToolError::ReadOnly));
            }
            snapshot(args, state).and_then(|snap| {
                let ops = args
                    .get("operations")
                    .and_then(Value::as_array)
                    .ok_or_else(|| {
                        ToolError::InvalidParams("`operations` must be an array".into())
                    })?;
                let mut session = make_session(&snap, true);
                let mut results = Vec::with_capacity(ops.len());
                for (index, item) in ops.iter().enumerate() {
                    let op = item.get("op").and_then(Value::as_str).ok_or_else(|| {
                        ToolError::InvalidParams(format!("operations[{index}] missing string `op`"))
                    })?;
                    let res =
                        apply_write_op(op, item, &snap, &mut session).map_err(|err| match err {
                            ToolError::InvalidParams(msg) => ToolError::InvalidParams(format!(
                                "operations[{index}] ({op}): {msg}"
                            )),
                            ToolError::Failed(msg) => {
                                ToolError::Failed(format!("operations[{index}] ({op}): {msg}"))
                            }
                            other => other,
                        })?;
                    results.push(res);
                }
                commit_session(
                    &snap.program_id,
                    session,
                    json!({ "results": results }),
                    state,
                )
            })
        }
        _ => return None,
    };
    Some(res)
}

fn handle_program_info(snap: &ProgramSnapshot) -> Result<Value, ToolError> {
    let mut session = make_session(snap, false);
    let Return::Program(ProgramReturn::Info(info)) =
        session.answer(Call::Program(ProgramCall::Info))
    else {
        return Err(ToolError::Failed("unexpected program info response".into()));
    };
    let Return::Program(ProgramReturn::Regions(regions)) =
        session.answer(Call::Program(ProgramCall::Regions))
    else {
        return Err(ToolError::Failed("unexpected regions response".into()));
    };
    let regions_json: Vec<Value> = regions
        .into_iter()
        .map(|r| {
            json!({
                "name": r.name,
                "start": hex(r.range.start),
                "end": hex(r.range.end),
                "size": r.range.end.saturating_sub(r.range.start),
                "permissions": format!(
                    "{}{}{}",
                    if r.readable { 'r' } else { '-' },
                    if r.writable { 'w' } else { '-' },
                    if r.executable { 'x' } else { '-' },
                ),
            })
        })
        .collect();
    Ok(json!({
        "program_id": snap.program_id,
        "name": info.name,
        "architecture": info.architecture,
        "language": info.language,
        "pointer_size": info.pointer_size,
        "endianness": if info.big_endian { "big" } else { "little" },
        "entry": hex(info.entry),
        "function_count": snap.program.functions.len(),
        "instruction_count": snap.program.instructions.len(),
        "data_count": snap.program.data.len(),
        "import_count": snap.program.linkage.imports.len(),
        "export_count": snap.program.linkage.exports.len(),
        "peripheral_count": snap.program.peripheral_registers.len(),
        "regions": regions_json,
    }))
}

fn handle_list_imports(args: &Value, snap: &ProgramSnapshot) -> Result<Value, ToolError> {
    let filter = args
        .get("filter")
        .and_then(Value::as_str)
        .map(|s| s.to_lowercase());
    let library = args
        .get("library")
        .and_then(Value::as_str)
        .map(|s| s.to_lowercase());
    let offset = args.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
    let limit = clamp_limit(args.get("limit"), DEFAULT_LIST_LIMIT) as usize;

    let mut session = make_session(snap, false);
    let Return::Program(ProgramReturn::Imports(all)) =
        session.answer(Call::Program(ProgramCall::Imports))
    else {
        return Err(ToolError::Failed("unexpected imports response".into()));
    };

    let filtered: Vec<_> = all
        .into_iter()
        .filter(|imp| {
            let name_ok = filter.as_ref().is_none_or(|needle| {
                imp.name.to_lowercase().contains(needle)
                    || imp
                        .demangled
                        .as_deref()
                        .is_some_and(|d| d.to_lowercase().contains(needle))
            });
            let lib_ok = library.as_ref().is_none_or(|needle| {
                imp.library
                    .as_deref()
                    .is_some_and(|l| l.to_lowercase().contains(needle))
            });
            name_ok && lib_ok
        })
        .collect();

    let total = filtered.len();
    let page: Vec<Value> = filtered
        .into_iter()
        .skip(offset)
        .take(limit)
        .map(|imp| {
            json!({
                "name": imp.name,
                "demangled": imp.demangled,
                "library": imp.library,
                "kind": format!("{:?}", imp.kind),
                "address": imp.address.map(hex),
                "slot": imp.slot.map(hex),
                "stub": imp.stub.map(hex),
            })
        })
        .collect();

    Ok(json!({
        "program_id": snap.program_id,
        "total": total,
        "offset": offset,
        "imports": page,
        "truncated": offset + page.len() < total,
    }))
}

fn handle_list_exports(args: &Value, snap: &ProgramSnapshot) -> Result<Value, ToolError> {
    let filter = args
        .get("filter")
        .and_then(Value::as_str)
        .map(|s| s.to_lowercase());
    let offset = args.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
    let limit = clamp_limit(args.get("limit"), DEFAULT_LIST_LIMIT) as usize;

    let mut session = make_session(snap, false);
    let Return::Program(ProgramReturn::Exports(all)) =
        session.answer(Call::Program(ProgramCall::Exports))
    else {
        return Err(ToolError::Failed("unexpected exports response".into()));
    };

    let filtered: Vec<_> = all
        .into_iter()
        .filter(|exp| {
            filter.as_ref().is_none_or(|needle| {
                exp.name.to_lowercase().contains(needle)
                    || exp
                        .demangled
                        .as_deref()
                        .is_some_and(|d| d.to_lowercase().contains(needle))
            })
        })
        .collect();

    let total = filtered.len();
    let page: Vec<Value> = filtered
        .into_iter()
        .skip(offset)
        .take(limit)
        .map(|exp| {
            json!({
                "name": exp.name,
                "demangled": exp.demangled,
                "address": hex(exp.address),
                "kind": format!("{:?}", exp.kind),
            })
        })
        .collect();

    Ok(json!({
        "program_id": snap.program_id,
        "total": total,
        "offset": offset,
        "exports": page,
        "truncated": offset + page.len() < total,
    }))
}

fn handle_list_peripherals(args: &Value, snap: &ProgramSnapshot) -> Result<Value, ToolError> {
    let filter = args
        .get("filter")
        .and_then(Value::as_str)
        .map(|s| s.to_lowercase());
    let limit = clamp_limit(args.get("limit"), DEFAULT_LIST_LIMIT) as usize;

    let mut session = make_session(snap, false);
    let Return::Program(ProgramReturn::Peripherals(all)) =
        session.answer(Call::Program(ProgramCall::Peripherals))
    else {
        return Err(ToolError::Failed("unexpected peripherals response".into()));
    };

    let items: Vec<Value> = all
        .into_iter()
        .filter(|reg| {
            filter
                .as_ref()
                .is_none_or(|needle| reg.name.to_lowercase().contains(needle))
        })
        .take(limit)
        .map(|reg| {
            json!({
                "name": reg.name,
                "address": hex(reg.address),
                "size": reg.size,
            })
        })
        .collect();

    Ok(json!({
        "program_id": snap.program_id,
        "peripherals": items,
    }))
}

fn handle_list_functions(args: &Value, snap: &ProgramSnapshot) -> Result<Value, ToolError> {
    let start = resolve_optional_address(args, "start", snap)?.unwrap_or(0);
    let limit = clamp_limit(args.get("limit"), DEFAULT_LIST_LIMIT);
    let filter = args
        .get("filter")
        .and_then(Value::as_str)
        .map(|s| s.to_lowercase());
    let unnamed_only = args
        .get("unnamed_only")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let sort = args
        .get("sort")
        .and_then(Value::as_str)
        .unwrap_or("address");

    let mut session = make_session(snap, false);
    let mut collected = Vec::new();
    let mut cursor = start;
    let need_full_scan = filter.is_some() || unnamed_only || sort != "address";

    loop {
        let batch_limit = if need_full_scan {
            4096
        } else {
            limit.saturating_add(1)
        };
        let Return::Functions(FunctionReturn::Functions(page)) =
            session.answer(Call::Functions(FunctionCall::Functions {
                start: cursor,
                limit: batch_limit,
            }))
        else {
            break;
        };
        if page.is_empty() {
            break;
        }
        let page_len = page.len();
        let last_entry = page.last().map(|f| f.entry).unwrap_or(cursor);
        for func in page {
            if unnamed_only && !is_auto_function_name(&func.name) {
                continue;
            }
            if let Some(needle) = &filter
                && !func.name.to_lowercase().contains(needle)
            {
                continue;
            }
            let size = func.extent.end.saturating_sub(func.extent.start);
            let xref_count = snap.references.incoming(func.entry).len();
            collected.push((func, size, xref_count));
            if !need_full_scan && collected.len() > limit as usize {
                break;
            }
        }
        if (!need_full_scan && collected.len() > limit as usize) || (page_len as u32) < batch_limit
        {
            break;
        }
        let Some(next) = last_entry.checked_add(1) else {
            break;
        };
        cursor = next;
    }

    match sort {
        "address" => {}
        "size" => collected.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.entry.cmp(&b.0.entry))),
        "xrefs" => collected.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.entry.cmp(&b.0.entry))),
        other => {
            return Err(ToolError::InvalidParams(format!(
                "unsupported sort `{other}` (expected address, size, or xrefs)"
            )));
        }
    }

    let truncated = collected.len() > limit as usize;
    let items: Vec<Value> = collected
        .into_iter()
        .take(limit as usize)
        .map(|(func, size, xref_count)| {
            json!({
                "entry": hex(func.entry),
                "end": hex(func.extent.end),
                "size": size,
                "name": func.name,
                "noreturn": func.noreturn,
                "xref_count": xref_count,
            })
        })
        .collect();

    Ok(json!({
        "program_id": snap.program_id,
        "functions": items,
        "truncated": truncated,
    }))
}

fn handle_get_function(args: &Value, snap: &ProgramSnapshot) -> Result<Value, ToolError> {
    let address = resolve_required_address(args, "address", snap)?;
    let mut session = make_session(snap, false);
    let Return::Functions(FunctionReturn::Function(Some(func))) =
        session.answer(Call::Functions(FunctionCall::FunctionAt(address)))
    else {
        return Err(ToolError::Failed(format!(
            "no function contains address {}",
            hex(address)
        )));
    };
    let signature = match session.answer(Call::Functions(FunctionCall::Signature(func.entry))) {
        Return::Functions(FunctionReturn::Signature(sig)) => sig,
        _ => None,
    };
    let blocks = match session.answer(Call::Functions(FunctionCall::FunctionBlocks(func.entry))) {
        Return::Functions(FunctionReturn::Blocks(b)) => b,
        _ => Vec::new(),
    };
    let comment = match session.answer(Call::Annotations(AnnotationCall::Annotation {
        address: func.entry,
        kind: AnnotationKind::FunctionComment,
    })) {
        Return::Annotations(AnnotationReturn::Annotation(c)) => c,
        _ => None,
    };
    Ok(json!({
        "program_id": snap.program_id,
        "entry": hex(func.entry),
        "end": hex(func.extent.end),
        "size": func.extent.end.saturating_sub(func.extent.start),
        "name": func.name,
        "noreturn": func.noreturn,
        "signature": signature,
        "comment": comment,
        "blocks": blocks.into_iter().map(|b| json!({
            "start": hex(b.start),
            "end": hex(b.end),
        })).collect::<Vec<_>>(),
    }))
}

fn handle_function_overview(args: &Value, snap: &ProgramSnapshot) -> Result<Value, ToolError> {
    let address = resolve_required_address(args, "address", snap)?;
    let mut session = make_session(snap, false);
    let Return::Functions(FunctionReturn::Function(Some(func))) =
        session.answer(Call::Functions(FunctionCall::FunctionAt(address)))
    else {
        return Err(ToolError::Failed(format!(
            "no function contains address {}",
            hex(address)
        )));
    };

    let signature = match session.answer(Call::Functions(FunctionCall::Signature(func.entry))) {
        Return::Functions(FunctionReturn::Signature(sig)) => sig,
        _ => None,
    };
    let comment = match session.answer(Call::Annotations(AnnotationCall::Annotation {
        address: func.entry,
        kind: AnnotationKind::FunctionComment,
    })) {
        Return::Annotations(AnnotationReturn::Annotation(c)) => c,
        _ => None,
    };
    let callers = match session.answer(Call::Functions(FunctionCall::Callers(func.entry))) {
        Return::Functions(FunctionReturn::Addresses(a)) => a,
        _ => Vec::new(),
    };
    let callees = match session.answer(Call::Functions(FunctionCall::Callees(func.entry))) {
        Return::Functions(FunctionReturn::Addresses(a)) => a,
        _ => Vec::new(),
    };

    let blocks = match session.answer(Call::Functions(FunctionCall::FunctionBlocks(func.entry))) {
        Return::Functions(FunctionReturn::Blocks(b)) => b,
        _ => vec![func.extent.clone()],
    };
    let mut referenced_strings = Vec::new();
    let mut referenced_data = Vec::new();
    let mut seen_targets = BTreeSet::new();
    for block in &blocks {
        for r in snap.references.outgoing_in(block.start..block.end) {
            if !seen_targets.insert(r.target) {
                continue;
            }
            if let Some(data) = snap.program.data_at(r.target) {
                if let kirin_core::data::DataType::String(enc) = data.kind {
                    referenced_strings.push(json!({
                        "address": hex(data.address),
                        "text": enc.text(&data.bytes, snap.program.layout),
                    }));
                } else {
                    referenced_data.push(json!({
                        "address": hex(data.address),
                        "label": crate::symbols::name(&snap.program, Some(&snap.knowledge), data.address)
                            .unwrap_or(&data.label),
                        "display": data.display,
                    }));
                }
            }
        }
    }

    let fmt_addr = |addr: u64| {
        json!({
            "address": hex(addr),
            "name": crate::symbols::destination(&snap.program, Some(&snap.knowledge), addr),
        })
    };

    Ok(json!({
        "program_id": snap.program_id,
        "entry": hex(func.entry),
        "end": hex(func.extent.end),
        "size": func.extent.end.saturating_sub(func.extent.start),
        "name": func.name,
        "noreturn": func.noreturn,
        "signature": signature,
        "comment": comment,
        "callers": callers.into_iter().map(fmt_addr).collect::<Vec<_>>(),
        "callees": callees.into_iter().map(fmt_addr).collect::<Vec<_>>(),
        "referenced_strings": referenced_strings,
        "referenced_data": referenced_data,
    }))
}

fn handle_get_cfg(args: &Value, snap: &ProgramSnapshot) -> Result<Value, ToolError> {
    let func_start = resolve_function_start(args, snap)?;
    let func = snap
        .program
        .functions
        .starting_at(func_start)
        .ok_or_else(|| ToolError::Failed(format!("No function at {}", hex(func_start))))?;
    let include_instructions = args
        .get("include_instructions")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let mut edges = Vec::new();
    let mut blocks = Vec::with_capacity(func.blocks.len());
    for block in &func.blocks {
        for edge in &block.edges {
            edges.push(json!({
                "from": hex(block.start),
                "to": hex(edge.destination),
                "label": edge.label,
            }));
        }
        let insns_all = &*snap.program.instructions;
        let lo = insns_all.partition_point(|i| i.address < block.start);
        let hi = insns_all.partition_point(|i| i.address < block.end);
        let insns_slice = &insns_all[lo..hi];
        let insns = include_instructions.then(|| {
            insns_slice
                .iter()
                .map(|i| {
                    json!({
                        "address": hex(i.address),
                        "mnemonic": i.mnemonic,
                        "operands": i.operands,
                    })
                })
                .collect::<Vec<_>>()
        });
        blocks.push(json!({
            "start": hex(block.start),
            "end": hex(block.end),
            "instruction_count": insns_slice.len(),
            "outgoing_edges": block.edges.iter().map(|e| json!({
                "to": hex(e.destination),
                "label": e.label,
            })).collect::<Vec<_>>(),
            "instructions": insns,
        }));
    }

    let name = crate::symbols::name(&snap.program, Some(&snap.knowledge), func.start)
        .unwrap_or(&func.name);
    Ok(json!({
        "program_id": snap.program_id,
        "function": hex(func.start),
        "end": hex(func.end),
        "name": name,
        "blocks_count": blocks.len(),
        "edges_count": edges.len(),
        "blocks": blocks,
        "edges": edges,
    }))
}

fn handle_call_graph(args: &Value, snap: &ProgramSnapshot) -> Result<Value, ToolError> {
    let start_addr = resolve_required_address(args, "address", snap)?;
    let target_addr = resolve_optional_address(args, "target", snap)?;
    let direction = args
        .get("direction")
        .and_then(Value::as_str)
        .unwrap_or("both");
    let depth = args
        .get("depth")
        .and_then(Value::as_u64)
        .unwrap_or(2)
        .clamp(1, MAX_CALL_GRAPH_DEPTH as u64) as usize;

    let mut session = make_session(snap, false);
    let root = match session.answer(Call::Functions(FunctionCall::FunctionAt(start_addr))) {
        Return::Functions(FunctionReturn::Function(Some(f))) => f.entry,
        _ => start_addr,
    };

    // Shortest-path mode when `target` is specified.
    if let Some(raw_target) = target_addr {
        let goal = match session.answer(Call::Functions(FunctionCall::FunctionAt(raw_target))) {
            Return::Functions(FunctionReturn::Function(Some(f))) => f.entry,
            _ => raw_target,
        };
        let mut queue = VecDeque::new();
        let mut parent: BTreeMap<u64, u64> = BTreeMap::new();
        let mut visited = BTreeSet::new();
        queue.push_back((root, 0usize));
        visited.insert(root);
        let mut found = root == goal;

        while let Some((curr, dist)) = queue.pop_front() {
            if curr == goal {
                found = true;
                break;
            }
            if dist >= MAX_CALL_GRAPH_DEPTH * 2 || visited.len() >= MAX_CALL_GRAPH_NODES * 4 {
                continue;
            }
            let nexts = match session.answer(Call::Functions(FunctionCall::Callees(curr))) {
                Return::Functions(FunctionReturn::Addresses(a)) => a,
                _ => Vec::new(),
            };
            for next in nexts {
                if visited.insert(next) {
                    parent.insert(next, curr);
                    if next == goal {
                        found = true;
                        break;
                    }
                    queue.push_back((next, dist + 1));
                }
            }
            if found {
                break;
            }
        }

        let path = if found {
            let mut chain = vec![goal];
            let mut curr = goal;
            while let Some(&prev) = parent.get(&curr) {
                chain.push(prev);
                curr = prev;
            }
            chain.reverse();
            Some(
                chain
                    .into_iter()
                    .map(|addr| {
                        json!({
                            "address": hex(addr),
                            "name": crate::symbols::destination(&snap.program, Some(&snap.knowledge), addr),
                        })
                    })
                    .collect::<Vec<_>>(),
            )
        } else {
            None
        };

        return Ok(json!({
            "program_id": snap.program_id,
            "from": hex(root),
            "to": hex(goal),
            "found": found,
            "path": path,
        }));
    }

    // Multi-hop neighborhood subgraph mode.
    let mut nodes: BTreeSet<u64> = BTreeSet::new();
    let mut edges: BTreeSet<(u64, u64)> = BTreeSet::new();
    let mut truncated = false;
    nodes.insert(root);

    if matches!(direction, "both" | "callers") {
        let mut queue = VecDeque::from([(root, 0usize)]);
        let mut seen = BTreeSet::from([root]);
        while let Some((curr, d)) = queue.pop_front() {
            if d >= depth {
                continue;
            }
            let callers = match session.answer(Call::Functions(FunctionCall::Callers(curr))) {
                Return::Functions(FunctionReturn::Addresses(a)) => a,
                _ => Vec::new(),
            };
            for caller in callers {
                if nodes.len() >= MAX_CALL_GRAPH_NODES && !nodes.contains(&caller) {
                    truncated = true;
                    break;
                }
                nodes.insert(caller);
                edges.insert((caller, curr));
                if seen.insert(caller) {
                    queue.push_back((caller, d + 1));
                }
            }
        }
    }

    if matches!(direction, "both" | "callees") {
        let mut queue = VecDeque::from([(root, 0usize)]);
        let mut seen = BTreeSet::from([root]);
        while let Some((curr, d)) = queue.pop_front() {
            if d >= depth {
                continue;
            }
            let callees = match session.answer(Call::Functions(FunctionCall::Callees(curr))) {
                Return::Functions(FunctionReturn::Addresses(a)) => a,
                _ => Vec::new(),
            };
            for callee in callees {
                if nodes.len() >= MAX_CALL_GRAPH_NODES && !nodes.contains(&callee) {
                    truncated = true;
                    break;
                }
                nodes.insert(callee);
                edges.insert((curr, callee));
                if seen.insert(callee) {
                    queue.push_back((callee, d + 1));
                }
            }
        }
    }

    Ok(json!({
        "program_id": snap.program_id,
        "root": hex(root),
        "direction": direction,
        "depth": depth,
        "nodes": nodes.into_iter().map(|addr| json!({
            "address": hex(addr),
            "name": crate::symbols::destination(&snap.program, Some(&snap.knowledge), addr),
        })).collect::<Vec<_>>(),
        "edges": edges.into_iter().map(|(from, to)| json!({
            "from": hex(from),
            "to": hex(to),
        })).collect::<Vec<_>>(),
        "truncated": truncated,
    }))
}

fn handle_disassemble(
    args: &Value,
    snap: &ProgramSnapshot,
    state: &ServerState,
) -> Result<Value, ToolError> {
    let func_addr = resolve_optional_address(args, "function", snap)?;
    let start_addr = resolve_optional_address(args, "start", snap)?;
    let limit = clamp_limit(args.get("limit"), 128);
    let include_pcode = args
        .get("include_pcode")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let mut session = make_session(snap, false);
    let call = if let Some(entry) = func_addr {
        Call::Instructions(InstructionCall::FunctionInstructions {
            entry,
            start: start_addr.unwrap_or(0),
            limit,
        })
    } else if let Some(start) = start_addr {
        Call::Instructions(InstructionCall::Instructions { start, limit })
    } else {
        return Err(ToolError::InvalidParams(
            "provide either `function` or `start` address".into(),
        ));
    };

    let Return::Instructions(InstructionReturn::Instructions(insns)) = session.answer(call) else {
        return Err(ToolError::Failed("unexpected instructions response".into()));
    };

    let pcode_cache: Option<Arc<Pcode>> = if include_pcode {
        let missing: Vec<u64> = insns
            .iter()
            .map(|i| i.address)
            .filter(|addr| snap.pcode.as_ref().is_none_or(|p| !p.contains(*addr)))
            .collect();
        if missing.is_empty() {
            snap.pcode.clone()
        } else {
            state
                .bridge
                .lift_pcode(&snap.program_id, &missing)
                .ok()
                .or_else(|| snap.pcode.clone())
        }
    } else {
        None
    };

    let mut rows = Vec::with_capacity(insns.len());
    for insn in insns {
        let comment = match session.answer(Call::Annotations(AnnotationCall::Annotation {
            address: insn.address,
            kind: AnnotationKind::Comment,
        })) {
            Return::Annotations(AnnotationReturn::Annotation(c)) => c,
            _ => None,
        };
        let label = crate::symbols::name(&snap.program, Some(&snap.knowledge), insn.address);
        let mut row = json!({
            "address": hex(insn.address),
            "bytes": hex::encode(&insn.bytes),
            "mnemonic": insn.mnemonic,
            "operands": insn.operands,
        });
        if let Some(lbl) = label {
            row["label"] = json!(lbl);
        }
        if let Some(c) = comment
            && !c.is_empty()
        {
            row["comment"] = json!(c);
        }
        if include_pcode
            && let Some(cache) = &pcode_cache
            && let Some(lines) =
                cache.format_instruction(&snap.program, Some(&snap.knowledge), insn.address)
        {
            row["pcode"] = json!(lines.into_iter().map(|l| l.line.text).collect::<Vec<_>>());
        }
        rows.push(row);
    }

    Ok(json!({
        "program_id": snap.program_id,
        "instructions": rows,
    }))
}

fn handle_xrefs(args: &Value, snap: &ProgramSnapshot) -> Result<Value, ToolError> {
    let address = resolve_required_address(args, "address", snap)?;
    let direction = args
        .get("direction")
        .and_then(Value::as_str)
        .unwrap_or("both");
    let limit = clamp_limit(args.get("limit"), DEFAULT_LIST_LIMIT);
    let mut session = make_session(snap, false);

    let format_ref = |source: u64, target: u64, kind: kirin_core::program::ReferenceKind| {
        json!({
            "source": hex(source),
            "source_name": crate::symbols::place(&snap.program, Some(&snap.knowledge), source),
            "target": hex(target),
            "target_name": crate::symbols::destination(&snap.program, Some(&snap.knowledge), target),
            "kind": format!("{kind:?}"),
        })
    };

    let mut out = json!({
        "program_id": snap.program_id,
        "address": hex(address),
    });

    if matches!(direction, "both" | "to") {
        let Return::References(ReferenceReturn::References(refs)) =
            session.answer(Call::References(ReferenceCall::ReferencesTo {
                target: address,
                start: 0,
                limit,
            }))
        else {
            return Err(ToolError::Failed("unexpected references response".into()));
        };
        out["incoming"] = json!(
            refs.into_iter()
                .map(|r| format_ref(r.source, r.target, r.kind))
                .collect::<Vec<_>>()
        );
    }

    if matches!(direction, "both" | "from") {
        let Return::References(ReferenceReturn::References(refs)) =
            session.answer(Call::References(ReferenceCall::ReferencesFrom(address)))
        else {
            return Err(ToolError::Failed("unexpected references response".into()));
        };
        out["outgoing"] = json!(
            refs.into_iter()
                .take(limit as usize)
                .map(|r| format_ref(r.source, r.target, r.kind))
                .collect::<Vec<_>>()
        );
    }

    Ok(out)
}

fn handle_search_symbols(args: &Value, snap: &ProgramSnapshot) -> Result<Value, ToolError> {
    let query = args
        .get("query")
        .and_then(Value::as_str)
        .ok_or_else(|| ToolError::InvalidParams("`query` must be a string".into()))?;
    let limit = clamp_limit(args.get("limit"), DEFAULT_LIST_LIMIT) as usize;
    let res =
        crate::search::search_with_knowledge(&snap.program, Some(&snap.knowledge), query, limit);
    let matches: Vec<Value> = res
        .matches
        .into_iter()
        .map(|m| {
            json!({
                "label": m.label,
                "description": m.description,
                "kind": format!("{:?}", m.kind),
                "address": hex(m.destination.virtual_address),
            })
        })
        .collect();
    Ok(json!({
        "program_id": snap.program_id,
        "matches": matches,
        "truncated": res.truncated,
        "diagnostic": res.diagnostic,
    }))
}

fn handle_search_instructions(args: &Value, snap: &ProgramSnapshot) -> Result<Value, ToolError> {
    let mnemonic = args
        .get("mnemonic")
        .and_then(Value::as_str)
        .map(|s| s.to_lowercase());
    let operands = args
        .get("operands")
        .and_then(Value::as_str)
        .map(|s| s.to_lowercase());
    let immediate = parse_numeric_optional(args, "immediate")?;
    if mnemonic.is_none() && operands.is_none() && immediate.is_none() {
        return Err(ToolError::InvalidParams(
            "provide at least one of `mnemonic`, `operands`, or `immediate`".into(),
        ));
    }
    let imm_hex = immediate.map(|v| format!("0x{v:x}"));
    let imm_dec = immediate.map(|v| v.to_string());
    let limit = clamp_limit(args.get("limit"), DEFAULT_LIST_LIMIT) as usize;

    let mut matches = Vec::new();
    let mut truncated = false;
    for insn in &snap.program.instructions {
        if let Some(m) = &mnemonic
            && !insn.mnemonic.to_lowercase().contains(m)
        {
            continue;
        }
        let ops_lower = insn.operands.to_lowercase();
        if let Some(o) = &operands
            && !ops_lower.contains(o)
        {
            continue;
        }
        if let (Some(h), Some(d)) = (&imm_hex, &imm_dec)
            && !ops_lower.contains(h)
            && !ops_lower.contains(d)
        {
            continue;
        }
        if matches.len() == limit {
            truncated = true;
            break;
        }
        matches.push(json!({
            "address": hex(insn.address),
            "place": crate::symbols::place(&snap.program, Some(&snap.knowledge), insn.address),
            "mnemonic": insn.mnemonic.as_ref(),
            "operands": crate::symbols::operands(
                &snap.program,
                Some(&snap.knowledge),
                insn.address,
                &insn.operands,
                insn.target,
            ),
        }));
    }

    Ok(json!({
        "program_id": snap.program_id,
        "matches": matches,
        "truncated": truncated,
    }))
}

fn handle_list_annotations(args: &Value, snap: &ProgramSnapshot) -> Result<Value, ToolError> {
    let kind_filter = args.get("kind").and_then(Value::as_str).unwrap_or("all");
    let text_filter = args
        .get("filter")
        .and_then(Value::as_str)
        .map(|s| s.to_lowercase());
    let limit = clamp_limit(args.get("limit"), DEFAULT_LIST_LIMIT) as usize;

    let mut items = Vec::new();
    let mut truncated = false;
    for (loc, prop, value) in snap.knowledge.annotations(&snap.program) {
        let kind_str = match prop {
            crate::knowledge::Property::Name => "name",
            crate::knowledge::Property::Comment => "comment",
            crate::knowledge::Property::FunctionComment => "function_comment",
        };
        if kind_filter != "all" && kind_filter != kind_str {
            continue;
        }
        if let Some(needle) = &text_filter
            && !value.to_lowercase().contains(needle)
        {
            continue;
        }
        if items.len() == limit {
            truncated = true;
            break;
        }
        items.push(json!({
            "address": hex(loc.virtual_address),
            "kind": kind_str,
            "value": value,
        }));
    }

    Ok(json!({
        "program_id": snap.program_id,
        "annotations": items,
        "truncated": truncated,
    }))
}

fn handle_edit_function(args: &Value, state: &ServerState) -> Result<Value, ToolError> {
    if state.is_read_only() {
        return Err(ToolError::ReadOnly);
    }
    let snap = snapshot(args, state)?;
    let start = resolve_required_address(args, "address", &snap)?;

    let existing = snap
        .knowledge
        .function_edits(&snap.program)
        .map_err(ToolError::Failed)?
        .get(&start)
        .cloned()
        .unwrap_or_default();

    let mut edit = existing;
    edit.deleted = false;
    if let Some(end_val) = args.get("end") {
        edit.end = if end_val.is_null() {
            None
        } else {
            resolve_optional_address(args, "end", &snap)?
        };
    }
    if let Some(nr_val) = args.get("noreturn") {
        edit.noreturn = if nr_val.is_null() {
            None
        } else {
            Some(nr_val.as_bool().ok_or_else(|| {
                ToolError::InvalidParams("`noreturn` must be a boolean or null".into())
            })?)
        };
    }
    if let Some(isa_val) = args.get("isa") {
        edit.isa = if isa_val.is_null() {
            None
        } else {
            let s = isa_val.as_str().ok_or_else(|| {
                ToolError::InvalidParams("`isa` must be \"arm\", \"thumb\", or null".into())
            })?;
            Some(s.trim().to_ascii_lowercase())
        };
    }

    let name = args.get("name").and_then(Value::as_str).map(str::to_owned);
    let signature = match args.get("prototype") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(Value::String(proto)) => {
            let table = snap.knowledge.types(&snap.program);
            let fn_name = snap
                .program
                .functions
                .iter()
                .find(|f| f.start == start)
                .map(|f| f.name.as_str())
                .unwrap_or("");
            let parsed = c::parse_prototype(proto, fn_name, &table, snap.program.layout)
                .map_err(|e| ToolError::InvalidParams(e.to_string()))?;
            Some(Some(parsed))
        }
        Some(_) => {
            return Err(ToolError::InvalidParams(
                "`prototype` must be a C prototype string or null".into(),
            ));
        }
    };

    let prototype = Prototype { name, signature };
    let revision = state
        .bridge
        .edit_knowledge(
            &snap.program_id,
            Box::new(move |knowledge, program, _source| {
                let expected = knowledge.revision();
                knowledge.edit_function(expected, &program, start, Some(edit), prototype, &[])
            }),
        )
        .map_err(ToolError::Failed)?;

    Ok(json!({
        "program_id": snap.program_id,
        "address": hex(start),
        "revision": revision,
    }))
}

fn apply_write_op(
    op: &str,
    args: &Value,
    snap: &ProgramSnapshot,
    session: &mut Session<'_>,
) -> Result<Value, ToolError> {
    match op {
        "rename" => {
            let address = resolve_required_address(args, "address", snap)?;
            let name = args
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| ToolError::InvalidParams("`name` must be a string".into()))?;
            if let Some(selector) = args.get("selector").and_then(Value::as_str) {
                let Return::Decompiler(DecompilerReturn::Edited(res)) =
                    session.answer(Call::Decompiler(DecompilerCall::RenameLocal {
                        entry: address,
                        selector: selector.to_owned(),
                        name: name.to_owned(),
                    }))
                else {
                    return Err(ToolError::Failed("unexpected rename_local response".into()));
                };
                res.map_err(call_error)?;
                Ok(
                    json!({ "op": "rename", "address": hex(address), "selector": selector, "name": name }),
                )
            } else {
                let Return::Annotations(AnnotationReturn::Edited(res)) =
                    session.answer(Call::Annotations(AnnotationCall::SetAnnotation {
                        address,
                        kind: AnnotationKind::Name,
                        value: name.to_owned(),
                    }))
                else {
                    return Err(ToolError::Failed("unexpected rename response".into()));
                };
                res.map_err(call_error)?;
                Ok(json!({ "op": "rename", "address": hex(address), "name": name }))
            }
        }
        "set_comment" => {
            let address = resolve_required_address(args, "address", snap)?;
            let comment = args
                .get("comment")
                .and_then(Value::as_str)
                .ok_or_else(|| ToolError::InvalidParams("`comment` must be a string".into()))?;
            let kind = args
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or("address");
            match kind {
                "address" => {
                    let Return::Annotations(AnnotationReturn::Edited(res)) =
                        session.answer(Call::Annotations(AnnotationCall::SetAnnotation {
                            address,
                            kind: AnnotationKind::Comment,
                            value: comment.to_owned(),
                        }))
                    else {
                        return Err(ToolError::Failed("unexpected set_comment response".into()));
                    };
                    res.map_err(call_error)?;
                    Ok(json!({ "op": "set_comment", "address": hex(address), "kind": "address" }))
                }
                "function" => {
                    let Return::Annotations(AnnotationReturn::Edited(res)) =
                        session.answer(Call::Annotations(AnnotationCall::SetAnnotation {
                            address,
                            kind: AnnotationKind::FunctionComment,
                            value: comment.to_owned(),
                        }))
                    else {
                        return Err(ToolError::Failed("unexpected set_comment response".into()));
                    };
                    res.map_err(call_error)?;
                    Ok(json!({ "op": "set_comment", "address": hex(address), "kind": "function" }))
                }
                "local" => {
                    let selector =
                        args.get("selector")
                            .and_then(Value::as_str)
                            .ok_or_else(|| {
                                ToolError::InvalidParams(
                                    "`selector` is required when kind is \"local\"".into(),
                                )
                            })?;
                    let Return::Decompiler(DecompilerReturn::Edited(res)) =
                        session.answer(Call::Decompiler(DecompilerCall::SetLocalComment {
                            entry: address,
                            selector: selector.to_owned(),
                            comment: comment.to_owned(),
                        }))
                    else {
                        return Err(ToolError::Failed(
                            "unexpected set_local_comment response".into(),
                        ));
                    };
                    res.map_err(call_error)?;
                    Ok(json!({
                        "op": "set_comment",
                        "address": hex(address),
                        "kind": "local",
                        "selector": selector,
                    }))
                }
                other => Err(ToolError::InvalidParams(format!(
                    "unknown comment kind `{other}` (expected address, function, or local)"
                ))),
            }
        }
        "set_signature" => {
            let address = resolve_required_address(args, "address", snap)?;
            let prototype = args
                .get("prototype")
                .and_then(Value::as_str)
                .ok_or_else(|| ToolError::InvalidParams("`prototype` must be a string".into()))?;
            let Return::Functions(FunctionReturn::Edited(res)) =
                session.answer(Call::Functions(FunctionCall::SetSignature {
                    entry: address,
                    prototype: prototype.to_owned(),
                }))
            else {
                return Err(ToolError::Failed(
                    "unexpected set_signature response".into(),
                ));
            };
            res.map_err(call_error)?;
            Ok(json!({ "op": "set_signature", "address": hex(address), "prototype": prototype }))
        }
        "set_call_signature" => {
            let entry = resolve_required_address(args, "address", snap)?;
            let call_address = resolve_required_address(args, "call_address", snap)?;
            let prototype = match args.get("prototype") {
                None | Some(Value::Null) => None,
                Some(Value::String(s)) => Some(s.clone()),
                Some(_) => {
                    return Err(ToolError::InvalidParams(
                        "`prototype` must be a string or null".into(),
                    ));
                }
            };
            let Return::Decompiler(DecompilerReturn::Edited(res)) =
                session.answer(Call::Decompiler(DecompilerCall::SetCallSignature {
                    entry,
                    call_address,
                    prototype: prototype.clone(),
                }))
            else {
                return Err(ToolError::Failed(
                    "unexpected set_call_signature response".into(),
                ));
            };
            res.map_err(call_error)?;
            Ok(json!({
                "op": "set_call_signature",
                "address": hex(entry),
                "call_address": hex(call_address),
                "prototype": prototype,
            }))
        }
        "set_noreturn" => {
            let entry = resolve_required_address(args, "address", snap)?;
            let noreturn = args
                .get("noreturn")
                .and_then(Value::as_bool)
                .ok_or_else(|| ToolError::InvalidParams("`noreturn` must be a boolean".into()))?;
            let Return::Functions(FunctionReturn::Edited(res)) =
                session.answer(Call::Functions(FunctionCall::SetNoreturn {
                    entry,
                    noreturn,
                }))
            else {
                return Err(ToolError::Failed("unexpected set_noreturn response".into()));
            };
            res.map_err(call_error)?;
            Ok(json!({ "op": "set_noreturn", "address": hex(entry), "noreturn": noreturn }))
        }
        "set_local_type" => {
            let address = resolve_required_address(args, "address", snap)?;
            let selector = args
                .get("selector")
                .and_then(Value::as_str)
                .ok_or_else(|| ToolError::InvalidParams("`selector` must be a string".into()))?;
            let c_type = match args.get("c_type") {
                None | Some(Value::Null) => None,
                Some(Value::String(s)) => Some(s.clone()),
                Some(_) => {
                    return Err(ToolError::InvalidParams(
                        "`c_type` must be a string or null".into(),
                    ));
                }
            };
            let Return::Decompiler(DecompilerReturn::Edited(res)) =
                session.answer(Call::Decompiler(DecompilerCall::SetLocalType {
                    entry: address,
                    selector: selector.to_owned(),
                    c_type: c_type.clone(),
                }))
            else {
                return Err(ToolError::Failed(
                    "unexpected set_local_type response".into(),
                ));
            };
            res.map_err(call_error)?;
            Ok(json!({
                "op": "set_local_type",
                "address": hex(address),
                "selector": selector,
                "c_type": c_type,
            }))
        }
        "define_types" => {
            let c_source = args
                .get("c_source")
                .and_then(Value::as_str)
                .ok_or_else(|| ToolError::InvalidParams("`c_source` must be a string".into()))?;
            let Return::Types(TypeReturn::Defined(res)) =
                session.answer(Call::Types(TypeCall::DefineTypes(c_source.to_owned())))
            else {
                return Err(ToolError::Failed("unexpected define_types response".into()));
            };
            let defined = res.map_err(call_error)?;
            Ok(json!({ "op": "define_types", "defined": defined }))
        }
        "remove_type" => {
            let name = args
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| ToolError::InvalidParams("`name` must be a string".into()))?;
            let Return::Types(TypeReturn::Removed(res)) =
                session.answer(Call::Types(TypeCall::RemoveType(name.to_owned())))
            else {
                return Err(ToolError::Failed("unexpected remove_type response".into()));
            };
            res.map_err(call_error)?;
            Ok(json!({ "op": "remove_type", "name": name }))
        }
        "classify_data" => {
            let address = resolve_required_address(args, "address", snap)?;
            let kind = args
                .get("kind")
                .and_then(Value::as_str)
                .ok_or_else(|| ToolError::InvalidParams("`kind` must be a string".into()))?;
            let count = args
                .get("count")
                .and_then(Value::as_u64)
                .map(|c| c.clamp(1, u32::MAX as u64) as u32);
            if matches!(kind, "code" | "undefined") {
                let length = args
                    .get("length")
                    .and_then(Value::as_u64)
                    .unwrap_or(1)
                    .max(1);
                let end = address.checked_add(length).ok_or_else(|| {
                    ToolError::InvalidParams("address + length overflows u64".into())
                })?;
                let classification = if kind == "code" {
                    Classification::Code
                } else {
                    Classification::Undefined
                };
                let Return::Data(DataReturn::Classified(res)) =
                    session.answer(Call::Data(DataCall::Classify {
                        range: address..end,
                        kind: classification,
                    }))
                else {
                    return Err(ToolError::Failed("unexpected classify response".into()));
                };
                res.map_err(call_error)?;
                return Ok(json!({
                    "op": "classify_data",
                    "address": hex(address),
                    "end": hex(end),
                    "kind": kind,
                }));
            }
            let data_type = parse_data_type(kind, count);
            let Return::Data(DataReturn::Defined(res)) =
                session.answer(Call::Data(DataCall::DefineData {
                    address,
                    kind: data_type,
                }))
            else {
                return Err(ToolError::Failed("unexpected define_data response".into()));
            };
            let range = res.map_err(call_error)?;
            Ok(json!({
                "op": "classify_data",
                "address": hex(range.start),
                "end": hex(range.end),
                "kind": kind,
            }))
        }
        "create_function" => {
            let entry = resolve_required_address(args, "address", snap)?;
            let end = resolve_optional_address(args, "end", snap)?;
            let name = args.get("name").and_then(Value::as_str).map(str::to_owned);
            let Return::Functions(FunctionReturn::Edited(res)) =
                session.answer(Call::Functions(FunctionCall::CreateFunction {
                    entry,
                    end,
                    name: name.clone(),
                }))
            else {
                return Err(ToolError::Failed(
                    "unexpected create_function response".into(),
                ));
            };
            res.map_err(call_error)?;
            Ok(json!({ "op": "create_function", "address": hex(entry), "name": name }))
        }
        "delete_function" => {
            let entry = resolve_required_address(args, "address", snap)?;
            let Return::Functions(FunctionReturn::Edited(res)) =
                session.answer(Call::Functions(FunctionCall::DeleteFunction(entry)))
            else {
                return Err(ToolError::Failed(
                    "unexpected delete_function response".into(),
                ));
            };
            res.map_err(call_error)?;
            Ok(json!({ "op": "delete_function", "address": hex(entry) }))
        }
        other => Err(ToolError::InvalidParams(format!(
            "unsupported write operation `{other}`"
        ))),
    }
}
