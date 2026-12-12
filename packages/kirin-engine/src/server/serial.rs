//! Serial request execution.
//!
//! The server runs requests itself here, one at a time.
//!
//! Platforms without fork run every request this way. A reference server runs its requests this way
//! on every platform.
//!
//! A request can leave state behind in the program here. Kirin cancels a request by stopping the
//! server, which it then starts again.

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
