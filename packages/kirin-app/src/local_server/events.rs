//! Server-to-client MCP notifications, resource subscriptions, cancellation, and SSE fan-out.

use std::collections::{HashMap, HashSet};
use std::sync::RwLock;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Value, json};
use tokio::sync::broadcast;

const EVENT_CHANNEL_CAPACITY: usize = 256;

/// RFC 5424 / MCP log severity levels ordered from most verbose to most severe.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LogLevel {
    Debug = 0,
    Info = 1,
    Notice = 2,
    Warning = 3,
    Error = 4,
    Critical = 5,
    Alert = 6,
    Emergency = 7,
}

impl LogLevel {
    /// Parses an MCP `logging/setLevel` severity string.
    pub fn parse(value: &str) -> Option<Self> {
        match value.to_ascii_lowercase().as_str() {
            "debug" => Some(Self::Debug),
            "info" => Some(Self::Info),
            "notice" => Some(Self::Notice),
            "warning" => Some(Self::Warning),
            "error" => Some(Self::Error),
            "critical" => Some(Self::Critical),
            "alert" => Some(Self::Alert),
            "emergency" => Some(Self::Emergency),
            _ => None,
        }
    }

    /// Returns the canonical lowercase MCP severity name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Debug => "debug",
            Self::Info => "info",
            Self::Notice => "notice",
            Self::Warning => "warning",
            Self::Error => "error",
            Self::Critical => "critical",
            Self::Alert => "alert",
            Self::Emergency => "emergency",
        }
    }
}

/// One server-initiated JSON-RPC notification queued for SSE delivery.
#[derive(Clone, Debug)]
pub(crate) struct SseEvent {
    pub id: u64,
    /// When `Some`, only SSE streams belonging to that session receive the event.
    pub target_session: Option<String>,
    pub payload: Value,
}

/// Coordinates SSE broadcast fan-out, resource subscriptions, log levels, and request cancellation.
pub(crate) struct EventHub {
    tx: broadcast::Sender<SseEvent>,
    next_id: AtomicU64,
    subscriptions: RwLock<HashMap<String, HashSet<String>>>,
    log_levels: RwLock<HashMap<String, LogLevel>>,
    cancelled: RwLock<HashSet<(String, String)>>,
}

impl Default for EventHub {
    fn default() -> Self {
        Self::new()
    }
}

impl EventHub {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(EVENT_CHANNEL_CAPACITY);
        Self {
            tx,
            next_id: AtomicU64::new(1),
            subscriptions: RwLock::new(HashMap::new()),
            log_levels: RwLock::new(HashMap::new()),
            cancelled: RwLock::new(HashSet::new()),
        }
    }

    /// Subscribes a new SSE stream to server-initiated notifications.
    pub fn subscribe_stream(&self) -> broadcast::Receiver<SseEvent> {
        self.tx.subscribe()
    }

    fn emit(&self, target_session: Option<String>, method: &str, params: Option<Value>) {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let payload = match params {
            Some(p) => json!({
                "jsonrpc": "2.0",
                "method": method,
                "params": p,
            }),
            None => json!({
                "jsonrpc": "2.0",
                "method": method,
            }),
        };
        let _ = self.tx.send(SseEvent {
            id,
            target_session,
            payload,
        });
    }

    /// Broadcasts `notifications/tools/list_changed` to all connected SSE clients.
    pub fn notify_tools_list_changed(&self) {
        self.emit(None, "notifications/tools/list_changed", None);
    }

    /// Broadcasts `notifications/resources/list_changed` to all connected SSE clients.
    pub fn notify_resources_list_changed(&self) {
        self.emit(None, "notifications/resources/list_changed", None);
    }

    /// Emits `notifications/resources/updated` to every session subscribed to `uri`.
    pub fn notify_resource_updated(&self, uri: &str) {
        let targets: Vec<String> = {
            let map = self.subscriptions.read().unwrap_or_else(|e| e.into_inner());
            map.iter()
                .filter(|(_, uris)| uris.contains(uri))
                .map(|(sid, _)| sid.clone())
                .collect()
        };
        for sid in targets {
            self.emit(
                Some(sid),
                "notifications/resources/updated",
                Some(json!({ "uri": uri })),
            );
        }
    }

    /// Emits `notifications/resources/updated` for all subscribed URIs belonging to `program_id`,
    /// plus `kirin://workspace`.
    pub fn notify_program_updated(&self, program_id: &str) {
        let prefix = format!("kirin://program/{program_id}/");
        let matches: Vec<(String, String)> = {
            let map = self.subscriptions.read().unwrap_or_else(|e| e.into_inner());
            let mut out = Vec::new();
            for (sid, uris) in map.iter() {
                for uri in uris {
                    if uri == "kirin://workspace" || uri.starts_with(&prefix) {
                        out.push((sid.clone(), uri.clone()));
                    }
                }
            }
            out
        };
        for (sid, uri) in matches {
            self.emit(
                Some(sid),
                "notifications/resources/updated",
                Some(json!({ "uri": uri })),
            );
        }
    }

    /// Emits `notifications/progress` for an in-flight request carrying `_meta.progressToken`.
    pub fn notify_progress(
        &self,
        session_id: Option<&str>,
        token: &Value,
        progress: f64,
        total: Option<f64>,
        message: Option<&str>,
    ) {
        let mut params = serde_json::Map::new();
        params.insert("progressToken".into(), token.clone());
        params.insert("progress".into(), json!(progress));
        if let Some(total) = total {
            params.insert("total".into(), json!(total));
        }
        if let Some(msg) = message {
            params.insert("message".into(), json!(msg));
        }
        self.emit(
            session_id.map(str::to_owned),
            "notifications/progress",
            Some(Value::Object(params)),
        );
    }

    /// Sets the minimum log level for `session_id` (via `logging/setLevel`).
    pub fn set_log_level(&self, session_id: &str, level: LogLevel) {
        self.log_levels
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert(session_id.to_owned(), level);
    }

    /// Emits `notifications/message` to every session whose configured log level permits `level`.
    pub fn emit_log(&self, level: LogLevel, logger: &str, data: Value) {
        let targets: Vec<String> = {
            let map = self.log_levels.read().unwrap_or_else(|e| e.into_inner());
            map.iter()
                .filter(|(_, min)| level >= **min)
                .map(|(sid, _)| sid.clone())
                .collect()
        };
        for sid in targets {
            self.emit(
                Some(sid),
                "notifications/message",
                Some(json!({
                    "level": level.as_str(),
                    "logger": logger,
                    "data": data,
                })),
            );
        }
    }

    /// Subscribes `session_id` to update notifications for `uri`.
    pub fn subscribe_resource(&self, session_id: &str, uri: String) {
        self.subscriptions
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .entry(session_id.to_owned())
            .or_default()
            .insert(uri);
    }

    /// Removes `uri` from `session_id`'s resource subscriptions.
    pub fn unsubscribe_resource(&self, session_id: &str, uri: &str) {
        let mut map = self
            .subscriptions
            .write()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(set) = map.get_mut(session_id) {
            set.remove(uri);
            if set.is_empty() {
                map.remove(session_id);
            }
        }
    }

    /// Records a `notifications/cancelled` request for `(session_id, request_id)`.
    pub fn mark_cancelled(&self, session_id: &str, request_id: &Value) {
        self.cancelled
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .insert((session_id.to_owned(), request_id_key(request_id)));
    }

    /// Returns `true` if `(session_id, request_id)` has been cancelled.
    pub fn is_cancelled(&self, session_id: &str, request_id: &Value) -> bool {
        self.cancelled
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .contains(&(session_id.to_owned(), request_id_key(request_id)))
    }

    /// Clears cancellation state once a request completes.
    pub fn clear_cancelled(&self, session_id: &str, request_id: &Value) {
        self.cancelled
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&(session_id.to_owned(), request_id_key(request_id)));
    }

    /// Cleans up subscriptions, log levels, and cancellation markers for a closed session.
    pub fn remove_session(&self, session_id: &str) {
        self.subscriptions
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .remove(session_id);
        self.log_levels
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .remove(session_id);
        self.cancelled
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|(sid, _)| sid != session_id);
    }
}

fn request_id_key(id: &Value) -> String {
    match id {
        Value::String(s) => format!("s:{s}"),
        Value::Number(n) => format!("n:{n}"),
        other => other.to_string(),
    }
}
