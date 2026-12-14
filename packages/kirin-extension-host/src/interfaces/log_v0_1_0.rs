//! Adapter for `kirin:extension/log@0.1.0`.

use crate::{State, connection, worlds::v0_1_0::kirin::extension::log};
use kirin_extension_protocol::{self as protocol, Message};

impl log::Host for State {
    fn log(&mut self, level: log::Level, message: String) -> wasmtime::Result<()> {
        let level = match level {
            log::Level::Debug => protocol::Level::Debug,
            log::Level::Info => protocol::Level::Info,
            log::Level::Warning => protocol::Level::Warning,
            log::Level::Error => protocol::Level::Error,
        };
        connection::send_message(
            self.request_id,
            Message::Log {
                level,
                text: message,
            },
        );
        Ok(())
    }
}
