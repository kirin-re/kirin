//! Requests that run in the server, one at a time: every request on platforms without fork,
//! and the requests of a reference server.
//!
//! A request can leave state behind in the program here, and cancelling one means stopping
//! the server, which Kirin then starts again.

use super::{Loaded, answer, envelope};
use kirin_engine_protocol::{Envelope, Request, frame};
use std::fs::File;
use std::io::{Read, Write};
use std::process::ExitCode;

/// Serves requests until stdin closes.
pub fn serve(mut loaded: Loaded, mut frames: File, mut stdin: impl Read) -> ExitCode {
    loop {
        let Envelope { id, body, .. } = match frame::read::<Envelope<Request>>(&mut stdin) {
            Ok(Some(envelope)) => envelope,
            Ok(None) => return ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("error: unreadable request: {error}");
                return ExitCode::FAILURE;
            }
        };
        if matches!(body, Request::Cancel) {
            continue;
        }
        let bytes = envelope(id, answer(&mut loaded, body));
        if frames
            .write_all(&bytes)
            .and_then(|()| frames.flush())
            .is_err()
        {
            return ExitCode::SUCCESS;
        }
    }
}
