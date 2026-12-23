//! Loopback HTTP/1.1 transport built on `hyper` + `tokio` with DNS-rebinding, CSRF,
//! constant-time Bearer-token enforcement, and Streamable HTTP SSE (`GET /mcp`).

use std::convert::Infallible;
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use bytes::Bytes;
use http::{HeaderMap, Method, Request, Response, StatusCode, header};
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::{Body, Frame, Incoming};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use subtle::ConstantTimeEq;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{broadcast, mpsc, watch};
use tokio::time::MissedTickBehavior;

use super::events::SseEvent;
use super::{ServerState, mcp};

const MAX_BODY_BYTES: usize = 4 * 1024 * 1024;
const SSE_KEEP_ALIVE_SECS: u64 = 15;
const SSE_OUTBOUND_BUFFER: usize = 64;

const GRACEFUL_SHUTDOWN_SECS: u64 = 2;

async fn wait_watch_true(rx: &mut watch::Receiver<bool>) {
    loop {
        if *rx.borrow_and_update() {
            return;
        }
        if rx.changed().await.is_err() {
            return;
        }
    }
}

/// Runs the HTTP/1.1 accept loop until `shutdown` signals `true`, then closes all sessions and
/// gracefully drains active connections.
pub(crate) async fn serve(
    listener: TcpListener,
    state: Arc<ServerState>,
    mut shutdown: watch::Receiver<bool>,
) {
    let mut connections = tokio::task::JoinSet::new();
    loop {
        tokio::select! {
            _ = wait_watch_true(&mut shutdown) => {
                break;
            }
            Some(_) = connections.join_next(), if !connections.is_empty() => {}
            accepted = listener.accept() => {
                let (stream, _peer) = match accepted {
                    Ok(conn) => conn,
                    Err(err) => {
                        log::warn!(target: "kirin::server", "Accept error: {err}");
                        continue;
                    }
                };
                let conn_state = Arc::clone(&state);
                let mut conn_shutdown = shutdown.clone();
                let req_shutdown = shutdown.clone();
                connections.spawn(async move {
                    let io = TokioIo(stream);
                    let service = service_fn(move |req| {
                        let st = Arc::clone(&conn_state);
                        let sd = req_shutdown.clone();
                        async move { Ok::<_, Infallible>(handle_request(req, st, sd).await) }
                    });
                    let conn = http1::Builder::new().serve_connection(io, service);
                    tokio::pin!(conn);
                    tokio::select! {
                        res = &mut conn => {
                            if let Err(err) = res {
                                log::debug!(target: "kirin::server", "Connection closed: {err}");
                            }
                        }
                        _ = wait_watch_true(&mut conn_shutdown) => {
                            conn.as_mut().graceful_shutdown();
                            let _ = tokio::time::timeout(
                                Duration::from_secs(GRACEFUL_SHUTDOWN_SECS),
                                conn,
                            )
                            .await;
                        }
                    }
                });
            }
        }
    }

    state.close_all_sessions();
    let _ = tokio::time::timeout(Duration::from_secs(GRACEFUL_SHUTDOWN_SECS), async {
        while connections.join_next().await.is_some() {}
    })
    .await;
    connections.abort_all();
}

enum HttpBody {
    Full(Full<Bytes>),
    Sse(SseBody),
}

impl Body for HttpBody {
    type Data = Bytes;
    type Error = Infallible;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        match self.get_mut() {
            Self::Full(full) => Pin::new(full).poll_frame(cx),
            Self::Sse(sse) => Pin::new(sse).poll_frame(cx),
        }
    }

    fn is_end_stream(&self) -> bool {
        match self {
            Self::Full(full) => full.is_end_stream(),
            Self::Sse(sse) => sse.ended,
        }
    }

    fn size_hint(&self) -> hyper::body::SizeHint {
        match self {
            Self::Full(full) => full.size_hint(),
            Self::Sse(_) => hyper::body::SizeHint::default(),
        }
    }
}

struct SseBody {
    rx: mpsc::Receiver<Bytes>,
    ended: bool,
}

impl Body for SseBody {
    type Data = Bytes;
    type Error = Infallible;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        if self.ended {
            return Poll::Ready(None);
        }
        match self.rx.poll_recv(cx) {
            Poll::Ready(Some(chunk)) => Poll::Ready(Some(Ok(Frame::data(chunk)))),
            Poll::Ready(None) => {
                self.ended = true;
                Poll::Ready(None)
            }
            Poll::Pending => Poll::Pending,
        }
    }
}

fn format_sse_event(ev: &SseEvent) -> Bytes {
    let json = serde_json::to_string(&ev.payload).unwrap_or_else(|_| ev.payload.to_string());
    Bytes::from(format!("id: {}\nevent: message\ndata: {json}\n\n", ev.id))
}

struct SseGuard {
    state: Arc<ServerState>,
    session_id: String,
}

impl Drop for SseGuard {
    fn drop(&mut self) {
        self.state.detach_sse(&self.session_id);
    }
}

fn open_sse_stream(
    session_id: String,
    state: Arc<ServerState>,
    mut shutdown: watch::Receiver<bool>,
    session_close: Option<(String, watch::Receiver<bool>)>,
) -> Response<HttpBody> {
    let (tx, rx) = mpsc::channel::<Bytes>(SSE_OUTBOUND_BUFFER);
    let mut events_rx = state.events.subscribe_stream();
    let sid_filter = session_id.clone();

    tokio::spawn(async move {
        let (_guard, mut close_rx) = match session_close {
            Some((tracked_id, close_rx)) => (
                Some(SseGuard {
                    state: Arc::clone(&state),
                    session_id: tracked_id,
                }),
                Some(close_rx),
            ),
            None => (None, None),
        };

        // Send an initial comment immediately so HTTP response headers flush without waiting.
        if tx
            .send(Bytes::from_static(b": connected\n\n"))
            .await
            .is_err()
        {
            return;
        }
        let mut keep_alive = tokio::time::interval(Duration::from_secs(SSE_KEEP_ALIVE_SECS));
        keep_alive.set_missed_tick_behavior(MissedTickBehavior::Delay);
        keep_alive.tick().await;

        loop {
            tokio::select! {
                _ = wait_watch_true(&mut shutdown) => {
                    break;
                }
                _ = async {
                    if let Some(rx) = close_rx.as_mut() {
                        wait_watch_true(rx).await;
                    } else {
                        std::future::pending::<()>().await;
                    }
                } => {
                    break;
                }
                _ = tx.closed() => {
                    break;
                }
                _ = keep_alive.tick() => {
                    if tx.send(Bytes::from_static(b": keep-alive\n\n")).await.is_err() {
                        break;
                    }
                }
                ev = events_rx.recv() => {
                    match ev {
                        Ok(ev) => {
                            let targeted = ev.target_session.as_deref();
                            if (targeted.is_none() || targeted == Some(sid_filter.as_str()))
                                && tx.send(format_sse_event(&ev)).await.is_err()
                            {
                                break;
                            }
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => continue,
                        Err(broadcast::error::RecvError::Closed) => break,
                    }
                }
            }
        }
    });

    let mut resp = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/event-stream")
        .header(header::CACHE_CONTROL, "no-cache")
        .header(header::CONNECTION, "keep-alive")
        .body(HttpBody::Sse(SseBody { rx, ended: false }))
        .expect("static response builder");
    if let Ok(val) = header::HeaderValue::from_str(&session_id) {
        resp.headers_mut()
            .insert(header::HeaderName::from_static("mcp-session-id"), val);
    }
    resp
}

async fn handle_request(
    req: Request<Incoming>,
    state: Arc<ServerState>,
    shutdown: watch::Receiver<bool>,
) -> Response<HttpBody> {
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
    let accept_header = req
        .headers()
        .get(header::ACCEPT)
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
            let sse_only = accept_header.as_deref().is_some_and(|a| {
                a.contains("text/event-stream") && !a.contains("application/json")
            });
            dispatch_json_body(
                req.into_body(),
                state,
                EndpointKind::Mcp {
                    session_id: session_header,
                    sse_only,
                },
                mcp::handle_mcp_payload,
            )
            .await
        }
        (Method::DELETE, "/mcp") => {
            let Some(id) = session_header.as_deref().filter(|s| !s.is_empty()) else {
                return json_error(
                    StatusCode::BAD_REQUEST,
                    "DELETE /mcp requires Mcp-Session-Id header",
                );
            };
            if state.remove_session(id) {
                empty_response(StatusCode::NO_CONTENT)
            } else {
                json_error(StatusCode::NOT_FOUND, "Unknown or terminated MCP session")
            }
        }
        (Method::GET, "/mcp") => {
            let accepts_sse = accept_header
                .as_deref()
                .is_none_or(|a| a.contains("text/event-stream") || a.contains("*/*"));
            if !accepts_sse {
                return json_error(
                    StatusCode::NOT_ACCEPTABLE,
                    "GET /mcp requires Accept: text/event-stream",
                );
            }
            if let Some(sid) = session_header.filter(|s| !s.is_empty()) {
                let Some(close_rx) = state.attach_sse(&sid) else {
                    return json_error(StatusCode::NOT_FOUND, "Unknown or terminated MCP session");
                };
                open_sse_stream(sid.clone(), state, shutdown, Some((sid, close_rx)))
            } else if let Some(sid) = state.most_recent_mcp_session_id()
                && let Some(close_rx) = state.attach_sse(&sid)
            {
                open_sse_stream(sid.clone(), state, shutdown, Some((sid, close_rx)))
            } else {
                open_sse_stream(
                    super::DEFAULT_MCP_SESSION_ID.to_owned(),
                    state,
                    shutdown,
                    None,
                )
            }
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
    Mcp {
        session_id: Option<String>,
        sse_only: bool,
    },
    Rpc {
        user_agent: Option<String>,
    },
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
    handler: fn(serde_json::Value, &ServerState, Option<&str>) -> Option<serde_json::Value>,
) -> Response<HttpBody> {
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
    let mut sse_only_response = false;
    let tracked_id = match endpoint {
        EndpointKind::Mcp {
            session_id,
            sse_only,
        } => {
            sse_only_response = sse_only;
            let rpc_method = value.get("method").and_then(|v| v.as_str());
            let active_tool = match rpc_method {
                Some("tools/call") => value
                    .get("params")
                    .and_then(|p| p.get("name"))
                    .and_then(|n| n.as_str())
                    .map(str::to_owned),
                _ => None,
            };
            if rpc_method == Some("initialize") {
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
                let id =
                    state.register_mcp_session(session_id.as_deref(), client_name, client_version);
                state.begin_session_request(&id, "mcp", "MCP client", active_tool);
                issued_session_id = Some(id.clone());
                Some(id)
            } else if let Some(id) = session_id.filter(|s| !s.is_empty()) {
                if !state.try_begin_existing_session(&id, active_tool) {
                    return json_error(StatusCode::NOT_FOUND, "Unknown or terminated MCP session");
                }
                Some(id)
            } else if is_sessionless_probe(&value) {
                None
            } else {
                let id = state
                    .most_recent_mcp_session_id()
                    .unwrap_or_else(|| super::DEFAULT_MCP_SESSION_ID.to_owned());
                state.begin_session_request(&id, "mcp", "MCP client", active_tool);
                Some(id)
            }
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
                .and_then(|m| m.as_str())
                .filter(|m| *m != "ping" && *m != "tools/list")
                .map(str::to_owned);
            state.begin_session_request(&id, "rpc", &label, active_tool);
            Some(id)
        }
    };

    let _guard = tracked_id.clone().map(|session_id| SessionGuard {
        state: Arc::clone(&state),
        session_id,
    });

    let dispatch_state = Arc::clone(&state);
    let dispatch_sid = tracked_id.clone();
    let reply = tokio::task::spawn_blocking(move || {
        handler(value, &dispatch_state, dispatch_sid.as_deref())
    })
    .await;

    let mut resp = match reply {
        Ok(Some(response_json)) if sse_only_response => {
            let text =
                serde_json::to_string(&response_json).unwrap_or_else(|_| response_json.to_string());
            Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, "text/event-stream")
                .header(header::CACHE_CONTROL, "no-cache")
                .body(HttpBody::Full(Full::new(Bytes::from(format!(
                    "event: message\ndata: {text}\n\n"
                )))))
                .expect("static response builder")
        }
        Ok(Some(response_json)) => json_response(StatusCode::OK, &response_json),
        Ok(None) => empty_response(StatusCode::ACCEPTED),
        Err(err) => json_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            &mcp::jsonrpc_error(
                serde_json::Value::Null,
                -32603,
                &format!("Internal server error: {err}"),
            ),
        ),
    };
    if let Some(session_id) = issued_session_id
        && let Ok(val) = header::HeaderValue::from_str(&session_id)
    {
        resp.headers_mut()
            .insert(header::HeaderName::from_static("mcp-session-id"), val);
    }
    resp
}

fn is_sessionless_probe(value: &serde_json::Value) -> bool {
    let is_probe_obj = |msg: &serde_json::Value| {
        msg.get("id").is_none() || msg.get("method").and_then(|m| m.as_str()) == Some("ping")
    };
    match value {
        serde_json::Value::Array(items) => items.iter().all(is_probe_obj),
        other => is_probe_obj(other),
    }
}

fn is_authorized(headers: &HeaderMap, expected_token: &str) -> bool {
    let Some(raw) = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    else {
        return false;
    };
    let Some(token) = raw.strip_prefix("Bearer ") else {
        return false;
    };
    token.as_bytes().ct_eq(expected_token.as_bytes()).into()
}

pub(crate) fn is_loopback_host(host: &str, port: u16) -> bool {
    let expected = [
        format!("127.0.0.1:{port}"),
        format!("localhost:{port}"),
        format!("[::1]:{port}"),
        "127.0.0.1".to_owned(),
        "localhost".to_owned(),
        "[::1]".to_owned(),
    ];
    expected
        .iter()
        .any(|allowed| host.eq_ignore_ascii_case(allowed))
}

fn json_response(status: StatusCode, value: &serde_json::Value) -> Response<HttpBody> {
    let bytes = serde_json::to_vec(value).unwrap_or_else(|_| b"{}".to_vec());
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CACHE_CONTROL, "no-store")
        .body(HttpBody::Full(Full::new(Bytes::from(bytes))))
        .expect("static response builder")
}

fn empty_response(status: StatusCode) -> Response<HttpBody> {
    Response::builder()
        .status(status)
        .header(header::CACHE_CONTROL, "no-store")
        .body(HttpBody::Full(Full::new(Bytes::new())))
        .expect("static response builder")
}

fn json_error(status: StatusCode, message: &str) -> Response<HttpBody> {
    json_response(status, &serde_json::json!({ "error": message }))
}

pub(crate) struct TokioIo(pub(crate) TcpStream);

impl hyper::rt::Read for TokioIo {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        mut buf: hyper::rt::ReadBufCursor<'_>,
    ) -> Poll<io::Result<()>> {
        let mut read_buf = ReadBuf::uninit(unsafe { buf.as_mut() });
        match Pin::new(&mut self.0).poll_read(cx, &mut read_buf) {
            Poll::Ready(Ok(())) => {
                let n = read_buf.filled().len();
                unsafe { buf.advance(n) };
                Poll::Ready(Ok(()))
            }
            Poll::Ready(Err(e)) => Poll::Ready(Err(e)),
            Poll::Pending => Poll::Pending,
        }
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
