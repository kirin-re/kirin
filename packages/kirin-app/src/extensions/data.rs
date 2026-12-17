//! Service for the `data` extension API interface.

use crate::{
    extensions::session::{PAGE, Session},
    knowledge::{Classification as CoreClassification, ClassifiedRange as CoreClassifiedRange},
};
use kirin_core::{
    data::{DataType as CoreDataType, Encoding as CoreEncoding, Scalar as CoreScalar},
    types::TypeTable,
};
use kirin_extension_protocol::{
    CallError, Permission,
    data::{
        ArrayType, Call, Classification, ClassifiedRange, DataType, DefinedData, Return, Scalar,
        StringEncoding, TypedData,
    },
};

impl Session<'_> {
    pub(crate) fn answer_data(&mut self, call: Call) -> Return {
        match call {
            Call::Classifications { start, limit } => {
                let table = self.knowledge.types_with_batch(self.program, &self.batch);
                let ranges = self
                    .knowledge
                    .classifications_with_batch(self.program, &self.batch)
                    .unwrap_or_default();
                let page = ranges
                    .into_iter()
                    .filter(|r| r.range.start >= start)
                    .take(limit.min(PAGE) as usize)
                    .filter_map(|r| proto_classified_range(&table, r))
                    .collect();
                Return::Classifications(page)
            }
            Call::ClassificationAt(address) => {
                let table = self.knowledge.types_with_batch(self.program, &self.batch);
                let ranges = self
                    .knowledge
                    .classifications_with_batch(self.program, &self.batch)
                    .unwrap_or_default();
                let found = ranges
                    .into_iter()
                    .find(|r| r.range.contains(&address))
                    .and_then(|r| proto_classified_range(&table, r));
                Return::Classification(found)
            }
            Call::Classify { range, kind } => {
                if !self.has_permission(Permission::EditProject) {
                    return Return::Classified(Err(CallError::Denied(Permission::EditProject)));
                }
                let table = self.knowledge.types_with_batch(self.program, &self.batch);
                let core_kind = match core_classification(&table, kind) {
                    Ok(k) => k,
                    Err(msg) => return Return::Classified(Err(CallError::Invalid(msg))),
                };
                match self.knowledge.batch_classify(
                    &mut self.batch,
                    self.program,
                    &[range],
                    Some(core_kind),
                ) {
                    Ok(()) => Return::Classified(Ok(())),
                    Err(msg) => Return::Classified(Err(CallError::Invalid(msg))),
                }
            }
            Call::DefineData { address, kind } => {
                if !self.has_permission(Permission::EditProject) {
                    return Return::Defined(Err(CallError::Denied(Permission::EditProject)));
                }
                if matches!(kind, DataType::StringData(_)) {
                    return Return::Defined(Err(CallError::Invalid(
                        "define-data cannot determine string length; use classify with an explicit range"
                           .into(),
                    )));
                }
                let table = self.knowledge.types_with_batch(self.program, &self.batch);
                let core_dt = match core_data_type(&table, kind) {
                    Ok(dt) => dt,
                    Err(msg) => return Return::Defined(Err(CallError::Invalid(msg))),
                };
                let Some(size) = core_dt.unit(self.program.layout, &table) else {
                    return Return::Defined(Err(CallError::Invalid(
                        "data type has no fixed size under this program's layout".into(),
                    )));
                };
                let Some(end) = address.checked_add(size) else {
                    return Return::Defined(Err(CallError::Invalid(
                        "data range overflows address space".into(),
                    )));
                };
                let range = address..end;
                match self.knowledge.batch_classify(
                    &mut self.batch,
                    self.program,
                    std::slice::from_ref(&range),
                    Some(CoreClassification::Data(core_dt)),
                ) {
                    Ok(()) => Return::Defined(Ok(range)),
                    Err(msg) => Return::Defined(Err(CallError::Invalid(msg))),
                }
            }
            Call::Items { start, limit } => {
                let pos = self.program.data.partition_point(|d| d.address < start);
                let items = self.program.data[pos..]
                    .iter()
                    .take(limit.min(PAGE) as usize)
                    .map(|d| DefinedData {
                        address: d.address,
                        length: d.bytes.len() as u64,
                        label: self.name(d.address).unwrap_or_else(|| d.label.clone()),
                        display: d.display.clone(),
                    })
                    .collect();
                Return::Items(items)
            }
            Call::ItemAt(address) => {
                let item = self.program.data_at(address).map(|d| DefinedData {
                    address: d.address,
                    length: d.bytes.len() as u64,
                    label: self.name(d.address).unwrap_or_else(|| d.label.clone()),
                    display: d.display.clone(),
                });
                Return::Item(item)
            }
        }
    }
}

fn core_scalar(s: Scalar) -> CoreScalar {
    match s {
        Scalar::U8 => CoreScalar::Unsigned(1),
        Scalar::U16 => CoreScalar::Unsigned(2),
        Scalar::U32 => CoreScalar::Unsigned(4),
        Scalar::U64 => CoreScalar::Unsigned(8),
        Scalar::I8 => CoreScalar::Signed(1),
        Scalar::I16 => CoreScalar::Signed(2),
        Scalar::I32 => CoreScalar::Signed(4),
        Scalar::I64 => CoreScalar::Signed(8),
        Scalar::F32 => CoreScalar::Float(4),
        Scalar::F64 => CoreScalar::Float(8),
        Scalar::Pointer => CoreScalar::Pointer,
    }
}

fn proto_scalar(s: CoreScalar) -> Option<Scalar> {
    match s {
        CoreScalar::Unsigned(1) => Some(Scalar::U8),
        CoreScalar::Unsigned(2) => Some(Scalar::U16),
        CoreScalar::Unsigned(4) => Some(Scalar::U32),
        CoreScalar::Unsigned(8) => Some(Scalar::U64),
        CoreScalar::Signed(1) => Some(Scalar::I8),
        CoreScalar::Signed(2) => Some(Scalar::I16),
        CoreScalar::Signed(4) => Some(Scalar::I32),
        CoreScalar::Signed(8) => Some(Scalar::I64),
        CoreScalar::Float(4) => Some(Scalar::F32),
        CoreScalar::Float(8) => Some(Scalar::F64),
        CoreScalar::Pointer => Some(Scalar::Pointer),
        _ => None,
    }
}

fn core_encoding(e: StringEncoding) -> CoreEncoding {
    match e {
        StringEncoding::Ascii => CoreEncoding::Ascii,
        StringEncoding::Utf8 => CoreEncoding::Utf8,
        StringEncoding::Utf16 => CoreEncoding::Utf16,
        StringEncoding::Utf32 => CoreEncoding::Utf32,
    }
}

fn proto_encoding(e: CoreEncoding) -> StringEncoding {
    match e {
        CoreEncoding::Ascii => StringEncoding::Ascii,
        CoreEncoding::Utf8 => StringEncoding::Utf8,
        CoreEncoding::Utf16 => StringEncoding::Utf16,
        CoreEncoding::Utf32 => StringEncoding::Utf32,
    }
}

fn core_data_type(table: &TypeTable, dt: DataType) -> Result<CoreDataType, String> {
    match dt {
        DataType::Scalar(s) => Ok(CoreDataType::Scalar(core_scalar(s))),
        DataType::Array(a) => {
            if a.count == 0 {
                return Err("array count must be at least 1".into());
            }
            Ok(CoreDataType::Array {
                element: core_scalar(a.element),
                count: a.count,
            })
        }
        DataType::StringData(e) => Ok(CoreDataType::String(core_encoding(e))),
        DataType::Typed(t) => {
            if t.count == 0 {
                return Err("typed data count must be at least 1".into());
            }
            let Some(id) = table.by_name(&t.type_name) else {
                return Err(format!("unknown type `{}`", t.type_name));
            };
            Ok(CoreDataType::Typed { id, count: t.count })
        }
    }
}

fn core_classification(
    table: &TypeTable,
    kind: Classification,
) -> Result<CoreClassification, String> {
    match kind {
        Classification::Code => Ok(CoreClassification::Code),
        Classification::Undefined => Ok(CoreClassification::Undefined),
        Classification::Data(dt) => Ok(CoreClassification::Data(core_data_type(table, dt)?)),
    }
}

fn proto_classified_range(
    table: &TypeTable,
    entry: CoreClassifiedRange,
) -> Option<ClassifiedRange> {
    let kind = match entry.classification {
        CoreClassification::Code => Classification::Code,
        CoreClassification::Undefined => Classification::Undefined,
        CoreClassification::Data(dt) => {
            let proto_dt = match dt {
                CoreDataType::Scalar(s) => DataType::Scalar(proto_scalar(s)?),
                CoreDataType::Array { element, count } => DataType::Array(ArrayType {
                    element: proto_scalar(element)?,
                    count,
                }),
                CoreDataType::String(e) => DataType::StringData(proto_encoding(e)),
                CoreDataType::Typed { id, count } => DataType::Typed(TypedData {
                    type_name: table.get(id)?.name.clone(),
                    count,
                }),
            };
            Classification::Data(proto_dt)
        }
    };
    Some(ClassifiedRange {
        range: entry.range,
        kind,
    })
}
