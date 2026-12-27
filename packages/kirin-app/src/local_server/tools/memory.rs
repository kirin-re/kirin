//! Memory layout, raw targets, regions, byte/string/pointer inspection, and range classification.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use kirin_core::data::{
    DataType as CoreDataType, Encoding as CoreStringEncoding, Scalar as CoreScalar,
};
use kirin_extension_protocol::{
    Call, Return,
    data::{Call as DataCall, Return as DataReturn},
    program::{Call as ProgramCall, Return as ProgramReturn},
};
use serde_json::{Value, json};

use crate::knowledge::Classification;
use crate::memory::layout::{Backing, Block, Layout};

use super::super::{ProgramSnapshot, ServerState};
use super::{
    DEFAULT_LIST_LIMIT, MAX_LIST_LIMIT, MAX_READ_BYTES, ToolError, call_error, clamp_limit, hex,
    make_session, parse_byte_pattern, parse_numeric_optional, required_str,
    resolve_optional_address, resolve_required_address, snapshot, tool,
};

pub(super) fn descriptors(program_id_prop: &Value, addr_schema: &Value) -> Vec<Value> {
    vec![
        tool(
            "list_raw_targets",
            "Search or list supported SLEIGH target IDs and instruction sets for raw binary import.",
            true,
            false,
            json!({
                "type": "object",
                "properties": {
                    "query": { "type": "string", "description": "Optional substring filter on target ID, architecture, or description (e.g. \"ARM\", \"Cortex\", \"MIPS\")." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": MAX_LIST_LIMIT, "default": 50 }
                }
            }),
        ),
        tool(
            "list_memory_regions",
            "Inspect the full memory layout of an open program: regions, backing sources/offsets, R/W/X/MMIO flags, overlays, analysis exclusions, and embedded project sources.",
            true,
            false,
            json!({ "type": "object", "properties": { "program_id": program_id_prop } }),
        ),
        tool(
            "set_memory_regions",
            "Replace a program's memory layout with custom blocks (or pass `restore: true` to revert to the loader's original layout). Undoable with Ctrl+Z (requires write mode).",
            false,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "restore": { "type": "boolean", "description": "Restore the loader's original memory layout (default false)." },
                    "blocks": {
                        "type": "array",
                        "description": "Complete list of memory blocks when `restore` is false.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "name": { "type": "string" },
                                "space": { "type": "string", "description": "Address space name (defaults to the program's primary address space)." },
                                "start": addr_schema,
                                "length": { "description": "Region length in bytes (hex string or integer)." },
                                "readable": { "type": "boolean", "default": true },
                                "writable": { "type": "boolean", "default": false },
                                "executable": { "type": "boolean", "default": false },
                                "backing": { "type": "string", "enum": ["file", "zero", "mmio", "unavailable"], "default": "zero" },
                                "source": { "type": ["string", "null"], "description": "Optional embedded source ID (`sha256:...`) from `embed_source_file` (defaults to the program's primary file)." },
                                "offset": { "description": "File offset in bytes when backing is \"file\" (default 0)." },
                                "initialized": { "description": "Initialized byte count read from file when backing is \"file\" (defaults to `length`)." }
                            },
                            "required": ["name", "start", "length"]
                        }
                    }
                }
            }),
        ),
        tool(
            "embed_source_file",
            "Embed an additional binary file into the open project so it can be mapped into memory regions via `set_memory_regions` (requires write mode).",
            false,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "path": { "type": "string", "description": "Path to the binary file to embed into the project." }
                },
                "required": ["path"]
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
                    "program_id": program_id_prop,
                    "address": addr_schema,
                    "length": { "type": "integer", "minimum": 1, "maximum": MAX_READ_BYTES }
                },
                "required": ["address", "length"]
            }),
        ),
        tool(
            "read_string",
            "Read a null-terminated string (ascii, utf8, or utf16) at any mapped address, even if unclassified.",
            true,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "address": addr_schema,
                    "encoding": { "type": "string", "enum": ["ascii", "utf8", "utf16"], "default": "utf8" },
                    "max_bytes": { "type": "integer", "minimum": 1, "maximum": MAX_READ_BYTES, "default": 512 }
                },
                "required": ["address"]
            }),
        ),
        tool(
            "read_pointers",
            "Read an array of pointer-sized values (respecting endianness and pointer width) and resolve symbol names for each target. Useful for vtables and jump/dispatch tables.",
            true,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "address": addr_schema,
                    "count": { "type": "integer", "minimum": 1, "maximum": 256, "default": 16 }
                },
                "required": ["address"]
            }),
        ),
        tool(
            "list_data",
            "List defined data items (globals, tables, inferred data) in address order with optional substring filter.",
            true,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "start": addr_schema,
                    "filter": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": MAX_LIST_LIMIT }
                }
            }),
        ),
        tool(
            "get_data",
            "Get the defined data item covering an address, including its label and decoded display value.",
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
            "search_strings",
            "Search defined strings in the program by case-insensitive substring match.",
            true,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "query": { "type": "string", "description": "Case-insensitive substring to match (empty lists strings)" },
                    "offset": { "type": "integer", "minimum": 0 },
                    "limit": { "type": "integer", "minimum": 1, "maximum": MAX_LIST_LIMIT }
                }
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
                    "program_id": program_id_prop,
                    "pattern": { "type": "string" },
                    "limit": { "type": "integer", "minimum": 1, "maximum": MAX_LIST_LIMIT }
                },
                "required": ["pattern"]
            }),
        ),
        tool(
            "list_classifications",
            "List explicit user byte-range classifications (code, data, or undefined) layered over automatic analysis.",
            true,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "limit": { "type": "integer", "minimum": 1, "maximum": MAX_LIST_LIMIT }
                }
            }),
        ),
        tool(
            "classify_ranges",
            "Bulk-classify one or more byte ranges as `code`, `undefined`, a data type (`u8`/`u16`/`u32`/`u64`/`i8`/`i16`/`i32`/`i64`/`f32`/`f64`/`ptr`/`ascii`/`utf8`/`utf16`/`utf32` or named struct), or `null` to restore automatic analysis. Undoable (requires write mode).",
            false,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "ranges": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "start": addr_schema,
                                "end": addr_schema
                            },
                            "required": ["start", "end"]
                        }
                    },
                    "kind": { "type": ["string", "null"], "description": "\"code\", \"undefined\", a data type name, or null to restore automatic analysis." }
                },
                "required": ["ranges"]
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
        "list_raw_targets" => handle_list_raw_targets(args),
        "list_memory_regions" => snapshot(args, state).and_then(|s| handle_list_memory_regions(&s)),
        "set_memory_regions" => handle_set_memory_regions(args, state),
        "embed_source_file" => handle_embed_source_file(args, state),
        "read_memory" => snapshot(args, state).and_then(|s| handle_read_memory(args, &s)),
        "read_string" => snapshot(args, state).and_then(|s| handle_read_string(args, &s)),
        "read_pointers" => snapshot(args, state).and_then(|s| handle_read_pointers(args, &s)),
        "list_data" => snapshot(args, state).and_then(|s| handle_list_data(args, &s)),
        "get_data" => snapshot(args, state).and_then(|s| handle_get_data(args, &s)),
        "search_strings" => snapshot(args, state).and_then(|s| handle_search_strings(args, &s)),
        "search_bytes" => snapshot(args, state).and_then(|s| handle_search_bytes(args, &s)),
        "list_classifications" => {
            snapshot(args, state).and_then(|s| handle_list_classifications(args, &s))
        }
        "classify_ranges" => handle_classify_ranges(args, state),
        _ => return None,
    };
    Some(res)
}

fn handle_list_raw_targets(args: &Value) -> Result<Value, ToolError> {
    let query = args
        .get("query")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let limit = clamp_limit(args.get("limit"), 50) as usize;
    let targets = crate::analysis::open::raw_targets().map_err(ToolError::Failed)?;
    let all = targets.all();
    let indices: Vec<usize> = if query.is_empty() {
        (0..all.len()).collect()
    } else {
        targets.search(query)
    };
    let total = indices.len();
    let items: Vec<Value> = indices
        .into_iter()
        .take(limit)
        .map(|i| {
            let t = &all[i];
            json!({
                "id": t.id,
                "language": t.language(),
                "description": t.description,
                "instruction_sets": t.instruction_sets,
                "deprecated": t.deprecated,
            })
        })
        .collect();
    Ok(json!({
        "total": total,
        "truncated": total > items.len(),
        "targets": items,
    }))
}

fn handle_list_memory_regions(snap: &ProgramSnapshot) -> Result<Value, ToolError> {
    let custom = snap
        .knowledge
        .memory_layout(&snap.program)
        .map_err(ToolError::Failed)?;
    let is_custom = custom.is_some();
    let layout = custom
        .cloned()
        .unwrap_or_else(|| Layout::from_program(&snap.program));

    let blocks: Vec<Value> = layout
        .blocks
        .iter()
        .map(|b| {
            let (backing, source, offset, initialized) = match &b.backing {
                Backing::File {
                    source,
                    offset,
                    initialized,
                } => ("file", source.clone(), Some(*offset), Some(*initialized)),
                Backing::Zero => ("zero", None, None, None),
                Backing::Mmio => ("mmio", None, None, None),
                Backing::Unavailable => ("unavailable", None, None, None),
            };
            json!({
                "name": b.name,
                "space": b.space,
                "start": hex(b.start),
                "end": b.end().map(hex),
                "length": b.length,
                "readable": b.readable,
                "writable": b.writable,
                "executable": b.executable,
                "backing": backing,
                "source": source,
                "offset": offset,
                "initialized": initialized,
            })
        })
        .collect();

    let overlays: Vec<Value> = snap
        .program
        .overlays
        .iter()
        .map(|ov| {
            json!({
                "name": ov.name,
                "regions": ov.regions.iter().map(|r| json!({
                    "name": r.name,
                    "start": hex(r.start),
                    "length": r.length,
                    "readable": r.readable,
                    "writable": r.writable,
                    "executable": r.executable,
                })).collect::<Vec<_>>(),
            })
        })
        .collect();

    let exclusions: Vec<Value> = snap
        .program
        .analysis_exclusions
        .iter()
        .map(|r| json!({ "start": hex(r.start), "end": hex(r.end) }))
        .collect();

    let sources: Vec<Value> = snap
        .knowledge
        .sources()
        .iter()
        .map(|s| json!({ "id": s.id, "name": s.name, "size": s.size }))
        .collect();

    Ok(json!({
        "program_id": snap.program_id,
        "address_space": snap.program.address_space,
        "custom_layout": is_custom,
        "blocks": blocks,
        "overlays": overlays,
        "analysis_exclusions": exclusions,
        "load_fixups_count": snap.program.load_fixups.len(),
        "embedded_sources": sources,
    }))
}

fn handle_set_memory_regions(args: &Value, state: &ServerState) -> Result<Value, ToolError> {
    if state.is_read_only() {
        return Err(ToolError::ReadOnly);
    }
    let snap = snapshot(args, state)?;
    let restore = args
        .get("restore")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let new_layout = if restore {
        None
    } else {
        let arr = args
            .get("blocks")
            .and_then(Value::as_array)
            .ok_or_else(|| {
                ToolError::InvalidParams(
                    "`blocks` must be an array (or pass `restore: true`)".into(),
                )
            })?;
        let mut blocks = Vec::with_capacity(arr.len());
        for (i, item) in arr.iter().enumerate() {
            let name = required_str(item, "name")?.to_owned();
            let space = item
                .get("space")
                .and_then(Value::as_str)
                .unwrap_or(&snap.program.address_space)
                .to_owned();
            let start = parse_numeric_optional(item, "start")?
                .ok_or_else(|| ToolError::InvalidParams(format!("blocks[{i}] missing `start`")))?;
            let length = parse_numeric_optional(item, "length")?
                .ok_or_else(|| ToolError::InvalidParams(format!("blocks[{i}] missing `length`")))?;
            let readable = item
                .get("readable")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let writable = item
                .get("writable")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let executable = item
                .get("executable")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let backing_kind = item
                .get("backing")
                .and_then(Value::as_str)
                .unwrap_or("zero");
            let backing = match backing_kind {
                "file" => {
                    let source = item
                        .get("source")
                        .and_then(Value::as_str)
                        .map(str::to_owned);
                    let offset = parse_numeric_optional(item, "offset")?.unwrap_or(0);
                    let initialized =
                        parse_numeric_optional(item, "initialized")?.unwrap_or(length);
                    Backing::File {
                        source,
                        offset,
                        initialized,
                    }
                }
                "zero" => Backing::Zero,
                "mmio" => Backing::Mmio,
                "unavailable" => Backing::Unavailable,
                other => {
                    return Err(ToolError::InvalidParams(format!(
                        "blocks[{i}]: unknown backing `{other}` (use file, zero, mmio, or unavailable)"
                    )));
                }
            };
            blocks.push(Block {
                name,
                space,
                start,
                length,
                readable,
                writable,
                executable,
                backing,
            });
        }
        let mut layout = Layout { version: 1, blocks };
        layout.sort();
        layout
            .validate(&snap.program.address_space)
            .map_err(ToolError::InvalidParams)?;
        Some(layout)
    };

    let block_count = new_layout.as_ref().map(|l| l.blocks.len());
    let revision = state
        .bridge
        .edit_knowledge(
            &snap.program_id,
            Box::new(move |knowledge, program, source| {
                let expected = knowledge.revision();
                knowledge.edit_memory_layout(expected, &program, source.as_deref(), new_layout)
            }),
        )
        .map_err(ToolError::Failed)?;

    Ok(json!({
        "program_id": snap.program_id,
        "restored": restore,
        "blocks_count": block_count,
        "revision": revision,
    }))
}

fn handle_embed_source_file(args: &Value, state: &ServerState) -> Result<Value, ToolError> {
    if state.is_read_only() {
        return Err(ToolError::ReadOnly);
    }
    let snap = snapshot(args, state)?;
    let path = PathBuf::from(required_str(args, "path")?);
    if !path.is_file() {
        return Err(ToolError::Failed(format!(
            "Source file not found: {}",
            path.display()
        )));
    }
    let embedded = Arc::new(Mutex::new(None));
    let embedded_slot = Arc::clone(&embedded);
    let revision = state
        .bridge
        .edit_knowledge(
            &snap.program_id,
            Box::new(move |knowledge, _program, _source| {
                let (next, source_file) = crate::project::add_source(&knowledge, &path)?;
                *embedded_slot.lock().unwrap() = Some(source_file);
                Ok(next)
            }),
        )
        .map_err(ToolError::Failed)?;

    let source_file = embedded.lock().unwrap().take();
    Ok(json!({
        "program_id": snap.program_id,
        "revision": revision,
        "source": source_file.map(|s| json!({
            "id": s.id,
            "name": s.name,
            "size": s.size,
        })),
    }))
}

fn handle_read_memory(args: &Value, snap: &ProgramSnapshot) -> Result<Value, ToolError> {
    let address = resolve_required_address(args, "address", snap)?;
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
        .map(|&b| {
            if b.is_ascii_graphic() || b == b' ' {
                b as char
            } else {
                '.'
            }
        })
        .collect();
    Ok(json!({
        "program_id": snap.program_id,
        "address": hex(address),
        "length": bytes.len(),
        "hex": hex_str,
        "ascii": ascii,
    }))
}

fn handle_read_string(args: &Value, snap: &ProgramSnapshot) -> Result<Value, ToolError> {
    let address = resolve_required_address(args, "address", snap)?;
    let encoding = args
        .get("encoding")
        .and_then(Value::as_str)
        .unwrap_or("utf8");
    let max_bytes = args
        .get("max_bytes")
        .and_then(Value::as_u64)
        .unwrap_or(512)
        .clamp(1, MAX_READ_BYTES);

    let Some(region) = snap.program.regions.iter().find(|r| r.contains(address)) else {
        return Err(ToolError::Failed(format!(
            "address {} is not mapped",
            hex(address)
        )));
    };
    let region_end = region.start.saturating_add(region.length);
    let read_len = max_bytes.min(region_end.saturating_sub(address));
    let Some(bytes) = snap.program.read(address..address.saturating_add(read_len)) else {
        return Err(ToolError::Failed("could not read mapped bytes".into()));
    };

    let (text, byte_len, terminated) = match encoding {
        "ascii" | "utf8" => {
            let nul = bytes.iter().position(|&b| b == 0);
            let slice = nul.map_or(bytes.as_slice(), |i| &bytes[..i]);
            let s = String::from_utf8_lossy(slice).into_owned();
            (s, slice.len(), nul.is_some())
        }
        "utf16" => {
            let big = snap.program.layout.big_endian;
            let mut units = Vec::new();
            let mut terminated = false;
            for &chunk in bytes.as_chunks::<2>().0 {
                let u = if big {
                    u16::from_be_bytes(chunk)
                } else {
                    u16::from_le_bytes(chunk)
                };
                if u == 0 {
                    terminated = true;
                    break;
                }
                units.push(u);
            }
            let byte_len = units.len() * 2;
            (String::from_utf16_lossy(&units), byte_len, terminated)
        }
        other => {
            return Err(ToolError::InvalidParams(format!(
                "unsupported encoding `{other}` (expected ascii, utf8, or utf16)"
            )));
        }
    };

    Ok(json!({
        "program_id": snap.program_id,
        "address": hex(address),
        "encoding": encoding,
        "text": text,
        "byte_length": byte_len,
        "terminated": terminated,
    }))
}

fn handle_read_pointers(args: &Value, snap: &ProgramSnapshot) -> Result<Value, ToolError> {
    let address = resolve_required_address(args, "address", snap)?;
    let count = args
        .get("count")
        .and_then(Value::as_u64)
        .unwrap_or(16)
        .clamp(1, 256);
    let ptr_size = u64::from(snap.program.layout.pointer_bytes.max(1));
    let total_bytes = count
        .checked_mul(ptr_size)
        .ok_or_else(|| ToolError::InvalidParams("pointer table size overflow".into()))?;
    let end = address
        .checked_add(total_bytes)
        .ok_or_else(|| ToolError::InvalidParams("address + size overflow".into()))?;

    let mut session = make_session(snap, false);
    let Return::Program(ProgramReturn::Bytes(bytes_res)) =
        session.answer(Call::Program(ProgramCall::ReadBytes(address..end)))
    else {
        return Err(ToolError::Failed("unexpected read_bytes response".into()));
    };
    let bytes = bytes_res.map_err(call_error)?;
    let big = snap.program.layout.big_endian;
    let width = ptr_size as usize;

    let mut entries = Vec::with_capacity(count as usize);
    for (idx, chunk) in bytes.chunks_exact(width).enumerate() {
        let value = match width {
            4 => {
                let arr: [u8; 4] = chunk.try_into().unwrap();
                u64::from(if big {
                    u32::from_be_bytes(arr)
                } else {
                    u32::from_le_bytes(arr)
                })
            }
            8 => {
                let arr: [u8; 8] = chunk.try_into().unwrap();
                if big {
                    u64::from_be_bytes(arr)
                } else {
                    u64::from_le_bytes(arr)
                }
            }
            _ => {
                let mut v = 0u64;
                if big {
                    for &b in chunk {
                        v = (v << 8) | u64::from(b);
                    }
                } else {
                    for &b in chunk.iter().rev() {
                        v = (v << 8) | u64::from(b);
                    }
                }
                v
            }
        };
        let slot_addr = address.saturating_add((idx as u64) * ptr_size);
        let mapped = value != 0 && snap.program.regions.iter().any(|r| r.contains(value));
        let symbol = mapped
            .then(|| crate::symbols::name(&snap.program, Some(&snap.knowledge), value))
            .flatten();
        entries.push(json!({
            "index": idx,
            "slot": hex(slot_addr),
            "value": hex(value),
            "mapped": mapped,
            "symbol": symbol,
        }));
    }

    Ok(json!({
        "program_id": snap.program_id,
        "address": hex(address),
        "pointer_size": ptr_size,
        "entries": entries,
    }))
}

fn handle_list_data(args: &Value, snap: &ProgramSnapshot) -> Result<Value, ToolError> {
    let start = resolve_optional_address(args, "start", snap)?.unwrap_or(0);
    let limit = clamp_limit(args.get("limit"), DEFAULT_LIST_LIMIT);
    let filter = args
        .get("filter")
        .and_then(Value::as_str)
        .map(|s| s.to_lowercase());

    let mut session = make_session(snap, false);
    let fetch_limit = if filter.is_some() {
        4096
    } else {
        limit.saturating_add(1)
    };
    let Return::Data(DataReturn::Items(items)) = session.answer(Call::Data(DataCall::Items {
        start,
        limit: fetch_limit,
    })) else {
        return Err(ToolError::Failed("unexpected data items response".into()));
    };

    let mut out = Vec::new();
    let mut truncated = false;
    for item in items {
        if let Some(needle) = &filter
            && !item.label.to_lowercase().contains(needle)
            && !item.display.to_lowercase().contains(needle)
        {
            continue;
        }
        if out.len() == limit as usize {
            truncated = true;
            break;
        }
        out.push(json!({
            "address": hex(item.address),
            "length": item.length,
            "label": item.label,
            "display": item.display,
        }));
    }

    Ok(json!({
        "program_id": snap.program_id,
        "items": out,
        "truncated": truncated,
    }))
}

fn handle_get_data(args: &Value, snap: &ProgramSnapshot) -> Result<Value, ToolError> {
    let address = resolve_required_address(args, "address", snap)?;
    let mut session = make_session(snap, false);
    let Return::Data(DataReturn::Item(found)) =
        session.answer(Call::Data(DataCall::ItemAt(address)))
    else {
        return Err(ToolError::Failed("unexpected data item response".into()));
    };
    let Some(item) = found else {
        return Err(ToolError::Failed(format!(
            "no defined data item covers {}",
            hex(address)
        )));
    };
    Ok(json!({
        "program_id": snap.program_id,
        "address": hex(item.address),
        "length": item.length,
        "label": item.label,
        "display": item.display,
    }))
}

fn handle_search_strings(args: &Value, snap: &ProgramSnapshot) -> Result<Value, ToolError> {
    let query = args
        .get("query")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_lowercase();
    let offset = args.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
    let limit = clamp_limit(args.get("limit"), DEFAULT_LIST_LIMIT) as usize;

    let mut session = make_session(snap, false);
    let mut matched = Vec::new();
    let mut total = 0usize;
    let mut cursor = 0u64;

    loop {
        let Return::Program(ProgramReturn::Strings(page)) =
            session.answer(Call::Program(ProgramCall::Strings {
                start: cursor,
                limit: 4096,
            }))
        else {
            return Err(ToolError::Failed("unexpected strings response".into()));
        };
        if page.is_empty() {
            break;
        }
        let page_len = page.len();
        let last_addr = page.last().map(|s| s.address).unwrap_or(cursor);
        for row in page {
            let matches_query = query.is_empty()
                || row.text.to_lowercase().contains(&query)
                || row.label.to_lowercase().contains(&query)
                || row.region.to_lowercase().contains(&query)
                || hex(row.address).contains(&query);
            if !matches_query {
                continue;
            }
            if total >= offset && matched.len() < limit {
                matched.push(json!({
                    "address": hex(row.address),
                    "length": row.length,
                    "encoding": row.encoding,
                    "text": row.text,
                    "label": row.label,
                    "region": row.region,
                    "references": row.references,
                }));
            }
            total += 1;
        }
        if page_len < 4096 {
            break;
        }
        let Some(next) = last_addr.checked_add(1) else {
            break;
        };
        cursor = next;
    }

    Ok(json!({
        "program_id": snap.program_id,
        "total": total,
        "offset": offset,
        "strings": matched,
        "truncated": offset + matched.len() < total,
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
        "program_id": snap.program_id,
        "matches": matches,
        "truncated": truncated,
    }))
}

fn handle_list_classifications(args: &Value, snap: &ProgramSnapshot) -> Result<Value, ToolError> {
    let limit = clamp_limit(args.get("limit"), DEFAULT_LIST_LIMIT) as usize;
    let ranges = snap
        .knowledge
        .classifications(&snap.program)
        .map_err(ToolError::Failed)?;
    let total = ranges.len();
    let items: Vec<Value> = ranges
        .iter()
        .take(limit)
        .map(|r| {
            let kind = match r.classification {
                Classification::Code => "code".to_owned(),
                Classification::Undefined => "undefined".to_owned(),
                Classification::Data(dt) => format!("data:{dt}"),
            };
            json!({
                "start": hex(r.range.start),
                "end": hex(r.range.end),
                "length": r.range.end.saturating_sub(r.range.start),
                "kind": kind,
            })
        })
        .collect();
    Ok(json!({
        "program_id": snap.program_id,
        "total": total,
        "truncated": total > items.len(),
        "classifications": items,
    }))
}

fn parse_classification_kind(
    kind: &str,
    snap: &ProgramSnapshot,
) -> Result<Classification, ToolError> {
    match kind.trim().to_ascii_lowercase().as_str() {
        "code" => Ok(Classification::Code),
        "undefined" => Ok(Classification::Undefined),
        "u8" => Ok(Classification::Data(CoreDataType::Scalar(
            CoreScalar::Unsigned(1),
        ))),
        "u16" => Ok(Classification::Data(CoreDataType::Scalar(
            CoreScalar::Unsigned(2),
        ))),
        "u32" => Ok(Classification::Data(CoreDataType::Scalar(
            CoreScalar::Unsigned(4),
        ))),
        "u64" => Ok(Classification::Data(CoreDataType::Scalar(
            CoreScalar::Unsigned(8),
        ))),
        "i8" => Ok(Classification::Data(CoreDataType::Scalar(
            CoreScalar::Signed(1),
        ))),
        "i16" => Ok(Classification::Data(CoreDataType::Scalar(
            CoreScalar::Signed(2),
        ))),
        "i32" => Ok(Classification::Data(CoreDataType::Scalar(
            CoreScalar::Signed(4),
        ))),
        "i64" => Ok(Classification::Data(CoreDataType::Scalar(
            CoreScalar::Signed(8),
        ))),
        "f32" => Ok(Classification::Data(CoreDataType::Scalar(
            CoreScalar::Float(4),
        ))),
        "f64" => Ok(Classification::Data(CoreDataType::Scalar(
            CoreScalar::Float(8),
        ))),
        "ptr" | "pointer" => Ok(Classification::Data(CoreDataType::Scalar(
            CoreScalar::Pointer,
        ))),
        "ascii" => Ok(Classification::Data(CoreDataType::String(
            CoreStringEncoding::Ascii,
        ))),
        "utf8" => Ok(Classification::Data(CoreDataType::String(
            CoreStringEncoding::Utf8,
        ))),
        "utf16" => Ok(Classification::Data(CoreDataType::String(
            CoreStringEncoding::Utf16,
        ))),
        "utf32" => Ok(Classification::Data(CoreDataType::String(
            CoreStringEncoding::Utf32,
        ))),
        _ => {
            let table = snap.knowledge.types(&snap.program);
            if let Some(id) = table.by_name(kind.trim()) {
                Ok(Classification::Data(CoreDataType::Typed { id, count: 1 }))
            } else {
                Err(ToolError::InvalidParams(format!(
                    "unknown classification kind `{kind}`"
                )))
            }
        }
    }
}

fn handle_classify_ranges(args: &Value, state: &ServerState) -> Result<Value, ToolError> {
    if state.is_read_only() {
        return Err(ToolError::ReadOnly);
    }
    let snap = snapshot(args, state)?;
    let arr = args
        .get("ranges")
        .and_then(Value::as_array)
        .ok_or_else(|| ToolError::InvalidParams("`ranges` must be an array".into()))?;
    if arr.is_empty() {
        return Err(ToolError::InvalidParams("`ranges` cannot be empty".into()));
    }
    let mut ranges = Vec::with_capacity(arr.len());
    for (i, item) in arr.iter().enumerate() {
        let start = resolve_required_address(item, "start", &snap)?;
        let end = resolve_required_address(item, "end", &snap)?;
        if end <= start {
            return Err(ToolError::InvalidParams(format!(
                "ranges[{i}]: `end` must be greater than `start`"
            )));
        }
        ranges.push(start..end);
    }
    let classification = match args.get("kind") {
        None | Some(Value::Null) => None,
        Some(Value::String(k)) => Some(parse_classification_kind(k, &snap)?),
        Some(_) => {
            return Err(ToolError::InvalidParams(
                "`kind` must be a string or null".into(),
            ));
        }
    };

    let count = ranges.len();
    let revision = state
        .bridge
        .edit_knowledge(
            &snap.program_id,
            Box::new(move |knowledge, program, _source| {
                let expected = knowledge.revision();
                knowledge.classify_ranges(expected, &program, &ranges, classification)
            }),
        )
        .map_err(ToolError::Failed)?;

    Ok(json!({
        "program_id": snap.program_id,
        "ranges_count": count,
        "revision": revision,
    }))
}
