//! Adapter for `kirin:extension/preferences@0.1.0`.

use crate::{State, interfaces::unexpected, worlds::v0_1_0::kirin::extension::preferences};
use kirin_extension_protocol::{Call, Return, preferences as proto};

impl preferences::Host for State {
    fn get(&mut self, key: String) -> wasmtime::Result<Option<preferences::PreferenceValue>> {
        match self.call(Call::Preferences(proto::Call::Get(key)))? {
            Return::Preferences(proto::Return::Value(value)) => Ok(value.map(|v| match v {
                proto::PreferenceValue::Toggle(b) => preferences::PreferenceValue::Toggle(b),
                proto::PreferenceValue::Number(n) => preferences::PreferenceValue::Number(n),
                proto::PreferenceValue::Decimal(d) => preferences::PreferenceValue::Decimal(d),
                proto::PreferenceValue::Text(s) => preferences::PreferenceValue::Text(s),
                proto::PreferenceValue::Choice(c) => preferences::PreferenceValue::Choice(c),
                proto::PreferenceValue::Directory(p) => preferences::PreferenceValue::Directory(p),
                proto::PreferenceValue::Url(u) => preferences::PreferenceValue::Url(u),
            })),
            other => Err(unexpected(other)),
        }
    }
}
