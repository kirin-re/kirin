//! Adapter for `kirin:extension/storage@0.1.0`.

use crate::{
    State,
    interfaces::{common_v0_1_0::error_of, unexpected},
    worlds::v0_1_0::kirin::extension::{common, storage},
};
use kirin_extension_protocol::{Call, Return, storage as proto};

fn scope_of(scope: storage::Scope) -> proto::Scope {
    match scope {
        storage::Scope::User => proto::Scope::User,
        storage::Scope::Project => proto::Scope::Project,
    }
}

impl storage::Host for State {
    fn get(&mut self, scope: storage::Scope, key: String) -> wasmtime::Result<Option<String>> {
        match self.call(Call::Storage(proto::Call::Get {
            scope: scope_of(scope),
            key,
        }))? {
            Return::Storage(proto::Return::Value(value)) => Ok(value),
            other => Err(unexpected(other)),
        }
    }

    fn set(
        &mut self,
        scope: storage::Scope,
        key: String,
        value: String,
    ) -> wasmtime::Result<Result<(), common::Error>> {
        match self.call(Call::Storage(proto::Call::Set {
            scope: scope_of(scope),
            key,
            value,
        }))? {
            Return::Storage(proto::Return::Edited(result)) => Ok(result.map_err(error_of)),
            other => Err(unexpected(other)),
        }
    }

    fn remove(
        &mut self,
        scope: storage::Scope,
        key: String,
    ) -> wasmtime::Result<Result<(), common::Error>> {
        match self.call(Call::Storage(proto::Call::Remove {
            scope: scope_of(scope),
            key,
        }))? {
            Return::Storage(proto::Return::Edited(result)) => Ok(result.map_err(error_of)),
            other => Err(unexpected(other)),
        }
    }

    fn keys(
        &mut self,
        scope: storage::Scope,
        prefix: String,
        after: String,
        limit: u32,
    ) -> wasmtime::Result<Vec<String>> {
        match self.call(Call::Storage(proto::Call::Keys {
            scope: scope_of(scope),
            prefix,
            after,
            limit,
        }))? {
            Return::Storage(proto::Return::Keys(keys)) => Ok(keys),
            other => Err(unexpected(other)),
        }
    }

    fn address_data(&mut self, address: u64, key: String) -> wasmtime::Result<Option<String>> {
        match self.call(Call::Storage(proto::Call::AddressData { address, key }))? {
            Return::Storage(proto::Return::Value(value)) => Ok(value),
            other => Err(unexpected(other)),
        }
    }

    fn set_address_data(
        &mut self,
        address: u64,
        key: String,
        value: String,
    ) -> wasmtime::Result<Result<(), common::Error>> {
        match self.call(Call::Storage(proto::Call::SetAddressData {
            address,
            key,
            value,
        }))? {
            Return::Storage(proto::Return::Edited(result)) => Ok(result.map_err(error_of)),
            other => Err(unexpected(other)),
        }
    }

    fn remove_address_data(
        &mut self,
        address: u64,
        key: String,
    ) -> wasmtime::Result<Result<(), common::Error>> {
        match self.call(Call::Storage(proto::Call::RemoveAddressData {
            address,
            key,
        }))? {
            Return::Storage(proto::Return::Edited(result)) => Ok(result.map_err(error_of)),
            other => Err(unexpected(other)),
        }
    }

    fn addresses_with(
        &mut self,
        key: String,
        start: u64,
        limit: u32,
    ) -> wasmtime::Result<Vec<u64>> {
        match self.call(Call::Storage(proto::Call::AddressesWith {
            key,
            start,
            limit,
        }))? {
            Return::Storage(proto::Return::Addresses(addresses)) => Ok(addresses),
            other => Err(unexpected(other)),
        }
    }
}
