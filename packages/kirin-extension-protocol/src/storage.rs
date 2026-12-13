//! Messages for the `storage` section (RFC 0012).

use crate::common::CallError;
use serde::{Deserialize, Serialize};

/// Where a stored key-value entry is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Scope {
    User,
    Project,
}

/// Call of the `storage` section.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Call {
    Get {
        scope: Scope,
        key: String,
    },
    Set {
        scope: Scope,
        key: String,
        value: String,
    },
    Remove {
        scope: Scope,
        key: String,
    },
    Keys {
        scope: Scope,
        prefix: String,
        after: String,
        limit: u32,
    },
    AddressData {
        address: u64,
        key: String,
    },
    SetAddressData {
        address: u64,
        key: String,
        value: String,
    },
    RemoveAddressData {
        address: u64,
        key: String,
    },
    AddressesWith {
        key: String,
        start: u64,
        limit: u32,
    },
}

/// Answer to a `storage` [`Call`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Return {
    Value(Option<String>),
    Edited(Result<(), CallError>),
    Keys(Vec<String>),
    Addresses(Vec<u64>),
}
