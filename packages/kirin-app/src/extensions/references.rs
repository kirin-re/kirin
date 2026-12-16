//! Service for the `references` extension API interface.

use crate::extensions::session::{PAGE, Session};
use kirin_extension_protocol::references::{Call, Reference, Return};

impl Session<'_> {
    pub(crate) fn answer_references(&mut self, call: Call) -> Return {
        match call {
            Call::ReferencesTo {
                target,
                start,
                limit,
            } => {
                let incoming = self.references.incoming(target);
                let first = incoming.partition_point(|r| r.source < start);
                Return::References(
                    incoming[first..]
                        .iter()
                        .take(limit.min(PAGE) as usize)
                        .map(reference_of)
                        .collect(),
                )
            }
            Call::ReferencesFrom(source) => Return::References(
                self.references
                    .containing(source)
                    .iter()
                    .map(reference_of)
                    .collect(),
            ),
        }
    }
}

fn reference_of(reference: &crate::references::Reference) -> Reference {
    Reference {
        source: reference.source,
        target: reference.target,
        kind: reference.kind,
    }
}
