//! Library function matches, signature export, bulk decompilation export, and symbol export.

use std::path::PathBuf;

use kirin_core::decompiler::OutputLanguage;
use serde_json::{Value, json};

use crate::decompile::DecompileRequest;
use kirin_core::analysis::SignatureKind;

use super::super::{ProgramSnapshot, ServerState};
use super::{
    DEFAULT_LIST_LIMIT, MAX_LIST_LIMIT, ToolError, clamp_limit, hex, required_str, snapshot, tool,
};

pub(super) fn descriptors(program_id_prop: &Value, _addr_schema: &Value) -> Vec<Value> {
    vec![
        tool(
            "list_library_functions",
            "List functions matched by FLIRT/FID signature files.",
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
            "export_signatures",
            "Export named functions from an open program into a FLIRT (`.sig`) or Function ID (`.fid`) signature file (requires write mode).",
            false,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "path": { "type": "string", "description": "Destination signature file path." },
                    "format": { "type": "string", "enum": ["flirt", "fid"], "default": "flirt" }
                },
                "required": ["path"]
            }),
        ),
        tool(
            "export_decompilation",
            "Decompile all or filtered functions of an open program and write them to a local file or directory (requires write mode).",
            false,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "output_path": { "type": "string", "description": "Output `.c`/`.rs`/`.go` file path (single combined file) or directory path when `per_function` is true." },
                    "language": { "type": "string", "enum": ["c", "rust", "go"] },
                    "filter": { "type": "string", "description": "Optional substring filter on function name." },
                    "per_function": { "type": "boolean", "default": false, "description": "Write one file per function inside `output_path` directory." },
                    "limit": { "type": "integer", "minimum": 1, "maximum": 2000, "default": 500 }
                },
                "required": ["output_path"]
            }),
        ),
        tool(
            "export_symbols",
            "Export functions, imports, exports, data items, and user annotations to a JSON or CSV file on disk (requires write mode).",
            false,
            false,
            json!({
                "type": "object",
                "properties": {
                    "program_id": program_id_prop,
                    "output_path": { "type": "string", "description": "Destination `.json` or `.csv` file path." },
                    "format": { "type": "string", "enum": ["json", "csv"], "default": "json" }
                },
                "required": ["output_path"]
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
        "list_library_functions" => {
            snapshot(args, state).and_then(|s| handle_list_library_functions(args, &s))
        }
        "export_signatures" => handle_export_signatures(args, state),
        "export_decompilation" => handle_export_decompilation(args, state),
        "export_symbols" => handle_export_symbols(args, state),
        _ => return None,
    };
    Some(res)
}

fn handle_list_library_functions(args: &Value, snap: &ProgramSnapshot) -> Result<Value, ToolError> {
    let filter = args
        .get("filter")
        .and_then(Value::as_str)
        .map(|s| s.to_ascii_lowercase());
    let limit = clamp_limit(args.get("limit"), DEFAULT_LIST_LIMIT) as usize;

    let matched: Vec<Value> = snap
        .program
        .library_functions
        .iter()
        .filter(|(_, m)| {
            filter.as_deref().is_none_or(|f| {
                m.name.to_ascii_lowercase().contains(f)
                    || m.library
                        .as_deref()
                        .is_some_and(|l| l.to_ascii_lowercase().contains(f))
            })
        })
        .take(limit)
        .map(|(&addr, m)| {
            json!({
                "address": hex(addr),
                "name": m.name,
                "library": m.library,
            })
        })
        .collect();

    Ok(json!({
        "program_id": snap.program_id,
        "total": snap.program.library_functions.len(),
        "count": matched.len(),
        "functions": matched,
    }))
}

fn handle_export_signatures(args: &Value, state: &ServerState) -> Result<Value, ToolError> {
    if state.is_read_only() {
        return Err(ToolError::ReadOnly);
    }
    let snap = snapshot(args, state)?;
    let source = snap.source.as_deref().ok_or_else(|| {
        ToolError::Failed("binary source path is unavailable for signature export".into())
    })?;
    let path = PathBuf::from(required_str(args, "path")?);
    let kind = match args
        .get("format")
        .and_then(Value::as_str)
        .unwrap_or("flirt")
    {
        "flirt" => SignatureKind::Flirt,
        "fid" => SignatureKind::Fid,
        other => {
            return Err(ToolError::InvalidParams(format!(
                "unknown signature format `{other}` (use \"flirt\" or \"fid\")"
            )));
        }
    };

    let functions = crate::analysis::signatures::exportable(&snap.program, Some(&snap.knowledge));
    if functions.is_empty() {
        return Err(ToolError::Failed(
            "No named non-import functions available to export".into(),
        ));
    }
    let exported =
        crate::analysis::signatures::export(&snap.program, &functions, source, kind, &path)
            .map_err(ToolError::Failed)?;

    Ok(json!({
        "program_id": snap.program_id,
        "path": path.display().to_string(),
        "written": exported.written,
        "skipped": exported.skipped,
    }))
}

fn handle_export_decompilation(args: &Value, state: &ServerState) -> Result<Value, ToolError> {
    if state.is_read_only() {
        return Err(ToolError::ReadOnly);
    }
    let snap = snapshot(args, state)?;
    let source = snap.source.as_deref().ok_or_else(|| {
        ToolError::Failed("binary source path is unavailable for decompilation export".into())
    })?;
    let output_path = PathBuf::from(required_str(args, "output_path")?);
    let per_function = args
        .get("per_function")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let filter = args
        .get("filter")
        .and_then(Value::as_str)
        .map(|s| s.to_ascii_lowercase());
    let limit = args
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(500)
        .clamp(1, 2000) as usize;
    let language = match args.get("language").and_then(Value::as_str) {
        None => None,
        Some("c") => Some(OutputLanguage::C),
        Some("rust") => Some(OutputLanguage::Rust),
        Some("go") => Some(OutputLanguage::Go),
        Some(other) => {
            return Err(ToolError::InvalidParams(format!(
                "unknown language `{other}` (use c, rust, or go)"
            )));
        }
    };
    let ext = match language {
        Some(OutputLanguage::Rust) => "rs",
        Some(OutputLanguage::Go) => "go",
        _ => "c",
    };

    let mut targets: Vec<(u64, String)> = snap
        .program
        .functions
        .iter()
        .map(|f| {
            let name = crate::symbols::name(&snap.program, Some(&snap.knowledge), f.start)
                .unwrap_or(&f.name)
                .to_owned();
            (f.start, name)
        })
        .filter(|(_, name)| {
            filter
                .as_deref()
                .is_none_or(|f| name.to_ascii_lowercase().contains(f))
        })
        .take(limit)
        .collect();
    targets.sort_by_key(|(addr, _)| *addr);

    if per_function {
        std::fs::create_dir_all(&output_path).map_err(|e| ToolError::Failed(e.to_string()))?;
    } else if let Some(parent) = output_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| ToolError::Failed(e.to_string()))?;
    }

    let request = DecompileRequest::default();
    let mut combined = String::new();
    let mut exported_count = 0usize;
    let mut failed_count = 0usize;

    for (addr, name) in &targets {
        let req = match language {
            Some(lang) => request.in_language(Some(lang)),
            None => request.clone(),
        };
        let res = req
            .run_with_knowledge(source, &snap.program, *addr, Some(&snap.knowledge))
            .map(|d| d.display);
        match res {
            Ok(decomp) => {
                exported_count += 1;
                if per_function {
                    let safe: String = name
                        .chars()
                        .map(|c| {
                            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                                c
                            } else {
                                '_'
                            }
                        })
                        .collect();
                    let file = output_path.join(format!("{:x}_{safe}.{ext}", addr));
                    std::fs::write(&file, &decomp.code)
                        .map_err(|e| ToolError::Failed(e.to_string()))?;
                } else {
                    combined.push_str(&format!("// {} ({})\n", name, hex(*addr)));
                    combined.push_str(&decomp.code);
                    combined.push_str("\n\n");
                }
            }
            Err(_) => {
                failed_count += 1;
            }
        }
    }

    if !per_function {
        std::fs::write(&output_path, &combined).map_err(|e| ToolError::Failed(e.to_string()))?;
    }

    Ok(json!({
        "program_id": snap.program_id,
        "output_path": output_path.display().to_string(),
        "per_function": per_function,
        "exported": exported_count,
        "failed": failed_count,
    }))
}

fn handle_export_symbols(args: &Value, state: &ServerState) -> Result<Value, ToolError> {
    if state.is_read_only() {
        return Err(ToolError::ReadOnly);
    }
    let snap = snapshot(args, state)?;
    let output_path = PathBuf::from(required_str(args, "output_path")?);
    let format = args.get("format").and_then(Value::as_str).unwrap_or("json");

    if let Some(parent) = output_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| ToolError::Failed(e.to_string()))?;
    }

    let mut rows: Vec<(u64, &'static str, String)> = Vec::new();
    for f in snap.program.functions.iter() {
        let name = crate::symbols::name(&snap.program, Some(&snap.knowledge), f.start)
            .unwrap_or(&f.name)
            .to_owned();
        rows.push((f.start, "function", name));
    }
    for exp in &snap.program.linkage.exports {
        rows.push((exp.address, "export", exp.display().to_owned()));
    }
    let resolved = crate::linkage::resolve(&snap.program);
    for reached in resolved.imports {
        let imp = &snap.program.linkage.imports[reached.import];
        rows.push((reached.address, "import", imp.display().to_owned()));
    }
    for data in snap.program.data.iter() {
        let name = crate::symbols::name(&snap.program, Some(&snap.knowledge), data.address)
            .unwrap_or(&data.label)
            .to_owned();
        rows.push((data.address, "data", name));
    }
    rows.sort_by_key(|(addr, _, _)| *addr);

    match format {
        "json" => {
            let payload: Vec<Value> = rows
                .iter()
                .map(|(addr, kind, name)| {
                    json!({
                        "address": hex(*addr),
                        "kind": kind,
                        "name": name,
                    })
                })
                .collect();
            let text = serde_json::to_string_pretty(&payload)
                .map_err(|e| ToolError::Failed(e.to_string()))?;
            std::fs::write(&output_path, text).map_err(|e| ToolError::Failed(e.to_string()))?;
        }
        "csv" => {
            let mut out = String::from("address,kind,name\n");
            for (addr, kind, name) in &rows {
                let escaped = name.replace('"', "\"\"");
                out.push_str(&format!("{},{},\"{}\"\n", hex(*addr), kind, escaped));
            }
            std::fs::write(&output_path, out).map_err(|e| ToolError::Failed(e.to_string()))?;
        }
        other => {
            return Err(ToolError::InvalidParams(format!(
                "unknown export format `{other}` (use \"json\" or \"csv\")"
            )));
        }
    }

    Ok(json!({
        "program_id": snap.program_id,
        "output_path": output_path.display().to_string(),
        "format": format,
        "symbols_count": rows.len(),
    }))
}
