//! Forked request execution.
//!
//! On Unix, the server runs every request in a forked child. The child writes its answer frame to a
//! pipe.
//!
//! The server stays single-threaded. A forked child has only the thread that forked it, so a lock
//! that another thread held at the fork would never be released in the child.

use super::{Loaded, answer, envelope};
use kirin_engine_protocol::{Answer, Envelope, Failure, Request, frame};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::process::ExitCode;

struct Child {
    id: u64,
    pipe: File,
    answer: Vec<u8>,
    cancelled: bool,
}

/// Serves requests until stdin closes, then stops every running request.
pub fn serve(
    mut loaded: Loaded,
    memory: Option<u64>,
    mut frames: File,
    mut stdin: File,
) -> ExitCode {
    let mut input = Vec::new();
    let mut children: BTreeMap<libc::pid_t, Child> = BTreeMap::new();
    loop {
        while let Some((request, used)) = take_frame::<Envelope<Request>>(&input) {
            input.drain(..used);
            let Envelope {
                id,
                body,
                background,
            } = match request {
                Ok(envelope) => envelope,
                Err(error) => {
                    eprintln!("error: unreadable request: {error}");
                    return ExitCode::FAILURE;
                }
            };
            match body {
                Request::Cancel => {
                    for (pid, child) in children.iter_mut().filter(|(_, child)| child.id == id) {
                        child.cancelled = true;
                        // SAFETY: `pid` is a child of this process that has not been reaped.
                        unsafe { libc::kill(*pid, libc::SIGKILL) };
                    }
                }
                request => match spawn(id, memory, background, || answer(&mut loaded, request)) {
                    Ok((pid, child)) => {
                        children.insert(pid, child);
                    }
                    Err(error) => send(
                        &mut frames,
                        &envelope(id, Answer::Failed(Failure::Engine(error))),
                    ),
                },
            }
        }

        let mut polled = vec![libc::pollfd {
            fd: stdin.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        }];
        polled.extend(children.values().map(|child| libc::pollfd {
            fd: child.pipe.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        }));
        // SAFETY: `polled` is a valid array of `polled.len()` descriptors.
        let ready = unsafe { libc::poll(polled.as_mut_ptr(), polled.len() as libc::nfds_t, -1) };
        if ready < 0 {
            if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return ExitCode::FAILURE;
        }

        if polled[0].revents != 0 {
            let mut chunk = [0; 65536];
            match stdin.read(&mut chunk) {
                // Kirin closed stdin, so the server stops its running requests and exits.
                Ok(0) | Err(_) => {
                    for pid in children.keys() {
                        // SAFETY: `pid` is a child of this process that has not been reaped.
                        unsafe { libc::kill(*pid, libc::SIGKILL) };
                    }
                    return ExitCode::SUCCESS;
                }
                Ok(n) => input.extend_from_slice(&chunk[..n]),
            }
        }

        let finished: Vec<libc::pid_t> = children
            .iter_mut()
            .zip(&polled[1..])
            .filter(|(_, polled)| polled.revents != 0)
            .filter_map(|((pid, child), _)| {
                let mut chunk = [0; 65536];
                match child.pipe.read(&mut chunk) {
                    Ok(0) | Err(_) => Some(*pid),
                    Ok(n) => {
                        child.answer.extend_from_slice(&chunk[..n]);
                        None
                    }
                }
            })
            .collect();
        for pid in finished {
            let child = children.remove(&pid).expect("a finished child is running");
            let answer = settle(pid, child, memory.is_some());
            send(&mut frames, &answer);
        }
    }
}

// Returns the frame that answers the request of a child once its pipe closed. The frame is the
// answer of the child, or the failure that prevented an answer.
fn settle(pid: libc::pid_t, child: Child, limited: bool) -> Vec<u8> {
    let mut status = 0;
    // SAFETY: `pid` is a child of this process, and `status` is a valid out pointer.
    unsafe { libc::waitpid(pid, &mut status, 0) };
    let exited = libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0;
    if exited && whole_frame(&child.answer) {
        return child.answer;
    }
    let failure = if child.cancelled {
        Failure::Cancelled
    } else if limited && libc::WIFSIGNALED(status) && libc::WTERMSIG(status) == libc::SIGABRT {
        // Rust aborts when an allocation fails, so an abort means that the child reached the data
        // limit.
        Failure::OutOfMemory
    } else if libc::WIFSIGNALED(status) {
        Failure::Engine(format!(
            "the request crashed with signal {}",
            libc::WTERMSIG(status)
        ))
    } else {
        Failure::Engine("the request ended without an answer".into())
    };
    envelope(child.id, Answer::Failed(failure))
}

// Returns `true` if `bytes` contain exactly one whole frame.
//
// A child writes its answer frame and then exits, so the whole frame of a child that exited
// cleanly is its answer. The server relays that frame without decoding it, because decoding
// would hold up the other requests that the single-threaded server handles.
fn whole_frame(bytes: &[u8]) -> bool {
    frame_length(bytes).is_some_and(|length| bytes.len() == length)
}

// Returns the first whole frame of `bytes`, decoded, and its length in bytes.
fn take_frame<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Option<(std::io::Result<T>, usize)> {
    let length = frame_length(bytes)?;
    Some((frame::decode(bytes.get(4..length)?), length))
}

// Returns the length of the frame that starts `bytes`, its length prefix included.
fn frame_length(bytes: &[u8]) -> Option<usize> {
    let prefix = bytes.get(..4)?.try_into().expect("four bytes");
    Some(4 + u32::from_le_bytes(prefix) as usize)
}

fn send(frames: &mut File, bytes: &[u8]) {
    if frames
        .write_all(bytes)
        .and_then(|()| frames.flush())
        .is_err()
    {
        // Kirin closed the pipe, so no reader is left for the frame.
        std::process::exit(0);
    }
}

// Forks a child that runs `work` and writes its answer to a pipe.
//
// With `memory`, the child may allocate that many bytes beyond what the server currently uses
// (Linux `RLIMIT_DATA`). A `background` child runs at background niceness.
fn spawn(
    id: u64,
    memory: Option<u64>,
    background: bool,
    work: impl FnOnce() -> Answer,
) -> Result<(libc::pid_t, Child), String> {
    let mut fds = [0; 2];
    // SAFETY: `fds` is a valid array of two descriptors.
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return Err("could not create a pipe".into());
    }
    #[cfg(target_os = "linux")]
    let limit = memory.and_then(|extra| data_bytes().map(|now| now + extra));
    // macOS does not enforce `RLIMIT_DATA`, so a request runs without a memory limit there.
    #[cfg(not(target_os = "linux"))]
    let _ = memory;
    // SAFETY: the server is single-threaded, so the child holds no lock another thread took.
    match unsafe { libc::fork() } {
        -1 => {
            // SAFETY: both descriptors are open and owned here.
            unsafe {
                libc::close(fds[0]);
                libc::close(fds[1]);
            }
            Err("could not start a request".into())
        }
        0 => {
            // SAFETY: the read end belongs to the server; the child only writes.
            unsafe { libc::close(fds[0]) };
            if background {
                // SAFETY: a plain process attribute call on this process.
                unsafe {
                    libc::setpriority(
                        libc::PRIO_PROCESS,
                        0,
                        kirin_engine_protocol::BACKGROUND_NICENESS,
                    )
                };
            }
            #[cfg(target_os = "linux")]
            // SAFETY: plain process attribute calls on this process.
            unsafe {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
                if let Some(limit) = limit {
                    let mut current = libc::rlimit {
                        rlim_cur: 0,
                        rlim_max: 0,
                    };
                    libc::getrlimit(libc::RLIMIT_DATA, &mut current);
                    // Never above the limit the server itself runs under.
                    let limit = (limit as libc::rlim_t).min(current.rlim_max);
                    let limit = libc::rlimit {
                        rlim_cur: limit,
                        rlim_max: limit,
                    };
                    libc::setrlimit(libc::RLIMIT_DATA, &limit);
                }
            }
            let bytes = envelope(id, work());
            // SAFETY: the write end is open and owned by the child, which exits right after.
            let mut pipe = unsafe { File::from_raw_fd(fds[1]) };
            let _ = pipe.write_all(&bytes);
            // `_exit` skips the destructors and exit handlers, which belong to the server.
            unsafe { libc::_exit(0) }
        }
        pid => {
            // SAFETY: the write end belongs to the child; the server only reads.
            unsafe { libc::close(fds[1]) };
            // SAFETY: the read end is open and owned by the server from here on.
            let pipe = unsafe { File::from_raw_fd(fds[0]) };
            Ok((
                pid,
                Child {
                    id,
                    pipe,
                    answer: Vec::new(),
                    cancelled: false,
                },
            ))
        }
    }
}

// Returns the size of the data segment that this process currently uses (`VmData`, Linux). A child
// inherits that segment, so its limit has to allow for it.
#[cfg(target_os = "linux")]
fn data_bytes() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|line| line.starts_with("VmData:"))?;
    let kib: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kib * 1024)
}
