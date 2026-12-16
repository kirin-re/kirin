//! Frames between the host and Kirin on the standard streams.
//!
//! Immediately on startup, the host writes a [`Hello`] on standard output. Kirin then writes a
//! [`Load`] on standard input, followed by one or more [`Envelope<Request>`] frames. While each
//! request runs, the host writes [`Envelope<Message>`] frames on standard output and reads
//! [`Envelope<Return>`] answers on standard input. Nothing else may write to standard output.

use kirin_engine_protocol::frame;
use kirin_extension_protocol::{Call, Envelope, Hello, Load, Message, Request, Return};
use serde::Serialize;
use std::io;

/// Writes the initial [`Hello`] frame before reading anything from Kirin.
pub fn send_hello() {
    send(&Hello::current());
}

/// Reads the [`Load`] frame that initializes this host process.
///
/// Returns `Ok(None)` if Kirin closed standard input before sending a load frame.
pub fn read_load() -> io::Result<Option<Load>> {
    frame::read(&mut io::stdin().lock())
}

/// Reads the next request envelope from Kirin.
///
/// Returns `Ok(None)` when Kirin closes standard input to shut down the host.
pub fn read_request() -> io::Result<Option<Envelope<Request>>> {
    frame::read(&mut io::stdin().lock())
}

/// Writes `frame` to Kirin.
///
/// A failed write means that Kirin stopped reading, which it does only when it gives up on the
/// host, so the process exits.
pub fn send(frame: &impl Serialize) {
    if frame::write(&mut io::stdout().lock(), frame).is_err() {
        std::process::exit(1);
    }
}

/// Writes a [`Message`] tagged with `request_id` to Kirin.
pub fn send_message(request_id: u64, message: Message) {
    send(&Envelope {
        id: request_id,
        payload: message,
    });
}

/// Sends `call` tagged with `request_id` to Kirin and returns Kirin's answer.
///
/// # Errors
///
/// Returns an error if Kirin closes standard input before it answers or replies with a mismatched
/// request ID.
pub fn call(request_id: u64, call: Call) -> io::Result<Return> {
    send_message(request_id, Message::Call(call));
    let envelope: Envelope<Return> = frame::read(&mut io::stdin().lock())?
        .ok_or_else(|| io::Error::from(io::ErrorKind::UnexpectedEof))?;
    if envelope.id != request_id {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "expected return for request {request_id}, got {}",
                envelope.id
            ),
        ));
    }
    Ok(envelope.payload)
}
