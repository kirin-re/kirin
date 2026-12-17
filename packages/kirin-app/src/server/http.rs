//! Loopback HTTP/1.1 transport built on `hyper` + `tokio` with DNS-rebinding, CSRF, and
//! constant-time Bearer-token enforcement.

use std::convert::Infallible;
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use bytes::Bytes;
use http::{HeaderMap, Method, Request, Response, StatusCode, header};
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use subtle::ConstantTimeEq;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;

use super::{ServerState, mcp};

const MAX_BODY_BYTES: usize = 4 * 1024 * 1024;

/// Runs the HTTP/1.1 accept loop until `shutdown` signals `true`.
pub(crate) async fn serve(
    listener: TcpListener,
    state: Arc<ServerState>,
    mut shutdown: watch::Receiver<bool>,
) {
    loop {
        tokio::select! {
            changed = shutdown.changed() => {
                if changed.is_err() || *shutdown.borrow() {
                    break;
                }
            }
            accepted = listener.accept() => {
                let (stream, _peer) = match accepted {
                    Ok(conn) => conn,
                    Err(err) => {
                        log::warn!(target: "kirin::server", "Accept error: {err}");
                        continue;
                    }
                };
                let conn_state = Arc::clone(&state);
                tokio::spawn(async move {
                    let io = TokioIo(stream);
                    let service = service_fn(move |req| {
                        let st = Arc::clone(&conn_state);
                        async move { Ok::<_, Infallible>(handle_request(req, st).await) }
                    });
                    if let Err(err) = http1::Builder::new()
                        .serve_connection(io, service)
                        .await
                    {
                        log::debug!(target: "kirin::server", "Connection closed: {err}");
                    }
                });
            }
        }
    }
}

async fn handle_request(req: Request<Incoming>, state: Arc<ServerState>) -> Response<Full<Bytes>> {
    // 1. Anti-DNS-rebinding: reject non-loopback Host headers.
    let host_ok = req
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|host| is_loopback_host(host, state.port));
    if !host_ok {
        return json_error(
            StatusCode::FORBIDDEN,
            "Host header must target loopback (127.0.0.1 or localhost)",
        );
    }

    // 2. Anti-CSRF: reject browser cross-origin requests.
    if req.headers().contains_key(header::ORIGIN) {
        return json_error(
            StatusCode::FORBIDDEN,
            "Cross-origin browser requests are not permitted",
        );
    }

    // 3. Per-session constant-time Bearer token check.
    if !is_authorized(req.headers(), &state.token()) {
        let mut resp = json_error(StatusCode::UNAUTHORIZED, "Missing or invalid Bearer token");
        resp.headers_mut().insert(
            header::WWW_AUTHENTICATE,
            header::HeaderValue::from_static("Bearer realm=\"kirin\""),
        );
        return resp;
    }

    let method = req.method().clone();
    let path = req.uri().path().to_owned();
    let session_header = req
        .headers()
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let user_agent = req
        .headers()
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);

    match (method, path.as_str()) {
        (Method::GET, "/health") => json_response(
            StatusCode::OK,
            &serde_json::json!({
                "status": "ok",
                "server": "kirin",
                "version": env!("CARGO_PKG_VERSION"),
                "read_only": state.is_read_only(),
                "sessions": state.sessions_snapshot().len(),
            }),
        ),
        (Method::POST, "/mcp") => {
            dispatch_json_body(
                req.into_body(),
                state,
                EndpointKind::Mcp {
                    session_id: session_header,
                },
                mcp::handle_mcp_payload,
            )
            .await
        }
        (Method::DELETE, "/mcp") => {
            if let Some(id) = session_header.as_deref() {
                state.remove_session(id);
            }
            empty_response(StatusCode::NO_CONTENT)
        }
        (Method::GET, "/mcp") => {
            let mut resp = json_error(
                StatusCode::METHOD_NOT_ALLOWED,
                "Use POST /mcp for JSON-RPC requests",
            );
            resp.headers_mut().insert(
                header::ALLOW,
                header::HeaderValue::from_static("POST, DELETE"),
            );
            resp
        }
        (Method::POST, "/rpc") => {
            dispatch_json_body(
                req.into_body(),
                state,
                EndpointKind::Rpc { user_agent },
                mcp::handle_rpc_payload,
            )
            .await
        }
        (_, "/mcp" | "/rpc" | "/health") => {
            json_error(StatusCode::METHOD_NOT_ALLOWED, "Unsupported HTTP method")
        }
        _ => json_error(StatusCode::NOT_FOUND, "Unknown endpoint"),
    }
}

enum EndpointKind {
    Mcp { session_id: Option<String> },
    Rpc { user_agent: Option<String> },
}

struct SessionGuard {
    state: Arc<ServerState>,
    session_id: String,
}

impl Drop for SessionGuard {
    fn drop(&mut self) {
        self.state.finish_session_request(&self.session_id);
    }
}

async fn dispatch_json_body(
    body: Incoming,
    state: Arc<ServerState>,
    endpoint: EndpointKind,
    handler: fn(serde_json::Value, &ServerState) -> Option<serde_json::Value>,
) -> Response<Full<Bytes>> {
    let limited = Limited::new(body, MAX_BODY_BYTES);
    let collected = match limited.collect().await {
        Ok(bytes) => bytes.to_bytes(),
        Err(_) => {
            return json_error(
                StatusCode::PAYLOAD_TOO_LARGE,
                "Request body exceeds 4 MiB limit",
            );
        }
    };

    let value: serde_json::Value = match serde_json::from_slice(&collected) {
        Ok(v) => v,
        Err(err) => {
            return json_response(
                StatusCode::BAD_REQUEST,
                &mcp::jsonrpc_error(
                    serde_json::Value::Null,
                    -32700,
                    &format!("Parse error: {err}"),
                ),
            );
        }
    };

    let mut issued_session_id: Option<String> = None;
    let tracked_id = match endpoint {
        EndpointKind::Mcp { session_id } => {
            let rpc_method = value.get("method").and_then(|v| v.as_str());
            let active_tool = match rpc_method {
                Some("tools/call") => value
                    .get("params")
                    .and_then(|p| p.get("name"))
                    .and_then(|n| n.as_str())
                    .map(str::to_owned),
                _ => None,
            };
            let id = if rpc_method == Some("initialize") {
                let client_name = value
                    .get("params")
                    .and_then(|p| p.get("clientInfo"))
                    .and_then(|c| c.get("name"))
                    .and_then(|n| n.as_str())
                    .unwrap_or("MCP client")
                    .to_owned();
                let client_version = value
                    .get("params")
                    .and_then(|p| p.get("clientInfo"))
                    .and_then(|c| c.get("version"))
                    .and_then(|v| v.as_str())
                    .map(str::to_owned);
                let id = state.register_mcp_session(
                    session_id.as_deref(),
                    client_name,
                    client_version,
                );
                issued_session_id = Some(id.clone());
                Some(id)
            } else if let Some(id) = session_id {
                Some(id)
            } else if is_sessionless_probe(&value) {
                None
            } else {
                Some(
                    state
                        .most_recent_mcp_session_id()
                        .unwrap_or_else(|| super::DEFAULT_MCP_SESSION_ID.to_owned()),
                )
            };
            if let Some(ref id) = id {
                state.begin_session_request(id, "mcp", "MCP client", active_tool);
            }
            id
        }
        EndpointKind::Rpc { user_agent } => {
            let label = user_agent
                .as_deref()
                .and_then(|ua| ua.split_whitespace().next())
                .filter(|s| !s.is_empty())
                .unwrap_or("RPC client")
                .to_owned();
            let id = format!("rpc:{label}");
            let active_tool = value
                .get("method")
                .and_then(|v| v.as_str())
                .map(str::to_owned);
            state.begin_session_request(&id, "rpc", &label, active_tool);
            Some(id)
        }
    };

    // Tool calls may block on UI bridge roundtrips or decompilation, so run them on Tokio's
    // blocking pool rather than stalling the HTTP accept/IO thread.
    let worker_state = Arc::clone(&state);
    let result = tokio::task::spawn_blocking(move || {
        let _guard = tracked_id.map(|session_id| SessionGuard {
            state: Arc::clone(&worker_state),
            session_id,
        });
        handler(value, &worker_state)
    })
    .await;

    let mut resp = match result {
        Ok(Some(reply)) => json_response(StatusCode::OK, &reply),
        Ok(None) => empty_response(StatusCode::ACCEPTED),
        Err(err) => json_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            &format!("Worker task failed: {err}"),
        ),
    };
    if let Some(id) = issued_session_id
        && let Ok(val) = header::HeaderValue::from_str(&id)
    {
        resp.headers_mut()
            .insert(header::HeaderName::from_static("mcp-session-id"), val);
    }
    resp
}

fn is_sessionless_probe(value: &serde_json::Value) -> bool {
    let is_probe_msg = |msg: &serde_json::Value| {
        msg.get("id").is_none() || msg.get("method").and_then(|m| m.as_str()) == Some("ping")
    };
    match value {
        serde_json::Value::Array(items) => !items.is_empty() && items.iter().all(is_probe_msg),
        other => is_probe_msg(other),
    }
}

fn is_authorized(headers: &HeaderMap, expected_token: &str) -> bool {
    headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer ").or_else(|| v.strip_prefix("bearer ")))
        .is_some_and(|presented| bool::from(presented.as_bytes().ct_eq(expected_token.as_bytes())))
}

pub(crate) fn is_loopback_host(host: &str, port: u16) -> bool {
    let trimmed = host.trim();
    let port_str = port.to_string();
    if trimmed.eq_ignore_ascii_case("localhost") || trimmed == "127.0.0.1" || trimmed == "[::1]" {
        return true;
    }
    if let Some((name, host_port)) = trimmed.rsplit_once(':')
        && host_port == port_str
    {
        return name.eq_ignore_ascii_case("localhost") || name == "127.0.0.1" || name == "[::1]";
    }
    false
}

fn json_response(status: StatusCode, value: &serde_json::Value) -> Response<Full<Bytes>> {
    let body = serde_json::to_vec(value).unwrap_or_else(|_| b"{}".to_vec());
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CACHE_CONTROL, "no-store")
        .body(Full::new(Bytes::from(body)))
        .unwrap()
}

fn empty_response(status: StatusCode) -> Response<Full<Bytes>> {
    Response::builder()
        .status(status)
        .header(header::CACHE_CONTROL, "no-store")
        .body(Full::new(Bytes::new()))
        .unwrap()
}

fn json_error(status: StatusCode, message: &str) -> Response<Full<Bytes>> {
    json_response(status, &serde_json::json!({ "error": message }))
}

/// Minimal `hyper::rt::{Read, Write}` adapter for `tokio::net::TcpStream`.
pub(crate) struct TokioIo(pub(crate) TcpStream);

impl hyper::rt::Read for TokioIo {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        mut buf: hyper::rt::ReadBufCursor<'_>,
    ) -> Poll<io::Result<()>> {
        let n = unsafe {
            let mut read_buf = ReadBuf::uninit(buf.as_mut());
            match Pin::new(&mut self.0).poll_read(cx, &mut read_buf) {
                Poll::Ready(Ok(())) => read_buf.filled().len(),
                Poll::Ready(Err(err)) => return Poll::Ready(Err(err)),
                Poll::Pending => return Poll::Pending,
            }
        };
        unsafe {
            buf.advance(n);
        }
        Poll::Ready(Ok(()))
    }
}

impl hyper::rt::Write for TokioIo {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.0).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.0).poll_shutdown(cx)
    }
}
