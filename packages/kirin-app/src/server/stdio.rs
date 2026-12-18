//! Stdio-to-HTTP bridge for MCP clients (`kirin mcp`).
//!
//! Reads newline-delimited JSON-RPC frames from stdin, discovers the running Kirin GUI's loopback
//! endpoint and Bearer token from `server.json`, forwards each frame to `POST /mcp`, and writes
//! responses back to stdout. Tracks `Mcp-Session-Id` across the session, reloads `server.json`
//! automatically if Kirin restarts or rotates its token, and sends `DELETE /mcp` on EOF so Kirin
//! immediately reflects client disconnect.

use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};

use bytes::Bytes;
use http::{Method, Request, StatusCode, header};
use http_body_util::{BodyExt, Full};
use hyper::client::conn::http1;
use serde_json::{Value, json};
use tokio::net::TcpStream;

use super::http::TokioIo;
use super::{ServerInfo, default_discovery_path, read_discovery_file};

/// Environment variable overriding the `server.json` discovery file path.
pub const DISCOVERY_ENV: &str = "KIRIN_SERVER_FILE";

/// Runs the MCP stdio bridge using process stdin/stdout until stdin reaches EOF.
pub fn run_stdio_bridge(discovery_path: Option<PathBuf>) -> io::Result<()> {
    let path = discovery_path
        .or_else(|| std::env::var_os(DISCOVERY_ENV).map(PathBuf::from))
        .unwrap_or_else(default_discovery_path);
    let stdin = io::stdin();
    let stdout = io::stdout();
    run_stdio_bridge_io(stdin.lock(), stdout.lock(), path)
}

/// Runs the MCP stdio bridge against arbitrary `BufRead`/`Write` streams (used by CLI and tests).
pub fn run_stdio_bridge_io<R: BufRead, W: Write>(
    mut reader: R,
    mut writer: W,
    discovery_path: PathBuf,
) -> io::Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;

    let mut cached: Option<ServerInfo> = None;
    let mut session_id: Option<String> = None;
    let mut line = String::new();

    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let parsed: Value = match serde_json::from_str(trimmed) {
            Ok(val) => val,
            Err(err) => {
                write_json_line(
                    &mut writer,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": Value::Null,
                        "error": { "code": -32700, "message": format!("Parse error: {err}") }
                    }),
                )?;
                continue;
            }
        };

        let request_id = parsed.as_object().and_then(|obj| obj.get("id")).cloned();

        match runtime.block_on(forward_with_retry(
            &mut cached,
            &mut session_id,
            &discovery_path,
            trimmed.as_bytes(),
        )) {
            Ok(BridgeReply::Empty) => {}
            Ok(BridgeReply::Json(reply)) => {
                write_json_line(&mut writer, &reply)?;
            }
            Err(message) => {
                if let Some(id) = request_id {
                    write_json_line(
                        &mut writer,
                        &json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "error": { "code": -32000, "message": message }
                        }),
                    )?;
                }
            }
        }
    }

    if let (Some(info), Some(sid)) = (cached.as_ref(), session_id.as_deref()) {
        let _ = runtime.block_on(delete_session(info, sid));
    }

    Ok(())
}

enum BridgeReply {
    Empty,
    Json(Value),
}

enum ForwardError {
    Retryable(String),
    SessionExpired(String),
    Fatal(String),
}

async fn forward_with_retry(
    cached: &mut Option<ServerInfo>,
    session_id: &mut Option<String>,
    discovery_path: &Path,
    payload: &[u8],
) -> Result<BridgeReply, String> {
    if cached.is_none() {
        *cached = Some(load_discovery(discovery_path)?);
    }

    let first_info = cached.as_ref().expect("cached info populated").clone();
    match post_mcp(&first_info, session_id.as_deref(), payload).await {
        Ok((reply, returned_sid)) => {
            if let Some(sid) = returned_sid {
                *session_id = Some(sid);
            }
            Ok(reply)
        }
        Err(ForwardError::SessionExpired(msg)) => {
            *session_id = None;
            Err(msg)
        }
        Err(ForwardError::Fatal(msg)) => Err(msg),
        Err(ForwardError::Retryable(_)) => {
            *cached = None;
            let reloaded = load_discovery(discovery_path)?;
            *cached = Some(reloaded.clone());
            match post_mcp(&reloaded, session_id.as_deref(), payload).await {
                Ok((reply, returned_sid)) => {
                    if let Some(sid) = returned_sid {
                        *session_id = Some(sid);
                    }
                    Ok(reply)
                }
                Err(ForwardError::SessionExpired(msg)) => {
                    *session_id = None;
                    Err(msg)
                }
                Err(ForwardError::Retryable(msg) | ForwardError::Fatal(msg)) => Err(msg),
            }
        }
    }
}

fn load_discovery(path: &Path) -> Result<ServerInfo, String> {
    read_discovery_file(path).map_err(|_| {
        format!(
            "Kirin server is not running (no discovery file at {}). Open Kirin and enable the local server in Preferences -> MCP Server.",
            path.display()
        )
    })
}

async fn post_mcp(
    info: &ServerInfo,
    session_id: Option<&str>,
    payload: &[u8],
) -> Result<(BridgeReply, Option<String>), ForwardError> {
    let addr = format!("127.0.0.1:{}", info.port);
    let stream = TcpStream::connect(&addr).await.map_err(|err| {
        ForwardError::Retryable(format!(
            "Could not connect to Kirin server on {addr}: {err}"
        ))
    })?;

    let (mut sender, conn) = http1::handshake(TokioIo(stream))
        .await
        .map_err(|err| ForwardError::Retryable(format!("HTTP handshake failed: {err}")))?;
    tokio::spawn(async move {
        let _ = conn.await;
    });

    let mut builder = Request::builder()
        .method(Method::POST)
        .uri("/mcp")
        .header(header::HOST, &addr)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT, "application/json")
        .header(header::AUTHORIZATION, format!("Bearer {}", info.token));
    if let Some(sid) = session_id {
        builder = builder.header("mcp-session-id", sid);
    }

    let req = builder
        .body(Full::new(Bytes::copy_from_slice(payload)))
        .map_err(|err| ForwardError::Fatal(format!("Failed to build HTTP request: {err}")))?;

    let resp = sender
        .send_request(req)
        .await
        .map_err(|err| ForwardError::Retryable(format!("HTTP request failed: {err}")))?;

    let status = resp.status();
    let returned_sid = resp
        .headers()
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let body = resp
        .into_body()
        .collect()
        .await
        .map_err(|err| ForwardError::Fatal(format!("Failed to read HTTP response: {err}")))?
        .to_bytes();

    if status == StatusCode::UNAUTHORIZED {
        return Err(ForwardError::Retryable(
            "Kirin server rejected Bearer token (401 Unauthorized)".into(),
        ));
    }
    if status == StatusCode::NOT_FOUND && session_id.is_some() {
        return Err(ForwardError::SessionExpired(
            "Kirin MCP session was closed or expired; re-initialize to reconnect".into(),
        ));
    }
    if matches!(status, StatusCode::ACCEPTED | StatusCode::NO_CONTENT) || body.is_empty() {
        return Ok((BridgeReply::Empty, returned_sid));
    }
    if !status.is_success() {
        let detail = String::from_utf8_lossy(&body);
        return Err(ForwardError::Fatal(format!(
            "Kirin server returned HTTP {}: {}",
            status.as_u16(),
            detail.trim()
        )));
    }

    let val: Value = serde_json::from_slice(&body)
        .map_err(|err| ForwardError::Fatal(format!("Invalid JSON from Kirin server: {err}")))?;
    Ok((BridgeReply::Json(val), returned_sid))
}

async fn delete_session(info: &ServerInfo, session_id: &str) -> Result<(), ()> {
    let addr = format!("127.0.0.1:{}", info.port);
    let stream = TcpStream::connect(&addr).await.map_err(|_| ())?;
    let (mut sender, conn) = http1::handshake(TokioIo(stream)).await.map_err(|_| ())?;
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let req = Request::builder()
        .method(Method::DELETE)
        .uri("/mcp")
        .header(header::HOST, &addr)
        .header(header::AUTHORIZATION, format!("Bearer {}", info.token))
        .header("mcp-session-id", session_id)
        .body(Full::new(Bytes::new()))
        .map_err(|_| ())?;
    let _ = sender.send_request(req).await;
    Ok(())
}

fn write_json_line<W: Write>(writer: &mut W, value: &Value) -> io::Result<()> {
    serde_json::to_writer(&mut *writer, value)
        .map_err(|err| io::Error::other(format!("serialize JSON-RPC response: {err}")))?;
    writer.write_all(b"\n")?;
    writer.flush()
}
