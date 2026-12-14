//! Adapter for `kirin:extension/commands@0.1.0`.

use crate::{State, connection, worlds::v0_1_0::kirin::extension::commands};
use kirin_extension_protocol::Message;

impl commands::Host for State {
    fn progress(&mut self, done: u64, total: u64, message: String) -> wasmtime::Result<()> {
        if !self.running {
            wasmtime::bail!("progress is not available while Kirin reads the manifest");
        }
        connection::send_message(
            self.request_id,
            Message::Progress {
                done,
                total,
                message,
            },
        );
        Ok(())
    }
}
