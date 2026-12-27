//! MCP argument completions (`completion/complete`) for prompt arguments and resource templates.

use serde_json::{Value, json};

use super::{ServerState, tools};

const MAX_COMPLETIONS: usize = 100;

/// Completes a prompt argument or resource template variable against the live Kirin workspace.
pub(crate) fn complete(params: &Value, state: &ServerState) -> Result<Value, String> {
    let arg = params
        .get("argument")
        .and_then(Value::as_object)
        .ok_or_else(|| "completion/complete requires an `argument` object".to_owned())?;
    let arg_name = arg
        .get("name")
        .and_then(Value::as_str)
        .ok_or_else(|| "completion/complete requires `argument.name`".to_owned())?;
    let prefix = arg.get("value").and_then(Value::as_str).unwrap_or("");
    let context_image = params
        .get("context")
        .and_then(|c| c.get("arguments"))
        .and_then(|a| a.get("program_id"))
        .and_then(Value::as_str);

    let mut all: Vec<String> = match arg_name {
        "program_id" => complete_programs(prefix, state),
        "addr" | "address" | "from" | "to" => complete_addresses(prefix, context_image, state),
        "type" => complete_types(prefix, context_image, state),
        _ => Vec::new(),
    };

    let total = all.len();
    let has_more = total > MAX_COMPLETIONS;
    all.truncate(MAX_COMPLETIONS);

    Ok(json!({
        "completion": {
            "values": all,
            "total": total,
            "hasMore": has_more,
        }
    }))
}

fn complete_programs(prefix: &str, state: &ServerState) -> Vec<String> {
    let needle = prefix.to_ascii_lowercase();
    state
        .bridge
        .list_programs()
        .into_iter()
        .filter(|p| {
            needle.is_empty()
                || p.program_id.to_ascii_lowercase().starts_with(&needle)
                || p.name.to_ascii_lowercase().contains(&needle)
        })
        .map(|p| p.program_id)
        .collect()
}

fn complete_addresses(prefix: &str, program_id: Option<&str>, state: &ServerState) -> Vec<String> {
    let mut args = serde_json::Map::new();
    if let Some(img) = program_id {
        args.insert("program_id".into(), json!(img));
    }
    args.insert("limit".into(), json!(500));
    let Ok(val) = tools::dispatch("list_functions", &Value::Object(args), state) else {
        return Vec::new();
    };
    let needle = prefix.to_ascii_lowercase();
    let mut out = Vec::new();
    if let Some(funcs) = val.get("functions").and_then(Value::as_array) {
        for f in funcs {
            let name = f.get("name").and_then(Value::as_str).unwrap_or("");
            let addr = f.get("address").and_then(Value::as_str).unwrap_or("");
            if !name.is_empty() {
                if needle.is_empty()
                    || name.to_ascii_lowercase().contains(&needle)
                    || addr.to_ascii_lowercase().starts_with(&needle)
                {
                    out.push(name.to_owned());
                }
            } else if !addr.is_empty()
                && (needle.is_empty() || addr.to_ascii_lowercase().starts_with(&needle))
            {
                out.push(addr.to_owned());
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

fn complete_types(prefix: &str, program_id: Option<&str>, state: &ServerState) -> Vec<String> {
    let mut args = serde_json::Map::new();
    if let Some(img) = program_id {
        args.insert("program_id".into(), json!(img));
    }
    args.insert("limit".into(), json!(500));
    let Ok(val) = tools::dispatch("list_types", &Value::Object(args), state) else {
        return Vec::new();
    };
    let needle = prefix.to_ascii_lowercase();
    let mut out = Vec::new();
    if let Some(types) = val.get("types").and_then(Value::as_array) {
        for t in types {
            if let Some(name) = t.get("name").and_then(Value::as_str)
                && (needle.is_empty() || name.to_ascii_lowercase().contains(&needle))
            {
                out.push(name.to_owned());
            }
        }
    }
    out.sort();
    out.dedup();
    out
}
