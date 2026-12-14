//! Adapter for `kirin:extension/notifications@0.1.0`.

use crate::{State, connection, worlds::v0_1_0::kirin::extension::notifications};
use kirin_extension_protocol::{Message, NotificationTone};

impl notifications::Host for State {
    fn notify(&mut self, tone: notifications::Tone, message: String) -> wasmtime::Result<()> {
        if !self.running {
            wasmtime::bail!("notifications are not available while Kirin reads the manifest");
        }
        let tone = match tone {
            notifications::Tone::Info => NotificationTone::Info,
            notifications::Tone::Warning => NotificationTone::Warning,
            notifications::Tone::Error => NotificationTone::Error,
        };
        connection::send_message(self.request_id, Message::Notify { tone, message });
        Ok(())
    }

    fn set_progress(
        &mut self,
        id: String,
        message: String,
        done: u64,
        total: u64,
    ) -> wasmtime::Result<()> {
        if !self.running {
            wasmtime::bail!("notifications are not available while Kirin reads the manifest");
        }
        connection::send_message(
            self.request_id,
            Message::ProgressSet {
                id,
                message,
                done,
                total,
            },
        );
        Ok(())
    }

    fn clear_progress(&mut self, id: String) -> wasmtime::Result<()> {
        if !self.running {
            wasmtime::bail!("notifications are not available while Kirin reads the manifest");
        }
        connection::send_message(self.request_id, Message::ProgressClear { id });
        Ok(())
    }
}
