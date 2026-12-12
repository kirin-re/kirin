//! The `kirin-engine serve` mode loads one program and runs the requests about it.
//!
//! The first frame is an [`Open`], which loads the program. Every later frame is an
//! [`Envelope`] that contains a [`Request`], and its reply is an [`Envelope`] with the same id.
//!
//! Running a request leaves state behind in the program, such as a callee prototype or
//! interned types. On Unix, each request therefore runs in a forked child on a copy of the loaded
//! program, which is discarded with the child (`fork`). As a result:
//!
//! - Answers match those of a freshly loaded program.
//! - Requests run in parallel.
//! - `Cancel` kills one child.
//! - A crash or allocation failure loses only its own request.
//!
//! Elsewhere, requests run in the server itself, one at a time (`serial`).
//!
//! A reference server walks the program on a thread of its own. A fork would not copy that
//! thread, so a reference server runs its requests itself on every platform.

#[cfg(unix)]
mod fork;
mod serial;

use kirin_engine_protocol::{
    Answer, Envelope, Failure, Hello, Open, Opened, Purpose, Request, frame,
};
use std::process::ExitCode;

/// Program that a server has loaded. Its variant determines which requests the server can run.
pub enum Loaded {
    Decompile(Box<crate::decompile::Session>),
    Decode(Box<crate::decode::Decoder>),
    References(Box<crate::references::Walk>),
}

/// Opens the program that the first frame on stdin describes, then serves requests about it.
pub fn run() -> ExitCode {
    let mut frames = crate::output::take();
    crate::output::send(&mut frames, &Hello::current());
    let mut stdin = requests();
    let open: Open = match frame::read(&mut stdin) {
        Ok(Some(open)) => open,
        Ok(None) => return ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: unreadable open request: {error}");
            return ExitCode::FAILURE;
        }
    };
    let opened = guarded(|| open_program(&open));
    let loaded = match opened {
        Ok((loaded, opened)) => {
            crate::output::send(&mut frames, &Ok::<Opened, Failure>(opened));
            loaded
        }
        Err(error) => {
            crate::output::send(&mut frames, &Err::<Opened, Failure>(Failure::Engine(error)));
            return ExitCode::FAILURE;
        }
    };
    match loaded {
        Loaded::References(_) => serial::serve(loaded, frames, stdin),
        #[cfg(unix)]
        _ => fork::serve(loaded, open.memory, frames, stdin),
        #[cfg(not(unix))]
        _ => serial::serve(loaded, frames, stdin),
    }
}

// Returns stdin without a buffer on Unix. The server polls the descriptor for requests, and
// bytes held in a buffer would not make the descriptor readable.
#[cfg(unix)]
fn requests() -> std::fs::File {
    use std::os::fd::FromRawFd;
    // SAFETY: descriptor 0 is the process's stdin, which nothing else reads in a server.
    unsafe { std::fs::File::from_raw_fd(0) }
}

#[cfg(not(unix))]
fn requests() -> std::io::StdinLock<'static> {
    std::io::stdin().lock()
}

fn open_program(open: &Open) -> Result<(Loaded, Opened), String> {
    let started = std::time::Instant::now();
    let (loaded, refused) = match &open.purpose {
        Purpose::Decompile {
            types,
            directives,
            svd,
        } => {
            let (session, refused) =
                crate::decompile::Session::open(&open.input, types, directives, svd.as_deref())?;
            (Loaded::Decompile(Box::new(session)), refused)
        }
        Purpose::Decode => (
            Loaded::Decode(Box::new(crate::decode::Decoder::open(&open.input)?)),
            Vec::new(),
        ),
        Purpose::References { peripherals } => (
            Loaded::References(Box::new(crate::references::Walk::open(
                &open.input,
                peripherals,
            )?)),
            Vec::new(),
        ),
    };
    Ok((
        loaded,
        Opened {
            seconds: started.elapsed().as_secs_f64(),
            refused,
        },
    ))
}

/// Runs `request` on `loaded` and returns its answer.
pub fn answer(loaded: &mut Loaded, request: Request) -> Answer {
    let answered = guarded(|| match (loaded, request) {
        (Loaded::Decompile(session), Request::Decompile(request)) => session
            .decompile(&request)
            .map(|decompiled| Answer::Decompiled(Box::new(decompiled))),
        (Loaded::Decompile(session), Request::Identify(request)) => {
            crate::signatures::identify(session, &request).map(Answer::Identified)
        }
        (Loaded::Decompile(session), Request::SignatureRecords(request)) => {
            crate::signatures::records(session, &request).map(Answer::SignatureRecords)
        }
        (Loaded::Decompile(session), Request::WriteSignatures(request)) => {
            crate::signatures::write(session, &request).map(Answer::SignaturesWritten)
        }
        (Loaded::Decode(decoder), Request::Lift(windows)) => {
            decoder.lift(&windows).map(Answer::Lifted)
        }
        (Loaded::Decode(decoder), Request::Disassemble(window)) => {
            decoder.disassemble(&window).map(Answer::Disassembled)
        }
        (Loaded::References(walk), Request::References { first }) => {
            walk.next(first).map(Answer::References)
        }
        (_, Request::Cancel) => Err("nothing to cancel".into()),
        (_, _) => Err("the server's program was opened for other requests".into()),
    });
    answered.unwrap_or_else(|error| Answer::Failed(Failure::Engine(error)))
}

/// Encodes `body` as an envelope with `id` and one frame.
pub fn envelope(id: u64, body: Answer) -> Vec<u8> {
    frame::encode(&Envelope {
        id,
        body,
        background: false,
    })
}

/// Runs `work` and turns a panic into an error.
///
/// The engine checks its invariants with panics. A panic fails only the request that caused it.
pub fn guarded<T>(work: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or_else(|panic| {
        let message = panic
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| panic.downcast_ref::<&str>().map(|s| (*s).to_owned()))
            .unwrap_or_else(|| "unknown panic".into());
        Err(format!("the engine panicked: {message}"))
    })
}
