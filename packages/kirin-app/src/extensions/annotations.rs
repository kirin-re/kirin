//! Service for the `annotations` extension API interface.

use crate::{extensions::session::Session, knowledge::Property};
use kirin_extension_protocol::{
    CallError, Permission,
    annotations::{AnnotationKind, Call, Return},
};

impl Session<'_> {
    pub(crate) fn answer_annotations(&mut self, call: Call) -> Return {
        match call {
            Call::Annotation { address, kind } => {
                let location = self.program.location(address);
                let property = property(kind);
                let value = match self.batch.value(&location, property) {
                    Some(staged) => staged,
                    None => self.knowledge.value(&location, property),
                };
                Return::Annotation(value.map(str::to_owned))
            }
            Call::SetAnnotation {
                address,
                kind,
                value,
            } => Return::Edited(if self.has_permission(Permission::EditProject) {
                self.knowledge
                    .batch_annotation(
                        &mut self.batch,
                        self.program,
                        self.program.location(address),
                        property(kind),
                        value,
                    )
                    .map_err(CallError::Invalid)
            } else {
                Err(CallError::Denied(Permission::EditProject))
            }),
        }
    }
}

fn property(kind: AnnotationKind) -> Property {
    match kind {
        AnnotationKind::Name => Property::Name,
        AnnotationKind::Comment => Property::Comment,
        AnnotationKind::FunctionComment => Property::FunctionComment,
    }
}
