use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, Mutex};

use kirin_core::program::Program;
use serde_json::{Value, json};

use crate::knowledge::{Batch, Knowledge};
use crate::references::Index;
use crate::server::{
    ActiveContext, CommitResult, HistoryResult, HostBridge, NavigateResult, ProgramSnapshot,
    ProgramSummary, ServerConfig, ServerHandle,
};

struct MockHost {
    image: String,
    program: Arc<Program>,
    references: Arc<Index>,
    knowledge: Mutex<Arc<Knowledge>>,
    cursor: Mutex<u64>,
    last_analyze: Mutex<Option<super::super::AnalyzeProgramRequest>>,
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
            last_analyze: Mutex::new(None),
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
            crate::knowledge::action::Action::RunExtension {
                extension: "MCP".into(),
                command: "edit".into(),
            },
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

    fn undo(&self, _image: &str) -> Result<HistoryResult, String> {
        let mut guard = self.knowledge.lock().unwrap();
        let label = guard.undo_label();
        let expected = guard.revision();
        let next = guard.undo(expected)?;
        let revision = next.revision();
        *guard = Arc::new(next);
        Ok(HistoryResult {
            image: self.image.clone(),
            revision,
            label,
        })
    }

    fn redo(&self, _image: &str) -> Result<HistoryResult, String> {
        let mut guard = self.knowledge.lock().unwrap();
        let label = guard.redo_label();
        let expected = guard.revision();
        let next = guard.redo(expected)?;
        let revision = next.revision();
        *guard = Arc::new(next);
        Ok(HistoryResult {
            image: self.image.clone(),
            revision,
            label,
        })
    }

    fn analyze_program(
        &self,
        image: &str,
        request: super::super::AnalyzeProgramRequest,
    ) -> Result<super::super::AnalysisStatusResult, String> {
        *self.last_analyze.lock().unwrap() = Some(request);
        let mut status = self.analysis_status(image)?;
        status.mode = Some("reanalyzed".into());
        Ok(status)
    }

    fn edit_knowledge(
        &self,
        _image: &str,
        edit: super::super::KnowledgeEditFn,
    ) -> Result<u64, String> {
        let mut guard = self.knowledge.lock().unwrap();
        let next = edit(Arc::clone(&guard), Arc::clone(&self.program), None)?;
        let rev = next.revision();
        *guard = Arc::new(next);
        Ok(rev)
    }

    fn cancel_analysis(&self, _image: &str) -> Result<bool, String> {
        Ok(false)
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
            token_path: None,
        },
    )
    .unwrap();
    let info = server.info();

    let (status, _) = http_raw(
        info.port,
        &format!("GET /health HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n", info.port),
    );
    assert_eq!(status, 401);

    let (status, _) = http_raw(
        info.port,
        &format!(
            "GET /health HTTP/1.1\r\nHost: evil.example\r\nAuthorization: Bearer {}\r\nConnection: close\r\n\r\n",
            info.token
        ),
    );
    assert_eq!(status, 403);

    let (status, _) = http_raw(
        info.port,
        &format!(
            "GET /health HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nOrigin: https://evil.example\r\nAuthorization: Bearer {}\r\nConnection: close\r\n\r\n",
            info.port, info.token
        ),
    );
    assert_eq!(status, 403);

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
}

#[test]
fn mcp_and_rpc_unified_session_tools_and_undo_flow() {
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
            token_path: None,
        },
    )
    .unwrap();
    let info = server.info();
    assert!(discovery.exists());

    // 1. MCP tools/list exposes the expanded toolset
    let (status, listed) = post_json(
        info.port,
        "/mcp",
        &info.token,
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
    );
    assert_eq!(status, 200);
    assert!(listed["result"]["tools"].as_array().unwrap().len() >= 35);

    // 2. Symbol-name address resolution + function_overview + call_graph
    let (status, overview) = post_json(
        info.port,
        "/rpc",
        &info.token,
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "function_overview",
            "params": { "address": "main" }
        }),
    );
    assert_eq!(status, 200);
    assert_eq!(overview["result"]["name"], "main");
    assert!(!overview["result"]["callees"].as_array().unwrap().is_empty());

    let (status, path) = post_json(
        info.port,
        "/rpc",
        &info.token,
        &json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "call_graph",
            "params": { "address": "main", "target": "helper" }
        }),
    );
    assert_eq!(status, 200);
    assert_eq!(path["result"]["found"], true);

    // 3. Imports, exports, data, and instruction search
    let (status, _) = post_json(
        info.port,
        "/rpc",
        &info.token,
        &json!({ "jsonrpc": "2.0", "id": 4, "method": "list_imports", "params": {} }),
    );
    assert_eq!(status, 200);

    let (status, insns) = post_json(
        info.port,
        "/rpc",
        &info.token,
        &json!({
            "jsonrpc": "2.0",
            "id": 5,
            "method": "search_instructions",
            "params": { "mnemonic": "call" }
        }),
    );
    assert_eq!(status, 200);
    assert!(!insns["result"]["matches"].as_array().unwrap().is_empty());

    // 3b. Lifecycle write tools blocked while read_only == true; analysis_status allowed
    for (req_id, tool_name, params) in [
        (40, "open_project", json!({ "path": "/tmp/demo.kirin" })),
        (41, "import_binary", json!({ "path": "/tmp/demo.elf" })),
        (42, "save_project", json!({ "path": "/tmp/demo.kirin" })),
        (43, "close_project", json!({})),
        (44, "analyze_program", json!({})),
    ] {
        let (status, resp) = post_json(
            info.port,
            "/mcp",
            &info.token,
            &json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "method": "tools/call",
                "params": { "name": tool_name, "arguments": params }
            }),
        );
        assert_eq!(status, 200);
        assert_eq!(resp["result"]["isError"], true, "{tool_name} must be blocked in read-only mode");
    }
    let (status, st) = post_json(
        info.port,
        "/rpc",
        &info.token,
        &json!({ "jsonrpc": "2.0", "id": 45, "method": "analysis_status", "params": {} }),
    );
    assert_eq!(status, 200);
    assert_eq!(st["result"]["running"], false);

    // 4. Write blocked while read_only == true
    let (status, blocked) = post_json(
        info.port,
        "/mcp",
        &info.token,
        &json!({
            "jsonrpc": "2.0",
            "id": 6,
            "method": "tools/call",
            "params": {
                "name": "rename",
                "arguments": { "address": "helper", "name": "helper_renamed" }
            }
        }),
    );
    assert_eq!(status, 200);
    assert_eq!(blocked["result"]["isError"], true);

    // 5. Toggle read_only off live -> batch_edit -> verify -> undo -> verify reverted!
    server.set_read_only(false);
    let (status, edited) = post_json(
        info.port,
        "/rpc",
        &info.token,
        &json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "batch_edit",
            "params": {
                "operations": [
                    { "op": "rename", "address": "helper", "name": "helper_renamed" },
                    { "op": "set_comment", "address": "helper", "comment": "audited", "kind": "function" }
                ]
            }
        }),
    );
    assert_eq!(status, 200);
    assert_eq!(edited["result"]["committed"], true);

    let (status, got) = post_json(
        info.port,
        "/rpc",
        &info.token,
        &json!({
            "jsonrpc": "2.0",
            "id": 8,
            "method": "get_function",
            "params": { "address": "helper_renamed" }
        }),
    );
    assert_eq!(status, 200);
    assert_eq!(got["result"]["name"], "helper_renamed");

    let (status, undone) = post_json(
        info.port,
        "/rpc",
        &info.token,
        &json!({ "jsonrpc": "2.0", "id": 9, "method": "undo", "params": {} }),
    );
    assert_eq!(status, 200);
    assert_eq!(undone["result"]["action"], "undo");

    let (status, reverted) = post_json(
        info.port,
        "/rpc",
        &info.token,
        &json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "get_function",
            "params": { "address": "helper" }
        }),
    );
    assert_eq!(status, 200);
    assert_eq!(reverted["result"]["name"], "helper");

    // 6. analyze_program parses analysis options (including SVD, lanes, entry, signatures)
    let (status, analyzed) = post_json(
        info.port,
        "/rpc",
        &info.token,
        &json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "analyze_program",
            "params": {
                "options": {
                    "dwarf": false,
                    "pdb": true,
                    "lanes": 4,
                    "folder": false,
                    "signatures": ["/tmp/custom.sig"],
                    "entry": "0x2000",
                    "svd_path": "/tmp/stm32.svd"
                },
                "reanalyze": true,
                "wait": true
            }
        }),
    );
    assert_eq!(status, 200);
    assert_eq!(analyzed["result"]["mode"], "reanalyzed");
    assert_eq!(analyzed["result"]["peripherals_count"], 0);

    let (status, cleared) = post_json(
        info.port,
        "/rpc",
        &info.token,
        &json!({
            "jsonrpc": "2.0",
            "id": 12,
            "method": "analyze_program",
            "params": {
                "options": {
                    "lanes": "automatic",
                    "entry": null,
                    "svd_path": null
                }
            }
        }),
    );
    assert_eq!(status, 200);
    assert_eq!(cleared["result"]["running"], false);

    // 7. Memory regions, seeds, CFG, classifications, decompiler language, library functions, and symbol export
    let (status, mem) = post_json(
        info.port,
        "/rpc",
        &info.token,
        &json!({ "jsonrpc": "2.0", "id": 13, "method": "list_memory_regions", "params": {} }),
    );
    assert_eq!(status, 200);
    assert!(!mem["result"]["blocks"].as_array().unwrap().is_empty());

    let (status, cfg) = post_json(
        info.port,
        "/rpc",
        &info.token,
        &json!({
            "jsonrpc": "2.0",
            "id": 14,
            "method": "get_cfg",
            "params": { "address": "main", "include_instructions": true }
        }),
    );
    assert_eq!(status, 200);
    assert!(cfg["result"]["blocks_count"].as_u64().unwrap() >= 1);

    let (status, seed_res) = post_json(
        info.port,
        "/rpc",
        &info.token,
        &json!({
            "jsonrpc": "2.0",
            "id": 15,
            "method": "add_seed",
            "params": { "address": "main" }
        }),
    );
    assert_eq!(status, 200);
    assert!(seed_res["result"]["revision"].as_u64().is_some());

    let (status, seeds) = post_json(
        info.port,
        "/rpc",
        &info.token,
        &json!({ "jsonrpc": "2.0", "id": 16, "method": "list_seeds", "params": {} }),
    );
    assert_eq!(status, 200);
    assert_eq!(seeds["result"]["count"], 1);

    let (status, lang_res) = post_json(
        info.port,
        "/rpc",
        &info.token,
        &json!({
            "jsonrpc": "2.0",
            "id": 17,
            "method": "set_decompiler_language",
            "params": { "address": "main", "language": "rust" }
        }),
    );
    assert_eq!(status, 200);
    assert_eq!(lang_res["result"]["language"], "rust");

    let (status, const_res) = post_json(
        info.port,
        "/rpc",
        &info.token,
        &json!({
            "jsonrpc": "2.0",
            "id": 18,
            "method": "set_constant_display",
            "params": { "address": "main", "constant_address": "main", "value": "0x2a", "format": "decimal" }
        }),
    );
    assert_eq!(status, 200);
    assert_eq!(const_res["result"]["cleared"], false);

    let sym_out = std::env::temp_dir().join(format!("kirin-syms-{}.json", std::process::id()));
    let (status, exp_res) = post_json(
        info.port,
        "/rpc",
        &info.token,
        &json!({
            "jsonrpc": "2.0",
            "id": 19,
            "method": "export_symbols",
            "params": { "output_path": sym_out.display().to_string(), "format": "json" }
        }),
    );
    assert_eq!(status, 200);
    assert!(exp_res["result"]["symbols_count"].as_u64().unwrap() >= 1);
    assert!(sym_out.is_file());
    let _ = std::fs::remove_file(&sym_out);

    let (status, notes) = post_json(
        info.port,
        "/rpc",
        &info.token,
        &json!({ "jsonrpc": "2.0", "id": 20, "method": "list_analysis_notes", "params": {} }),
    );
    assert_eq!(status, 200);
    assert_eq!(notes["result"]["count"], 0);

    server.stop();
    assert!(!discovery.exists());
}

#[test]
fn persisted_token_rotation_and_stdio_bridge() {
    let base = std::env::temp_dir().join(format!(
        "kirin-mcp-stdio-test-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&base);
    let discovery = base.join("server.json");
    let token_path = base.join("server.token");

    // 1. Bridge returns clean JSON-RPC error when Kirin is not running
    let missing_input = concat!(
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#, "
",
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#, "
",
    );
    let mut missing_out = Vec::new();
    super::super::stdio::run_stdio_bridge_io(
        std::io::Cursor::new(missing_input.as_bytes()),
        &mut missing_out,
        discovery.clone(),
    )
    .unwrap();
    let missing_lines: Vec<&str> = std::str::from_utf8(&missing_out).unwrap().lines().collect();
    assert_eq!(missing_lines.len(), 1);
    let missing_resp: Value = serde_json::from_str(missing_lines[0]).unwrap();
    assert_eq!(missing_resp["id"], 1);
    assert_eq!(missing_resp["error"]["code"], -32000);

    // 2. Persisted token survives restart
    let bridge = Arc::new(MockHost::new());
    let mut server = ServerHandle::start(
        bridge.clone(),
        ServerConfig {
            port: 0,
            read_only: true,
            discovery_path: Some(discovery.clone()),
            token_path: Some(token_path.clone()),
        },
    )
    .unwrap();
    let first_token = server.info().token;
    server.stop();

    let mut server = ServerHandle::start(
        bridge,
        ServerConfig {
            port: 0,
            read_only: true,
            discovery_path: Some(discovery.clone()),
            token_path: Some(token_path.clone()),
        },
    )
    .unwrap();
    assert_eq!(server.info().token, first_token);

    // 3. Stdio bridge forwards initialize, skips notification, and calls tools
    let stdio_input = concat!(
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"test","version":"1"}}}"#, "
",
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#, "
",
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"list_programs","arguments":{}}}"#, "
",
    );
    let mut out = Vec::new();
    super::super::stdio::run_stdio_bridge_io(
        std::io::Cursor::new(stdio_input.as_bytes()),
        &mut out,
        discovery.clone(),
    )
    .unwrap();
    let lines: Vec<&str> = std::str::from_utf8(&out).unwrap().lines().collect();
    assert_eq!(lines.len(), 2);
    let init: Value = serde_json::from_str(lines[0]).unwrap();
    assert_eq!(init["result"]["serverInfo"]["name"], "kirin");
    let list: Value = serde_json::from_str(lines[1]).unwrap();
    assert_eq!(list["id"], 2);
    assert_eq!(list["result"]["isError"], false);
    // Stdio bridge sends DELETE /mcp on EOF, so the session disconnects cleanly.
    assert!(server.sessions().is_empty());

    // 4. Live token rotation rejects old token and updates server.token + server.json
    let old_info = server.info();
    let rotated = server.regenerate_token().unwrap();
    assert_ne!(rotated.token, old_info.token);
    assert_eq!(
        std::fs::read_to_string(&token_path).unwrap().trim(),
        rotated.token
    );
    let (status, _) = post_json(
        rotated.port,
        "/rpc",
        &old_info.token,
        &json!({ "jsonrpc": "2.0", "id": 1, "method": "list_programs", "params": {} }),
    );
    assert_eq!(status, 401);
    let (status, _) = post_json(
        rotated.port,
        "/rpc",
        &rotated.token,
        &json!({ "jsonrpc": "2.0", "id": 2, "method": "list_programs", "params": {} }),
    );
    assert_eq!(status, 200);

    server.stop();
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn mcp_sessions_deduplicate_same_client_and_sessionless_requests() {
    let bridge = Arc::new(MockHost::new());
    let mut server = ServerHandle::start(
        bridge,
        ServerConfig {
            port: 0,
            read_only: true,
            discovery_path: None,
            token_path: None,
        },
    )
    .unwrap();
    let info = server.info();

    let init_payload = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-03-26",
            "capabilities": {},
            "clientInfo": { "name": "test-ide", "version": "1.2.3" }
        }
    });

    // First initialize creates one tracked client.
    let (status, _) = post_json(info.port, "/mcp", &info.token, &init_payload);
    assert_eq!(status, 200);
    let sessions = server.sessions();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].client_name, "test-ide");
    assert_eq!(sessions[0].client_version.as_deref(), Some("1.2.3"));
    assert_eq!(sessions[0].request_count, 1);

    // A follow-up sessionless tools/list attaches to the existing client rather than
    // spawning a duplicate "MCP client" placeholder.
    let (status, _) = post_json(
        info.port,
        "/mcp",
        &info.token,
        &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {} }),
    );
    assert_eq!(status, 200);
    let sessions = server.sessions();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].client_name, "test-ide");
    assert_eq!(sessions[0].request_count, 2);

    // A second initialize from the same client identity coalesces into one row.
    let (status, _) = post_json(info.port, "/mcp", &info.token, &init_payload);
    assert_eq!(status, 200);
    let sessions = server.sessions();
    assert_eq!(sessions.len(), 1);
    assert_eq!(sessions[0].client_name, "test-ide");
    assert_eq!(sessions[0].request_count, 3);

    // Disconnecting the coalesced client removes all of its underlying sessions.
    server.disconnect_session(&sessions[0].id);
    assert!(server.sessions().is_empty());

    server.stop();
}
