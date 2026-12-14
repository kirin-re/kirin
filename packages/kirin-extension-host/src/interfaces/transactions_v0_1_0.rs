//! Adapter for `kirin:extension/transactions@0.1.0`.

use crate::{
    State,
    interfaces::{common_v0_1_0::error_of, unexpected},
    worlds::v0_1_0::kirin::extension::{common, transactions},
};
use kirin_extension_protocol::{Call, Return, transactions as protocol};

impl transactions::Host for State {
    fn begin(&mut self, label: String) -> wasmtime::Result<Result<(), common::Error>> {
        match self.call(Call::Transactions(protocol::Call::Begin { label }))? {
            Return::Transactions(protocol::Return::Ack(result)) => {
                Ok(result.map_err(error_of))
            }
            other => Err(unexpected(other)),
        }
    }

    fn commit(&mut self) -> wasmtime::Result<Result<(), common::Error>> {
        match self.call(Call::Transactions(protocol::Call::Commit))? {
            Return::Transactions(protocol::Return::Ack(result)) => {
                Ok(result.map_err(error_of))
            }
            other => Err(unexpected(other)),
        }
    }

    fn abort(&mut self) -> wasmtime::Result<()> {
        match self.call(Call::Transactions(protocol::Call::Abort))? {
            Return::Transactions(protocol::Return::Aborted) => Ok(()),
            other => Err(unexpected(other)),
        }
    }
}
