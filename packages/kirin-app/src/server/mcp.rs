//! JSON-RPC 2.0 handlers for Streamable HTTP MCP (`/mcp`) and direct scripting RPC (`/rpc`).

use serde_json::{Value, json};

use super::{ServerState, tools};

/// MCP protocol version advertised by Kirin's Streamable HTTP server.
pub const MCP_PROTOCOL_VERSION: &str = "2025-03-26";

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
pub(crate) fn handle_mcp_payload(payload: Value, state: &ServerState) -> Option<Value> {
    handle_payload(payload, state, handle_mcp_single)
}

/// Handles a single JSON-RPC message or batch arriving at `POST /rpc`.
///
/// `/rpc` exposes every tool directly by name (`method: "disassemble"`, `params: { ... }`) without
/// MCP text-content wrapping, making it ergonomic for Python and shell scripting clients.
pub(crate) fn handle_rpc_payload(payload: Value, state: &ServerState) -> Option<Value> {
    handle_payload(payload, state, handle_rpc_single)
}

fn handle_payload(
    payload: Value,
    state: &ServerState,
    handler: fn(Value, &ServerState) -> Option<Value>,
) -> Option<Value> {
    match payload {
        Value::Array(items) => {
            if items.is_empty() {
                return Some(jsonrpc_error(Value::Null, -32600, "Empty JSON-RPC batch"));
            }
            let replies: Vec<Value> = items
                .into_iter()
                .filter_map(|item| handler(item, state))
                .collect();
            if replies.is_empty() {
                None
            } else {
                Some(Value::Array(replies))
            }
        }
        other => handler(other, state),
    }
}

fn handle_mcp_single(msg: Value, state: &ServerState) -> Option<Value> {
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
    let params = obj
        .get("params")
        .cloned()
        .unwrap_or_else(|| json!({}));

    // Notifications carry no `id` and expect no JSON-RPC response body.
    let id = id?;

    match method {
        "initialize" => Some(jsonrpc_ok(
            id,
            json!({
                "protocolVersion": MCP_PROTOCOL_VERSION,
                "capabilities": {
                    "tools": {
                        "listChanged": false
                    }
                },
                "serverInfo": {
                    "name": "kirin",
                    "version": env!("CARGO_PKG_VERSION"),
                },
                "instructions": "Kirin reverse-engineering workbench. All program-scoped tools accept an optional `image` parameter and default to the currently focused program. Addresses accept hex strings (e.g. \"0x401000\"), integers, or symbol/function names (e.g. \"main\")."
            }),
        )),
        "ping" => Some(jsonrpc_ok(id, json!({}))),
        "tools/list" => Some(jsonrpc_ok(
            id,
            json!({
                "tools": tools::mcp_tool_descriptors(),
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
            match tools::dispatch(name, &arguments, state) {
                Ok(value) => {
                    let text = serde_json::to_string(&value)
                        .unwrap_or_else(|_| value.to_string());
                    Some(jsonrpc_ok(
                        id,
                        json!({
                            "content": [{ "type": "text", "text": text }],
                            "structuredContent": value,
                            "isError": false,
                        }),
                    ))
                }
                Err(tools::ToolError::UnknownTool(unknown)) => {
                    Some(jsonrpc_error(id, -32602, &format!("Unknown tool: {unknown}")))
                }
                Err(err) => Some(jsonrpc_ok(
                    id,
                    json!({
                        "content": [{ "type": "text", "text": err.to_string() }],
                        "isError": true,
                    }),
                )),
            }
        }
        _ => Some(jsonrpc_error(
            id,
            -32601,
            &format!("Method not found: {method}"),
        )),
    }
}

fn handle_rpc_single(msg: Value, state: &ServerState) -> Option<Value> {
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
    let params = obj
        .get("params")
        .cloned()
        .unwrap_or_else(|| json!({}));

    match method {
        "ping" => Some(jsonrpc_ok(id, json!({ "ok": true }))),
        "tools/list" => Some(jsonrpc_ok(
            id,
            json!({ "tools": tools::mcp_tool_descriptors() }),
        )),
        _ => match tools::dispatch(method, &params, state) {
            Ok(value) => Some(jsonrpc_ok(id, value)),
            Err(tools::ToolError::UnknownTool(unknown)) => {
                Some(jsonrpc_error(id, -32601, &format!("Unknown method: {unknown}")))
            }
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
