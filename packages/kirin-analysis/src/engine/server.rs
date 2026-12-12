//! Resident engine servers.
//!
//! Resident `kirin-engine serve` processes keep programs loaded between requests.
//!
//! `kirin-engine serve` loads one program and answers requests about it. Loading takes most of the
//! time of a single decompile or decode. A server therefore loads the program once, and every later
//! request costs only its own work. A decompile server loads with the project types installed as
//! exact layouts. A decode server loads the program for lifting code only.
//!
//! On Unix, the server runs each request in a forked copy of the loaded program. As a result:
//!
//! - The answer is the same as after a fresh load.
//! - A crash or allocation failure ends only that request.
//! - Cancelling a request kills only its copy.
//!
//! On other platforms, the server answers one request at a time, and cancelling a request stops the
//! server. A reference server answers one request at a time on every platform, because its walk
//! runs on a thread that a fork would not copy.
//!
//! Servers are pooled by `Key`, which contains everything that the load depends on: the engine, the
//! input, and the purpose. A type edit therefore starts a new server. The least recently used
//! server of the same purpose is evicted once the pool is full. Requests take an engine slot like
//! any other engine run (`gate::acquire`). The foreground and background limits therefore still
//! apply. The server process runs under the same memory cap.

use super::{gate, memory, process};
use crate::{Cancellation, Error, Result};
use kirin_engine_protocol::{
    Answer, Decompile, Decompiled, Envelope, Failure, Input, Open, Opened, Purpose, Request, frame,
};
use std::{
    collections::{HashMap, VecDeque},
    io::{BufReader, Read},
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

/// Number of servers kept loaded for each purpose.
///
/// Each server loads a whole program, so only a few are kept.
const POOL: usize = 2;

/// Idle time after which a server is stopped.
const IDLE: Duration = Duration::from_secs(600);

/// Time a server may take to load its program.
///
/// The timeout of the request that starts a load does not bound it. A background lift has a
/// timeout of two seconds. A server killed mid-load would only load again.
const LOAD: Duration = Duration::from_secs(300);

/// Bytes of server diagnostics kept for reporting how a server failed.
const STDERR_TAIL: usize = 64 * 1024;

/// Cache key identifying a loaded program configuration on a server.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub(crate) struct Key {
    /// Content identity of the served program. `stop_images` compares it when a program closes.
    pub image: String,
    pub executable: PathBuf,
    pub input: Input,
    pub purpose: Purpose,
}

impl Key {
    // Returns the pool of the server. Servers of the same purpose share a pool and evict each
    // other.
    fn pool(&self) -> std::mem::Discriminant<Purpose> {
        std::mem::discriminant(&self.purpose)
    }

    // Returns `true` if the server runs each request in a forked child that `Cancel` stops.
    fn forks(&self) -> bool {
        cfg!(unix) && !matches!(self.purpose, Purpose::References { .. })
    }
}

type Waiting = Arc<Mutex<HashMap<u64, mpsc::Sender<Answer>>>>;

/// Engine server process with its waiting requests.
struct Server {
    key: Key,
    child: Mutex<Child>,
    stdin: Mutex<ChildStdin>,

    /// Senders of the requests that wait for an answer keyed by request ID.
    waiting: Waiting,
    next: AtomicU64,

    /// If true, the server has stopped answering. The pool does not hand it out again.
    dead: Arc<AtomicBool>,
    stderr: Arc<Mutex<Vec<u8>>>,

    /// Types that the engine refused at load as `(name, reason)` pairs.
    refused: Vec<(String, String)>,

    /// Time of the last request. The server with the oldest time is evicted first.
    used: Mutex<Instant>,

    /// Memory cap of the server process, or `None` if it is uncapped.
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

/// Stops the servers for the programs in `images` and drops their cached replies.
///
/// This runs when a project closes, for example.
pub fn stop_images(images: &[String]) {
    SERVERS
        .lock()
        .unwrap()
        .retain(|server| !images.contains(&server.key.image));
    REPLIES
        .lock()
        .unwrap()
        .retain(|(key, ..)| !images.contains(&key.image));
}

/// Stops the server for `key` so that the next request for it starts a new server.
pub(crate) fn stop(key: &Key) {
    SERVERS.lock().unwrap().retain(|server| server.key != *key);
}

/// Decompile answer with any types that the server refused at load, as `(name, reason)` pairs.
pub(crate) type Reply = (Decompiled, Vec<(String, String)>);

/// Recent decompile replies. The newest reply is last.
///
/// A reply depends only on the server key and the request, because each request runs in a fresh
/// copy of the loaded program. Repeated requests are served from this cache. An edit that changes only
/// Kirin's rendering (e.g. renaming a local) needs no engine request. A type edit changes
/// the server key, so its requests go to the engine again.
static REPLIES: Mutex<VecDeque<(Key, Decompile, Reply)>> = Mutex::new(VecDeque::new());

/// Number of replies kept in `REPLIES`.
///
/// That is enough for the results of a few functions, each with and without the user annotations.
const REPLIES_KEPT: usize = 32;

/// Decompiles a function on the server for `key`, starting one if needed.
///
/// A reply kept in `REPLIES` is returned without an engine request.
pub(crate) fn decompile(
    key: &Key,
    request: Decompile,
    cancel: &Cancellation,
    timeout: Duration,
) -> Result<Reply> {
    let kept = |replies: &VecDeque<(Key, Decompile, Reply)>| {
        replies
            .iter()
            .position(|(k, r, _)| *r == request && k == key)
    };
    {
        let mut replies = REPLIES.lock().unwrap();
        if let Some(index) = kept(&replies) {
            let entry = replies.remove(index).expect("a kept reply");
            let reply = entry.2.clone();
            replies.push_back(entry);
            return Ok(reply);
        }
    }
    let (answer, refused) = ask(
        key,
        Request::Decompile(request.clone()),
        cancel,
        timeout,
        false,
    )?;
    let Answer::Decompiled(decompiled) = answer else {
        return Err(super::unexpected());
    };
    let reply = (*decompiled, refused);

    // An engine error may be transient (e.g. a memory or time limit), so it is not cached.
    if reply.0.function.is_ok() {
        let mut replies = REPLIES.lock().unwrap();
        if kept(&replies).is_none() {
            replies.push_back((key.clone(), request, reply.clone()));
            while replies.len() > REPLIES_KEPT {
                replies.pop_front();
            }
        }
    }
    Ok(reply)
}

/// Sends `request` to the server for `key`, starting a server if needed.
///
/// Returns the answer with any types that the server refused at load. If `background` is true, the
/// request waits for a background engine slot.
///
/// # Errors
///
/// Returns the failure reported in the answer. Also returns the errors of a server that could not
/// start or stopped twice in a row.
pub(crate) fn ask(
    key: &Key,
    request: Request,
    cancel: &Cancellation,
    timeout: Duration,
    background: bool,
) -> Result<(Answer, Vec<(String, String)>)> {
    // A server that died or was stopped since the last request is replaced once. A reference walk
    // is never replaced, because a new server would walk from the start again and repeat the
    // references that the earlier walk already reported.
    let attempts = if matches!(key.purpose, Purpose::References { .. }) {
        1
    } else {
        2
    };
    for attempt in 0..attempts {
        let server = server(key, cancel, background)?;

        match server.ask(&request, cancel, timeout, background) {
            Err(Error::Engine(_) | Error::TimedOut)
                if attempt + 1 < attempts && server.dead.load(Ordering::Relaxed) =>
            {
                log::warn!(target: "kirin::engine", "Engine server stopped; starting another");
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

/// Returns the pooled server for `key`, or starts one if the pool has none.
fn server(key: &Key, cancel: &Cancellation, background: bool) -> Result<Arc<Server>> {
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

    // Loading runs outside the pool lock. Two requests for the same key may both load. The
    // later server is kept.
    let server = Arc::new(start(key, cancel, background)?);
    let mut servers = SERVERS.lock().unwrap();
    servers.retain(|other| other.key != *key);
    servers.push(server.clone());

    // The least recently used server of the same purpose is evicted first.
    let pool = key.pool();
    while servers.iter().filter(|s| s.key.pool() == pool).count() > POOL {
        let oldest = servers
            .iter()
            .enumerate()
            .filter(|(_, server)| server.key.pool() == pool)
            .min_by_key(|(_, server)| *server.used.lock().unwrap())
            .map(|(index, _)| index)
            .expect("the pool holds a server of this purpose");
        servers.remove(oldest);
    }

    Ok(server)
}

/// Starts a server process for `key` and waits until it has loaded its program.
fn start(key: &Key, cancel: &Cancellation, background: bool) -> Result<Server> {
    let _permit = gate::acquire(cancel, background)?;
    let limit = memory::memory_limit();
    let mut command = process::engine_command(&key.executable, limit);
    command
        .arg("serve")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|e| Error::Engine(format!("Cannot start {}: {e}", key.executable.display())))?;
    let stdin = child.stdin.take().expect("piped stdin");
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    let tail = Arc::new(Mutex::new(Vec::new()));
    {
        let tail = tail.clone();
        thread::spawn(move || keep_tail(stderr, &tail));
    }
    let waiting: Waiting = Default::default();
    let dead = Arc::new(AtomicBool::new(false));
    let (opened_send, opened) = mpsc::channel();
    {
        let waiting = waiting.clone();
        let dead = dead.clone();
        thread::spawn(move || {
            let mut stdout = BufReader::new(stdout);
            let greeting = super::greeted(&mut stdout).and_then(|()| {
                frame::read::<std::result::Result<Opened, Failure>>(&mut stdout)
                    .map_err(|e| Error::Protocol(format!("Unreadable engine answer: {e}")))
            });
            let serving = matches!(greeting, Ok(Some(Ok(_))));
            let _ = opened_send.send(greeting);
            while serving
                && let Ok(Some(Envelope { id, body, .. })) =
                    frame::read::<Envelope<Answer>>(&mut stdout)
            {
                if let Some(waiter) = waiting.lock().unwrap().remove(&id) {
                    let _ = waiter.send(body);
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
    let open = Open {
        input: key.input.clone(),
        purpose: key.purpose.clone(),
        memory: limit,
    };
    if frame::write(&mut *server.stdin.lock().unwrap(), &open).is_err() {
        return Err(server.failure("the engine server stopped"));
    }
    match server.wait(&opened, cancel, LOAD, || server.stop())? {
        Ok(Some(Ok(opened))) => {
            server.refused = opened.refused;

            // Each request of a forking server runs in a copy of the loaded server. The size of
            // the loaded server is therefore the memory that a background engine counts.
            if background && key.forks() {
                let pid = server.child.lock().unwrap().id();
                if let Some(resident) = memory::MemoryWatch::new(pid).sample() {
                    memory::record_peak(resident);
                }
            }
        }
        Ok(Some(Err(failure))) => return Err(super::failure(failure, limit)),
        Ok(None) => return Err(server.failure("the engine server stopped")),
        Err(error) => return Err(error),
    }
    Ok(server)
}

// Keeps the last `STDERR_TAIL` bytes of `stderr` in `tail` until the stream ends.
fn keep_tail(mut stderr: impl Read, tail: &Mutex<Vec<u8>>) {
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
}

impl Server {
    // Sends one request and waits for its answer under an engine slot. Cancellation, the timeout,
    // and the memory cap all apply.
    fn ask(
        &self,
        request: &Request,
        cancel: &Cancellation,
        timeout: Duration,
        background: bool,
    ) -> Result<Answer> {
        let _permit = gate::acquire(cancel, background)?;
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (send, answers) = mpsc::channel();
        self.waiting.lock().unwrap().insert(id, send);
        let envelope = Envelope {
            id,
            body: request,
            background,
        };
        if frame::write(&mut *self.stdin.lock().unwrap(), &envelope).is_err() {
            self.waiting.lock().unwrap().remove(&id);
            self.dead.store(true, Ordering::Relaxed);
            return Err(self.failure("the engine server stopped"));
        }
        let stop = || {
            self.waiting.lock().unwrap().remove(&id);
            if self.key.forks() {
                let cancel = Envelope {
                    id,
                    body: Request::Cancel,
                    background: false,
                };
                let _ = frame::write(&mut *self.stdin.lock().unwrap(), &cancel);
            } else {
                // A server without fork runs the request itself, and only stopping the
                // server stops the request.
                self.stop();
            }
        };
        match self.wait(&answers, cancel, timeout, stop) {
            Ok(Answer::Failed(failure)) => Err(super::failure(failure, self.limit)),
            Ok(answer) => Ok(answer),
            Err(Error::Engine(_) | Error::TimedOut) if self.dead.load(Ordering::Relaxed) => {
                Err(self.failure("the engine server stopped"))
            }
            Err(error) => Err(error),
        }
    }

    // Waits for the server to send on `answers`. While waiting, checks for cancellation, the
    // timeout, and the resident memory of the server. `stop` runs when the wait is cancelled or
    // times out.
    fn wait<T>(
        &self,
        answers: &mpsc::Receiver<T>,
        cancel: &Cancellation,
        timeout: Duration,
        stop: impl FnOnce(),
    ) -> Result<T> {
        let started = Instant::now();
        let pid = self.child.lock().unwrap().id();
        let mut watch = self.limit.map(|_| memory::MemoryWatch::new(pid));
        loop {
            match answers.recv_timeout(Duration::from_millis(10)) {
                Ok(answer) => return Ok(answer),
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(Error::Engine("the engine server stopped".into()));
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            if let (Some(watch), Some(limit)) = (watch.as_mut(), self.limit)
                && watch.resident().is_some_and(|resident| resident > limit)
            {
                self.stop();
                return Err(Error::Memory { limit: Some(limit) });
            }
            if cancel.is_cancelled() || started.elapsed() > timeout {
                stop();
                return Err(if cancel.is_cancelled() {
                    Error::Cancelled
                } else {
                    Error::TimedOut
                });
            }
        }
    }

    // Stops the server process and takes it out of the pool.
    fn stop(&self) {
        self.dead.store(true, Ordering::Relaxed);
        process::terminate(&mut self.child.lock().unwrap());
        SERVERS
            .lock()
            .unwrap()
            .retain(|other| !std::ptr::eq(Arc::as_ptr(other), self));
    }

    fn failure(&self, what: &str) -> Error {
        let tail = self.stderr.lock().unwrap();
        let text = String::from_utf8_lossy(&tail);
        let last = text.trim().lines().last().unwrap_or_default();
        log::warn!(target: "kirin::engine", "Engine server: {what} ({last})");
        if let Some(limit) = self.limit
            && memory::exhausted_memory(&tail)
        {
            return Error::Memory { limit: Some(limit) };
        }

        if last.is_empty() {
            Error::Engine(what.into())
        } else {
            Error::Engine(format!("{what}: {last}"))
        }
    }
}
