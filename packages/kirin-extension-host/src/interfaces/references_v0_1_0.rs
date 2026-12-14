//! Adapter for `kirin:extension/references@0.1.0`.

use crate::{State, interfaces::unexpected, worlds::v0_1_0::kirin::extension::references};
use kirin_core::program::ReferenceKind as CoreReferenceKind;
use kirin_extension_protocol::{Call, Return, references as proto};

fn reference_of(reference: proto::Reference) -> references::Reference {
    use references::ReferenceKind as Kind;
    references::Reference {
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

impl references::Host for State {
    fn references_to(
        &mut self,
        target: u64,
        start: u64,
        limit: u32,
    ) -> wasmtime::Result<Vec<references::Reference>> {
        match self.call(Call::References(proto::Call::ReferencesTo {
            target,
            start,
            limit,
        }))? {
            Return::References(proto::Return::References(references)) => {
                Ok(references.into_iter().map(reference_of).collect())
            }
            other => Err(unexpected(other)),
        }
    }

    fn references_from(&mut self, source: u64) -> wasmtime::Result<Vec<references::Reference>> {
        match self.call(Call::References(proto::Call::ReferencesFrom(source)))? {
            Return::References(proto::Return::References(references)) => {
                Ok(references.into_iter().map(reference_of).collect())
            }
            other => Err(unexpected(other)),
        }
    }
}
