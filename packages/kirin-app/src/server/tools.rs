//! Shared tool registry and domain handlers for both `/mcp` and `/rpc`.
//!
//! Program-scoped handlers execute through [`crate::extensions::Session`] so read/write semantics,
//! type parsing, decompilation, and atomic knowledge transactions stay identical across extensions,
//! MCP agents, and scripting clients.

use std::fmt;
use std::sync::Arc;

use kirin_extension_protocol::{
    Call, CallError, Return,
    annotations::{AnnotationKind, Call as AnnotationCall, Return as AnnotationReturn},
    data::{
        ArrayType, Call as DataCall, Classification, DataType, Return as DataReturn, Scalar,
        StringEncoding, TypedData,
    },
    decompiler::{
        Call as DecompilerCall, DecompileError, DecompileOptions, OutputLanguage,
        Return as DecompilerReturn,
    },
    functions::{Call as FunctionCall, Return as FunctionReturn},
    instructions::{Call as InstructionCall, Return as InstructionReturn},
    program::{Call as ProgramCall, Return as ProgramReturn},
    references::{Call as ReferenceCall, Return as ReferenceReturn},
    types::{Call as TypeCall, Return as TypeReturn},
};
use serde_json::{Value, json};

use crate::extensions::Session;
use crate::pcode::Pcode;

use super::{ProgramSnapshot, ServerState};

const MAX_READ_BYTES: u64 = 4096;
const MAX_LIST_LIMIT: u32 = 500;
const DEFAULT_LIST_LIMIT: u32 = 100;

/// Error produced by dispatching a tool call.
#[derive(Debug)]
pub enum ToolError {
    UnknownTool(String),
    InvalidParams(String),
    ReadOnly,
    Failed(String),
}

impl fmt::Display for ToolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownTool(name) => write!(f, "unknown tool: {name}"),
            Self::InvalidParams(msg) => write!(f, "invalid parameters: {msg}"),
            Self::ReadOnly => write!(
                f,
                "server is in read-only mode; enable edits in Kirin Preferences to modify projects"
            ),
            Self::Failed(msg) => write!(f, "{msg}"),
        }
    }
}

/// Returns MCP tool descriptors for `tools/list`.
pub fn mcp_tool_descriptors() -> Vec<Value> {
    let image_prop = json!({
        "type": "string",
        "description": "Optional program image ID from list_programs. Defaults to the currently focused program."
    });
    let addr_schema = json!({
        "oneOf": [
            { "type": "string", "description": "Hex address (e.g. \"0x401000\") or decimal string" },
            { "type": "integer", "minimum": 0 }
        ]
    });

    let tool = |name: &str, desc: &str, read_only: bool, destructive: bool, schema: Value| {
        json!({
            "name": name,
            "description": desc,
            "inputSchema": schema,
            "annotations": {
                "readOnlyHint": read_only,
                "destructiveHint": destructive,
                "idempotentHint": read_only,
            }
        })
    };

    vec![
        tool(
            "list_programs",
            "List all open programs across Kirin windows, showing which one is currently focused.",
            true,
            false,
            json!({ "type": "object", "properties": {} }),
        ),
        tool(
            "get_context",
            "Get the currently focused program, cursor address, selection range, and containing function.",
            true,
            false,
            json!({ "type": "object", "properties": {} }),
        ),
        tool(
            "navigate",
            "Move Kirin's active program view cursor to an address.",
            false,
            false,
            json!({
                "type": "object",
                "properties": {
                    "image": image_prop,
                    "address": addr_schema,
                },
                "required": ["address"]
            }),
        ),
        tool(
            "program_info",
            "Get program metadata (architecture, pointer size, endianness, entry point, counts) and mapped memory regions.",
            true,
            false,
            json!({
                "type": "object",
                "properties": { "image": image_prop }
            }),
        ),
        tool(
            "read_memory",
            "Read raw bytes from mapped memory at an address (up to 4096 bytes), returning hex and ASCII preview.",
            true,
            false,
            json!({
                "type": "object",
                "properties": {
                    "image": image_prop,
                    "address": addr_schema,
                    "length": { "type": "integer", "minimum": 1, "maximum": MAX_READ_BYTES }
                },
                "required": ["address", "length"]
            }),
        ),
        tool(
            "list_functions",
            "List functions in address order with optional case-insensitive name filter and pagination.",
            true,
            false,
            json!({
                "type": "object",
                "properties": {
                    "image": image_prop,
                    "start": addr_schema,
                    "limit": { "type": "integer", "minimum": 1, "maximum": MAX_LIST_LIMIT },
                    "filter": { "type": "string", "description": "Optional substring filter on function name" }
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
                    "image": image_prop,
                    "address": addr_schema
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
                    "image": image_prop,
                    "function": addr_schema,
                    "start": addr_schema,
                    "limit": { "type": "integer", "minimum": 1, "maximum": MAX_LIST_LIMIT },
                    "include_pcode": { "type": "boolean", "description": "Include lifted SLEIGH raw P-code operations for each instruction" }
                }
            }),
        ),
        tool(
            "decompile",
            "Decompile the function at an address into C, Rust, or Go pseudocode, returning code, local variables, and recovered types.",
            true,
            false,
            json!({
                "type": "object",
                "properties": {
                    "image": image_prop,
                    "address": addr_schema,
                    "language": { "type": "string", "enum": ["c", "rust", "go"] }
                },
                "required": ["address"]
            }),
        ),
        tool(
            "xrefs",
            "Get incoming and/or outgoing cross-references for an address with resolved symbol names.",
            true,
            false,
            json!({
                "type": "object",
                "properties": {
                    "image": image_prop,
                    "address": addr_schema,
                    "direction": { "type": "string", "enum": ["both", "to", "from"], "default": "both" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": MAX_LIST_LIMIT }
                },
                "required": ["address"]
            }),
        ),
        tool(
            "search_strings",
            "Search defined strings in the program by case-insensitive substring match.",
            true,
            false,
            json!({
                "type": "object",
                "properties": {
                    "image": image_prop,
                    "query": { "type": "string", "description": "Case-insensitive substring to match (empty lists strings)" },
                    "offset": { "type": "integer", "minimum": 0 },
                    "limit": { "type": "integer", "minimum": 1, "maximum": MAX_LIST_LIMIT }
                }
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
                    "image": image_prop,
                    "query": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": MAX_LIST_LIMIT }
                },
                "required": ["query"]
            }),
        ),
        tool(
            "search_bytes",
            "Search mapped memory regions for a hex byte pattern with optional ?? wildcards (e.g. \"48 89 5c 24 ?? 57\").",
            true,
            false,
            json!({
                "type": "object",
                "properties": {
                    "image": image_prop,
                    "pattern": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": MAX_LIST_LIMIT }
                },
                "required": ["pattern"]
            }),
        ),
        tool(
            "list_types",
            "List user-defined types in alphabetical order with optional substring filter.",
            true,
            false,
            json!({
                "type": "object",
                "properties": {
                    "image": image_prop,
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
                    "image": image_prop,
                    "name": { "type": "string" }
                },
                "required": ["name"]
            }),
        ),
        // Write tools
        tool(
            "rename",
            "Rename a symbol/function at an address, or rename a decompiler local variable (when `selector` is provided). Undoable with Ctrl+Z.",
            false,
            false,
            json!({
                "type": "object",
                "properties": {
                    "image": image_prop,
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
                    "image": image_prop,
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
                    "image": image_prop,
                    "address": addr_schema,
                    "prototype": { "type": "string" }
                },
                "required": ["address", "prototype"]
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
                    "image": image_prop,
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
                    "image": image_prop,
                    "c_source": { "type": "string" }
                },
                "required": ["c_source"]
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
                    "image": image_prop,
                    "address": addr_schema,
                    "kind": { "type": "string", "description": "Scalar (u8..u64, i8..i64, f32, f64, ptr), string (ascii, utf8, utf16, utf32), \"code\", \"undefined\", or a user type name" },
                    "count": { "type": "integer", "minimum": 1, "description": "Optional element count for arrays or typed arrays" },
                    "length": { "type": "integer", "minimum": 1, "description": "Byte length when kind is \"code\" or \"undefined\"" }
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
                    "image": image_prop,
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
                    "image": image_prop,
                    "address": addr_schema
                },
                "required": ["address"]
            }),
        ),
        tool(
            "batch_edit",
            "Apply multiple write operations (rename, set_comment, set_signature, set_local_type, define_types, classify_data, create_function, delete_function) atomically as a single undoable transaction.",
            false,
            false,
            json!({
                "type": "object",
                "properties": {
                    "image": image_prop,
                    "operations": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "op": { "type": "string" }
                            },
                            "required": ["op"]
                        }
                    }
                },
                "required": ["operations"]
            }),
        ),
    ]
}

/// Dispatches a named tool call against `state`.
pub(crate) fn dispatch(name: &str, args: &Value, state: &ServerState) -> Result<Value, ToolError> {
    match name {
        // Workspace & navigation
        "list_programs" => Ok(json!({ "programs": state.bridge.list_programs() })),
        "get_context" => handle_get_context(state),
        "navigate" => handle_navigate(args, state),

        // Read tools
        "program_info" => {
            let snap = snapshot(args, state)?;
            handle_program_info(&snap)
        }
        "read_memory" => {
            let snap = snapshot(args, state)?;
            handle_read_memory(args, &snap)
        }
        "list_functions" => {
            let snap = snapshot(args, state)?;
            handle_list_functions(args, &snap)
        }
        "get_function" => {
            let snap = snapshot(args, state)?;
            handle_get_function(args, &snap)
        }
        "disassemble" => {
            let snap = snapshot(args, state)?;
            handle_disassemble(args, &snap, state)
        }
        "decompile" => {
            let snap = snapshot(args, state)?;
            handle_decompile(args, &snap)
        }
        "xrefs" => {
            let snap = snapshot(args, state)?;
            handle_xrefs(args, &snap)
        }
        "search_strings" => {
            let snap = snapshot(args, state)?;
            handle_search_strings(args, &snap)
        }
        "search_symbols" => {
            let snap = snapshot(args, state)?;
            handle_search_symbols(args, &snap)
        }
        "search_bytes" => {
            let snap = snapshot(args, state)?;
            handle_search_bytes(args, &snap)
        }
        "list_types" => {
            let snap = snapshot(args, state)?;
            handle_list_types(args, &snap)
        }
        "get_type" => {
            let snap = snapshot(args, state)?;
            handle_get_type(args, &snap)
        }

        // Write tools
        "rename"
        | "set_comment"
        | "set_signature"
        | "set_local_type"
        | "define_types"
        | "classify_data"
        | "create_function"
        | "delete_function" => {
            if state.is_read_only() {
                return Err(ToolError::ReadOnly);
            }
            let snap = snapshot(args, state)?;
            let mut session = make_session(&snap, true);
            let outcome = apply_write_op(name, args, &mut session)?;
            commit_session(&snap.image, session, outcome, state)
        }
        "batch_edit" => {
            if state.is_read_only() {
                return Err(ToolError::ReadOnly);
            }
            let snap = snapshot(args, state)?;
            let ops = args
                .get("operations")
                .and_then(Value::as_array)
                .ok_or_else(|| ToolError::InvalidParams("`operations` must be an array".into()))?;
            let mut session = make_session(&snap, true);
            let mut results = Vec::with_capacity(ops.len());
            for (index, item) in ops.iter().enumerate() {
                let op = item.get("op").and_then(Value::as_str).ok_or_else(|| {
                    ToolError::InvalidParams(format!("operations[{index}] missing string `op`"))
                })?;
                let res = apply_write_op(op, item, &mut session).map_err(|err| match err {
                    ToolError::InvalidParams(msg) => {
                        ToolError::InvalidParams(format!("operations[{index}] ({op}): {msg}"))
                    }
                    ToolError::Failed(msg) => {
                        ToolError::Failed(format!("operations[{index}] ({op}): {msg}"))
                    }
                    other => other,
                })?;
                results.push(res);
            }
            commit_session(&snap.image, session, json!({ "results": results }), state)
        }

        other => Err(ToolError::UnknownTool(other.to_owned())),
    }
}

fn snapshot(args: &Value, state: &ServerState) -> Result<ProgramSnapshot, ToolError> {
    let image = args.get("image").and_then(Value::as_str);
    state.bridge.snapshot(image).map_err(ToolError::Failed)
}

fn make_session<'a>(snap: &'a ProgramSnapshot, allow_edits: bool) -> Session<'a> {
    Session::new_direct(
        &snap.program,
        &snap.references,
        &snap.knowledge,
        "mcp",
        allow_edits,
    )
    .with_source(snap.source.as_deref())
}

fn commit_session(
    image: &str,
    session: Session<'_>,
    mut payload: Value,
    state: &ServerState,
) -> Result<Value, ToolError> {
    let batch = session.into_batch();
    let commit = if batch.is_empty() {
        None
    } else {
        Some(
            state
                .bridge
                .commit_batch(image, batch)
                .map_err(ToolError::Failed)?,
        )
    };
    if let Some(obj) = payload.as_object_mut() {
        obj.insert("image".into(), json!(image));
        if let Some(c) = commit {
            obj.insert("committed".into(), json!(true));
            obj.insert("revision".into(), json!(c.revision));
            obj.insert("changes".into(), json!(c.changes));
        } else {
            obj.insert("committed".into(), json!(false));
        }
    }
    Ok(payload)
}

//
// MARK: Read handlers
//

fn handle_get_context(state: &ServerState) -> Result<Value, ToolError> {
    let Some(ctx) = state.bridge.active_context() else {
        return Ok(json!({ "active": false }));
    };
    let mut result = json!({
        "active": true,
        "image": ctx.image,
        "name": ctx.name,
        "architecture": ctx.architecture,
        "address": hex(ctx.address),
        "selection": ctx.selection.map(|(start, end)| json!({
            "start": hex(start),
            "end": hex(end),
            "length": end.saturating_sub(start),
        })),
    });
    if let Ok(snap) = state.bridge.snapshot(Some(&ctx.image)) {
        let mut session = make_session(&snap, false);
        if let Return::Functions(FunctionReturn::Function(Some(func))) =
            session.answer(Call::Functions(FunctionCall::FunctionAt(ctx.address)))
        {
            result["function"] = json!({
                "entry": hex(func.entry),
                "end": hex(func.extent.end),
                "name": func.name,
            });
        }
    }
    Ok(result)
}

fn handle_navigate(args: &Value, state: &ServerState) -> Result<Value, ToolError> {
    let image = args.get("image").and_then(Value::as_str);
    let address = require_address(args, "address")?;
    let res = state
        .bridge
        .navigate(image, address)
        .map_err(ToolError::Failed)?;
    Ok(json!({
        "image": res.image,
        "address": hex(res.address),
    }))
}

fn handle_program_info(snap: &ProgramSnapshot) -> Result<Value, ToolError> {
    let mut session = make_session(snap, false);
    let Return::Program(ProgramReturn::Info(info)) = session.answer(Call::Program(ProgramCall::Info))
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
        "image": snap.image,
        "name": info.name,
        "architecture": info.architecture,
        "language": info.language,
        "pointer_size": info.pointer_size,
        "endianness": if info.big_endian { "big" } else { "little" },
        "entry": hex(info.entry),
        "function_count": snap.program.functions.len(),
        "instruction_count": snap.program.instructions.len(),
        "data_count": snap.program.data.len(),
        "regions": regions_json,
    }))
}

fn handle_read_memory(args: &Value, snap: &ProgramSnapshot) -> Result<Value, ToolError> {
    let address = require_address(args, "address")?;
    let length = args
        .get("length")
        .and_then(Value::as_u64)
        .ok_or_else(|| ToolError::InvalidParams("`length` must be a positive integer".into()))?;
    if length == 0 || length > MAX_READ_BYTES {
        return Err(ToolError::InvalidParams(format!(
            "`length` must be between 1 and {MAX_READ_BYTES}"
        )));
    }
    let end = address
        .checked_add(length)
        .ok_or_else(|| ToolError::InvalidParams("address + length overflows u64".into()))?;
    let mut session = make_session(snap, false);
    let Return::Program(ProgramReturn::Bytes(bytes_res)) =
        session.answer(Call::Program(ProgramCall::ReadBytes(address..end)))
    else {
        return Err(ToolError::Failed("unexpected read_bytes response".into()));
    };
    let bytes = bytes_res.map_err(call_error)?;
    let hex_str = hex::encode(&bytes);
    let ascii: String = bytes
        .iter()
        .map(|&b| if b.is_ascii_graphic() || b == b' ' { b as char } else { '.' })
        .collect();
    Ok(json!({
        "image": snap.image,
        "address": hex(address),
        "length": bytes.len(),
        "hex": hex_str,
        "ascii": ascii,
    }))
}

fn handle_list_functions(args: &Value, snap: &ProgramSnapshot) -> Result<Value, ToolError> {
    let start = optional_address(args, "start")?.unwrap_or(0);
    let limit = clamp_limit(args.get("limit"), DEFAULT_LIST_LIMIT);
    let filter = args
        .get("filter")
        .and_then(Value::as_str)
        .map(|s| s.to_lowercase());

    let mut session = make_session(snap, false);
    let mut items = Vec::new();
    let mut cursor = start;
    let mut more = false;

    // Page through Session::Functions so renames are reflected consistently.
    loop {
        let batch_limit = if filter.is_some() { 1024 } else { limit.saturating_add(1) };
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
            if let Some(needle) = &filter
                && !func.name.to_lowercase().contains(needle)
            {
                continue;
            }
            if items.len() == limit as usize {
                more = true;
                break;
            }
            items.push(json!({
                "entry": hex(func.entry),
                "end": hex(func.extent.end),
                "size": func.extent.end.saturating_sub(func.extent.start),
                "name": func.name,
                "noreturn": func.noreturn,
            }));
        }
        if more || (page_len as u32) < batch_limit {
            break;
        }
        let Some(next) = last_entry.checked_add(1) else {
            break;
        };
        cursor = next;
    }

    Ok(json!({
        "image": snap.image,
        "functions": items,
        "truncated": more,
    }))
}

fn handle_get_function(args: &Value, snap: &ProgramSnapshot) -> Result<Value, ToolError> {
    let address = require_address(args, "address")?;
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
        "image": snap.image,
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

fn handle_disassemble(
    args: &Value,
    snap: &ProgramSnapshot,
    state: &ServerState,
) -> Result<Value, ToolError> {
    let func_addr = optional_address(args, "function")?;
    let start_addr = optional_address(args, "start")?;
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

    // Lift P-code on demand if requested and any instruction is missing from the cache.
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
                .lift_pcode(&snap.image, &missing)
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
            row["pcode"] = json!(
                lines
                    .into_iter()
                    .map(|l| l.line.text)
                    .collect::<Vec<_>>()
            );
        }
        rows.push(row);
    }

    Ok(json!({
        "image": snap.image,
        "instructions": rows,
    }))
}

fn handle_decompile(args: &Value, snap: &ProgramSnapshot) -> Result<Value, ToolError> {
    let address = require_address(args, "address")?;
    let language = match args.get("language").and_then(Value::as_str) {
        None => None,
        Some("c" | "C") => Some(OutputLanguage::C),
        Some("rust" | "Rust") => Some(OutputLanguage::Rust),
        Some("go" | "Go") => Some(OutputLanguage::Go),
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
                include_tokens: false,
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

    Ok(json!({
        "image": snap.image,
        "entry": hex(decomp.entry),
        "name": decomp.name,
        "language": match decomp.language {
            OutputLanguage::C => "c",
            OutputLanguage::Rust => "rust",
            OutputLanguage::Go => "go",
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
        "recovered_types": decomp.recovered_types,
        "warnings": decomp.warnings,
    }))
}

fn handle_xrefs(args: &Value, snap: &ProgramSnapshot) -> Result<Value, ToolError> {
    let address = require_address(args, "address")?;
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
        "image": snap.image,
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

fn handle_search_strings(args: &Value, snap: &ProgramSnapshot) -> Result<Value, ToolError> {
    let query = args
        .get("query")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_lowercase();
    let offset = args.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
    let limit = clamp_limit(args.get("limit"), DEFAULT_LIST_LIMIT) as usize;

    let rows = crate::strings::rows(&snap.program, &snap.references, Some(&snap.knowledge));
    let mut matched: Vec<Value> = Vec::new();
    let mut total = 0usize;
    for row in rows {
        if !query.is_empty() && !row.search_text().contains(&query) {
            continue;
        }
        if total >= offset && matched.len() < limit {
            matched.push(json!({
                "address": hex(row.address),
                "length": row.length,
                "encoding": row.encoding_label(),
                "text": row.text,
                "label": row.label,
                "region": row.region,
                "references": row.references,
            }));
        }
        total += 1;
    }

    Ok(json!({
        "image": snap.image,
        "total": total,
        "offset": offset,
        "strings": matched,
        "truncated": offset + matched.len() < total,
    }))
}

fn handle_search_symbols(args: &Value, snap: &ProgramSnapshot) -> Result<Value, ToolError> {
    let query = args
        .get("query")
        .and_then(Value::as_str)
        .ok_or_else(|| ToolError::InvalidParams("`query` must be a string".into()))?;
    let limit = clamp_limit(args.get("limit"), DEFAULT_LIST_LIMIT) as usize;
    let res = crate::search::search_with_knowledge(&snap.program, Some(&snap.knowledge), query, limit);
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
        "image": snap.image,
        "matches": matches,
        "truncated": res.truncated,
        "diagnostic": res.diagnostic,
    }))
}

fn handle_search_bytes(args: &Value, snap: &ProgramSnapshot) -> Result<Value, ToolError> {
    let pattern_str = args
        .get("pattern")
        .and_then(Value::as_str)
        .ok_or_else(|| ToolError::InvalidParams("`pattern` must be a hex string".into()))?;
    let pattern = parse_byte_pattern(pattern_str)?;
    let limit = clamp_limit(args.get("limit"), DEFAULT_LIST_LIMIT) as usize;

    let mut matches = Vec::new();
    let mut truncated = false;
    'outer: for region in &snap.program.regions {
        let end = region.start.saturating_add(region.length);
        let Some(data) = snap.program.read(region.start..end) else {
            continue;
        };
        if data.len() < pattern.len() {
            continue;
        }
        for i in 0..=(data.len() - pattern.len()) {
            let hit = pattern
                .iter()
                .enumerate()
                .all(|(j, expected)| expected.is_none_or(|b| data[i + j] == b));
            if hit {
                if matches.len() == limit {
                    truncated = true;
                    break 'outer;
                }
                let addr = region.start.saturating_add(i as u64);
                matches.push(json!({
                    "address": hex(addr),
                    "region": region.name,
                    "place": crate::symbols::place(&snap.program, Some(&snap.knowledge), addr),
                }));
            }
        }
    }

    Ok(json!({
        "image": snap.image,
        "matches": matches,
        "truncated": truncated,
    }))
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
        "image": snap.image,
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
        "image": snap.image,
        "type": def,
    }))
}

//
// MARK: Write handlers (reused by both single write tools and batch_edit)
//

fn apply_write_op(op: &str, args: &Value, session: &mut Session<'_>) -> Result<Value, ToolError> {
    match op {
        "rename" => {
            let address = require_address(args, "address")?;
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
                Ok(json!({ "op": "rename", "address": hex(address), "selector": selector, "name": name }))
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
            let address = require_address(args, "address")?;
            let comment = args
                .get("comment")
                .and_then(Value::as_str)
                .ok_or_else(|| ToolError::InvalidParams("`comment` must be a string".into()))?;
            let kind = args.get("kind").and_then(Value::as_str).unwrap_or("address");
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
                    let selector = args
                        .get("selector")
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
                        return Err(ToolError::Failed("unexpected set_local_comment response".into()));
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
            let address = require_address(args, "address")?;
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
                return Err(ToolError::Failed("unexpected set_signature response".into()));
            };
            res.map_err(call_error)?;
            Ok(json!({ "op": "set_signature", "address": hex(address), "prototype": prototype }))
        }
        "set_local_type" => {
            let address = require_address(args, "address")?;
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
                return Err(ToolError::Failed("unexpected set_local_type response".into()));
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
        "classify_data" => {
            let address = require_address(args, "address")?;
            let kind = args
                .get("kind")
                .and_then(Value::as_str)
                .ok_or_else(|| ToolError::InvalidParams("`kind` must be a string".into()))?;
            let count = args
                .get("count")
                .and_then(Value::as_u64)
                .map(|c| c.clamp(1, u32::MAX as u64) as u32);
            if matches!(kind, "code" | "undefined") {
                let length = args.get("length").and_then(Value::as_u64).unwrap_or(1).max(1);
                let end = address
                    .checked_add(length)
                    .ok_or_else(|| ToolError::InvalidParams("address + length overflows u64".into()))?;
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
            let entry = require_address(args, "address")?;
            let end = optional_address(args, "end")?;
            let name = args.get("name").and_then(Value::as_str).map(str::to_owned);
            let Return::Functions(FunctionReturn::Edited(res)) =
                session.answer(Call::Functions(FunctionCall::CreateFunction {
                    entry,
                    end,
                    name: name.clone(),
                }))
            else {
                return Err(ToolError::Failed("unexpected create_function response".into()));
            };
            res.map_err(call_error)?;
            Ok(json!({ "op": "create_function", "address": hex(entry), "name": name }))
        }
        "delete_function" => {
            let entry = require_address(args, "address")?;
            let Return::Functions(FunctionReturn::Edited(res)) =
                session.answer(Call::Functions(FunctionCall::DeleteFunction(entry)))
            else {
                return Err(ToolError::Failed("unexpected delete_function response".into()));
            };
            res.map_err(call_error)?;
            Ok(json!({ "op": "delete_function", "address": hex(entry) }))
        }
        other => Err(ToolError::InvalidParams(format!(
            "unsupported write operation `{other}`"
        ))),
    }
}

//
// MARK: Parsing & formatting helpers
//

fn hex(addr: u64) -> String {
    format!("0x{addr:x}")
}

fn clamp_limit(value: Option<&Value>, default: u32) -> u32 {
    value
        .and_then(Value::as_u64)
        .map(|v| (v as u32).clamp(1, MAX_LIST_LIMIT))
        .unwrap_or(default)
}

fn require_address(args: &Value, field: &str) -> Result<u64, ToolError> {
    optional_address(args, field)?
        .ok_or_else(|| ToolError::InvalidParams(format!("missing required `{field}` address")))
}

fn optional_address(args: &Value, field: &str) -> Result<Option<u64>, ToolError> {
    let Some(val) = args.get(field) else {
        return Ok(None);
    };
    if val.is_null() {
        return Ok(None);
    }
    if let Some(n) = val.as_u64() {
        return Ok(Some(n));
    }
    if let Some(s) = val.as_str() {
        let trimmed = s.trim();
        let parsed = if let Some(hex_digits) = trimmed
            .strip_prefix("0x")
            .or_else(|| trimmed.strip_prefix("0X"))
        {
            u64::from_str_radix(hex_digits, 16)
        } else {
            trimmed.parse::<u64>()
        };
        return parsed.map(Some).map_err(|_| {
            ToolError::InvalidParams(format!(
                "`{field}` must be a hex string (e.g. \"0x1000\") or non-negative integer, got `{s}`"
            ))
        });
    }
    Err(ToolError::InvalidParams(format!(
        "`{field}` must be an address string or integer"
    )))
}

fn parse_byte_pattern(pattern: &str) -> Result<Vec<Option<u8>>, ToolError> {
    let tokens: Vec<&str> = pattern.split_whitespace().collect();
    if tokens.is_empty() {
        return Err(ToolError::InvalidParams("byte pattern cannot be empty".into()));
    }
    let mut out = Vec::with_capacity(tokens.len());
    for tok in tokens {
        if tok == "?" || tok == "??" {
            out.push(None);
        } else if tok.len() == 2
            && let Ok(byte) = u8::from_str_radix(tok, 16)
        {
            out.push(Some(byte));
        } else {
            return Err(ToolError::InvalidParams(format!(
                "invalid byte token `{tok}` (use two hex digits or `??`)"
            )));
        }
    }
    Ok(out)
}

fn parse_data_type(kind: &str, count: Option<u32>) -> DataType {
    let scalar = match kind.to_ascii_lowercase().as_str() {
        "u8" => Some(Scalar::U8),
        "u16" => Some(Scalar::U16),
        "u32" => Some(Scalar::U32),
        "u64" => Some(Scalar::U64),
        "i8" => Some(Scalar::I8),
        "i16" => Some(Scalar::I16),
        "i32" => Some(Scalar::I32),
        "i64" => Some(Scalar::I64),
        "f32" => Some(Scalar::F32),
        "f64" => Some(Scalar::F64),
        "ptr" | "pointer" => Some(Scalar::Pointer),
        _ => None,
    };
    if let Some(element) = scalar {
        return match count {
            Some(c) if c > 1 => DataType::Array(ArrayType { element, count: c }),
            _ => DataType::Scalar(element),
        };
    }
    match kind.to_ascii_lowercase().as_str() {
        "ascii" | "cstr" | "string" => DataType::StringData(StringEncoding::Ascii),
        "utf8" | "utf-8" => DataType::StringData(StringEncoding::Utf8),
        "utf16" | "utf-16" => DataType::StringData(StringEncoding::Utf16),
        "utf32" | "utf-32" => DataType::StringData(StringEncoding::Utf32),
        _ => DataType::Typed(TypedData {
            type_name: kind.to_owned(),
            count: count.unwrap_or(1),
        }),
    }
}

fn call_error(err: CallError) -> ToolError {
    match err {
        CallError::Denied(_) => ToolError::ReadOnly,
        CallError::Invalid(msg) => ToolError::InvalidParams(msg),
        CallError::NoProgram => ToolError::Failed("no program is open".into()),
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::TcpStream;
    use std::sync::{Arc, Mutex};

    use kirin_core::program::Program;
    use serde_json::{Value, json};

    use crate::knowledge::{Batch, Knowledge};
    use crate::references::Index;
    use crate::server::{
        ActiveContext, CommitResult, HostBridge, NavigateResult, ProgramSnapshot, ProgramSummary,
        ServerConfig, ServerHandle,
    };

    struct MockHost {
        image: String,
        program: Arc<Program>,
        references: Arc<Index>,
        knowledge: Mutex<Arc<Knowledge>>,
        cursor: Mutex<u64>,
    }

    impl MockHost {
        fn new() -> Self {
            let program = Arc::new(kirin_core::program::sample());
            let references = Arc::new(Index::new(&program));
            let dir = std::env::temp_dir().join(format!(
                "kirin-mcp-test-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            std::fs::create_dir_all(&dir).unwrap();
            let knowledge = Arc::new(
                Knowledge::load_at(&program, None, dir.join("test.kirin"))
                    .expect("create temporary project knowledge"),
            );
            let start = program.functions[0].start;
            Self {
                image: program.image.clone(),
                program,
                references,
                knowledge: Mutex::new(knowledge),
                cursor: Mutex::new(start),
            }
        }
    }

    impl HostBridge for MockHost {
        fn list_programs(&self) -> Vec<ProgramSummary> {
            vec![ProgramSummary {
                image: self.image.clone(),
                name: self.program.name.clone(),
                architecture: self.program.architecture.clone(),
                project_title: self.program.name.clone(),
                active: true,
                modified: false,
            }]
        }

        fn active_context(&self) -> Option<ActiveContext> {
            Some(ActiveContext {
                image: self.image.clone(),
                name: self.program.name.clone(),
                architecture: self.program.architecture.clone(),
                address: *self.cursor.lock().unwrap(),
                selection: None,
            })
        }

        fn snapshot(&self, image: Option<&str>) -> Result<ProgramSnapshot, String> {
            if let Some(req) = image
                && req != self.image
            {
                return Err(format!("unknown program image: {req}"));
            }
            Ok(ProgramSnapshot {
                image: self.image.clone(),
                program: Arc::clone(&self.program),
                references: Arc::clone(&self.references),
                knowledge: Arc::clone(&self.knowledge.lock().unwrap()),
                source: None,
                pcode: None,
            })
        }

        fn navigate(&self, _image: Option<&str>, address: u64) -> Result<NavigateResult, String> {
            *self.cursor.lock().unwrap() = address;
            Ok(NavigateResult {
                image: self.image.clone(),
                address,
            })
        }

        fn commit_batch(&self, _image: &str, batch: Batch) -> Result<CommitResult, String> {
            let mut guard = self.knowledge.lock().unwrap();
            let changes = batch.len();
            let expected = guard.revision();
            let next = guard.commit_batch(
                expected,
                crate::knowledge::action::Action::RunExtension { extension: "MCP".into(), command: "edit".into() },
                batch,
            )?;
            let revision = next.revision();
            *guard = Arc::new(next);
            Ok(CommitResult {
                image: self.image.clone(),
                revision,
                changes,
            })
        }
    }

    fn http_raw(port: u16, request: &str) -> (u16, String) {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        stream.flush().unwrap();
        let mut buf = String::new();
        stream.read_to_string(&mut buf).unwrap();
        let status = buf
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|c| c.parse::<u16>().ok())
            .unwrap_or(0);
        let body = buf.split_once("\r\n\r\n").map(|(_, b)| b).unwrap_or("");
        (status, body.to_owned())
    }

    fn post_json(port: u16, path: &str, token: &str, payload: &Value) -> (u16, Value) {
        let body = serde_json::to_string(payload).unwrap();
        let req = format!(
            "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        let (status, resp_body) = http_raw(port, &req);
        let parsed = if resp_body.is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&resp_body).unwrap_or(Value::String(resp_body))
        };
        (status, parsed)
    }

    #[test]
    fn http_security_rejects_bad_host_origin_and_token() {
        let host = Arc::new(MockHost::new());
        let server = ServerHandle::start(
            host,
            ServerConfig {
                port: 0,
                read_only: true,
                discovery_path: None,
            },
        )
        .unwrap();
        let info = server.info();

        // Missing auth -> 401
        let (status, _) = http_raw(
            info.port,
            &format!("GET /health HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n", info.port),
        );
        assert_eq!(status, 401);

        // Non-loopback Host -> 403
        let (status, _) = http_raw(
            info.port,
            &format!(
                "GET /health HTTP/1.1\r\nHost: evil.example\r\nAuthorization: Bearer {}\r\nConnection: close\r\n\r\n",
                info.token
            ),
        );
        assert_eq!(status, 403);

        // Browser Origin header -> 403
        let (status, _) = http_raw(
            info.port,
            &format!(
                "GET /health HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nOrigin: https://evil.example\r\nAuthorization: Bearer {}\r\nConnection: close\r\n\r\n",
                info.port, info.token
            ),
        );
        assert_eq!(status, 403);

        // Valid loopback + Bearer -> 200
        let (status, body) = http_raw(
            info.port,
            &format!(
                "GET /health HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nConnection: close\r\n\r\n",
                info.port, info.token
            ),
        );
        assert_eq!(status, 200);
        let parsed: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(parsed["status"], "ok");
        assert_eq!(parsed["read_only"], true);
    }

    #[test]
    fn mcp_and_rpc_read_write_and_batch_edit_flow() {
        let host = Arc::new(MockHost::new());
        let discovery = std::env::temp_dir().join(format!(
            "kirin-server-discovery-{}.json",
            std::process::id()
        ));
        let mut server = ServerHandle::start(
            host,
            ServerConfig {
                port: 0,
                read_only: true,
                discovery_path: Some(discovery.clone()),
            },
        )
        .unwrap();
        let info = server.info();
        assert!(discovery.exists());

        // 1. MCP initialize + notification + tools/list
        let (status, init) = post_json(
            info.port,
            "/mcp",
            &info.token,
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }),
        );
        assert_eq!(status, 200);
        assert_eq!(init["result"]["serverInfo"]["name"], "kirin");

        let (status, _) = post_json(
            info.port,
            "/mcp",
            &info.token,
            &json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        );
        assert_eq!(status, 202);

        let (status, listed) = post_json(
            info.port,
            "/mcp",
            &info.token,
            &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
        );
        assert_eq!(status, 200);
        assert!(listed["result"]["tools"].as_array().unwrap().len() >= 20);

        // 2. Read tools over /mcp and /rpc
        let (status, funcs) = post_json(
            info.port,
            "/rpc",
            &info.token,
            &json!({ "jsonrpc": "2.0", "id": 3, "method": "list_functions", "params": {} }),
        );
        assert_eq!(status, 200);
        let first_entry = funcs["result"]["functions"][0]["entry"]
            .as_str()
            .unwrap()
            .to_owned();

        let (status, disasm) = post_json(
            info.port,
            "/rpc",
            &info.token,
            &json!({
                "jsonrpc": "2.0",
                "id": 4,
                "method": "disassemble",
                "params": { "function": first_entry, "limit": 10 }
            }),
        );
        assert_eq!(status, 200);
        assert!(!disasm["result"]["instructions"].as_array().unwrap().is_empty());

        // 3. Write blocked while read_only == true
        let (status, blocked) = post_json(
            info.port,
            "/mcp",
            &info.token,
            &json!({
                "jsonrpc": "2.0",
                "id": 5,
                "method": "tools/call",
                "params": {
                    "name": "rename",
                    "arguments": { "address": first_entry, "name": "entry_renamed" }
                }
            }),
        );
        assert_eq!(status, 200);
        assert_eq!(blocked["result"]["isError"], true);

        // 4. Toggle read_only off live (no restart, same token!) and run atomic batch_edit
        server.set_read_only(false);
        let (status, edited) = post_json(
            info.port,
            "/rpc",
            &info.token,
            &json!({
                "jsonrpc": "2.0",
                "id": 6,
                "method": "batch_edit",
                "params": {
                    "operations": [
                        { "op": "rename", "address": first_entry, "name": "entry_renamed" },
                        { "op": "set_comment", "address": first_entry, "comment": "audited entry", "kind": "function" }
                    ]
                }
            }),
        );
        assert_eq!(status, 200);
        assert_eq!(edited["result"]["committed"], true);
        assert_eq!(edited["result"]["changes"], 2);

        // Verify rename and comment are visible immediately
        let (status, got) = post_json(
            info.port,
            "/rpc",
            &info.token,
            &json!({
                "jsonrpc": "2.0",
                "id": 7,
                "method": "get_function",
                "params": { "address": first_entry }
            }),
        );
        assert_eq!(status, 200);
        assert_eq!(got["result"]["name"], "entry_renamed");
        assert_eq!(got["result"]["comment"], "audited entry");

        // 5. Stop removes discovery file cleanly
        server.stop();
        assert!(!discovery.exists());
    }
}
