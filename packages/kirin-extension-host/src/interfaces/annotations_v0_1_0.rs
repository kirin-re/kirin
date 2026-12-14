//! Adapter for `kirin:extension/annotations@0.1.0`.

use crate::{
    State,
    interfaces::{common_v0_1_0::error_of, unexpected},
    worlds::v0_1_0::kirin::extension::{annotations, common},
};
use kirin_extension_protocol::{Call, Return, annotations as proto};

fn annotation_kind(kind: annotations::AnnotationKind) -> proto::AnnotationKind {
    match kind {
        annotations::AnnotationKind::Name => proto::AnnotationKind::Name,
        annotations::AnnotationKind::Comment => proto::AnnotationKind::Comment,
        annotations::AnnotationKind::FunctionComment => proto::AnnotationKind::FunctionComment,
    }
}

impl annotations::Host for State {
    fn annotation(
        &mut self,
        address: u64,
        kind: annotations::AnnotationKind,
    ) -> wasmtime::Result<Option<String>> {
        match self.call(Call::Annotations(proto::Call::Annotation {
            address,
            kind: annotation_kind(kind),
        }))? {
            Return::Annotations(proto::Return::Annotation(text)) => Ok(text),
            other => Err(unexpected(other)),
        }
    }

    fn set_annotation(
        &mut self,
        address: u64,
        kind: annotations::AnnotationKind,
        value: String,
    ) -> wasmtime::Result<Result<(), common::Error>> {
        match self.call(Call::Annotations(proto::Call::SetAnnotation {
            address,
            kind: annotation_kind(kind),
            value,
        }))? {
            Return::Annotations(proto::Return::Edited(result)) => Ok(result.map_err(error_of)),
            other => Err(unexpected(other)),
        }
    }
}
