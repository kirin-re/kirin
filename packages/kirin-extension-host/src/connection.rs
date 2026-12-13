//! Frames between the host and Kirin on the standard streams.
//!
//! Kirin writes the request and the answers to calls on standard input. The host writes every
//! other frame on standard output. Nothing else may write to standard output.

use kirin_engine_protocol::frame;
use kirin_extension_protocol::{Call, Message, Request, Return};
use serde::Serialize;
use std::io;

/// Reads the request that this process serves.
pub fn read_request() -> io::Result<Request> {
    frame::read(&mut io::stdin().lock())?.ok_or_else(|| io::ErrorKind::UnexpectedEof.into())
}

/// Writes `message` to Kirin.
///
/// A failed write means that Kirin stopped reading, which it does only when it gives up on the
/// request, so the process exits.
pub fn send(message: &impl Serialize) {
    if frame::write(&mut io::stdout().lock(), message).is_err() {
        std::process::exit(1);
    }
}

/// Sends `call` to Kirin and returns Kirin's answer.
///
/// # Errors
///
/// Returns an error if Kirin closes standard input before it answers.
pub fn call(call: Call) -> io::Result<Return> {
    send(&Message::Call(call));
    frame::read(&mut io::stdin().lock())?.ok_or_else(|| io::ErrorKind::UnexpectedEof.into())
}
