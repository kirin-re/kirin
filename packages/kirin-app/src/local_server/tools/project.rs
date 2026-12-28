//! Project lifecycle, workspace navigation, analysis runs, seeds, diagnostics, and archives.

use std::path::PathBuf;

use kirin_extension_protocol::{
    Call, Return,
    functions::{Call as FunctionCall, Return as FunctionReturn},
};
use serde_json::{Value, json};

use crate::analysis::open::OpenRequest;

use super::super::{
    AnalyzeProgramRequest, ImportBinaryRequest, OpenProjectRequest, ProgramSnapshot, RawImportSpec,
    RawRegionSpec, ServerState,
};
use super::{
    DEFAULT_LIST_LIMIT, MAX_LIST_LIMIT, ToolError, clamp_limit, hex, make_session,
    parse_numeric_optional, parse_optional_analysis_options, required_str,
    resolve_required_address, snapshot, tool,
};

pub(super) fn descriptors(program_id_prop: &Value, addr_schema: &Value) -> Vec<Value> {
    let analysis_options_schema = json!({
        "type": "object",
        "description": "Analysis options patch. Omitted fields keep the program's current setting (or defaults on initial import).",
        "properties": {
            "dwarf": { "type": "boolean", "description": "Load DWARF debug info if present (default true)." },
            "pdb": { "type": "boolean", "description": "Load PDB debug info if present (default true)." },
            "lanes": {
                "oneOf": [
                    { "type": "string", "enum": ["automatic", "auto"] },
                    { "type": "integer", "minimum": 0 }
                ],
                "description": "Parallel analysis lanes: \"automatic\" (or 0) or a positive integer."
            },
            "folder": { "type": "boolean", "description": "Match unnamed functions against signature files in Kirin's signature folder (default true)." },
            "signatures": {
                "type": "array",
                "items": { "type": "string" },
                "description": "Explicit list of function signature file paths (.sig / .pat) to match."
            },
            "entry": {
                "oneOf": [
                    { "type": "string", "description": "Hex/decimal entry point address for raw images." },
                    { "type": "integer", "minimum": 0 },
                    { "type": "null", "description": "Clear custom entry point." }
                ]
            },
            "svd_path": {
                "type": ["string", "null"],
                "description": "Path to a CMSIS-SVD (.svd) file to load memory-mapped peripheral registers, or null to remove an existing SVD."
            }
        }
    });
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
            "Move Kirin's active program view cursor to an address or symbol.",
            false,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "address": addr_schema,
                },
                "required": ["address"]
            }),
        ),
        tool(
            "undo",
            "Undo the most recent project transaction.",
            false,
            false,
            json!({ "type": "object", "properties": { "program_id": program_id_prop } }),
        ),
        tool(
            "redo",
            "Redo the most recently undone project transaction.",
            false,
            false,
            json!({ "type": "object", "properties": { "program_id": program_id_prop } }),
        ),
        tool(
            "open_project",
            "Open an existing .kirin project file in Kirin (requires write mode).",
            false,
            false,
            json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Path to the .kirin project file to open." },
                    "new_window": { "type": "boolean", "description": "Open in a new window even if an empty window is available (default false)." }
                },
                "required": ["path"]
            }),
        ),
        tool(
            "import_binary",
            "Import a binary (ELF/PE/Mach-O, static archive, or raw program_id) into a new Kirin project or an existing open project, optionally running analysis and saving to a .kirin file (requires write mode).",
            false,
            false,
            json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Path to the binary or archive file to import." },
                    "into_project": { "type": "string", "description": "Optional image ID of an already-open project to add this binary into. Omit to create a new project." },
                    "analyze": { "type": "boolean", "description": "Run default background analysis after loading (default true)." },
                    "wait_for_analysis": { "type": "boolean", "description": "Wait for background analysis to finish before returning (default true when analyze is true)." },
                    "save_as": { "type": "string", "description": "Optional .kirin file path to save the project immediately after import." },
                    "members": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Member names to import when `path` is a static archive (.a/.lib)."
                    },
                    "raw": {
                        "type": "object",
                        "description": "Raw-image parameters for files without an executable header.",
                        "properties": {
                            "target": { "type": "string", "description": "Target ID (`processor:endian:size:variant:compiler`, e.g. `ARM:LE:32:Cortex:default`)." },
                            "isa": { "type": "string", "description": "Optional instruction set name (e.g. `Thumb`)." },
                            "base_address": { "description": "Load address for the raw file bytes (hex string or integer, default 0)." },
                            "entry": { "description": "Optional initial entry point address (hex string or integer)." },
                            "regions": {
                                "type": "array",
                                "description": "Optional multi-region layout (Flash, SRAM, MMIO, overlays). Overrides `base_address` when provided.",
                                "items": {
                                    "type": "object",
                                    "properties": {
                                        "name": { "type": "string" },
                                        "address": { "description": "Virtual load address (hex string or integer)." },
                                        "length": { "description": "Region length in bytes (hex string or integer)." },
                                        "offset": { "description": "File offset in bytes (default 0)." },
                                        "initialized": { "description": "Optional initialized byte count from file (0 for uninitialized/BSS/MMIO, omit for full `length`)." },
                                        "readable": { "type": "boolean", "default": true },
                                        "writable": { "type": "boolean", "default": false },
                                        "executable": { "type": "boolean", "default": false },
                                        "volatile": { "type": "boolean", "default": false },
                                        "source_path": { "type": "string", "description": "Optional path to a secondary binary file for this region." }
                                    },
                                    "required": ["name", "address", "length"]
                                }
                            }
                        },
                        "required": ["target"]
                    },
                    "analysis_options": analysis_options_schema
                },
                "required": ["path"]
            }),
        ),
        tool(
            "save_project",
            "Save an open project in place, or to a new .kirin path (Save As). Required before closing untitled projects cleanly (requires write mode).",
            false,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "path": { "type": "string", "description": "Optional destination .kirin path (required for untitled projects or Save As)." }
                }
            }),
        ),
        tool(
            "close_project",
            "Close an open project and its views. Refuses if unsaved unless `force: true` is passed (requires write mode).",
            false,
            true,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "force": { "type": "boolean", "description": "Discard unsaved changes and close anyway (default false)." }
                }
            }),
        ),
        tool(
            "analyze_program",
            "Configure analysis options (such as attaching a CMSIS-SVD file, signature files, DWARF/PDB, or entry point) and apply or re-run analysis on an open program (requires write mode). Uses a fast in-place update when the program is already analyzed and only SVD, signatures, folder, or lanes changed (unless reanalyze is true).",
            false,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "options": analysis_options_schema,
                    "reanalyze": { "type": "boolean", "description": "Force a full reanalysis even if only SVD/signatures/folder/lanes changed (default false)." },
                    "wait": { "type": "boolean", "description": "Wait for analysis or option application to complete before returning (default true)." }
                }
            }),
        ),
        tool(
            "analysis_status",
            "Check background analysis status, active analysis options, and function/peripheral counts for an open program.",
            true,
            false,
            json!({ "type": "object", "properties": { "program_id": program_id_prop } }),
        ),
        tool(
            "cancel_analysis",
            "Cancel any in-flight background analysis for an open program (requires write mode).",
            false,
            false,
            json!({ "type": "object", "properties": { "program_id": program_id_prop } }),
        ),
        tool(
            "list_seeds",
            "List user-defined disassembly/analysis seeds (addresses and optional ISA overrides) for an open program.",
            true,
            false,
            json!({ "type": "object", "properties": { "program_id": program_id_prop } }),
        ),
        tool(
            "add_seed",
            "Add a manual disassembly seed at an executable address with an optional ISA override (`arm` or `thumb`). Undoable (requires write mode).",
            false,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "address": addr_schema,
                    "isa": { "type": ["string", "null"], "enum": ["arm", "thumb", null], "description": "Optional instruction set for multi-ISA targets (e.g. \"arm\" or \"thumb\")." }
                },
                "required": ["address"]
            }),
        ),
        tool(
            "list_analysis_notes",
            "List analysis notes, warnings, unsupported-feature notices, and refusals recorded for an open program.",
            true,
            false,
            json!({ "type": "object", "properties": { "program_id": program_id_prop } }),
        ),
        tool(
            "list_archive_members",
            "Inspect members of a static archive (`.a` / `.lib`) with optional substring filter and pagination before importing.",
            true,
            false,
            json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Path to the `.a` or `.lib` archive file." },
                    "filter": { "type": "string" },
                    "offset": { "type": "integer", "minimum": 0 },
                    "limit": { "type": "integer", "minimum": 1, "maximum": MAX_LIST_LIMIT }
                },
                "required": ["path"]
            }),
        ),
    ]
}

pub(super) fn try_dispatch(
    name: &str,
    args: &Value,
    state: &ServerState,
) -> Option<Result<Value, ToolError>> {
    match name {
        "list_programs"
        | "get_context"
        | "navigate"
        | "cancel_analysis"
        | "list_seeds"
        | "add_seed"
        | "list_analysis_notes"
        | "list_archive_members"
        | "undo"
        | "redo"
        | "open_project"
        | "import_binary"
        | "save_project"
        | "close_project"
        | "analyze_program"
        | "analysis_status" => Some(dispatch_project(name, args, state)),
        _ => None,
    }
}

fn dispatch_project(name: &str, args: &Value, state: &ServerState) -> Result<Value, ToolError> {
    match name {
        "list_programs" => Ok(json!({ "programs": state.bridge.list_programs() })),
        "get_context" => handle_get_context(state),
        "navigate" => handle_navigate(args, state),
        "cancel_analysis" => handle_cancel_analysis(args, state),
        "list_seeds" => snapshot(args, state).and_then(|s| handle_list_seeds(&s)),
        "add_seed" => handle_add_seed(args, state),
        "list_analysis_notes" => handle_list_analysis_notes(args, state),
        "list_archive_members" => handle_list_archive_members(args),
        "undo" | "redo" => {
            if state.is_read_only() {
                return Err(ToolError::ReadOnly);
            }
            let snap = snapshot(args, state)?;
            let res = if name == "undo" {
                state.bridge.undo(&snap.program_id)
            } else {
                state.bridge.redo(&snap.program_id)
            }
            .map_err(ToolError::Failed)?;
            Ok(json!({
                "program_id": res.program_id,
                "action": name,
                "revision": res.revision,
                "label": res.label,
            }))
        }
        "open_project" => {
            if state.is_read_only() {
                return Err(ToolError::ReadOnly);
            }
            let path = required_str(args, "path")?;
            let new_window = args
                .get("new_window")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let res = state
                .bridge
                .open_project(OpenProjectRequest {
                    path: std::path::PathBuf::from(path),
                    new_window,
                })
                .map_err(ToolError::Failed)?;
            serde_json::to_value(res).map_err(|e| ToolError::Failed(e.to_string()))
        }
        "import_binary" => {
            if state.is_read_only() {
                return Err(ToolError::ReadOnly);
            }
            let path = required_str(args, "path")?;
            let into_project = args
                .get("into_project")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let analyze = args.get("analyze").and_then(Value::as_bool).unwrap_or(true);
            let wait_for_analysis = args
                .get("wait_for_analysis")
                .and_then(Value::as_bool)
                .unwrap_or(analyze);
            let save_as = args
                .get("save_as")
                .and_then(Value::as_str)
                .map(std::path::PathBuf::from);
            let members = match args.get("members") {
                None | Some(Value::Null) => None,
                Some(Value::Array(arr)) => {
                    let mut out = Vec::with_capacity(arr.len());
                    for item in arr {
                        let s = item.as_str().ok_or_else(|| {
                            ToolError::InvalidParams("`members` entries must be strings".into())
                        })?;
                        out.push(s.to_owned());
                    }
                    Some(out)
                }
                Some(_) => {
                    return Err(ToolError::InvalidParams(
                        "`members` must be an array of strings".into(),
                    ));
                }
            };
            let raw = match args.get("raw") {
                None | Some(Value::Null) => None,
                Some(obj @ Value::Object(_)) => {
                    let target = required_str(obj, "target")?.to_owned();
                    let isa = obj.get("isa").and_then(Value::as_str).map(str::to_owned);
                    let base_address = parse_numeric_optional(obj, "base_address")?.unwrap_or(0);
                    let entry = parse_numeric_optional(obj, "entry")?;
                    let regions = match obj.get("regions") {
                        None | Some(Value::Null) => None,
                        Some(Value::Array(arr)) => {
                            let mut out = Vec::with_capacity(arr.len());
                            for (i, item) in arr.iter().enumerate() {
                                let name = required_str(item, "name")?.to_owned();
                                let address =
                                    parse_numeric_optional(item, "address")?.ok_or_else(|| {
                                        ToolError::InvalidParams(format!(
                                            "raw.regions[{i}] missing `address`"
                                        ))
                                    })?;
                                let length =
                                    parse_numeric_optional(item, "length")?.ok_or_else(|| {
                                        ToolError::InvalidParams(format!(
                                            "raw.regions[{i}] missing `length`"
                                        ))
                                    })?;
                                let offset = parse_numeric_optional(item, "offset")?.unwrap_or(0);
                                let initialized = parse_numeric_optional(item, "initialized")?;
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
                                let volatile = item
                                    .get("volatile")
                                    .and_then(Value::as_bool)
                                    .unwrap_or(false);
                                let source_path = item
                                    .get("source_path")
                                    .and_then(Value::as_str)
                                    .map(std::path::PathBuf::from);
                                out.push(RawRegionSpec {
                                    name,
                                    address,
                                    length,
                                    offset,
                                    initialized,
                                    readable,
                                    writable,
                                    executable,
                                    volatile,
                                    source_path,
                                });
                            }
                            Some(out)
                        }
                        Some(_) => {
                            return Err(ToolError::InvalidParams(
                                "`raw.regions` must be an array".into(),
                            ));
                        }
                    };
                    Some(RawImportSpec {
                        target,
                        isa,
                        base_address,
                        entry,
                        regions,
                    })
                }
                Some(_) => {
                    return Err(ToolError::InvalidParams("`raw` must be an object".into()));
                }
            };
            let analysis_options = parse_optional_analysis_options(args, "analysis_options")?;
            let res = state
                .bridge
                .import_binary(ImportBinaryRequest {
                    path: std::path::PathBuf::from(path),
                    into_project,
                    analyze,
                    wait_for_analysis,
                    save_as,
                    members,
                    raw,
                    analysis_options,
                })
                .map_err(ToolError::Failed)?;
            serde_json::to_value(res).map_err(|e| ToolError::Failed(e.to_string()))
        }
        "save_project" => {
            if state.is_read_only() {
                return Err(ToolError::ReadOnly);
            }
            let snap = snapshot(args, state)?;
            let path = args
                .get("path")
                .and_then(Value::as_str)
                .map(std::path::PathBuf::from);
            let res = state
                .bridge
                .save_project(&snap.program_id, path)
                .map_err(ToolError::Failed)?;
            serde_json::to_value(res).map_err(|e| ToolError::Failed(e.to_string()))
        }
        "close_project" => {
            if state.is_read_only() {
                return Err(ToolError::ReadOnly);
            }
            let snap = snapshot(args, state)?;
            let force = args.get("force").and_then(Value::as_bool).unwrap_or(false);
            let res = state
                .bridge
                .close_project(&snap.program_id, force)
                .map_err(ToolError::Failed)?;
            serde_json::to_value(res).map_err(|e| ToolError::Failed(e.to_string()))
        }
        "analyze_program" => {
            if state.is_read_only() {
                return Err(ToolError::ReadOnly);
            }
            let snap = snapshot(args, state)?;
            let options = match parse_optional_analysis_options(args, "options")? {
                Some(patch) => Some(patch),
                None => parse_optional_analysis_options(args, "analysis_options")?,
            };
            let reanalyze = args
                .get("reanalyze")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let wait = args.get("wait").and_then(Value::as_bool).unwrap_or(true);
            let res = state
                .bridge
                .analyze_program(
                    &snap.program_id,
                    AnalyzeProgramRequest {
                        options,
                        reanalyze,
                        wait,
                    },
                )
                .map_err(ToolError::Failed)?;
            serde_json::to_value(res).map_err(|e| ToolError::Failed(e.to_string()))
        }
        "analysis_status" => {
            let snap = snapshot(args, state)?;
            let res = state
                .bridge
                .analysis_status(&snap.program_id)
                .map_err(ToolError::Failed)?;
            serde_json::to_value(res).map_err(|e| ToolError::Failed(e.to_string()))
        }
        _ => Err(ToolError::UnknownTool(name.to_owned())),
    }
}

fn handle_get_context(state: &ServerState) -> Result<Value, ToolError> {
    let Some(ctx) = state.bridge.active_context() else {
        return Ok(json!({ "active": false }));
    };
    let mut result = json!({
        "active": true,
        "program_id": ctx.program_id,
        "name": ctx.name,
        "architecture": ctx.architecture,
        "address": hex(ctx.address),
        "selection": ctx.selection.map(|(start, end)| json!({
            "start": hex(start),
            "end": hex(end),
            "length": end.saturating_sub(start),
        })),
    });
    if let Ok(snap) = state.bridge.snapshot(Some(&ctx.program_id)) {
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
    let program_id = args.get("program_id").and_then(Value::as_str);
    let snap = state
        .bridge
        .snapshot(program_id)
        .map_err(ToolError::Failed)?;
    let address = resolve_required_address(args, "address", &snap)?;
    let res = state
        .bridge
        .navigate(Some(&snap.program_id), address)
        .map_err(ToolError::Failed)?;
    Ok(json!({
        "program_id": res.program_id,
        "address": hex(res.address),
    }))
}

fn handle_cancel_analysis(args: &Value, state: &ServerState) -> Result<Value, ToolError> {
    if state.is_read_only() {
        return Err(ToolError::ReadOnly);
    }
    let snap = snapshot(args, state)?;
    let cancelled = state
        .bridge
        .cancel_analysis(&snap.program_id)
        .map_err(ToolError::Failed)?;
    Ok(json!({
        "program_id": snap.program_id,
        "cancelled": cancelled,
    }))
}

fn handle_list_seeds(snap: &ProgramSnapshot) -> Result<Value, ToolError> {
    let seeds = snap
        .knowledge
        .seeds(&snap.program)
        .map_err(ToolError::Failed)?;
    let items: Vec<Value> = seeds
        .iter()
        .map(|(&addr, isa)| json!({ "address": hex(addr), "isa": isa }))
        .collect();
    Ok(json!({
        "program_id": snap.program_id,
        "count": items.len(),
        "seeds": items,
    }))
}

fn handle_add_seed(args: &Value, state: &ServerState) -> Result<Value, ToolError> {
    if state.is_read_only() {
        return Err(ToolError::ReadOnly);
    }
    let snap = snapshot(args, state)?;
    let address = resolve_required_address(args, "address", &snap)?;
    let isa = match args.get("isa") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => {
            let lower = s.trim().to_ascii_lowercase();
            if lower.is_empty() { None } else { Some(lower) }
        }
        Some(_) => {
            return Err(ToolError::InvalidParams(
                "`isa` must be \"arm\", \"thumb\", or null".into(),
            ));
        }
    };
    let isa_out = isa.clone();
    let revision = state
        .bridge
        .edit_knowledge(
            &snap.program_id,
            Box::new(move |knowledge, program, _source| {
                let expected = knowledge.revision();
                knowledge.add_seed(expected, &program, address, isa)
            }),
        )
        .map_err(ToolError::Failed)?;
    Ok(json!({
        "program_id": snap.program_id,
        "address": hex(address),
        "isa": isa_out,
        "revision": revision,
    }))
}

fn handle_list_analysis_notes(args: &Value, state: &ServerState) -> Result<Value, ToolError> {
    let snap = snapshot(args, state)?;
    let notes = state
        .bridge
        .analysis_notes(&snap.program_id)
        .map_err(ToolError::Failed)?;
    Ok(json!({
        "program_id": snap.program_id,
        "count": notes.len(),
        "notes": notes,
    }))
}

fn handle_list_archive_members(args: &Value) -> Result<Value, ToolError> {
    let path = PathBuf::from(required_str(args, "path")?);
    if !path.is_file() {
        return Err(ToolError::Failed(format!(
            "Archive file not found: {}",
            path.display()
        )));
    }
    let filter = args
        .get("filter")
        .and_then(Value::as_str)
        .map(|s| s.to_ascii_lowercase());
    let offset = args.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
    let limit = clamp_limit(args.get("limit"), DEFAULT_LIST_LIMIT) as usize;

    let members = OpenRequest::default()
        .members(&path)
        .map_err(ToolError::Failed)?;
    let filtered: Vec<_> = members
        .into_iter()
        .filter(|m| {
            filter
                .as_deref()
                .is_none_or(|f| m.selector.to_ascii_lowercase().contains(f))
        })
        .collect();
    let total = filtered.len();
    let items: Vec<Value> = filtered
        .into_iter()
        .skip(offset)
        .take(limit)
        .map(|m| {
            json!({
                "selector": m.selector,
                "size": m.size,
                "object": m.object,
            })
        })
        .collect();

    Ok(json!({
        "path": path.display().to_string(),
        "total": total,
        "offset": offset,
        "truncated": offset + items.len() < total,
        "members": items,
    }))
}
