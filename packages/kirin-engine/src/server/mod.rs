//! `kirin-engine serve`: one program kept loaded, answering requests about it.
//!
//! The first frame is an [`Open`], which loads the program. Every later frame is an
//! [`Envelope`] holding a [`Request`], answered by an envelope with the same id.
//!
//! A request leaves state behind in the program, such as a callee prototype or types it
//! interned. On Unix each request therefore runs in a forked child on a copy of the loaded
//! program that is discarded with it (`fork`), so answers match a fresh load, requests run
//! in parallel, `Cancel` kills one child, and a crash or allocation failure loses only its
//! own request. Elsewhere requests run in the server itself, one at a time (`serial`).
//!
//! A reference server walks the program on a thread of its own, which a fork would not
//! copy, so it answers in the server itself on every platform.

#[cfg(unix)]
mod fork;
mod serial;

use kirin_engine_protocol::{
    Answer, Envelope, Failure, Hello, Open, Opened, Purpose, Request, frame,
};
use std::process::ExitCode;

/// Program a server keeps loaded.
pub enum Loaded {
    Decompile(Box<crate::decompile::Session>),
    Decode(Box<crate::decode::Decoder>),
    References(Box<crate::references::Walk>),
}

/// Serves the program that the first frame on stdin opens.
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

// Returns stdin, unbuffered on Unix: the server polls the descriptor, and bytes held in a
// buffer would never wake the poll.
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

/// Answers `request` on `loaded`.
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

/// Encodes the envelope that answers `id`.
pub fn envelope(id: u64, body: Answer) -> Vec<u8> {
    frame::encode(&Envelope {
        id,
        body,
        background: false,
    })
}

/// Runs `work` and turns a panic into an error.
///
/// The engine asserts its invariants with panics, and one function that trips one should
/// fail that request, not the process.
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
