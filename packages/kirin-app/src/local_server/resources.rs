//! MCP Resources and Resource Templates (`resources/list`, `resources/templates/list`, `resources/read`).

use serde_json::{Value, json};

use super::{ServerState, tools};

/// Static and open-program resource descriptors returned by `resources/list`.
pub(crate) fn list_resources(state: &ServerState) -> Vec<Value> {
    let mut resources = vec![json!({
        "uri": "kirin://workspace",
        "name": "Workspace",
        "description": "Currently open programs, focused program, cursor address, and selection.",
        "mimeType": "application/json",
    })];

    for program in state.bridge.list_programs() {
        let program_id = &program.program_id;
        let name = &program.name;
        resources.push(json!({
            "uri": format!("kirin://program/{program_id}/summary"),
            "name": format!("{name} — Summary"),
            "description": format!("Architecture, segments, entry point, and analysis status for {name}."),
            "mimeType": "application/json",
        }));
        resources.push(json!({
            "uri": format!("kirin://program/{program_id}/types"),
            "name": format!("{name} — Types"),
            "description": format!("C type definitions currently stored in {name}."),
            "mimeType": "text/x-c",
        }));
        resources.push(json!({
            "uri": format!("kirin://program/{program_id}/imports"),
            "name": format!("{name} — Imports"),
            "description": format!("Imported symbols and resolved stub/slot addresses in {name}."),
            "mimeType": "application/json",
        }));
        resources.push(json!({
            "uri": format!("kirin://program/{program_id}/strings"),
            "name": format!("{name} — Strings"),
            "description": format!("Defined strings in {name} (first 200 entries)."),
            "mimeType": "application/json",
        }));
    }

    resources
}

/// Parameterized resource templates returned by `resources/templates/list`.
pub(crate) fn list_resource_templates() -> Vec<Value> {
    vec![
        json!({
            "uriTemplate": "kirin://program/{program_id}/summary",
            "name": "Program Summary",
            "description": "Metadata, memory regions, and background analysis status for a program.",
            "mimeType": "application/json",
        }),
        json!({
            "uriTemplate": "kirin://program/{program_id}/function/{addr}/decompile",
            "name": "Decompiled Function",
            "description": "Decompiled pseudocode for the function at `addr` (hex address or symbol name).",
            "mimeType": "text/x-c",
        }),
        json!({
            "uriTemplate": "kirin://program/{program_id}/function/{addr}/disasm",
            "name": "Function Disassembly",
            "description": "Disassembly listing for the function at `addr` (hex address or symbol name).",
            "mimeType": "text/plain",
        }),
        json!({
            "uriTemplate": "kirin://program/{program_id}/types",
            "name": "Program Types",
            "description": "C header representation of all defined types in a program.",
            "mimeType": "text/x-c",
        }),
        json!({
            "uriTemplate": "kirin://program/{program_id}/strings",
            "name": "Program Strings",
            "description": "Defined strings in a program.",
            "mimeType": "application/json",
        }),
        json!({
            "uriTemplate": "kirin://program/{program_id}/imports",
            "name": "Program Imports",
            "description": "Imported symbols and stub addresses in a program.",
            "mimeType": "application/json",
        }),
        json!({
            "uriTemplate": "kirin://program/{program_id}/exports",
            "name": "Program Exports",
            "description": "Exported symbols in a program.",
            "mimeType": "application/json",
        }),
        json!({
            "uriTemplate": "kirin://program/{program_id}/segments",
            "name": "Memory Regions",
            "description": "Mapped memory regions, permissions, overlays, and backing sources.",
            "mimeType": "application/json",
        }),
    ]
}

/// Reads a `kirin://` resource URI and returns an MCP `resources/read` result object.
pub(crate) fn read_resource(uri: &str, state: &ServerState) -> Result<Value, String> {
    if uri == "kirin://workspace" {
        let programs = state.bridge.list_programs();
        let active = state.bridge.active_context();
        let body = json!({
            "programs": programs,
            "active_context": active,
            "read_only": state.is_read_only(),
        });
        return Ok(text_content(uri, "application/json", pretty_json(&body)));
    }

    let Some(rest) = uri.strip_prefix("kirin://program/") else {
        return Err(format!("Unknown resource URI: {uri}"));
    };
    let parts: Vec<&str> = rest.split('/').collect();
    if parts.len() < 2 || parts[0].is_empty() {
        return Err(format!("Malformed program resource URI: {uri}"));
    }
    let program_id = percent_decode(parts[0]);

    match parts.as_slice() {
        [_, "summary"] => {
            let info = tools::dispatch("program_info", &json!({ "program_id": program_id }), state)
                .map_err(|e| e.to_string())?;
            let status = tools::dispatch(
                "analysis_status",
                &json!({ "program_id": program_id }),
                state,
            )
            .ok();
            let body = json!({
                "program": info,
                "analysis": status,
            });
            Ok(text_content(uri, "application/json", pretty_json(&body)))
        }
        [_, "types"] => {
            let val = tools::dispatch(
                "list_types",
                &json!({ "program_id": program_id, "limit": 500 }),
                state,
            )
            .map_err(|e| e.to_string())?;
            let mut out = String::new();
            if let Some(items) = val.get("types").and_then(Value::as_array) {
                for item in items {
                    if let Some(decl) = item.get("c_declaration").and_then(Value::as_str) {
                        out.push_str(decl);
                        if !decl.ends_with('\n') {
                            out.push('\n');
                        }
                        out.push('\n');
                    } else if let Some(name) = item.get("name").and_then(Value::as_str) {
                        out.push_str(&format!("// {name}\n"));
                    }
                }
            }
            if out.is_empty() {
                out = "// No defined types\n".to_owned();
            }
            Ok(text_content(uri, "text/x-c", out))
        }
        [_, "imports"] => {
            let val = tools::dispatch(
                "list_imports",
                &json!({ "program_id": program_id, "limit": 500 }),
                state,
            )
            .map_err(|e| e.to_string())?;
            Ok(text_content(uri, "application/json", pretty_json(&val)))
        }
        [_, "exports"] => {
            let val = tools::dispatch(
                "list_exports",
                &json!({ "program_id": program_id, "limit": 500 }),
                state,
            )
            .map_err(|e| e.to_string())?;
            Ok(text_content(uri, "application/json", pretty_json(&val)))
        }
        [_, "strings"] => {
            let val = tools::dispatch(
                "search_strings",
                &json!({ "program_id": program_id, "query": "", "limit": 200 }),
                state,
            )
            .map_err(|e| e.to_string())?;
            Ok(text_content(uri, "application/json", pretty_json(&val)))
        }
        [_, "segments"] => {
            let val = tools::dispatch(
                "list_memory_regions",
                &json!({ "program_id": program_id }),
                state,
            )
            .map_err(|e| e.to_string())?;
            Ok(text_content(uri, "application/json", pretty_json(&val)))
        }
        [_, "function", raw_addr, "decompile"] => {
            let addr = percent_decode(raw_addr);
            let val = tools::dispatch(
                "decompile",
                &json!({ "program_id": program_id, "address": addr }),
                state,
            )
            .map_err(|e| e.to_string())?;
            let code = val
                .get("code")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| pretty_json(&val));
            Ok(text_content(uri, "text/x-c", code))
        }
        [_, "function", raw_addr, "disasm"] => {
            let addr = percent_decode(raw_addr);
            let val = tools::dispatch(
                "disassemble",
                &json!({ "program_id": program_id, "function": addr }),
                state,
            )
            .map_err(|e| e.to_string())?;
            let text = format_disassembly(&val);
            Ok(text_content(uri, "text/plain", text))
        }
        _ => Err(format!("Unknown resource URI: {uri}")),
    }
}

fn text_content(uri: &str, mime_type: &str, text: String) -> Value {
    json!({
        "contents": [{
            "uri": uri,
            "mimeType": mime_type,
            "text": text,
        }]
    })
}

fn pretty_json(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string())
}

fn format_disassembly(val: &Value) -> String {
    let Some(insns) = val.get("instructions").and_then(Value::as_array) else {
        return pretty_json(val);
    };
    let mut out = String::new();
    for insn in insns {
        let addr = insn.get("address").and_then(Value::as_str).unwrap_or("");
        let text = insn
            .get("text")
            .and_then(Value::as_str)
            .or_else(|| insn.get("mnemonic").and_then(Value::as_str))
            .unwrap_or("");
        if let Some(comment) = insn.get("comment").and_then(Value::as_str) {
            out.push_str(&format!("{addr}: {text}  ; {comment}\n"));
        } else {
            out.push_str(&format!("{addr}: {text}\n"));
        }
    }
    out
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| input.to_owned())
}

const fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}
