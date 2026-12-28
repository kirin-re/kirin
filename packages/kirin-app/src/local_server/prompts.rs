//! MCP Prompts (`prompts/list`, `prompts/get`) for common reverse-engineering workflows.

use serde_json::{Value, json};

use super::{ServerState, tools};

const SINK_SUBSTRINGS: &[&str] = &[
    "strcpy",
    "strcat",
    "sprintf",
    "vsprintf",
    "gets",
    "scanf",
    "sscanf",
    "memcpy",
    "memmove",
    "system",
    "popen",
    "exec",
    "dlopen",
    "eval",
    "winexec",
    "shellexecute",
];

/// Returns the catalog of built-in reverse-engineering prompts.
pub(crate) fn list_prompts() -> Vec<Value> {
    vec![
        json!({
            "name": "triage-binary",
            "description": "Initial triage of an open binary: architecture, segments, imports, exports, and notable strings.",
            "arguments": [
                {
                    "name": "program_id",
                    "description": "Optional program image ID (defaults to the currently focused program).",
                    "required": false
                }
            ]
        }),
        json!({
            "name": "analyze-function",
            "description": "Deep analysis of a function with pre-loaded decompilation (or disassembly), callers, callees, and referenced strings.",
            "arguments": [
                {
                    "name": "addr",
                    "description": "Function address (e.g. 0x401000) or symbol name (e.g. main).",
                    "required": true
                },
                {
                    "name": "program_id",
                    "description": "Optional program image ID (defaults to the currently focused program).",
                    "required": false
                }
            ]
        }),
        json!({
            "name": "recover-struct",
            "description": "Infer a C struct layout from field accesses in a function and produce a `define_types` declaration.",
            "arguments": [
                {
                    "name": "addr",
                    "description": "Function address or symbol name where the struct pointer is used.",
                    "required": true
                },
                {
                    "name": "variable",
                    "description": "Optional parameter or local variable name to focus on.",
                    "required": false
                },
                {
                    "name": "program_id",
                    "description": "Optional program image ID (defaults to the currently focused program).",
                    "required": false
                }
            ]
        }),
        json!({
            "name": "explain-call-chain",
            "description": "Trace and explain the call path between two functions.",
            "arguments": [
                {
                    "name": "from",
                    "description": "Starting function address or symbol name.",
                    "required": true
                },
                {
                    "name": "to",
                    "description": "Target function address or symbol name.",
                    "required": true
                },
                {
                    "name": "program_id",
                    "description": "Optional program image ID (defaults to the currently focused program).",
                    "required": false
                }
            ]
        }),
        json!({
            "name": "audit-dangerous-calls",
            "description": "Find calls to memory-unsafe or command-execution imports and triage their callers.",
            "arguments": [
                {
                    "name": "program_id",
                    "description": "Optional program image ID (defaults to the currently focused program).",
                    "required": false
                }
            ]
        }),
    ]
}

/// Renders a prompt with live context fetched from the open Kirin workspace.
pub(crate) fn get_prompt(name: &str, args: &Value, state: &ServerState) -> Result<Value, String> {
    let program_id = args.get("program_id").and_then(Value::as_str);
    match name {
        "triage-binary" => prompt_triage_binary(program_id, state),
        "analyze-function" => {
            let addr = require_arg(args, "addr")?;
            prompt_analyze_function(program_id, addr, state)
        }
        "recover-struct" => {
            let addr = require_arg(args, "addr")?;
            let variable = args.get("variable").and_then(Value::as_str);
            prompt_recover_struct(program_id, addr, variable, state)
        }
        "explain-call-chain" => {
            let from = require_arg(args, "from")?;
            let to = require_arg(args, "to")?;
            prompt_explain_call_chain(program_id, from, to, state)
        }
        "audit-dangerous-calls" => prompt_audit_dangerous_calls(program_id, state),
        _ => Err(format!("Unknown prompt: {name}")),
    }
}

fn require_arg<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    args.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| format!("Prompt requires non-empty string argument `{key}`"))
}

fn with_program_id(mut obj: serde_json::Map<String, Value>, program_id: Option<&str>) -> Value {
    if let Some(img) = program_id {
        obj.insert("program_id".into(), json!(img));
    }
    Value::Object(obj)
}

fn prompt_triage_binary(program_id: Option<&str>, state: &ServerState) -> Result<Value, String> {
    let base = with_program_id(serde_json::Map::new(), program_id);
    let info = tools::dispatch("program_info", &base, state).map_err(|e| e.to_string())?;
    let imports = tools::dispatch(
        "list_imports",
        &with_program_id(json_map(&[("limit", json!(100))]), program_id),
        state,
    )
    .ok();
    let exports = tools::dispatch(
        "list_exports",
        &with_program_id(json_map(&[("limit", json!(50))]), program_id),
        state,
    )
    .ok();
    let strings = tools::dispatch(
        "search_strings",
        &with_program_id(
            json_map(&[("query", json!("")), ("limit", json!(60))]),
            program_id,
        ),
        state,
    )
    .ok();

    let text = format!(
        "Perform an initial reverse-engineering triage of this binary.\n\
         Summarize its architecture, likely purpose, key subsystems, notable imports/exports, and the top 3-5 functions worth inspecting first.\n\n\
         ## Program Info\n```json\n{}\n```\n\n\
         ## Imports (up to 100)\n```json\n{}\n```\n\n\
         ## Exports (up to 50)\n```json\n{}\n```\n\n\
         ## Sample Strings (up to 60)\n```json\n{}\n```",
        pretty(&info),
        imports
            .as_ref()
            .map(pretty)
            .unwrap_or_else(|| "null".into()),
        exports
            .as_ref()
            .map(pretty)
            .unwrap_or_else(|| "null".into()),
        strings
            .as_ref()
            .map(pretty)
            .unwrap_or_else(|| "null".into()),
    );
    Ok(user_prompt("Initial triage of an open binary.", text))
}

fn prompt_analyze_function(
    program_id: Option<&str>,
    addr: &str,
    state: &ServerState,
) -> Result<Value, String> {
    let args = with_program_id(json_map(&[("address", json!(addr))]), program_id);
    let overview = tools::dispatch("function_overview", &args, state).map_err(|e| e.to_string())?;
    let code_block = match tools::dispatch("decompile", &args, state) {
        Ok(val) => {
            let code = val
                .get("code")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| pretty(&val));
            format!("## Decompilation\n```c\n{code}\n```")
        }
        Err(_) => {
            let disasm = tools::dispatch(
                "disassemble",
                &with_program_id(json_map(&[("function", json!(addr))]), program_id),
                state,
            )
            .ok();
            format!(
                "## Disassembly (decompiler unavailable)\n```json\n{}\n```",
                disasm.as_ref().map(pretty).unwrap_or_else(|| "null".into())
            )
        }
    };

    let text = format!(
        "Analyze function `{addr}`.\n\
         Explain its purpose, inputs/outputs, side effects, and edge cases. Suggest a clean function name, C prototype, local variable names, and concise comments.\n\n\
         ## Overview\n```json\n{}\n```\n\n\
         {code_block}",
        pretty(&overview),
    );
    Ok(user_prompt(
        &format!("Deep analysis of function `{addr}`."),
        text,
    ))
}

fn prompt_recover_struct(
    program_id: Option<&str>,
    addr: &str,
    variable: Option<&str>,
    state: &ServerState,
) -> Result<Value, String> {
    let args = with_program_id(json_map(&[("address", json!(addr))]), program_id);
    let decomp = tools::dispatch("decompile", &args, state).ok();
    let types = tools::dispatch(
        "list_types",
        &with_program_id(json_map(&[("limit", json!(100))]), program_id),
        state,
    )
    .ok();
    let focus = variable
        .map(|v| format!(" focusing on variable `{v}`"))
        .unwrap_or_default();

    let code = decomp
        .as_ref()
        .and_then(|v| v.get("code"))
        .and_then(Value::as_str)
        .unwrap_or("// Decompilation unavailable — call `disassemble` or `analyze_type_uses`.");

    let text = format!(
        "Recover the C struct layout used in function `{addr}`{focus}.\n\
         Inspect every offset dereference, size, and field type, check for overlap with existing types, and produce a ready-to-apply C `struct` definition (with explicit padding if needed).\n\n\
         ## Decompilation\n```c\n{code}\n```\n\n\
         ## Existing Types\n```json\n{}\n```",
        types.as_ref().map(pretty).unwrap_or_else(|| "[]".into()),
    );
    Ok(user_prompt(
        &format!("Recover struct layout from `{addr}`."),
        text,
    ))
}

fn prompt_explain_call_chain(
    program_id: Option<&str>,
    from: &str,
    to: &str,
    state: &ServerState,
) -> Result<Value, String> {
    let cg = tools::dispatch(
        "call_graph",
        &with_program_id(
            json_map(&[("address", json!(from)), ("target", json!(to))]),
            program_id,
        ),
        state,
    )
    .map_err(|e| e.to_string())?;

    let text = format!(
        "Explain the call chain from `{from}` to `{to}`.\n\
         Walk through each hop along the path, what conditions guard the calls, and what data flows from `{from}` into `{to}`.\n\n\
         ## Call Graph Path\n```json\n{}\n```",
        pretty(&cg),
    );
    Ok(user_prompt(
        &format!("Call chain from `{from}` to `{to}`."),
        text,
    ))
}

fn prompt_audit_dangerous_calls(
    program_id: Option<&str>,
    state: &ServerState,
) -> Result<Value, String> {
    let imports = tools::dispatch(
        "list_imports",
        &with_program_id(json_map(&[("limit", json!(500))]), program_id),
        state,
    )
    .map_err(|e| e.to_string())?;

    let mut sinks = Vec::new();
    if let Some(items) = imports.get("imports").and_then(Value::as_array) {
        for imp in items {
            let name = imp.get("name").and_then(Value::as_str).unwrap_or("");
            let lower = name.to_ascii_lowercase();
            if SINK_SUBSTRINGS.iter().any(|pat| lower.contains(pat)) {
                let target_addr = imp
                    .get("stub_address")
                    .or_else(|| imp.get("address"))
                    .and_then(Value::as_str);
                let callers = target_addr.and_then(|a| {
                    tools::dispatch(
                        "xrefs",
                        &with_program_id(
                            json_map(&[("address", json!(a)), ("direction", json!("to"))]),
                            program_id,
                        ),
                        state,
                    )
                    .ok()
                });
                sinks.push(json!({
                    "import": imp,
                    "incoming_xrefs": callers,
                }));
            }
        }
    }

    let text = format!(
        "Audit the potentially dangerous import calls listed below.\n\
         For each caller, determine whether attacker-controlled input can reach the sink without proper bounds checking or sanitization, and prioritize the highest-risk call sites to decompile next.\n\n\
         ## Matched Sinks and Callers\n```json\n{}\n```",
        pretty(&Value::Array(sinks)),
    );
    Ok(user_prompt(
        "Audit calls to potentially unsafe imports.",
        text,
    ))
}

fn user_prompt(description: &str, text: String) -> Value {
    json!({
        "description": description,
        "messages": [
            {
                "role": "user",
                "content": {
                    "type": "text",
                    "text": text,
                }
            }
        ]
    })
}

fn json_map(pairs: &[(&str, Value)]) -> serde_json::Map<String, Value> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), v.clone()))
        .collect()
}

fn pretty(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string())
}
