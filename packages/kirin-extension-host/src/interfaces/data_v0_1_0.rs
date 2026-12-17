//! Adapter for `kirin:extension/data@0.1.0`.

use crate::{
    State,
    interfaces::{common_v0_1_0::error_of, unexpected},
    worlds::v0_1_0::kirin::extension::{common, data},
};
use kirin_extension_protocol::{Call, Return, data as proto};

fn scalar_to_proto(s: data::Scalar) -> proto::Scalar {
    match s {
        data::Scalar::Uint8 => proto::Scalar::U8,
        data::Scalar::Uint16 => proto::Scalar::U16,
        data::Scalar::Uint32 => proto::Scalar::U32,
        data::Scalar::Uint64 => proto::Scalar::U64,
        data::Scalar::Int8 => proto::Scalar::I8,
        data::Scalar::Int16 => proto::Scalar::I16,
        data::Scalar::Int32 => proto::Scalar::I32,
        data::Scalar::Int64 => proto::Scalar::I64,
        data::Scalar::Float32 => proto::Scalar::F32,
        data::Scalar::Float64 => proto::Scalar::F64,
        data::Scalar::Pointer => proto::Scalar::Pointer,
    }
}

fn scalar_from_proto(s: proto::Scalar) -> data::Scalar {
    match s {
        proto::Scalar::U8 => data::Scalar::Uint8,
        proto::Scalar::U16 => data::Scalar::Uint16,
        proto::Scalar::U32 => data::Scalar::Uint32,
        proto::Scalar::U64 => data::Scalar::Uint64,
        proto::Scalar::I8 => data::Scalar::Int8,
        proto::Scalar::I16 => data::Scalar::Int16,
        proto::Scalar::I32 => data::Scalar::Int32,
        proto::Scalar::I64 => data::Scalar::Int64,
        proto::Scalar::F32 => data::Scalar::Float32,
        proto::Scalar::F64 => data::Scalar::Float64,
        proto::Scalar::Pointer => data::Scalar::Pointer,
    }
}

fn encoding_to_proto(e: data::StringEncoding) -> proto::StringEncoding {
    match e {
        data::StringEncoding::Ascii => proto::StringEncoding::Ascii,
        data::StringEncoding::Utf8 => proto::StringEncoding::Utf8,
        data::StringEncoding::Utf16 => proto::StringEncoding::Utf16,
        data::StringEncoding::Utf32 => proto::StringEncoding::Utf32,
    }
}

fn encoding_from_proto(e: proto::StringEncoding) -> data::StringEncoding {
    match e {
        proto::StringEncoding::Ascii => data::StringEncoding::Ascii,
        proto::StringEncoding::Utf8 => data::StringEncoding::Utf8,
        proto::StringEncoding::Utf16 => data::StringEncoding::Utf16,
        proto::StringEncoding::Utf32 => data::StringEncoding::Utf32,
    }
}

fn data_type_to_proto(dt: data::DataType) -> proto::DataType {
    match dt {
        data::DataType::Scalar(s) => proto::DataType::Scalar(scalar_to_proto(s)),
        data::DataType::Array(a) => proto::DataType::Array(proto::ArrayType {
            element: scalar_to_proto(a.element),
            count: a.count,
        }),
        data::DataType::StringData(e) => proto::DataType::StringData(encoding_to_proto(e)),
        data::DataType::Typed(t) => proto::DataType::Typed(proto::TypedData {
            type_name: t.type_name,
            count: t.count,
        }),
    }
}

fn data_type_from_proto(dt: proto::DataType) -> data::DataType {
    match dt {
        proto::DataType::Scalar(s) => data::DataType::Scalar(scalar_from_proto(s)),
        proto::DataType::Array(a) => data::DataType::Array(data::ArrayType {
            element: scalar_from_proto(a.element),
            count: a.count,
        }),
        proto::DataType::StringData(e) => data::DataType::StringData(encoding_from_proto(e)),
        proto::DataType::Typed(t) => data::DataType::Typed(data::TypedData {
            type_name: t.type_name,
            count: t.count,
        }),
    }
}

fn classification_to_proto(c: data::Classification) -> proto::Classification {
    match c {
        data::Classification::Code => proto::Classification::Code,
        data::Classification::Undefined => proto::Classification::Undefined,
        data::Classification::Data(dt) => proto::Classification::Data(data_type_to_proto(dt)),
    }
}

fn classification_from_proto(c: proto::Classification) -> data::Classification {
    match c {
        proto::Classification::Code => data::Classification::Code,
        proto::Classification::Undefined => data::Classification::Undefined,
        proto::Classification::Data(dt) => data::Classification::Data(data_type_from_proto(dt)),
    }
}

fn classified_range_from_proto(r: proto::ClassifiedRange) -> data::ClassifiedRange {
    data::ClassifiedRange {
        range: common::AddressRange {
            start: r.range.start,
            end: r.range.end,
        },
        kind: classification_from_proto(r.kind),
    }
}

impl data::Host for State {
    fn classifications(
        &mut self,
        start: u64,
        limit: u32,
    ) -> wasmtime::Result<Vec<data::ClassifiedRange>> {
        match self.call(Call::Data(proto::Call::Classifications { start, limit }))? {
            Return::Data(proto::Return::Classifications(ranges)) => Ok(ranges
                .into_iter()
                .map(classified_range_from_proto)
                .collect()),
            other => Err(unexpected(other)),
        }
    }

    fn classification_at(
        &mut self,
        address: u64,
    ) -> wasmtime::Result<Option<data::ClassifiedRange>> {
        match self.call(Call::Data(proto::Call::ClassificationAt(address)))? {
            Return::Data(proto::Return::Classification(range)) => {
                Ok(range.map(classified_range_from_proto))
            }
            other => Err(unexpected(other)),
        }
    }

    fn classify(
        &mut self,
        range: common::AddressRange,
        kind: data::Classification,
    ) -> wasmtime::Result<Result<(), common::Error>> {
        match self.call(Call::Data(proto::Call::Classify {
            range: range.start..range.end,
            kind: classification_to_proto(kind),
        }))? {
            Return::Data(proto::Return::Classified(res)) => Ok(res.map_err(error_of)),
            other => Err(unexpected(other)),
        }
    }

    fn define_data(
        &mut self,
        address: u64,
        kind: data::DataType,
    ) -> wasmtime::Result<Result<common::AddressRange, common::Error>> {
        match self.call(Call::Data(proto::Call::DefineData {
            address,
            kind: data_type_to_proto(kind),
        }))? {
            Return::Data(proto::Return::Defined(res)) => Ok(res
                .map(|r| common::AddressRange {
                    start: r.start,
                    end: r.end,
                })
                .map_err(error_of)),
            other => Err(unexpected(other)),
        }
    }

    fn items(&mut self, start: u64, limit: u32) -> wasmtime::Result<Vec<data::DefinedData>> {
        match self.call(Call::Data(proto::Call::Items { start, limit }))? {
            Return::Data(proto::Return::Items(items)) => Ok(items
                .into_iter()
                .map(|item| data::DefinedData {
                    address: item.address,
                    length: item.length,
                    label: item.label,
                    display: item.display,
                })
                .collect()),
            other => Err(unexpected(other)),
        }
    }

    fn item_at(&mut self, address: u64) -> wasmtime::Result<Option<data::DefinedData>> {
        match self.call(Call::Data(proto::Call::ItemAt(address)))? {
            Return::Data(proto::Return::Item(item)) => Ok(item.map(|item| data::DefinedData {
                address: item.address,
                length: item.length,
                label: item.label,
                display: item.display,
            })),
            other => Err(unexpected(other)),
        }
    }
}
