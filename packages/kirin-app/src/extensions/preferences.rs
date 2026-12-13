//! Service for the `preferences` extension API section (RFC 0012).

use crate::extensions::session::Session;
use kirin_extension_protocol::{
    Manifest, Preference, PreferenceKind, PreferenceValue,
    preferences::{Call, Return},
};
use std::collections::BTreeMap;

/// Resolves all declared preferences of `manifest` against optional stored JSON values.
///
/// Any stored value whose type or bounds no longer fit the manifest declaration is replaced by
/// the manifest's default and logged.
pub fn resolve(
    manifest: &Manifest,
    stored: Option<&BTreeMap<String, serde_json::Value>>,
) -> BTreeMap<String, PreferenceValue> {
    let mut resolved = BTreeMap::new();
    for pref in &manifest.preferences {
        let value = match stored.and_then(|map| map.get(&pref.key)) {
            Some(raw) => match parse_value(pref, raw) {
                Some(valid) => valid,
                None => {
                    log::info!(
                        target: "kirin::extension",
                        "{}: stored preference {:?} no longer fits its declaration; using default",
                        manifest.id,
                        pref.key
                    );
                    default_value(&pref.kind)
                }
            },
            None => default_value(&pref.kind),
        };
        resolved.insert(pref.key.clone(), value);
    }
    resolved
}

fn default_value(kind: &PreferenceKind) -> PreferenceValue {
    match kind {
        PreferenceKind::Toggle(default) => PreferenceValue::Toggle(*default),
        PreferenceKind::Number(n) => PreferenceValue::Number(n.default),
        PreferenceKind::Decimal(d) => PreferenceValue::Decimal(d.default),
        PreferenceKind::Text(default) => PreferenceValue::Text(default.clone()),
        PreferenceKind::Choice(c) => PreferenceValue::Choice(c.default.clone()),
    }
}

fn parse_value(pref: &Preference, raw: &serde_json::Value) -> Option<PreferenceValue> {
    match &pref.kind {
        PreferenceKind::Toggle(_) => raw.as_bool().map(PreferenceValue::Toggle),
        PreferenceKind::Number(n) => {
            let value = raw.as_i64()?;
            if n.min.is_some_and(|min| value < min) || n.max.is_some_and(|max| value > max) {
                return None;
            }
            Some(PreferenceValue::Number(value))
        }
        PreferenceKind::Decimal(d) => {
            let value = raw.as_f64()?;
            if !value.is_finite()
                || d.min.is_some_and(|min| value < min)
                || d.max.is_some_and(|max| value > max)
            {
                return None;
            }
            Some(PreferenceValue::Decimal(value))
        }
        PreferenceKind::Text(_) => raw.as_str().map(|s| PreferenceValue::Text(s.to_owned())),
        PreferenceKind::Choice(c) => {
            let value = raw.as_str()?;
            c.options
                .iter()
                .any(|opt| opt.value == value)
                .then(|| PreferenceValue::Choice(value.to_owned()))
        }
    }
}

impl Session<'_> {
    pub(crate) fn answer_preferences(&mut self, call: Call) -> Return {
        match call {
            Call::Get(key) => Return::Value(self.preferences.get(&key).cloned()),
        }
    }
}
