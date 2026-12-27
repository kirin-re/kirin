//! JSON-RPC 2.0 handlers for Streamable HTTP MCP (`/mcp`) and direct scripting RPC (`/rpc`).

use serde_json::{Value, json};

use super::events::LogLevel;
use super::{ServerState, completions, prompts, resources, tools};

/// Latest MCP protocol version advertised by Kirin's Streamable HTTP server.
pub const MCP_PROTOCOL_VERSION: &str = "2025-06-18";

/// MCP protocol versions supported by this server, ordered newest-first.
pub const SUPPORTED_PROTOCOL_VERSIONS: &[&str] = &["2025-06-18", "2025-03-26"];

/// Negotiates the protocol version for `initialize`: echoes the client's requested version
/// when supported, otherwise returns [`MCP_PROTOCOL_VERSION`].
pub fn negotiate_protocol_version(requested: Option<&str>) -> &'static str {
    if let Some(req) = requested {
        for &supported in SUPPORTED_PROTOCOL_VERSIONS {
            if supported == req {
                return supported;
            }
        }
    }
    MCP_PROTOCOL_VERSION
}

/// Builds a JSON-RPC 2.0 error object.
pub fn jsonrpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message,
        }
    })
}

fn jsonrpc_ok(id: Value, result: Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    })
}

/// Handles a single JSON-RPC message or batch arriving at `POST /mcp`.
///
/// Returns `None` when the payload contained only notifications (so the HTTP layer replies `202`).
pub(crate) fn handle_mcp_payload(
    payload: Value,
    state: &ServerState,
    session_id: Option<&str>,
) -> Option<Value> {
    handle_payload(payload, state, session_id, handle_mcp_single)
}

/// Handles a single JSON-RPC message or batch arriving at `POST /rpc`.
///
/// `/rpc` exposes every tool directly by name (`method: "disassemble"`, `params: { ... }`) without
/// MCP text-content wrapping, making it ergonomic for Python and shell scripting clients.
pub(crate) fn handle_rpc_payload(
    payload: Value,
    state: &ServerState,
    session_id: Option<&str>,
) -> Option<Value> {
    handle_payload(payload, state, session_id, handle_rpc_single)
}

fn handle_payload(
    payload: Value,
    state: &ServerState,
    session_id: Option<&str>,
    handler: fn(Value, &ServerState, Option<&str>) -> Option<Value>,
) -> Option<Value> {
    match payload {
        Value::Array(items) => {
            if items.is_empty() {
                return Some(jsonrpc_error(Value::Null, -32600, "Empty JSON-RPC batch"));
            }
            let replies: Vec<Value> = items
                .into_iter()
                .filter_map(|item| handler(item, state, session_id))
                .collect();
            if replies.is_empty() {
                None
            } else {
                Some(Value::Array(replies))
            }
        }
        other => handler(other, state, session_id),
    }
}

fn handle_mcp_single(msg: Value, state: &ServerState, session_id: Option<&str>) -> Option<Value> {
    let Some(obj) = msg.as_object() else {
        return Some(jsonrpc_error(
            Value::Null,
            -32600,
            "JSON-RPC message must be an object",
        ));
    };
    let id = obj.get("id").cloned();
    let Some(method) = obj.get("method").and_then(Value::as_str) else {
        return id.map(|id| jsonrpc_error(id, -32600, "Missing JSON-RPC method"));
    };
    let params = obj.get("params").cloned().unwrap_or_else(|| json!({}));

    // Handle notifications (no `id`) before returning `None`.
    let Some(id) = id else {
        if method == "notifications/cancelled"
            && let Some(req_id) = params.get("requestId")
        {
            let sid = session_id.unwrap_or(super::DEFAULT_MCP_SESSION_ID);
            state.events.mark_cancelled(sid, req_id);
        }
        return None;
    };

    let sid = session_id.unwrap_or(super::DEFAULT_MCP_SESSION_ID);

    match method {
        "initialize" => {
            let requested = params.get("protocolVersion").and_then(Value::as_str);
            let negotiated = negotiate_protocol_version(requested);
            Some(jsonrpc_ok(
                id,
                json!({
                    "protocolVersion": negotiated,
                    "capabilities": {
                        "tools": {
                            "listChanged": true
                        },
                        "resources": {
                            "subscribe": true,
                            "listChanged": true
                        },
                        "prompts": {
                            "listChanged": false
                        },
                        "completions": {},
                        "logging": {}
                    },
                    "serverInfo": {
                        "name": "kirin",
                        "version": env!("CARGO_PKG_VERSION"),
                    },
                    "instructions": "Kirin reverse-engineering workbench. All program-scoped tools accept an optional `program_id` parameter and default to the currently focused program. Addresses accept hex strings (e.g. \"0x401000\"), integers, or symbol/function names (e.g. \"main\")."
                }),
            ))
        }
        "ping" => Some(jsonrpc_ok(id, json!({}))),
        "tools/list" => Some(jsonrpc_ok(
            id,
            json!({
                "tools": tools::mcp_tool_descriptors_for(state.is_read_only()),
            }),
        )),
        "tools/call" => {
            let Some(name) = params.get("name").and_then(Value::as_str) else {
                return Some(jsonrpc_error(
                    id,
                    -32602,
                    "tools/call requires a string `name` parameter",
                ));
            };
            let arguments = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            let progress_token = params
                .get("_meta")
                .and_then(|m| m.get("progressToken"))
                .cloned();

            if state.events.is_cancelled(sid, &id) {
                state.events.clear_cancelled(sid, &id);
                return Some(jsonrpc_error(id, -32800, "Request cancelled"));
            }

            if let Some(ref token) = progress_token {
                state.events.notify_progress(
                    session_id,
                    token,
                    0.0,
                    Some(1.0),
                    Some(&format!("Running {name}")),
                );
            }

            let result = tools::dispatch(name, &arguments, state);

            if let Some(ref token) = progress_token {
                state.events.notify_progress(
                    session_id,
                    token,
                    1.0,
                    Some(1.0),
                    Some(&format!("Finished {name}")),
                );
            }

            if state.events.is_cancelled(sid, &id) {
                state.events.clear_cancelled(sid, &id);
                return Some(jsonrpc_error(id, -32800, "Request cancelled"));
            }
            state.events.clear_cancelled(sid, &id);

            match result {
                Ok(value) => {
                    notify_after_tool_call(name, &value, state);
                    let text = serde_json::to_string(&value).unwrap_or_else(|_| value.to_string());
                    Some(jsonrpc_ok(
                        id,
                        json!({
                            "content": [{ "type": "text", "text": text }],
                            "structuredContent": value,
                            "isError": false,
                        }),
                    ))
                }
                Err(tools::ToolError::UnknownTool(unknown)) => Some(jsonrpc_error(
                    id,
                    -32602,
                    &format!("Unknown tool: {unknown}"),
                )),
                Err(err) => Some(jsonrpc_ok(
                    id,
                    json!({
                        "content": [{ "type": "text", "text": err.to_string() }],
                        "isError": true,
                    }),
                )),
            }
        }
        "resources/list" => Some(jsonrpc_ok(
            id,
            json!({
                "resources": resources::list_resources(state),
            }),
        )),
        "resources/templates/list" => Some(jsonrpc_ok(
            id,
            json!({
                "resourceTemplates": resources::list_resource_templates(),
            }),
        )),
        "resources/read" => {
            let Some(uri) = params.get("uri").and_then(Value::as_str) else {
                return Some(jsonrpc_error(
                    id,
                    -32602,
                    "resources/read requires a string `uri` parameter",
                ));
            };
            match resources::read_resource(uri, state) {
                Ok(result) => Some(jsonrpc_ok(id, result)),
                Err(msg) => Some(jsonrpc_error(id, -32002, &msg)),
            }
        }
        "resources/subscribe" => {
            let Some(uri) = params.get("uri").and_then(Value::as_str) else {
                return Some(jsonrpc_error(
                    id,
                    -32602,
                    "resources/subscribe requires a string `uri` parameter",
                ));
            };
            state.events.subscribe_resource(sid, uri.to_owned());
            Some(jsonrpc_ok(id, json!({})))
        }
        "resources/unsubscribe" => {
            let Some(uri) = params.get("uri").and_then(Value::as_str) else {
                return Some(jsonrpc_error(
                    id,
                    -32602,
                    "resources/unsubscribe requires a string `uri` parameter",
                ));
            };
            state.events.unsubscribe_resource(sid, uri);
            Some(jsonrpc_ok(id, json!({})))
        }
        "prompts/list" => Some(jsonrpc_ok(
            id,
            json!({
                "prompts": prompts::list_prompts(),
            }),
        )),
        "prompts/get" => {
            let Some(name) = params.get("name").and_then(Value::as_str) else {
                return Some(jsonrpc_error(
                    id,
                    -32602,
                    "prompts/get requires a string `name` parameter",
                ));
            };
            let args = params
                .get("arguments")
                .cloned()
                .unwrap_or_else(|| json!({}));
            match prompts::get_prompt(name, &args, state) {
                Ok(result) => Some(jsonrpc_ok(id, result)),
                Err(msg) => Some(jsonrpc_error(id, -32602, &msg)),
            }
        }
        "completion/complete" => match completions::complete(&params, state) {
            Ok(result) => Some(jsonrpc_ok(id, result)),
            Err(msg) => Some(jsonrpc_error(id, -32602, &msg)),
        },
        "logging/setLevel" => {
            let Some(level_str) = params.get("level").and_then(Value::as_str) else {
                return Some(jsonrpc_error(
                    id,
                    -32602,
                    "logging/setLevel requires a string `level` parameter",
                ));
            };
            let Some(level) = LogLevel::parse(level_str) else {
                return Some(jsonrpc_error(
                    id,
                    -32602,
                    &format!("Unknown log level: {level_str}"),
                ));
            };
            state.events.set_log_level(sid, level);
            Some(jsonrpc_ok(id, json!({})))
        }
        _ => Some(jsonrpc_error(
            id,
            -32601,
            &format!("Method not found: {method}"),
        )),
    }
}

fn notify_after_tool_call(name: &str, result: &Value, state: &ServerState) {
    match name {
        "open_project" | "import_binary" | "close_project" => {
            state.events.notify_resources_list_changed();
            state.events.notify_resource_updated("kirin://workspace");
        }
        "navigate" => {
            state.events.notify_resource_updated("kirin://workspace");
        }
        "undo" | "redo" | "analyze_program" | "set_memory_regions" | "add_seed"
        | "classify_ranges" | "edit_function" => {
            if let Some(program_id) = result.get("program_id").and_then(Value::as_str) {
                state.events.notify_program_updated(program_id);
            }
        }
        _ => {}
    }
}

fn handle_rpc_single(msg: Value, state: &ServerState, _session_id: Option<&str>) -> Option<Value> {
    let Some(obj) = msg.as_object() else {
        return Some(jsonrpc_error(
            Value::Null,
            -32600,
            "JSON-RPC message must be an object",
        ));
    };
    let id = obj.get("id").cloned()?;
    let Some(method) = obj.get("method").and_then(Value::as_str) else {
        return Some(jsonrpc_error(id, -32600, "Missing JSON-RPC method"));
    };
    let params = obj.get("params").cloned().unwrap_or_else(|| json!({}));

    match method {
        "ping" => Some(jsonrpc_ok(id, json!({ "ok": true }))),
        "tools/list" => Some(jsonrpc_ok(
            id,
            json!({ "tools": tools::mcp_tool_descriptors() }),
        )),
        _ => match tools::dispatch(method, &params, state) {
            Ok(value) => Some(jsonrpc_ok(id, value)),
            Err(tools::ToolError::UnknownTool(unknown)) => Some(jsonrpc_error(
                id,
                -32601,
                &format!("Unknown method: {unknown}"),
            )),
            Err(tools::ToolError::InvalidParams(msg)) => Some(jsonrpc_error(id, -32602, &msg)),
            Err(tools::ToolError::ReadOnly) => Some(jsonrpc_error(
                id,
                -32001,
                "Server is in read-only mode; enable edits in Kirin Preferences to modify projects",
            )),
            Err(tools::ToolError::Failed(msg)) => Some(jsonrpc_error(id, -32000, &msg)),
        },
    }
}
