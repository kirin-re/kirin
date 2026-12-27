use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::{Arc, Mutex};

use kirin_core::program::Program;
use serde_json::{Value, json};

use crate::knowledge::{Batch, Knowledge};
use crate::local_server::{
    ActiveContext, CommitResult, HistoryResult, HostBridge, NavigateResult, ProgramSnapshot,
    ProgramSummary, ServerConfig, ServerHandle,
};
use crate::references::Index;

struct MockHost {
    program_id: String,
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
            program_id: program.id.clone(),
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
            program_id: self.program_id.clone(),
            name: self.program.name.clone(),
            architecture: self.program.architecture.clone(),
            project_title: self.program.name.clone(),
            active: true,
            modified: false,
        }]
    }

    fn active_context(&self) -> Option<ActiveContext> {
        Some(ActiveContext {
            program_id: self.program_id.clone(),
            name: self.program.name.clone(),
            architecture: self.program.architecture.clone(),
            address: *self.cursor.lock().unwrap(),
            selection: None,
        })
    }

    fn snapshot(&self, program_id: Option<&str>) -> Result<ProgramSnapshot, String> {
        if let Some(req) = program_id
            && req != self.program_id
        {
            return Err(format!("unknown program program_id: {req}"));
        }
        Ok(ProgramSnapshot {
            program_id: self.program_id.clone(),
            program: Arc::clone(&self.program),
            references: Arc::clone(&self.references),
            knowledge: Arc::clone(&self.knowledge.lock().unwrap()),
            source: None,
            pcode: None,
        })
    }

    fn navigate(&self, _program_id: Option<&str>, address: u64) -> Result<NavigateResult, String> {
        *self.cursor.lock().unwrap() = address;
        Ok(NavigateResult {
            program_id: self.program_id.clone(),
            address,
        })
    }

    fn commit_batch(&self, _program_id: &str, batch: Batch) -> Result<CommitResult, String> {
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
            program_id: self.program_id.clone(),
            revision,
            changes,
        })
    }

    fn undo(&self, _program_id: &str) -> Result<HistoryResult, String> {
        let mut guard = self.knowledge.lock().unwrap();
        let label = guard.undo_label();
        let expected = guard.revision();
        let next = guard.undo(expected)?;
        let revision = next.revision();
        *guard = Arc::new(next);
        Ok(HistoryResult {
            program_id: self.program_id.clone(),
            revision,
            label,
        })
    }

    fn redo(&self, _program_id: &str) -> Result<HistoryResult, String> {
        let mut guard = self.knowledge.lock().unwrap();
        let label = guard.redo_label();
        let expected = guard.revision();
        let next = guard.redo(expected)?;
        let revision = next.revision();
        *guard = Arc::new(next);
        Ok(HistoryResult {
            program_id: self.program_id.clone(),
            revision,
            label,
        })
    }

    fn analyze_program(
        &self,
        program_id: &str,
        request: super::super::AnalyzeProgramRequest,
    ) -> Result<super::super::AnalysisStatusResult, String> {
        *self.last_analyze.lock().unwrap() = Some(request);
        let mut status = self.analysis_status(program_id)?;
        status.mode = Some("reanalyzed".into());
        Ok(status)
    }

    fn edit_knowledge(
        &self,
        _program_id: &str,
        edit: super::super::KnowledgeEditFn,
    ) -> Result<u64, String> {
        let mut guard = self.knowledge.lock().unwrap();
        let next = edit(Arc::clone(&guard), Arc::clone(&self.program), None)?;
        let rev = next.revision();
        *guard = Arc::new(next);
        Ok(rev)
    }

    fn cancel_analysis(&self, _program_id: &str) -> Result<bool, String> {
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
        &format!(
            "GET /health HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n",
            info.port
        ),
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
        assert_eq!(
            resp["result"]["isError"], true,
            "{tool_name} must be blocked in read-only mode"
        );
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
fn persisted_token_and_live_rotation() {
    let base = std::env::temp_dir().join(format!("kirin-mcp-token-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let discovery = base.join("server.json");
    let token_path = base.join("server.token");

    // 1. Persisted token survives restart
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

    // 2. Live token rotation rejects old token and updates server.token + server.json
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

#[test]
fn mcp_resources_prompts_completions_and_tool_hints() {
    let host = Arc::new(MockHost::new());
    let img = host.program_id.clone();
    let mut server = ServerHandle::start(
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

    // 1. Protocol version negotiation & advertised capabilities.
    let (status, init_old) = post_json(
        info.port,
        "/mcp",
        &info.token,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-03-26",
                "capabilities": {},
                "clientInfo": { "name": "test-client", "version": "1.0" }
            }
        }),
    );
    assert_eq!(status, 200);
    assert_eq!(init_old["result"]["protocolVersion"], "2025-03-26");
    assert_eq!(
        init_old["result"]["capabilities"]["tools"]["listChanged"],
        true
    );
    assert_eq!(
        init_old["result"]["capabilities"]["resources"]["subscribe"],
        true
    );
    assert!(init_old["result"]["capabilities"]["prompts"].is_object());
    assert!(init_old["result"]["capabilities"]["completions"].is_object());
    assert!(init_old["result"]["capabilities"]["logging"].is_object());

    let (status, init_new) = post_json(
        info.port,
        "/mcp",
        &info.token,
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": "test-client", "version": "2.0" }
            }
        }),
    );
    assert_eq!(status, 200);
    assert_eq!(init_new["result"]["protocolVersion"], "2025-06-18");

    // 2. Read-only mode filters out write tools and populates title + idempotentHint.
    let (status, ro_tools) = post_json(
        info.port,
        "/mcp",
        &info.token,
        &json!({ "jsonrpc": "2.0", "id": 3, "method": "tools/list" }),
    );
    assert_eq!(status, 200);
    let ro_list = ro_tools["result"]["tools"].as_array().unwrap();
    assert!(!ro_list.is_empty());
    assert!(
        ro_list
            .iter()
            .all(|t| t["annotations"]["readOnlyHint"] == true)
    );
    assert!(
        ro_list
            .iter()
            .all(|t| t["annotations"]["idempotentHint"] == true)
    );
    assert!(
        ro_list
            .iter()
            .all(|t| t["title"].as_str().is_some_and(|s| !s.is_empty()))
    );
    assert!(!ro_list.iter().any(|t| t["name"] == "rename"));

    // Enabling write mode exposes mutating tools with accurate idempotentHint.
    server.set_read_only(false);
    let (status, rw_tools) = post_json(
        info.port,
        "/mcp",
        &info.token,
        &json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/list" }),
    );
    assert_eq!(status, 200);
    let rw_list = rw_tools["result"]["tools"].as_array().unwrap();
    assert!(rw_list.len() > ro_list.len());
    let rename_tool = rw_list.iter().find(|t| t["name"] == "rename").unwrap();
    assert_eq!(rename_tool["title"], "Rename");
    assert_eq!(rename_tool["annotations"]["readOnlyHint"], false);
    assert_eq!(rename_tool["annotations"]["idempotentHint"], true);
    let undo_tool = rw_list.iter().find(|t| t["name"] == "undo").unwrap();
    assert_eq!(undo_tool["annotations"]["idempotentHint"], false);

    // 3. Resources & Resource Templates.
    let (status, res_list) = post_json(
        info.port,
        "/mcp",
        &info.token,
        &json!({ "jsonrpc": "2.0", "id": 5, "method": "resources/list" }),
    );
    assert_eq!(status, 200);
    let resources = res_list["result"]["resources"].as_array().unwrap();
    assert!(resources.iter().any(|r| r["uri"] == "kirin://workspace"));
    assert!(
        resources
            .iter()
            .any(|r| r["uri"] == format!("kirin://program/{img}/summary"))
    );

    let (status, tpl_list) = post_json(
        info.port,
        "/mcp",
        &info.token,
        &json!({ "jsonrpc": "2.0", "id": 6, "method": "resources/templates/list" }),
    );
    assert_eq!(status, 200);
    let templates = tpl_list["result"]["resourceTemplates"].as_array().unwrap();
    assert!(
        templates
            .iter()
            .any(|t| t["uriTemplate"] == "kirin://program/{program_id}/function/{addr}/decompile")
    );

    let (status, ws_read) = post_json(
        info.port,
        "/mcp",
        &info.token,
        &json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "resources/read",
            "params": { "uri": "kirin://workspace" }
        }),
    );
    assert_eq!(status, 200);
    let ws_text = ws_read["result"]["contents"][0]["text"].as_str().unwrap();
    assert!(ws_text.contains(&img));

    let (status, disasm_read) = post_json(
        info.port,
        "/mcp",
        &info.token,
        &json!({
            "jsonrpc": "2.0",
            "id": 8,
            "method": "resources/read",
            "params": { "uri": format!("kirin://program/{img}/function/main/disasm") }
        }),
    );
    assert_eq!(status, 200);
    assert_eq!(
        disasm_read["result"]["contents"][0]["mimeType"],
        "text/plain"
    );
    assert!(
        !disasm_read["result"]["contents"][0]["text"]
            .as_str()
            .unwrap()
            .is_empty()
    );

    // 4. Prompts.
    let (status, prompts_resp) = post_json(
        info.port,
        "/mcp",
        &info.token,
        &json!({ "jsonrpc": "2.0", "id": 9, "method": "prompts/list" }),
    );
    assert_eq!(status, 200);
    let prompt_list = prompts_resp["result"]["prompts"].as_array().unwrap();
    assert_eq!(prompt_list.len(), 5);

    let (status, prompt_get) = post_json(
        info.port,
        "/mcp",
        &info.token,
        &json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "prompts/get",
            "params": {
                "name": "analyze-function",
                "arguments": { "addr": "main" }
            }
        }),
    );
    assert_eq!(status, 200);
    let msg_text = prompt_get["result"]["messages"][0]["content"]["text"]
        .as_str()
        .unwrap();
    assert!(msg_text.contains("main"));

    // 5. Completions.
    let (status, comp_img) = post_json(
        info.port,
        "/mcp",
        &info.token,
        &json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "completion/complete",
            "params": {
                "ref": { "type": "ref/prompt", "name": "triage-binary" },
                "argument": { "name": "program_id", "value": &img[..4] }
            }
        }),
    );
    assert_eq!(status, 200);
    assert_eq!(comp_img["result"]["completion"]["values"][0], img);

    let (status, comp_addr) = post_json(
        info.port,
        "/mcp",
        &info.token,
        &json!({
            "jsonrpc": "2.0",
            "id": 12,
            "method": "completion/complete",
            "params": {
                "ref": { "type": "ref/prompt", "name": "analyze-function" },
                "argument": { "name": "addr", "value": "ma" }
            }
        }),
    );
    assert_eq!(status, 200);
    let vals = comp_addr["result"]["completion"]["values"]
        .as_array()
        .unwrap();
    assert!(vals.iter().any(|v| v == "main"));

    server.stop();
}

#[test]
fn mcp_sse_stream_notifications_progress_logging_and_cancellation() {
    use std::io::BufRead;
    use std::time::Duration;

    let host = Arc::new(MockHost::new());
    let mut server = ServerHandle::start(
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

    // GET /mcp without text/event-stream is rejected with 406.
    let (status, _) = http_raw(
        info.port,
        &format!(
            "GET /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nAccept: application/json\r\nConnection: close\r\n\r\n",
            info.port, info.token
        ),
    );
    assert_eq!(status, 406);

    // Initialize a session first so Mcp-Session-Id is registered.
    let init_body = serde_json::to_string(&json!({
        "jsonrpc": "2.0",
        "id": 0,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": { "name": "sse-test", "version": "1.0" }
        }
    }))
    .unwrap();
    let (init_st, _) = http_raw(
        info.port,
        &format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{init_body}",
            info.port,
            info.token,
            init_body.len()
        ),
    );
    assert_eq!(init_st, 200);
    let sid = server.sessions()[0].id.clone();

    // Open a live GET /mcp SSE stream on a dedicated TCP connection.
    let mut sse_stream = TcpStream::connect(("127.0.0.1", info.port)).unwrap();
    sse_stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let req = format!(
        "GET /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nAccept: text/event-stream\r\nMcp-Session-Id: {sid}\r\n\r\n",
        info.port, info.token
    );
    sse_stream.write_all(req.as_bytes()).unwrap();
    sse_stream.flush().unwrap();

    let mut reader = std::io::BufReader::new(sse_stream);
    let mut status_line = String::new();
    reader.read_line(&mut status_line).unwrap();
    assert!(
        status_line.contains("200"),
        "unexpected SSE status: {status_line}"
    );
    let mut saw_sse_ct = false;
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        if line == "\r\n" || line == "\n" {
            break;
        }
        if line.to_ascii_lowercase().contains("text/event-stream") {
            saw_sse_ct = true;
        }
    }
    assert!(saw_sse_ct, "missing text/event-stream content-type");

    // Helper to post with our explicit Mcp-Session-Id.
    let post_sid = |payload: &Value| -> (u16, Value) {
        let body = serde_json::to_string(payload).unwrap();
        let raw = format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nMcp-Session-Id: {sid}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            info.port,
            info.token,
            body.len()
        );
        let (st, text) = http_raw(info.port, &raw);
        let parsed = if text.trim().is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&text).unwrap_or_else(|e| panic!("invalid JSON ({e}): {text}"))
        };
        (st, parsed)
    };

    // Helper to read the next JSON-RPC `data:` payload from the chunked SSE stream.
    let mut read_next_sse_json = || -> Value {
        loop {
            let mut line = String::new();
            let n = reader.read_line(&mut line).unwrap();
            assert!(n > 0, "SSE stream closed before expected event");
            let trimmed = line.trim();
            if let Some(json_str) = trimmed.strip_prefix("data: ") {
                return serde_json::from_str(json_str).unwrap();
            }
        }
    };

    // Subscribe to kirin://workspace and set log level to "info".
    let (st, _) = post_sid(&json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "resources/subscribe",
        "params": { "uri": "kirin://workspace" }
    }));
    assert_eq!(st, 200);
    let (st, _) = post_sid(&json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "logging/setLevel",
        "params": { "level": "info" }
    }));
    assert_eq!(st, 200);

    // 1. Toggling read_only emits notifications/tools/list_changed.
    server.set_read_only(false);
    let ev = read_next_sse_json();
    assert_eq!(ev["method"], "notifications/tools/list_changed");

    // 2. Tool call with _meta.progressToken emits start/finish progress + resource updated.
    let (st, res) = post_sid(&json!({
        "jsonrpc": "2.0",
        "id": 3,
        "method": "tools/call",
        "params": {
            "name": "navigate",
            "arguments": { "address": "main" },
            "_meta": { "progressToken": "tok-nav" }
        }
    }));
    assert_eq!(st, 200);
    assert_eq!(res["result"]["isError"], false);

    let mut seen_progress = 0;
    let mut seen_updated = false;
    for _ in 0..3 {
        let ev = read_next_sse_json();
        match ev["method"].as_str() {
            Some("notifications/progress") => {
                assert_eq!(ev["params"]["progressToken"], "tok-nav");
                seen_progress += 1;
            }
            Some("notifications/resources/updated") => {
                assert_eq!(ev["params"]["uri"], "kirin://workspace");
                seen_updated = true;
            }
            other => panic!("unexpected SSE event: {other:?}"),
        }
    }
    assert_eq!(seen_progress, 2);
    assert!(seen_updated);

    // 3. Logging level filters Debug out and forwards Info over SSE.
    server.emit_log(
        crate::local_server::LogLevel::Debug,
        "kirin::analysis",
        json!("ignored debug"),
    );
    server.emit_log(
        crate::local_server::LogLevel::Info,
        "kirin::analysis",
        json!("analysis ready"),
    );
    let log_ev = read_next_sse_json();
    assert_eq!(log_ev["method"], "notifications/message");
    assert_eq!(log_ev["params"]["level"], "info");
    assert_eq!(log_ev["params"]["data"], "analysis ready");

    // 4. notifications/cancelled cancels a request ID cleanly.
    let (st, _) = post_sid(&json!({
        "jsonrpc": "2.0",
        "method": "notifications/cancelled",
        "params": { "requestId": 99, "reason": "user aborted" }
    }));
    assert_eq!(st, 202);
    let (st, cancelled_resp) = post_sid(&json!({
        "jsonrpc": "2.0",
        "id": 99,
        "method": "tools/call",
        "params": { "name": "list_programs", "arguments": {} }
    }));
    assert_eq!(st, 200);
    assert_eq!(cancelled_resp["error"]["code"], -32800);

    drop(reader);
    server.stop();
}

#[test]
fn stdio_bridge_forwards_mcp_and_cleans_up_session() {
    use std::io::Cursor;

    let tmp_dir = std::env::temp_dir().join(format!(
        "kirin-stdio-test-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let discovery_path = tmp_dir.join("server.json");

    let host = Arc::new(MockHost::new());
    let mut server = ServerHandle::start(
        host,
        ServerConfig {
            port: 0,
            read_only: false,
            discovery_path: Some(discovery_path.clone()),
            token_path: Some(tmp_dir.join("server.token")),
        },
    )
    .expect("start server");

    let input = concat!(
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","clientInfo":{"name":"stdio-test","version":"1.0"}}}"#,
        "
",
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        "
",
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
        "
",
    );
    let mut output = Vec::new();
    crate::local_server::stdio::run_stdio_bridge_io(
        Cursor::new(input.as_bytes()),
        &mut output,
        discovery_path.clone(),
    )
    .expect("run stdio bridge");

    let lines: Vec<Value> = String::from_utf8(output)
        .expect("utf8 output")
        .lines()
        .map(|l| serde_json::from_str(l).expect("valid json line"))
        .collect();
    assert_eq!(lines.len(), 2, "initialize + tools/list replies");
    assert_eq!(lines[0]["id"], 1);
    assert_eq!(lines[0]["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(lines[1]["id"], 2);
    assert!(
        lines[1]["result"]["tools"]
            .as_array()
            .is_some_and(|t| !t.is_empty())
    );

    // EOF triggers DELETE /mcp so no active session remains.
    assert_eq!(server.sessions().len(), 0);

    server.stop();
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn mcp_session_termination_closes_sse_and_rejects_stale_session_ids() {
    use std::io::BufRead;
    use std::time::Duration;
    let host = Arc::new(MockHost::new());
    let mut server = ServerHandle::start(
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

    // DELETE without Mcp-Session-Id is 400; unknown session on DELETE/POST/GET is 404.
    let (st, _) = http_raw(
        info.port,
        &format!(
            "DELETE /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nConnection: close\r\n\r\n",
            info.port, info.token
        ),
    );
    assert_eq!(st, 400);

    let (st, _) = http_raw(
        info.port,
        &format!(
            "DELETE /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nMcp-Session-Id: nonexistent\r\nConnection: close\r\n\r\n",
            info.port, info.token
        ),
    );
    assert_eq!(st, 404);

    let (st, _) = http_raw(
        info.port,
        &format!(
            "GET /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nAccept: text/event-stream\r\nMcp-Session-Id: nonexistent\r\nConnection: close\r\n\r\n",
            info.port, info.token
        ),
    );
    assert_eq!(st, 404);

    let ping_body = serde_json::to_string(&json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/list",
        "params": {}
    }))
    .unwrap();
    let (st, _) = http_raw(
        info.port,
        &format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nMcp-Session-Id: nonexistent\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{ping_body}",
            info.port,
            info.token,
            ping_body.len()
        ),
    );
    assert_eq!(st, 404);
    assert!(
        server.sessions().is_empty(),
        "404 must not resurrect a session"
    );

    // Helper: initialize a session and open an attached SSE stream.
    let init_and_open_sse = |client_name: &str| -> (String, std::io::BufReader<TcpStream>) {
        let init_body = serde_json::to_string(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": { "name": client_name, "version": "1.0" }
            }
        }))
        .unwrap();
        let (st, _) = http_raw(
            info.port,
            &format!(
                "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{init_body}",
                info.port,
                info.token,
                init_body.len()
            ),
        );
        assert_eq!(st, 200);
        let sid = server
            .sessions()
            .into_iter()
            .find(|s| s.client_name == client_name)
            .expect("session registered")
            .id;

        let mut stream = TcpStream::connect(("127.0.0.1", info.port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let req = format!(
            "GET /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nAccept: text/event-stream\r\nMcp-Session-Id: {sid}\r\n\r\n",
            info.port, info.token
        );
        stream.write_all(req.as_bytes()).unwrap();
        stream.flush().unwrap();

        let mut reader = std::io::BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        assert!(line.contains("200"), "unexpected SSE status: {line}");
        // Drain headers + initial `: connected` chunk.
        loop {
            line.clear();
            reader.read_line(&mut line).unwrap();
            if line.contains(": connected") {
                break;
            }
        }
        (sid, reader)
    };

    // 1. DELETE /mcp immediately closes the attached SSE stream and invalidates the session ID.
    let (sid1, mut sse1) = init_and_open_sse("client-delete");
    let (st, _) = http_raw(
        info.port,
        &format!(
            "DELETE /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nMcp-Session-Id: {sid1}\r\nConnection: close\r\n\r\n",
            info.port, info.token
        ),
    );
    assert_eq!(st, 204);

    // Chunked SSE stream terminates with `0\r\n\r\n` immediately after DELETE.
    let mut saw_chunked_eof = false;
    for _ in 0..8 {
        let mut line = String::new();
        let n = sse1.read_line(&mut line).unwrap();
        if n == 0 || line == "0\r\n" {
            saw_chunked_eof = true;
            break;
        }
    }
    assert!(
        saw_chunked_eof,
        "DELETE /mcp must close the SSE stream immediately"
    );

    let (st, _) = http_raw(
        info.port,
        &format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nMcp-Session-Id: {sid1}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{ping_body}",
            info.port,
            info.token,
            ping_body.len()
        ),
    );
    assert_eq!(st, 404);
    assert!(server.sessions().is_empty());

    // 2. UI disconnect_session() immediately closes the SSE stream and invalidates the session ID.
    let (sid2, mut sse2) = init_and_open_sse("client-ui-disconnect");
    server.disconnect_session(&sid2);

    let mut saw_chunked_eof = false;
    for _ in 0..8 {
        let mut line = String::new();
        let n = sse2.read_line(&mut line).unwrap();
        if n == 0 || line == "0\r\n" {
            saw_chunked_eof = true;
            break;
        }
    }
    assert!(
        saw_chunked_eof,
        "disconnect_session must close the SSE stream immediately"
    );

    let (st, _) = http_raw(
        info.port,
        &format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nMcp-Session-Id: {sid2}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{ping_body}",
            info.port,
            info.token,
            ping_body.len()
        ),
    );
    assert_eq!(st, 404);
    assert!(server.sessions().is_empty());

    // 3. Server stop closes remaining open SSE streams cleanly without hanging.
    let (_sid3, mut sse3) = init_and_open_sse("client-shutdown");
    server.stop();
    let mut saw_eof = false;
    for _ in 0..8 {
        let mut line = String::new();
        match sse3.read_line(&mut line) {
            Ok(0) => {
                saw_eof = true;
                break;
            }
            Ok(_) if line == "0\r\n" => {
                saw_eof = true;
                break;
            }
            Ok(_) => continue,
            Err(_) => {
                saw_eof = true;
                break;
            }
        }
    }
    assert!(saw_eof, "server.stop() must close open SSE streams");
}
