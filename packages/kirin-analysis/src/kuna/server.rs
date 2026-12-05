//! Manages resident engines that keep a program loaded between requests.
//!
//! `kuna serve` loads one program and answers decompile and identify requests over a line
//! protocol on its standard streams. A decompile through the CLI spends nearly all its time
//! loading the program, which takes most of a second for a few megabytes of code. A server
//! loads the program once, with the project types installed as exact layouts, so every
//! later request costs only the function.
//!
//! The server runs each request in a forked copy of the loaded program. As a result:
//!
//! - Answers match what a fresh `kuna decompile` gives.
//! - A crash or allocation failure ends only that request.
//! - Cancelling a request kills only its copy.
//!
//! Servers are pooled by everything their load depends on (`Key`): engine, input, load
//! flags and types. A type edit therefore starts a new server and evicts the old one.
//! Requests take an engine slot like any other engine run (`gate::acquire`), so the
//! foreground and background limits still hold, and server resident memory is held to the
//! same cap.

use super::{gate, memory, process};
use crate::{Cancellation, Error, Result};
use kirin_core::types::EngineTypes;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    ffi::OsString,
    io::{BufRead, BufReader, Read, Write},
    path::PathBuf,
    process::{Child, ChildStdin, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

/// Prefix that marks answer lines in server output.
const MARK: &str = "kirin-serve ";

/// Number of decompile servers kept loaded at once, since each holds a whole program.
const POOL: usize = 2;

/// Idle time after which a server is stopped.
const IDLE: Duration = Duration::from_secs(600);

/// Bytes of server diagnostics kept for reporting how a server failed.
const STDERR_TAIL: usize = 64 * 1024;

/// Cache key identifying a loaded program configuration on a server.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub(crate) struct Key {
    /// Identity of the served program, so closing the program can stop its server.
    pub image: String,
    pub executable: PathBuf,

    /// Input path and load flags passed after `serve`.
    pub args: Vec<OsString>,
    pub types: EngineTypes,
}

impl Key {
    // Returns `true` if this key belongs to a decode server (`decode`).
    fn decodes(&self) -> bool {
        self.args.first().is_some_and(|arg| arg == DECODE)
    }
}

/// Parsed answer line, with the bytes that follow it.
///
/// The header states the length of those bytes, which hold the output a decode server
/// captured from a run.
type Answer = std::result::Result<(Value, Vec<u8>), String>;

struct Server {
    key: Key,
    child: Mutex<Child>,
    stdin: Mutex<ChildStdin>,
    waiting: Arc<Mutex<HashMap<u64, mpsc::Sender<Answer>>>>,
    next: AtomicU64,
    dead: Arc<AtomicBool>,
    stderr: Arc<Mutex<Vec<u8>>>,

    /// Types the engine refused at load, as `(name, reason)` pairs.
    refused: Vec<(String, String)>,
    used: Mutex<Instant>,
    limit: Option<u64>,
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Ok(mut child) = self.child.lock() {
            process::terminate(&mut child);
            let _ = child.wait();
        }
    }
}

static SERVERS: Mutex<Vec<Arc<Server>>> = Mutex::new(Vec::new());

/// Stops the servers for the programs in `images`, for example when their project closes.
pub fn stop_images(images: &[String]) {
    // Decode servers serve every program (`decode`), so they stop as well and start again
    // when next needed.
    SERVERS
        .lock()
        .unwrap()
        .retain(|server| !server.key.decodes() && !images.contains(&server.key.image));
    REPLIES
        .lock()
        .unwrap()
        .retain(|(key, ..)| !images.contains(&key.image));
}

/// Answer to one decompile request.
#[derive(Clone)]
pub(crate) struct Reply {
    /// Document the engine returned for the request.
    pub document: Value,

    /// Types the engine refused when it loaded the program, as `(name, reason)` pairs.
    pub refused: Vec<(String, String)>,

    /// Outcome of each split in the request, `true` if it separated its value.
    pub splits: Vec<bool>,

    /// Outcome of each forced union field in the request, `true` if it held.
    pub facets: Vec<bool>,
}

/// Recent replies, newest last.
///
/// A reply depends only on the server key and the request, because each request runs in a
/// fresh copy of the loaded program. Repeated requests are answered from here. An edit that
/// changes only Kirin rendering, such as renaming a local, re-reads results it already had.
/// A retype asks the engine only for the result it changes.
static REPLIES: Mutex<VecDeque<(Key, String, Reply)>> = Mutex::new(VecDeque::new());

/// Number of replies kept in `REPLIES`.
///
/// This covers results for a few functions, each with and without the user annotations.
const REPLIES_KEPT: usize = 32;

/// Sends a decompile `request` to the server for `key`, starting one if needed.
pub(crate) fn decompile(
    key: &Key,
    request: Value,
    cancel: &Cancellation,
    timeout: Duration,
) -> Result<Reply> {
    let text = request.to_string();
    let kept = |replies: &VecDeque<(Key, String, Reply)>| {
        replies.iter().position(|(k, r, _)| *r == text && k == key)
    };
    {
        let mut replies = REPLIES.lock().unwrap();
        if let Some(index) = kept(&replies) {
            let entry = replies.remove(index).unwrap();
            let reply = entry.2.clone();
            replies.push_back(entry);
            return Ok(reply);
        }
    }
    let (answer, refused) = ask(key, request, cancel, timeout, false)?;
    let document = answer
        .get("document")
        .cloned()
        .ok_or_else(|| Error::Protocol("Kuna server answered without a document".into()))?;
    let outcomes = |key: &str| -> Vec<bool> {
        answer
            .get(key)
            .and_then(Value::as_array)
            .map(|all| all.iter().map(|s| s.as_bool() == Some(true)).collect())
            .unwrap_or_default()
    };
    let reply = Reply {
        document,
        refused,
        splits: outcomes("splits"),
        facets: outcomes("facets"),
    };

    // An engine error may be transient, such as memory or time, so it is not cached.
    if reply.document.get("error").is_none_or(Value::is_null) {
        let mut replies = REPLIES.lock().unwrap();
        if kept(&replies).is_none() {
            replies.push_back((key.clone(), text, reply.clone()));

            while replies.len() > REPLIES_KEPT {
                replies.pop_front();
            }
        }
    }
    Ok(reply)
}

/// Sends `request` to the server for `key`, starting a server if needed.
///
/// Returns the answer and the types the server refused at load. If `background` is true,
/// the request waits for a background engine slot.
pub(crate) fn ask(
    key: &Key,
    request: Value,
    cancel: &Cancellation,
    timeout: Duration,
    background: bool,
) -> Result<(Value, Vec<(String, String)>)> {
    // A server that died or was stopped since the last request is replaced once.
    for attempt in 0..2 {
        let server = server(key, cancel, timeout, background)?;

        match server.ask(request.clone(), cancel, timeout, background) {
            Err(Error::Engine(_)) if attempt == 0 && server.dead.load(Ordering::Relaxed) => {
                log::warn!(target: "kirin::engine", "Decompile server stopped; starting another");
                retire(&server);
            }
            Err(error) => return Err(error),
            Ok(answer) => return Ok((answer, server.refused.clone())),
        }
    }

    unreachable!()
}

fn retire(server: &Arc<Server>) {
    SERVERS
        .lock()
        .unwrap()
        .retain(|other| !Arc::ptr_eq(other, server));
}

fn server(
    key: &Key,
    cancel: &Cancellation,
    timeout: Duration,
    background: bool,
) -> Result<Arc<Server>> {
    {
        let mut servers = SERVERS.lock().unwrap();
        servers.retain(|server| {
            !server.dead.load(Ordering::Relaxed) && server.used.lock().unwrap().elapsed() < IDLE
        });
        if let Some(server) = servers.iter().find(|server| &server.key == key) {
            *server.used.lock().unwrap() = Instant::now();
            return Ok(server.clone());
        }
    }

    // Loading runs outside the pool lock. Two requests for the same key may both load, and
    // the later server is kept.
    let server = Arc::new(start(key, cancel, timeout, background)?);
    let mut servers = SERVERS.lock().unwrap();
    servers.retain(|other| other.key != *key);
    servers.push(server.clone());

    // The least recently used server of the same kind is evicted first. Decode servers are
    // pooled separately, one per engine.
    let kind = key.decodes();
    let pool = if kind { 1 } else { POOL };

    while servers.iter().filter(|s| s.key.decodes() == kind).count() > pool {
        let oldest = servers
            .iter()
            .enumerate()
            .filter(|(_, server)| server.key.decodes() == kind)
            .min_by_key(|(_, server)| *server.used.lock().unwrap())
            .map(|(index, _)| index)
            .unwrap();
        servers.remove(oldest);
    }

    Ok(server)
}

fn start(key: &Key, cancel: &Cancellation, timeout: Duration, background: bool) -> Result<Server> {
    let limit = memory::memory_limit();
    let mut command = process::engine_command(&key.executable, limit);
    command
        .arg("serve")
        .args(&key.args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|e| Error::Engine(format!("Cannot start {}: {e}", key.executable.display())))?;
    let stdin = child.stdin.take().expect("piped stdin");
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    let waiting: Arc<Mutex<HashMap<u64, mpsc::Sender<Answer>>>> = Default::default();
    let dead = Arc::new(AtomicBool::new(false));
    let tail = Arc::new(Mutex::new(Vec::new()));
    {
        let tail = tail.clone();
        thread::spawn(move || {
            let mut stderr = stderr;
            let mut chunk = [0u8; 8192];

            while let Ok(n) = stderr.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                let mut tail = tail.lock().unwrap();
                tail.extend_from_slice(&chunk[..n]);
                if tail.len() > STDERR_TAIL {
                    let excess = tail.len() - STDERR_TAIL;
                    tail.drain(..excess);
                }
            }
        });
    }
    {
        let waiting = waiting.clone();
        let dead = dead.clone();
        thread::spawn(move || {
            let mut stdout = BufReader::new(stdout);
            let mut line = Vec::new();

            loop {
                line.clear();
                if !matches!(stdout.read_until(b'\n', &mut line), Ok(n) if n > 0) {
                    break;
                }
                let Some(answer) = line.strip_prefix(MARK.as_bytes()) else {
                    continue;
                };
                let header = serde_json::from_slice::<Value>(answer).map_err(|e| e.to_string());

                // A run's output and diagnostics follow its answer line, then a newline.
                let length = header.as_ref().ok().map_or(0, |header| {
                    let field = |key| header.get(key).and_then(Value::as_u64).unwrap_or(0);
                    field("stdout") + field("stderr")
                });
                let mut payload = vec![0; length as usize];
                if length > 0 {
                    let mut newline = [0u8];
                    if stdout.read_exact(&mut payload).is_err()
                        || stdout.read_exact(&mut newline).is_err()
                    {
                        break;
                    }
                }
                let answer: Answer = header.map(|header| (header, payload));
                let id = answer
                    .as_ref()
                    .ok()
                    .and_then(|(a, _)| a.get("id"))
                    .and_then(Value::as_u64);

                if let Some(id) = id
                    && let Some(waiter) = waiting.lock().unwrap().remove(&id)
                {
                    let _ = waiter.send(answer);
                }
            }
            dead.store(true, Ordering::Relaxed);

            // Dropping the senders wakes every waiting request at once.
            waiting.lock().unwrap().clear();
        });
    }
    let mut server = Server {
        key: key.clone(),
        child: Mutex::new(child),
        stdin: Mutex::new(stdin),
        waiting,
        next: AtomicU64::new(1),
        dead,
        stderr: tail,
        refused: Vec::new(),
        used: Mutex::new(Instant::now()),
        limit,
    };

    if key.decodes() {
        // A decode server loads each program the first time a run asks for it.
        return Ok(server);
    }
    let answer = server.ask(
        json!({ "op": "load", "types": key.types, "memory": limit }),
        cancel,
        timeout,
        background,
    )?;

    if let Some(refused) = answer.get("types").and_then(Value::as_array) {
        server.refused = refused
            .iter()
            .map(|row| {
                let text = |key: &str| {
                    row.get(key)
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned()
                };
                (text("name"), text("error"))
            })
            .collect();
    }

    Ok(server)
}

impl Server {
    // Sends one request and waits for its answer under an engine slot. Cancellation, the
    // timeout and the memory cap all apply.
    fn ask(
        &self,
        request: Value,
        cancel: &Cancellation,
        timeout: Duration,
        background: bool,
    ) -> Result<Value> {
        self.ask_with_payload(request, cancel, timeout, background)
            .map(|(answer, _)| answer)
    }

    // Behaves like `Server::ask` and also returns the bytes that follow the answer.
    fn ask_with_payload(
        &self,
        mut request: Value,
        cancel: &Cancellation,
        timeout: Duration,
        background: bool,
    ) -> Result<(Value, Vec<u8>)> {
        let _permit = gate::acquire(cancel, background)?;
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        request["id"] = json!(id);
        let (send, answers) = mpsc::channel();
        self.waiting.lock().unwrap().insert(id, send);
        let diagnostics = self.stderr.lock().unwrap().len();
        let mut line = serde_json::to_vec(&request)?;
        line.push(b'\n');
        let written = {
            let mut stdin = self.stdin.lock().unwrap();
            stdin.write_all(&line).and_then(|()| stdin.flush())
        };

        if written.is_err() {
            self.waiting.lock().unwrap().remove(&id);
            self.dead.store(true, Ordering::Relaxed);
            return Err(self.failure("the Kuna server stopped"));
        }
        let started = Instant::now();
        let pid = self.child.lock().unwrap().id();
        let mut watch = self.limit.map(|_| memory::MemoryWatch::new(pid));

        loop {
            match answers.recv_timeout(Duration::from_millis(10)) {
                Ok(Ok((answer, payload))) => {
                    if answer.get("ok").and_then(Value::as_bool) == Some(true) {
                        return Ok((answer, payload));
                    }
                    let error = answer
                        .get("error")
                        .and_then(Value::as_str)
                        .unwrap_or("the engine failed")
                        .to_owned();

                    // If the copy for this request ran out of memory, the Rust allocation
                    // message reaches the server diagnostics before the copy aborts.
                    if let Some(limit) = self.limit {
                        let tail = self.stderr.lock().unwrap();
                        if tail.len() > diagnostics
                            && memory::exhausted_memory(&tail[diagnostics..])
                        {
                            return Err(Error::Memory { limit });
                        }
                    }
                    return Err(Error::Engine(error));
                }
                Ok(Err(error)) => {
                    return Err(Error::Protocol(format!("Kuna server answer: {error}")));
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(self.failure("the Kuna server stopped"));
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            let over = |resident: u64| self.limit.is_some_and(|limit| resident > limit);

            if let Some(watch) = watch.as_mut()
                && watch.resident().is_some_and(over)
            {
                let limit = self.limit.unwrap();
                self.dead.store(true, Ordering::Relaxed);
                process::terminate(&mut self.child.lock().unwrap());
                retire_self(self);
                return Err(Error::Memory { limit });
            }

            if cancel.is_cancelled() || started.elapsed() > timeout {
                self.waiting.lock().unwrap().remove(&id);
                let cancel_line = format!("{}\n", json!({ "op": "cancel", "id": id }));
                let _ = self.stdin.lock().unwrap().write_all(cancel_line.as_bytes());
                let _ = self.stdin.lock().unwrap().flush();
                return Err(if cancel.is_cancelled() {
                    Error::Cancelled
                } else {
                    Error::Engine(crate::kuna::process::TIMED_OUT.into())
                });
            }
        }
    }

    fn failure(&self, what: &str) -> Error {
        let tail = self.stderr.lock().unwrap();
        let text = String::from_utf8_lossy(&tail);
        let last = text.trim().lines().last().unwrap_or_default();
        log::warn!(target: "kirin::engine", "Decompile server: {what} ({last})");
        if let Some(limit) = self.limit
            && memory::exhausted_memory(&tail)
        {
            return Error::Memory { limit };
        }

        if last.is_empty() {
            Error::Engine(what.into())
        } else {
            Error::Engine(format!("{what}: {last}"))
        }
    }
}

fn retire_self(server: &Server) {
    SERVERS
        .lock()
        .unwrap()
        .retain(|other| !std::ptr::eq(Arc::as_ptr(other), server));
}

/// Argument after `serve` that starts a decode server.
const DECODE: &str = "--decode";

/// Returns `true` if `raw-pcode` and `disassemble` runs go to a decode server.
///
/// The decode server is used only on Unix, where it forks a copy of its loaded program for
/// each run. `KIRIN_DECODE_SERVER=0` turns it off, which helps when comparing against
/// separate runs. It also stays off for the session after a server could not answer.
pub(crate) fn decodes() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    !DECODE_FAILED.load(Ordering::Relaxed)
        && *ON.get_or_init(|| {
            cfg!(unix) && std::env::var_os("KIRIN_DECODE_SERVER").is_none_or(|value| value != "0")
        })
}

/// If true, decoding runs as separate processes for the rest of the session.
///
/// This is set when a decode server could not answer a request at all, for example an
/// engine without `serve --decode` that exits at once. It avoids starting a server for
/// every run.
static DECODE_FAILED: AtomicBool = AtomicBool::new(false);

/// Stops sending runs to decode servers for this session.
fn give_up_decoding(why: &str) {
    if !DECODE_FAILED.swap(true, Ordering::Relaxed) {
        log::warn!(target: "kirin::engine", "Decoding runs separately from now on: {why}");
    }
}

/// Runs a `raw-pcode` or `disassemble` command (`args`) on a resident decode server.
///
/// The server keeps the program loaded between runs, so the output matches a separate run
/// without its process start and load. `args` starts with the command.
///
/// # Returns
///
/// Returns `None` if the server itself could not answer because it did not start, stopped,
/// crashed or ran out of memory. The caller then runs the command as a one-off process.
/// Timeouts, cancellation and the output limit are returned as errors, the same way a
/// separate run reports them.
pub(crate) fn decode(
    executable: &std::path::Path,
    args: &[&std::ffi::OsStr],
    cancel: &Cancellation,
    timeout: Duration,
    background: bool,
    output_limit: u64,
) -> Option<Result<std::process::Output>> {
    let argv: Option<Vec<&str>> = args.iter().map(|arg| arg.to_str()).collect();
    let argv = argv?;
    let key = Key {
        image: String::new(),
        executable: executable.to_owned(),
        args: vec![DECODE.into()],
        types: EngineTypes::default(),
    };
    let request = json!({ "op": "run", "argv": argv, "memory": memory::memory_limit() });
    let mut answer = None;

    for attempt in 0..2 {
        let server = match server(&key, cancel, timeout, background) {
            Ok(server) => server,
            Err(Error::Cancelled) => return Some(Err(Error::Cancelled)),
            Err(error) => {
                give_up_decoding(&format!("the decode server did not start ({error})"));
                return None;
            }
        };

        match server.ask_with_payload(request.clone(), cancel, timeout, background) {
            Err(Error::Engine(error)) if server.dead.load(Ordering::Relaxed) => {
                retire(&server);

                // A server that stops twice in a row is not going to serve.
                if attempt == 1 {
                    give_up_decoding(&format!("the decode server stopped ({error})"));
                    return None;
                }
            }
            result => {
                answer = Some(result);
                break;
            }
        }
    }
    let (header, mut payload) = match answer? {
        Ok(answer) => answer,
        Err(Error::Cancelled) => return Some(Err(Error::Cancelled)),
        Err(Error::Engine(message)) if message == process::TIMED_OUT => {
            return Some(Err(Error::Engine(message)));
        }

        // The engine does not know the `run` request.
        Err(Error::Engine(message)) if message.starts_with("unreadable request") => {
            give_up_decoding(&message);
            return None;
        }

        // A request that crashed or ran out of memory runs as a separate process, where the
        // watchdog applies and a background run can retry alone under the whole cap.
        Err(_) => return None,
    };
    let field = |key: &str| header.get(key).and_then(Value::as_u64);
    let (Some(status), Some(length)) = (field("status"), field("stdout")) else {
        give_up_decoding("the engine answers runs without their output");
        return None;
    };

    if background && let Some(peak) = field("peak").filter(|&peak| peak > 0) {
        memory::record_peak(peak);
    }

    if length > output_limit {
        return Some(Err(Error::Engine(process::OUTPUT_OVERFLOW.into())));
    }
    let stderr = payload.split_off((length as usize).min(payload.len()));
    #[cfg(unix)]
    let status = std::os::unix::process::ExitStatusExt::from_raw((status as i32 & 0xff) << 8);
    #[cfg(not(unix))]
    let status = std::os::windows::process::ExitStatusExt::from_raw(status as u32);
    Some(Ok(std::process::Output {
        status,
        stdout: payload,
        stderr,
    }))
}
