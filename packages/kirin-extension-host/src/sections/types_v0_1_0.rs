//! Adapter for `kirin:extension/types@0.1.0` (RFC 0013).

use crate::{
    State,
    sections::{common_v0_1_0::error_of, unexpected},
    worlds::v0_1_0::kirin::extension::{common, types},
};
use kirin_extension_protocol::{Call, Return, types as proto};

fn kind_of(kind: proto::TypeKind) -> types::TypeKind {
    match kind {
        proto::TypeKind::Struct => types::TypeKind::StructType,
        proto::TypeKind::Union => types::TypeKind::UnionType,
        proto::TypeKind::Enum => types::TypeKind::EnumType,
        proto::TypeKind::Typedef => types::TypeKind::TypedefType,
        proto::TypeKind::Function => types::TypeKind::FunctionType,
    }
}

fn summary_of(s: proto::TypeSummary) -> types::TypeSummary {
    types::TypeSummary {
        name: s.name,
        kind: kind_of(s.kind),
        size: s.size,
        align: s.align,
    }
}

fn field_of(f: proto::StructField) -> types::StructField {
    types::StructField {
        name: f.name,
        offset: f.offset,
        size: f.size,
        type_name: f.type_name,
        comment: f.comment,
    }
}

fn record_body_of(b: proto::RecordBody) -> types::RecordBody {
    types::RecordBody {
        size: b.size,
        fields: b.fields.into_iter().map(field_of).collect(),
    }
}

fn body_of(body: proto::TypeBody) -> types::TypeBody {
    match body {
        proto::TypeBody::Struct(r) => types::TypeBody::StructType(record_body_of(r)),
        proto::TypeBody::Union(r) => types::TypeBody::UnionType(record_body_of(r)),
        proto::TypeBody::Enum(e) => types::TypeBody::EnumType(types::EnumBody {
            size: e.size,
            signed: e.signed,
            is_flags: e.flags,
            members: e
                .members
                .into_iter()
                .map(|m| types::EnumMember {
                    name: m.name,
                    value: m.value,
                    comment: m.comment,
                })
                .collect(),
        }),
        proto::TypeBody::Typedef(t) => types::TypeBody::TypedefType(t),
        proto::TypeBody::Function(f) => types::TypeBody::FunctionType(f),
    }
}

fn definition_of(d: proto::TypeDefinition) -> types::TypeDefinition {
    types::TypeDefinition {
        name: d.name,
        size: d.size,
        align: d.align,
        comment: d.comment,
        body: body_of(d.body),
        c_source: d.c_source,
    }
}

impl types::Host for State {
    fn types(&mut self, after: String, limit: u32) -> wasmtime::Result<Vec<types::TypeSummary>> {
        match self.call(Call::Types(proto::Call::Types { after, limit }))? {
            Return::Types(proto::Return::Types(list)) => {
                Ok(list.into_iter().map(summary_of).collect())
            }
            other => Err(unexpected(other)),
        }
    }

    fn get_type(&mut self, name: String) -> wasmtime::Result<Option<types::TypeDefinition>> {
        match self.call(Call::Types(proto::Call::GetType(name)))? {
            Return::Types(proto::Return::Type(def)) => Ok(def.map(definition_of)),
            other => Err(unexpected(other)),
        }
    }

    fn define_types(
        &mut self,
        c_source: String,
    ) -> wasmtime::Result<Result<Vec<String>, common::Error>> {
        match self.call(Call::Types(proto::Call::DefineTypes(c_source)))? {
            Return::Types(proto::Return::Defined(res)) => Ok(res.map_err(error_of)),
            other => Err(unexpected(other)),
        }
    }

    fn remove_type(&mut self, name: String) -> wasmtime::Result<Result<(), common::Error>> {
        match self.call(Call::Types(proto::Call::RemoveType(name)))? {
            Return::Types(proto::Return::Removed(res)) => Ok(res.map_err(error_of)),
            other => Err(unexpected(other)),
        }
    }
}
