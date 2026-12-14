//! Adapter for `kirin:extension/panel-control@0.1.0`.

use crate::{State, connection, worlds::v0_1_0::kirin::extension::panel_control};
use kirin_extension_protocol::Message;

impl panel_control::Host for State {
    fn invalidate(&mut self, panel: String) -> wasmtime::Result<()> {
        if !self.running {
            wasmtime::bail!("panel-control is not available while Kirin reads the manifest");
        }
        connection::send_message(self.request_id, Message::InvalidatePanel { panel });
        Ok(())
    }
}
