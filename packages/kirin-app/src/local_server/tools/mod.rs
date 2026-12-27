//! Shared tool registry and domain handlers for `/mcp` and `/rpc`.
//!
//! Program-scoped handlers execute through [`crate::extensions::Session`] so read/write semantics,
//! linkage resolution, type parsing, decompilation, and atomic knowledge transactions stay
//! identical across WASM extensions, MCP agents, and scripting clients.

mod decompile;
mod export;
mod memory;
mod program;
mod project;
mod types;

#[cfg(test)]
mod tests;

use std::fmt;

use kirin_extension_protocol::{
    CallError,
    data::{ArrayType, DataType, Scalar, StringEncoding, TypedData},
};
use serde_json::{Value, json};

use crate::extensions::Session;

use super::{AnalysisOptionsPatch, ProgramSnapshot, ServerState};

pub(super) const MAX_READ_BYTES: u64 = 4096;
pub(super) const MAX_LIST_LIMIT: u32 = 500;
pub(super) const DEFAULT_LIST_LIMIT: u32 = 100;
pub(super) const MAX_CALL_GRAPH_DEPTH: usize = 4;
pub(super) const MAX_CALL_GRAPH_NODES: usize = 200;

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

fn humanize_tool_name(name: &str) -> String {
    name.split('_')
        .map(|word| match word {
            "cfg" => "CFG".to_owned(),
            "pdb" => "PDB".to_owned(),
            "svd" => "SVD".to_owned(),
            "isa" => "ISA".to_owned(),
            "pcode" => "P-Code".to_owned(),
            "xrefs" => "Xrefs".to_owned(),
            "id" => "ID".to_owned(),
            other => {
                let mut chars = other.chars();
                match chars.next() {
                    Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
                    None => String::new(),
                }
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn is_idempotent_write(name: &str) -> bool {
    matches!(
        name,
        "navigate"
            | "save_project"
            | "cancel_analysis"
            | "add_seed"
            | "set_memory_regions"
            | "classify_ranges"
            | "edit_function"
            | "rename"
            | "set_comment"
            | "set_function_comment"
            | "set_prototype"
            | "set_constant_display"
            | "force_union_field"
            | "set_decompiler_language"
            | "define_types"
            | "retype_local"
            | "retype_data"
            | "adopt_debug_type"
    )
}

pub(super) fn tool(
    name: &str,
    description: &str,
    read_only: bool,
    destructive: bool,
    input_schema: Value,
) -> Value {
    let title = humanize_tool_name(name);
    let idempotent = read_only || (!destructive && is_idempotent_write(name));
    json!({
        "name": name,
        "title": title,
        "description": description,
        "inputSchema": input_schema,
        "annotations": {
            "title": title,
            "readOnlyHint": read_only,
            "destructiveHint": destructive,
            "idempotentHint": idempotent,
            "openWorldHint": false
        }
    })
}

/// Returns MCP tool descriptors for `tools/list`, hiding mutating tools when `read_only` is true.
pub fn mcp_tool_descriptors_for(read_only: bool) -> Vec<Value> {
    let all = mcp_tool_descriptors();
    if !read_only {
        return all;
    }
    all.into_iter()
        .filter(|t| {
            t.get("annotations")
                .and_then(|a| a.get("readOnlyHint"))
                .and_then(Value::as_bool)
                .unwrap_or(false)
        })
        .collect()
}

/// Returns all MCP tool descriptors regardless of read-only mode.
pub fn mcp_tool_descriptors() -> Vec<Value> {
    let program_id_prop = json!({
        "type": "string",
        "description": "Optional program image ID from list_programs. Defaults to the currently focused program."
    });
    let addr_schema = json!({
        "oneOf": [
            { "type": "string", "description": "Hex address (e.g. \"0x401000\"), decimal string, or symbol/function name (e.g. \"main\")" },
            { "type": "integer", "minimum": 0 }
        ]
    });

    let mut tools = Vec::new();
    tools.extend(project::descriptors(&program_id_prop, &addr_schema));
    tools.extend(memory::descriptors(&program_id_prop, &addr_schema));
    tools.extend(program::descriptors(&program_id_prop, &addr_schema));
    tools.extend(decompile::descriptors(&program_id_prop, &addr_schema));
    tools.extend(types::descriptors(&program_id_prop, &addr_schema));
    tools.extend(export::descriptors(&program_id_prop, &addr_schema));
    tools
}

/// Dispatches a named tool call against `state`.
pub(crate) fn dispatch(name: &str, args: &Value, state: &ServerState) -> Result<Value, ToolError> {
    if let Some(res) = project::try_dispatch(name, args, state) {
        return res;
    }
    if let Some(res) = memory::try_dispatch(name, args, state) {
        return res;
    }
    if let Some(res) = program::try_dispatch(name, args, state) {
        return res;
    }
    if let Some(res) = decompile::try_dispatch(name, args, state) {
        return res;
    }
    if let Some(res) = types::try_dispatch(name, args, state) {
        return res;
    }
    if let Some(res) = export::try_dispatch(name, args, state) {
        return res;
    }
    Err(ToolError::UnknownTool(name.to_owned()))
}

pub(super) fn snapshot(args: &Value, state: &ServerState) -> Result<ProgramSnapshot, ToolError> {
    let program_id = args.get("program_id").and_then(Value::as_str);
    state.bridge.snapshot(program_id).map_err(ToolError::Failed)
}

pub(super) fn make_session<'a>(snap: &'a ProgramSnapshot, allow_edits: bool) -> Session<'a> {
    Session::new_direct(
        &snap.program,
        &snap.references,
        &snap.knowledge,
        "mcp",
        allow_edits,
    )
    .with_source(snap.source.as_deref())
}

pub(super) fn commit_session(
    program_id: &str,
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
                .commit_batch(program_id, batch)
                .map_err(ToolError::Failed)?,
        )
    };
    if let Some(obj) = payload.as_object_mut() {
        obj.insert("program_id".into(), json!(program_id));
        if let Some(c) = commit {
            state.events.notify_program_updated(program_id);
            obj.insert("committed".into(), json!(true));
            obj.insert("revision".into(), json!(c.revision));
            obj.insert("changes".into(), json!(c.changes));
        } else {
            obj.insert("committed".into(), json!(false));
        }
    }
    Ok(payload)
}

pub(super) fn hex(addr: u64) -> String {
    format!("0x{addr:x}")
}

pub(super) fn clamp_limit(value: Option<&Value>, default: u32) -> u32 {
    value
        .and_then(Value::as_u64)
        .map(|v| (v as u32).clamp(1, MAX_LIST_LIMIT))
        .unwrap_or(default)
}

pub(super) fn is_auto_function_name(name: &str) -> bool {
    name.starts_with("FUN_") || name.starts_with("sub_") || name.starts_with("fn_")
}

pub(super) fn required_str<'a>(args: &'a Value, field: &str) -> Result<&'a str, ToolError> {
    args.get(field)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ToolError::InvalidParams(format!("missing required string `{field}`")))
}

pub(super) fn parse_numeric_optional(args: &Value, field: &str) -> Result<Option<u64>, ToolError> {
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
            ToolError::InvalidParams(format!("`{field}` must be a hex or decimal integer"))
        });
    }
    Err(ToolError::InvalidParams(format!(
        "`{field}` must be a hex string or integer"
    )))
}

pub(super) fn parse_optional_analysis_options(
    args: &Value,
    field: &str,
) -> Result<Option<AnalysisOptionsPatch>, ToolError> {
    match args.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(obj @ Value::Object(_)) => parse_analysis_options_patch(obj).map(Some),
        Some(_) => Err(ToolError::InvalidParams(format!(
            "`{field}` must be an object"
        ))),
    }
}

fn parse_analysis_options_patch(obj: &Value) -> Result<AnalysisOptionsPatch, ToolError> {
    let opt_bool = |key: &str| -> Result<Option<bool>, ToolError> {
        match obj.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Bool(b)) => Ok(Some(*b)),
            Some(_) => Err(ToolError::InvalidParams(format!(
                "`{key}` must be a boolean"
            ))),
        }
    };

    let dwarf = opt_bool("dwarf")?;
    let pdb = opt_bool("pdb")?;
    let folder = opt_bool("folder")?;

    let lanes = match obj.get("lanes") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => match s.trim().to_ascii_lowercase().as_str() {
            "automatic" | "auto" => Some(None),
            _ => {
                return Err(ToolError::InvalidParams(
                    "`lanes` string must be \"automatic\" or \"auto\"".into(),
                ));
            }
        },
        Some(Value::Number(n)) => {
            let count = n.as_u64().ok_or_else(|| {
                ToolError::InvalidParams("`lanes` must be a non-negative integer".into())
            })?;
            if count == 0 {
                Some(None)
            } else {
                let count = usize::try_from(count).map_err(|_| {
                    ToolError::InvalidParams("`lanes` value is out of range".into())
                })?;
                Some(Some(count))
            }
        }
        Some(_) => {
            return Err(ToolError::InvalidParams(
                "`lanes` must be \"automatic\" or a non-negative integer".into(),
            ));
        }
    };

    let signatures = match obj.get("signatures") {
        None | Some(Value::Null) => None,
        Some(Value::Array(arr)) => {
            let mut files = Vec::with_capacity(arr.len());
            for item in arr {
                let s = item.as_str().ok_or_else(|| {
                    ToolError::InvalidParams(
                        "`signatures` entries must be file path strings".into(),
                    )
                })?;
                files.push(std::path::PathBuf::from(s));
            }
            Some(files)
        }
        Some(_) => {
            return Err(ToolError::InvalidParams(
                "`signatures` must be an array of file path strings".into(),
            ));
        }
    };

    let entry = match obj.get("entry") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(_) => Some(parse_numeric_optional(obj, "entry")?),
    };

    let svd_path = match obj.get("svd_path") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                Some(None)
            } else {
                Some(Some(std::path::PathBuf::from(trimmed)))
            }
        }
        Some(_) => {
            return Err(ToolError::InvalidParams(
                "`svd_path` must be a file path string or null".into(),
            ));
        }
    };

    Ok(AnalysisOptionsPatch {
        dwarf,
        pdb,
        lanes,
        folder,
        signatures,
        entry,
        svd_path,
    })
}

pub(super) fn resolve_required_address(
    args: &Value,
    field: &str,
    snap: &ProgramSnapshot,
) -> Result<u64, ToolError> {
    resolve_optional_address(args, field, snap)?
        .ok_or_else(|| ToolError::InvalidParams(format!("missing required `{field}` address")))
}

/// Resolves an address argument accepting an integer, hex/decimal string, or symbol name.
pub(super) fn resolve_optional_address(
    args: &Value,
    field: &str,
    snap: &ProgramSnapshot,
) -> Result<Option<u64>, ToolError> {
    let Some(val) = args.get(field) else {
        return Ok(None);
    };
    if val.is_null() {
        return Ok(None);
    }
    if let Some(n) = val.as_u64() {
        return Ok(Some(n));
    }
    let Some(raw) = val.as_str() else {
        return Err(ToolError::InvalidParams(format!(
            "`{field}` must be an address string, symbol name, or integer"
        )));
    };
    let trimmed = raw.trim();
    if let Some(hex_digits) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        return u64::from_str_radix(hex_digits, 16).map(Some).map_err(|_| {
            ToolError::InvalidParams(format!("invalid hex address `{trimmed}` for `{field}`"))
        });
    }
    if let Ok(n) = trimmed.parse::<u64>() {
        return Ok(Some(n));
    }

    // Resolve exact symbol name: user renames, functions, labels, exports, imports.
    for func in &snap.program.functions {
        let shown = crate::symbols::name(&snap.program, Some(&snap.knowledge), func.start)
            .unwrap_or(&func.name);
        if shown == trimmed || func.name == trimmed {
            return Ok(Some(func.start));
        }
    }
    for exp in &snap.program.linkage.exports {
        if exp.name == trimmed || exp.display() == trimmed {
            return Ok(Some(exp.address));
        }
    }
    let resolved = crate::linkage::resolve(&snap.program);
    for reached in resolved.imports {
        let imp = &snap.program.linkage.imports[reached.import];
        if imp.name == trimmed || imp.display() == trimmed {
            return Ok(Some(reached.address));
        }
    }
    for (&addr, label) in &snap.program.labels {
        if label == trimmed {
            return Ok(Some(addr));
        }
    }
    for data in snap.program.data.iter() {
        let shown = crate::symbols::name(&snap.program, Some(&snap.knowledge), data.address)
            .unwrap_or(&data.label);
        if shown == trimmed || data.label == trimmed {
            return Ok(Some(data.address));
        }
    }
    for (loc, prop, value) in snap.knowledge.annotations(&snap.program) {
        if prop == crate::knowledge::Property::Name && value == trimmed {
            return Ok(Some(loc.virtual_address));
        }
    }

    Err(ToolError::InvalidParams(format!(
        "could not resolve `{trimmed}` as an address or symbol name for `{field}`"
    )))
}

pub(super) fn resolve_function_start(
    args: &Value,
    snap: &ProgramSnapshot,
) -> Result<u64, ToolError> {
    let addr = resolve_required_address(args, "address", snap)?;
    let func = snap
        .program
        .function_at(addr)
        .ok_or_else(|| ToolError::Failed(format!("No function contains address {}", hex(addr))))?;
    Ok(func.start)
}

pub(super) fn parse_byte_pattern(pattern: &str) -> Result<Vec<Option<u8>>, ToolError> {
    let tokens: Vec<&str> = pattern.split_whitespace().collect();
    if tokens.is_empty() {
        return Err(ToolError::InvalidParams(
            "byte pattern cannot be empty".into(),
        ));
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

pub(super) fn parse_data_type(kind: &str, count: Option<u32>) -> DataType {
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

pub(super) fn call_error(err: CallError) -> ToolError {
    match err {
        CallError::Denied(_) => ToolError::ReadOnly,
        CallError::Invalid(msg) => ToolError::InvalidParams(msg),
        CallError::NoProgram => ToolError::Failed("no program is open".into()),
    }
}
