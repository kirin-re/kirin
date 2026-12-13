//! Version 0.1.0 of the extension API.
//!
//! The bindings are generated from the frozen WIT of this version in
//! `packages/kirin-extension-api/wit/since_v0.1.0`. The host functions convert between its types
//! and the protocol types, which follow the newest API version. When a later version changes a
//! type, this module keeps converting the old form, so Kirin never sees which version an extension
//! was built against.

use crate::{State, connection};
use kirin_core::program::ReferenceKind as CoreReferenceKind;
use kirin_extension_protocol::{
    self as protocol, Call, CallError, Failure, Message, Outcome, Request, Return,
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
use kirin::extension::{host, program, project, types};

/// Instantiates `component` in a store with `state` and serves `request` on it.
///
/// # Errors
///
/// - `Failure::Load` if the component does not instantiate, such as when it imports something
///   that the host does not provide.
/// - `Failure::Trap` if the extension traps.
/// - `Failure::Manifest` if the manifest is malformed.
/// - `Failure::Command` if the command returns an error.
pub fn serve(
    engine: &Engine,
    component: &Component,
    state: State,
    request: Request,
) -> Result<Outcome, Failure> {
    let load = |e: wasmtime::Error| Failure::Load(format!("{e:#}"));
    let trap = |e: wasmtime::Error| Failure::Trap(format!("{e:#}"));
    let mut linker = Linker::new(engine);
    State::add_wasi(&mut linker)?;
    Kirin::add_to_linker::<State, HasSelf<State>>(&mut linker, |state| state).map_err(load)?;
    let mut store = Store::new(engine, state);
    store.limiter(|state| &mut state.limits);
    let instance = Kirin::instantiate(&mut store, component, &linker).map_err(load)?;
    let extension = instance.kirin_extension_extension();
    match request {
        Request::Manifest(_) => {
            let manifest = extension.call_manifest(&mut store).map_err(trap)?;
            manifest_of(manifest).map(Outcome::Manifest)
        }
        Request::Run {
            command,
            invocation,
            ..
        } => {
            store.data_mut().running = true;
            let invocation = extension::Invocation {
                address: invocation.address,
                selection: invocation
                    .selection
                    .into_iter()
                    .map(|range| types::AddressRange {
                        start: range.start,
                        end: range.end,
                    })
                    .collect(),
            };
            match extension
                .call_run(&mut store, &command, &invocation)
                .map_err(trap)?
            {
                Ok(message) => Ok(Outcome::Ran(message)),
                Err(message) => Err(Failure::Command(message)),
            }
        }
    }
}

//
// MARK: Manifests
//

// Checks the manifest and converts it to the protocol's form.
fn manifest_of(manifest: extension::ExtensionManifest) -> Result<protocol::Manifest, Failure> {
    let identifier = |text: &str, dots: bool| {
        !text.is_empty()
            && text.len() <= 64
            && text.chars().all(|c| {
                c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || (dots && c == '.')
            })
    };
    if !identifier(&manifest.id, true) {
        return Err(Failure::Manifest(format!(
            "The extension ID {:?} is not 1 to 64 lowercase letters, digits, `-`, and `.`",
            manifest.id
        )));
    }
    let mut commands: Vec<protocol::Command> = Vec::with_capacity(manifest.commands.len());
    for command in manifest.commands {
        if !identifier(&command.id, false) {
            return Err(Failure::Manifest(format!(
                "The command ID {:?} is not 1 to 64 lowercase letters, digits, and `-`",
                command.id
            )));
        }
        if commands.iter().any(|other| other.id == command.id) {
            return Err(Failure::Manifest(format!(
                "The command ID {:?} appears twice",
                command.id
            )));
        }
        commands.push(protocol::Command {
            id: command.id,
            label: command.label,
            description: command.description,
        });
    }
    let mut permissions: Vec<_> = manifest
        .permissions
        .into_iter()
        .map(|permission| match permission {
            types::Permission::EditProject => protocol::Permission::EditProject,
        })
        .collect();
    permissions.sort();
    permissions.dedup();
    Ok(protocol::Manifest {
        api: "0.1.0".into(),
        id: manifest.id,
        name: manifest.name,
        version: manifest.version,
        description: manifest.description,
        permissions,
        commands,
    })
}

//
// MARK: Host calls
//

impl State {
    // Forwards `call` to Kirin. Kirin has no program while it reads a manifest, so the call traps
    // then.
    fn call(&mut self, call: Call) -> wasmtime::Result<Return> {
        if !self.running {
            wasmtime::bail!("{call:?} is not available while Kirin reads the manifest");
        }
        connection::call(call).map_err(|e| wasmtime::format_err!("Kirin stopped answering: {e}"))
    }
}

fn unexpected(answer: Return) -> wasmtime::Error {
    wasmtime::format_err!("Kirin answered with {answer:?}")
}

fn error_of(error: CallError) -> types::Error {
    match error {
        CallError::Denied(protocol::Permission::EditProject) => {
            types::Error::Denied(types::Permission::EditProject)
        }
        CallError::Invalid(reason) => types::Error::Invalid(reason),
    }
}

fn function_of(function: protocol::Function) -> program::Function {
    program::Function {
        entry: function.entry,
        name: function.name,
        extent: types::AddressRange {
            start: function.extent.start,
            end: function.extent.end,
        },
        noreturn: function.noreturn,
    }
}

fn reference_of(reference: protocol::Reference) -> program::Reference {
    use program::ReferenceKind as Kind;
    program::Reference {
        source: reference.source,
        target: reference.target,
        kind: match reference.kind {
            CoreReferenceKind::Call => Kind::Call,
            CoreReferenceKind::Branch => Kind::Branch,
            CoreReferenceKind::ConditionalBranch => Kind::ConditionalBranch,
            CoreReferenceKind::Read => Kind::Read,
            CoreReferenceKind::Write => Kind::Write,
            CoreReferenceKind::Address => Kind::Address,
            CoreReferenceKind::Pointer => Kind::Pointer,
            CoreReferenceKind::Unknown => Kind::Unknown,
        },
    }
}

fn annotation_kind(kind: program::AnnotationKind) -> protocol::AnnotationKind {
    match kind {
        program::AnnotationKind::Name => protocol::AnnotationKind::Name,
        program::AnnotationKind::Comment => protocol::AnnotationKind::Comment,
        program::AnnotationKind::FunctionComment => protocol::AnnotationKind::FunctionComment,
    }
}

impl types::Host for State {}

impl host::Host for State {
    fn log(&mut self, level: host::Level, message: String) -> wasmtime::Result<()> {
        let level = match level {
            host::Level::Debug => protocol::Level::Debug,
            host::Level::Info => protocol::Level::Info,
            host::Level::Warning => protocol::Level::Warning,
            host::Level::Error => protocol::Level::Error,
        };
        connection::send(&Message::Log {
            level,
            text: message,
        });
        Ok(())
    }

    fn progress(&mut self, done: u64, total: u64, message: String) -> wasmtime::Result<()> {
        connection::send(&Message::Progress {
            done,
            total,
            message,
        });
        Ok(())
    }
}

impl program::Host for State {
    fn info(&mut self) -> wasmtime::Result<program::ProgramInfo> {
        match self.call(Call::Info)? {
            Return::Info(info) => Ok(program::ProgramInfo {
                name: info.name,
                architecture: info.architecture,
                language: info.language,
                pointer_size: info.pointer_size,
                big_endian: info.big_endian,
                entry: info.entry,
            }),
            other => Err(unexpected(other)),
        }
    }

    fn regions(&mut self) -> wasmtime::Result<Vec<program::Region>> {
        match self.call(Call::Regions)? {
            Return::Regions(regions) => Ok(regions
                .into_iter()
                .map(|region| program::Region {
                    name: region.name,
                    range: types::AddressRange {
                        start: region.range.start,
                        end: region.range.end,
                    },
                    readable: region.readable,
                    writable: region.writable,
                    executable: region.executable,
                })
                .collect()),
            other => Err(unexpected(other)),
        }
    }

    fn functions(&mut self, start: u64, limit: u32) -> wasmtime::Result<Vec<program::Function>> {
        match self.call(Call::Functions { start, limit })? {
            Return::Functions(functions) => Ok(functions.into_iter().map(function_of).collect()),
            other => Err(unexpected(other)),
        }
    }

    fn function_at(&mut self, address: u64) -> wasmtime::Result<Option<program::Function>> {
        match self.call(Call::FunctionAt(address))? {
            Return::Function(function) => Ok(function.map(function_of)),
            other => Err(unexpected(other)),
        }
    }

    fn instructions(
        &mut self,
        start: u64,
        limit: u32,
    ) -> wasmtime::Result<Vec<program::Instruction>> {
        match self.call(Call::Instructions { start, limit })? {
            Return::Instructions(instructions) => Ok(instructions
                .into_iter()
                .map(|instruction| program::Instruction {
                    address: instruction.address,
                    bytes: instruction.bytes,
                    mnemonic: instruction.mnemonic,
                    operands: instruction.operands,
                })
                .collect()),
            other => Err(unexpected(other)),
        }
    }

    fn read_bytes(
        &mut self,
        range: types::AddressRange,
    ) -> wasmtime::Result<Result<Vec<u8>, types::Error>> {
        match self.call(Call::ReadBytes(range.start..range.end))? {
            Return::Bytes(bytes) => Ok(bytes.map_err(error_of)),
            other => Err(unexpected(other)),
        }
    }

    fn name(&mut self, address: u64) -> wasmtime::Result<Option<String>> {
        match self.call(Call::Name(address))? {
            Return::Text(text) => Ok(text),
            other => Err(unexpected(other)),
        }
    }

    fn annotation(
        &mut self,
        address: u64,
        kind: program::AnnotationKind,
    ) -> wasmtime::Result<Option<String>> {
        match self.call(Call::Annotation(address, annotation_kind(kind)))? {
            Return::Text(text) => Ok(text),
            other => Err(unexpected(other)),
        }
    }

    fn references_to(
        &mut self,
        target: u64,
        limit: u32,
    ) -> wasmtime::Result<Vec<program::Reference>> {
        match self.call(Call::ReferencesTo { target, limit })? {
            Return::References(references) => {
                Ok(references.into_iter().map(reference_of).collect())
            }
            other => Err(unexpected(other)),
        }
    }

    fn references_from(&mut self, source: u64) -> wasmtime::Result<Vec<program::Reference>> {
        match self.call(Call::ReferencesFrom(source))? {
            Return::References(references) => {
                Ok(references.into_iter().map(reference_of).collect())
            }
            other => Err(unexpected(other)),
        }
    }
}

impl project::Host for State {
    fn set_annotation(
        &mut self,
        address: u64,
        kind: program::AnnotationKind,
        value: String,
    ) -> wasmtime::Result<Result<(), types::Error>> {
        let call = Call::SetAnnotation {
            address,
            kind: annotation_kind(kind),
            value,
        };
        match self.call(call)? {
            Return::Edited(result) => Ok(result.map_err(error_of)),
            other => Err(unexpected(other)),
        }
    }
}
