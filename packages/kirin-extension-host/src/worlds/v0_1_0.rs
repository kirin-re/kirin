//! Version 0.1.0 of the extension API.
//!
//! The bindings are generated from the WIT of this version in
//! `packages/kirin-extension-api/wit/since_v0.1.0`. Section host traits are implemented in
//! `crate::sections::*_v0_1_0` so future worlds can reuse unchanged section adapters.

use crate::{State, connection, fail_first_request};
use kirin_extension_protocol::{
    self as protocol, Failure, Message, Outcome, Request,
    commands::{
        AppliesTo, Command, DecompilerToken, DecompilerTokenKind, Invocation, InvocationSource,
        Subject,
    },
};
use wasmtime::{
    Engine, Store,
    component::{Component, HasSelf, Linker},
};

wasmtime::component::bindgen!({
    path: "../kirin-extension-api/wit/since_v0.1.0",
    world: "kirin",
    imports: { default: trappable },
});

use exports::kirin::extension::extension;
use kirin::extension::{commands, common, preferences};

/// Instantiates `component` in a store with `state` and serves requests until shutdown or trap.
pub fn serve(engine: &Engine, component: &Component, state: State) {
    let load = |e: wasmtime::Error| Failure::Load(format!("{e:#}"));
    let mut linker = Linker::new(engine);
    if let Err(failure) = State::add_wasi(&mut linker) {
        fail_first_request(failure);
        return;
    }
    if let Err(failure) =
        Kirin::add_to_linker::<State, HasSelf<State>>(&mut linker, |state| state).map_err(load)
    {
        fail_first_request(failure);
        return;
    }
    let mut store = Store::new(engine, state);
    store.limiter(|state| &mut state.limits);
    let instance = match Kirin::instantiate(&mut store, component, &linker).map_err(load) {
        Ok(instance) => instance,
        Err(failure) => {
            fail_first_request(failure);
            return;
        }
    };
    let ext = instance.kirin_extension_extension();

    loop {
        let envelope = match connection::read_request() {
            Ok(Some(envelope)) => envelope,
            Ok(None) => return,
            Err(error) => {
                eprintln!("kirin-extension-host: cannot read request: {error}");
                return;
            }
        };
        if matches!(envelope.payload, Request::Shutdown) {
            return;
        }
        store.data_mut().request_id = envelope.id;
        let (result, poisoned) = handle_request(&mut store, &ext, envelope.payload);
        connection::send_message(envelope.id, Message::Done(result));
        if poisoned {
            // A Wasmtime trap poisons the instance; exit so Kirin starts a fresh host next time.
            return;
        }
    }
}

fn handle_request(
    store: &mut Store<State>,
    ext: &extension::Guest,
    request: Request,
) -> (Result<Outcome, Failure>, bool) {
    match request {
        Request::Manifest => {
            store.data_mut().running = false;
            match ext.call_manifest(&mut *store) {
                Ok(manifest) => (manifest_of(manifest).map(Outcome::Manifest), false),
                Err(error) => (Err(Failure::Trap(format!("{error:#}"))), true),
            }
        }
        Request::Run {
            command,
            invocation,
        } => {
            store.data_mut().running = true;
            let invocation = wit_invocation(invocation);
            let outcome = match ext.call_run_command(&mut *store, &command, &invocation) {
                Ok(Ok(message)) => (Ok(Outcome::Ran(message)), false),
                Ok(Err(message)) => (Err(Failure::Command(message)), false),
                Err(error) => (Err(Failure::Trap(format!("{error:#}"))), true),
            };
            store.data_mut().running = false;
            outcome
        }
        Request::Shutdown => (Ok(Outcome::Ran(None)), false),
    }
}

fn wit_invocation(invocation: Invocation) -> commands::Invocation {
    let subject = match invocation.subject {
        Subject::None => commands::Subject::None,
        Subject::Address(address) => commands::Subject::Address(address),
        Subject::Selection(ranges) => commands::Subject::Selection(
            ranges
                .into_iter()
                .map(|range| common::AddressRange {
                    start: range.start,
                    end: range.end,
                })
                .collect(),
        ),
        Subject::DecompilerToken(DecompilerToken {
            function,
            address,
            text,
            kind,
        }) => commands::Subject::DecompilerToken(commands::DecompilerToken {
            function,
            address,
            text,
            kind: match kind {
                DecompilerTokenKind::Function => commands::DecompilerTokenKind::Function,
                DecompilerTokenKind::Global => commands::DecompilerTokenKind::Global,
                DecompilerTokenKind::Local => commands::DecompilerTokenKind::Local,
                DecompilerTokenKind::Parameter => commands::DecompilerTokenKind::Parameter,
                DecompilerTokenKind::Field => commands::DecompilerTokenKind::Field,
                DecompilerTokenKind::TypeName => commands::DecompilerTokenKind::TypeName,
                DecompilerTokenKind::Other => commands::DecompilerTokenKind::Other,
            },
        }),
    };
    let source = match invocation.source {
        InvocationSource::Palette => commands::InvocationSource::Palette,
        InvocationSource::Shortcut => commands::InvocationSource::Shortcut,
        InvocationSource::MainMenu => commands::InvocationSource::MainMenu,
        InvocationSource::ContextMenu => commands::InvocationSource::ContextMenu,
    };
    commands::Invocation { subject, source }
}

//
// MARK: Manifests
//

fn is_alnum_lower(byte: u8) -> bool {
    byte.is_ascii_lowercase() || byte.is_ascii_digit()
}

/// Validates an extension ID per RFC 0004:
/// 1 to 64 ASCII lowercase letters, digits, `-`, and `.`, starting and ending with a letter or
/// digit, without `..`, and never `kirin` or starting with `kirin.`.
pub(crate) fn valid_extension_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.is_empty() || bytes.len() > 64 {
        return false;
    }
    if !is_alnum_lower(bytes[0]) || !is_alnum_lower(bytes[bytes.len() - 1]) {
        return false;
    }
    if id.contains("..") || id == "kirin" || id.starts_with("kirin.") {
        return false;
    }
    bytes
        .iter()
        .all(|&b| is_alnum_lower(b) || b == b'-' || b == b'.')
}

/// Validates a local ID (command, panel, preference, menu group) per RFC 0004:
/// 1 to 64 ASCII lowercase letters, digits, and `-`, starting and ending with a letter or digit.
pub(crate) fn valid_local_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.is_empty() || bytes.len() > 64 {
        return false;
    }
    if !is_alnum_lower(bytes[0]) || !is_alnum_lower(bytes[bytes.len() - 1]) {
        return false;
    }
    bytes.iter().all(|&b| is_alnum_lower(b) || b == b'-')
}

// Checks the manifest and converts it to the protocol's form.
fn manifest_of(manifest: extension::ExtensionManifest) -> Result<protocol::Manifest, Failure> {
    if !valid_extension_id(&manifest.id) {
        return Err(Failure::Manifest(format!(
            "The extension ID {:?} must be 1 to 64 ASCII lowercase letters, digits, `-`, and `.`, \
             starting and ending with a letter or digit, without `..`, and not reserved for `kirin`",
            manifest.id
        )));
    }
    let mut commands: Vec<Command> = Vec::with_capacity(manifest.commands.len());
    for command in manifest.commands {
        if !valid_local_id(&command.id) {
            return Err(Failure::Manifest(format!(
                "The command ID {:?} must be 1 to 64 ASCII lowercase letters, digits, and `-`, \
                 starting and ending with a letter or digit",
                command.id
            )));
        }
        if commands.iter().any(|other| other.id == command.id) {
            return Err(Failure::Manifest(format!(
                "The command ID {:?} appears twice",
                command.id
            )));
        }
        commands.push(Command {
            id: command.id,
            label: command.label,
            description: command.description,
            applies_to: match command.applies_to {
                commands::AppliesTo::Always => AppliesTo::Always,
                commands::AppliesTo::Program => AppliesTo::Program,
                commands::AppliesTo::Function => AppliesTo::Function,
                commands::AppliesTo::Selection => AppliesTo::Selection,
            },
        });
    }
    let mut permissions: Vec<_> = manifest
        .permissions
        .into_iter()
        .map(|permission| match permission {
            common::Permission::EditProject => protocol::Permission::EditProject,
        })
        .collect();
    permissions.sort();
    permissions.dedup();
    let mut prefs: Vec<protocol::Preference> = Vec::with_capacity(manifest.preferences.len());
    for pref in manifest.preferences {
        if !valid_local_id(&pref.key) {
            return Err(Failure::Manifest(format!(
                "The preference key {:?} must be 1 to 64 ASCII lowercase letters, digits, and `-`,                  starting and ending with a letter or digit",
                pref.key
            )));
        }
        if prefs.iter().any(|other| other.key == pref.key) {
            return Err(Failure::Manifest(format!(
                "The preference key {:?} appears twice",
                pref.key
            )));
        }
        let kind = match pref.kind {
            preferences::PreferenceKind::Toggle(default) => {
                protocol::PreferenceKind::Toggle(default)
            }
            preferences::PreferenceKind::Number(n) => {
                if let (Some(min), Some(max)) = (n.min, n.max)
                    && min > max
                {
                    return Err(Failure::Manifest(format!(
                        "Preference {:?} has min ({min}) greater than max ({max})",
                        pref.key
                    )));
                }
                if n.min.is_some_and(|min| n.default < min)
                    || n.max.is_some_and(|max| n.default > max)
                {
                    return Err(Failure::Manifest(format!(
                        "Preference {:?} default {} is outside its min/max bounds",
                        pref.key, n.default
                    )));
                }
                protocol::PreferenceKind::Number(protocol::NumberPreference {
                    default: n.default,
                    min: n.min,
                    max: n.max,
                    step: n.step,
                })
            }
            preferences::PreferenceKind::Decimal(d) => {
                if !d.default.is_finite() {
                    return Err(Failure::Manifest(format!(
                        "Preference {:?} default must be finite",
                        pref.key
                    )));
                }
                if let (Some(min), Some(max)) = (d.min, d.max)
                    && min > max
                {
                    return Err(Failure::Manifest(format!(
                        "Preference {:?} has min ({min}) greater than max ({max})",
                        pref.key
                    )));
                }
                if d.min.is_some_and(|min| d.default < min)
                    || d.max.is_some_and(|max| d.default > max)
                {
                    return Err(Failure::Manifest(format!(
                        "Preference {:?} default {} is outside its min/max bounds",
                        pref.key, d.default
                    )));
                }
                protocol::PreferenceKind::Decimal(protocol::DecimalPreference {
                    default: d.default,
                    min: d.min,
                    max: d.max,
                    step: d.step,
                })
            }
            preferences::PreferenceKind::Text(default) => protocol::PreferenceKind::Text(default),
            preferences::PreferenceKind::Choice(c) => {
                if !c.options.iter().any(|opt| opt.value == c.default) {
                    return Err(Failure::Manifest(format!(
                        "Preference {:?} default {:?} is not in its options",
                        pref.key, c.default
                    )));
                }
                protocol::PreferenceKind::Choice(protocol::ChoicePreference {
                    default: c.default,
                    options: c
                        .options
                        .into_iter()
                        .map(|opt| protocol::ChoiceOption {
                            value: opt.value,
                            label: opt.label,
                        })
                        .collect(),
                })
            }
        };
        prefs.push(protocol::Preference {
            key: pref.key,
            label: pref.label,
            description: pref.description,
            kind,
        });
    }
    let mut menu_items: Vec<protocol::MenuItem> = Vec::with_capacity(manifest.menu_items.len());
    for item in manifest.menu_items {
        if !commands.iter().any(|c| c.id == item.command) {
            return Err(Failure::Manifest(format!(
                "Menu item references unknown command {:?}",
                item.command
            )));
        }
        let place = match item.place {
            extension::MenuPlace::Extensions => protocol::MenuPlace::Extensions,
            extension::MenuPlace::Address => protocol::MenuPlace::Address,
            extension::MenuPlace::Function => protocol::MenuPlace::Function,
            extension::MenuPlace::Selection => protocol::MenuPlace::Selection,
            extension::MenuPlace::Decompiler => protocol::MenuPlace::Decompiler,
        };
        if menu_items
            .iter()
            .any(|existing| existing.command == item.command && existing.place == place)
        {
            return Err(Failure::Manifest(format!(
                "Duplicate menu item for command {:?} in {place:?}",
                item.command
            )));
        }
        menu_items.push(protocol::MenuItem {
            command: item.command,
            place,
        });
    }
    Ok(protocol::Manifest {
        api: "0.1.0".into(),
        id: manifest.id,
        name: manifest.name,
        version: manifest.version,
        description: manifest.description,
        permissions,
        commands,
        menu_items,
        preferences: prefs,
    })
}

#[cfg(test)]
mod tests {
    use super::{valid_extension_id, valid_local_id};

    #[test]
    fn extension_id_rules() {
        assert!(valid_extension_id("example.callers"));
        assert!(valid_extension_id("a"));
        assert!(valid_extension_id("my-ext.v2"));
        assert!(!valid_extension_id(""));
        assert!(!valid_extension_id(".leading"));
        assert!(!valid_extension_id("trailing."));
        assert!(!valid_extension_id("-leading"));
        assert!(!valid_extension_id("trailing-"));
        assert!(!valid_extension_id("a..b"));
        assert!(!valid_extension_id("kirin"));
        assert!(!valid_extension_id("kirin.internal"));
        assert!(valid_extension_id("kirin-extra"));
        assert!(!valid_extension_id(&"a".repeat(65)));
    }

    #[test]
    fn local_id_rules() {
        assert!(valid_local_id("rename-thunks"));
        assert!(valid_local_id("a"));
        assert!(!valid_local_id(""));
        assert!(!valid_local_id("-bad"));
        assert!(!valid_local_id("bad-"));
        assert!(!valid_local_id("no.dots"));
        assert!(!valid_local_id(&"a".repeat(65)));
    }
}
