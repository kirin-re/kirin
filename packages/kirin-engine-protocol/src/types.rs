//! Types in the form the engine installs them, and their encoding from a [`TypeTable`].
//!
//! The engine reads C declarations for names and enumerations, and an exact layout for
//! each structure and union, since C text cannot place every field where Kirin has it.

use kirin_core::data::{DataLayout, Scalar};
use kirin_core::types::{
    DEPTH, Spelling, TypeDef, TypeExpr, TypeId, TypeKind, TypeTable, enum_value, scalar_name,
};
use serde::{Deserialize, Serialize};

/// Types in the form the engine installs them, as built by [`EngineTypes::build`].
///
/// Holds C declarations, and records described by their exact layout.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EngineTypes {
    pub declarations: Vec<String>,
    pub records: Vec<EngineRecord>,
}

/// Structure or union layout sent to the engine.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EngineRecord {
    /// Name of the record in C.
    pub name: String,

    /// If true, the fields overlap as in a C union.
    pub union: bool,
    pub size: u64,
    pub align: u64,
    pub fields: Vec<EngineField>,
    pub bits: Vec<EngineBits>,
}

/// Field of an [`EngineRecord`].
///
/// `ty` is a C declaration of a placeholder name, such as `struct node *_`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EngineField {
    pub name: String,
    pub ty: String,
    pub offset: u64,
}

/// Bit-field of an [`EngineRecord`].
///
/// The storage unit is `size` bytes at `offset`, and the field holds bits
/// `lsb..lsb + width` of the value of that unit.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct EngineBits {
    pub name: String,
    pub ty: String,
    pub offset: u64,
    pub size: u64,
    pub lsb: u32,
    pub width: u32,
}

impl EngineTypes {
    /// Returns the types the engine needs for `roots`, in the order it installs them.
    ///
    /// C declarations (forward declarations and enumerations) come first. Record layouts
    /// follow, each after the records it holds by value.
    ///
    /// `engine_has` reports a record the engine already holds exactly. When Kirin could
    /// only approximate such a record, the layout of the engine is the better one, so
    /// only a forward declaration is sent. A record that an installed record holds by
    /// value is still sent, since the engine could not complete the holder otherwise.
    ///
    /// # Returns
    ///
    /// Returns the engine types, and the records that could only be approximated with
    /// the reason for each.
    pub fn build(
        table: &TypeTable,
        roots: &[TypeId],
        layout: DataLayout,
        engine_has: &dyn Fn(TypeId) -> bool,
    ) -> (Self, Vec<(TypeId, String)>) {
        let ids = table.closure(roots);
        let mut out = EngineTypes::default();
        let mut approximated = Vec::new();
        let records: Vec<TypeId> = ids
            .iter()
            .copied()
            .filter(|id| {
                matches!(
                    table.get(*id).map(|d| &d.kind),
                    Some(TypeKind::Struct { .. } | TypeKind::Union { .. })
                )
            })
            .collect();

        // Records left to the engine: approximated ones it holds exactly,
        // unless a record that is installed holds one by value, which the
        // engine could not then complete.
        let mut skipped: std::collections::BTreeSet<TypeId> = records
            .iter()
            .copied()
            .filter(|id| engine_has(*id) && !record(table, *id, layout).1.is_empty())
            .collect();

        loop {
            let mut needed = Vec::new();

            for id in records.iter().filter(|id| !skipped.contains(id)) {
                if let Some(TypeKind::Struct { fields, .. } | TypeKind::Union { fields, .. }) =
                    table.get(*id).map(|d| &d.kind)
                {
                    for field in fields {
                        by_value(table, &field.ty, &mut needed, 0);
                    }
                }
            }
            let before = skipped.len();

            for id in needed {
                skipped.remove(&id);
            }
            if skipped.len() == before {
                break;
            }
        }

        // Forward declarations: opaque names, and the records the engine
        // keeps, which the installed types may point at.
        for id in &ids {
            let Some(def) = table.get(*id) else { continue };

            match def.kind {
                TypeKind::Opaque { .. } => out.declarations.push(format!("struct {};", def.name)),
                TypeKind::Struct { .. } if skipped.contains(id) => {
                    out.declarations.push(format!("struct {};", def.name))
                }
                TypeKind::Union { .. } if skipped.contains(id) => {
                    out.declarations.push(format!("union {};", def.name))
                }
                _ => {}
            }
        }

        for id in &ids {
            if let Some(TypeDef {
                name,
                kind:
                    TypeKind::Enum {
                        size,
                        signed,
                        members,
                        ..
                    },
                ..
            }) = table.get(*id)
            {
                let underlying = scalar_name(
                    if *signed {
                        Scalar::Signed(*size)
                    } else {
                        Scalar::Unsigned(*size)
                    },
                    Spelling::Engine,
                );
                let members: Vec<_> = members
                    .iter()
                    .map(|m| format!("{} = {}", m.name, enum_value(m.value)))
                    .collect();
                out.declarations.push(format!(
                    "enum {name} : {underlying} {{ {} }};",
                    members.join(", ")
                ));
            }
        }

        // Record layouts in by-value dependency order.
        let mut done = std::collections::BTreeSet::new();
        #[allow(clippy::too_many_arguments)]
        fn visit(
            table: &TypeTable,
            id: TypeId,
            layout: DataLayout,
            done: &mut std::collections::BTreeSet<TypeId>,
            out: &mut EngineTypes,
            approximated: &mut Vec<(TypeId, String)>,
            skipped: &std::collections::BTreeSet<TypeId>,
            depth: usize,
        ) {
            if depth > DEPTH || !done.insert(id) {
                return;
            }
            let Some(def) = table.get(id) else { return };
            let (TypeKind::Struct { fields, .. } | TypeKind::Union { fields, .. }) = &def.kind
            else {
                return;
            };

            for field in fields {
                let mut named = Vec::new();
                by_value(table, &field.ty, &mut named, 0);

                for dependency in named {
                    visit(
                        table,
                        dependency,
                        layout,
                        done,
                        out,
                        approximated,
                        skipped,
                        depth + 1,
                    );
                }
            }

            if skipped.contains(&id) {
                return;
            }
            let (record, notes) = record(table, id, layout);

            if !notes.is_empty() {
                approximated.push((id, notes.join("; ")));
            }
            out.records.push(record);
        }
        fn by_value(table: &TypeTable, ty: &TypeExpr, out: &mut Vec<TypeId>, depth: usize) {
            if depth > DEPTH {
                return;
            }
            match ty {
                TypeExpr::Array(element, _) => by_value(table, element, out, depth + 1),
                TypeExpr::Named(id) => match table.get(*id).map(|d| &d.kind) {
                    Some(TypeKind::Typedef(target)) => by_value(table, target, out, depth + 1),
                    Some(TypeKind::Struct { .. } | TypeKind::Union { .. }) => out.push(*id),
                    _ => {}
                },
                _ => {}
            }
        }

        for id in &ids {
            visit(
                table,
                *id,
                layout,
                &mut done,
                &mut out,
                &mut approximated,
                &skipped,
                0,
            );
        }

        (out, approximated)
    }
}

// Returns the layout of one record for the engine, with notes for what it leaves out.
//
// Every field is placed at its offset, each bit-field in its storage unit, together
// with the size and the alignment the record can have. The engine cannot hold these,
// so they are left out and reported in the notes:
//
// - Overlapping fields.
// - Flexible array members.
// - Bit-fields in unions or outside their unit.
fn record(table: &TypeTable, id: TypeId, layout: DataLayout) -> (EngineRecord, Vec<String>) {
    let def = table.get(id).expect("caller checked");

    let (union, size, fields) = match &def.kind {
        TypeKind::Struct { size, fields } => (false, *size, fields),
        TypeKind::Union { size, fields } => (true, *size, fields),
        _ => unreachable!(),
    };

    // Its alignment divides its size: the largest field alignment that
    // does (a packed record's is 1).
    let limit = 1u64 << size.max(1).trailing_zeros().min(4);
    let align = fields
        .iter()
        .map(|f| table.align_of(&f.ty, layout))
        .max()
        .unwrap_or(1)
        .min(limit)
        .max(1);
    let mut record = EngineRecord {
        name: def.name.clone(),
        union,
        size,
        align,
        fields: Vec::new(),
        bits: Vec::new(),
    };
    let mut notes = Vec::new();
    let mut order: Vec<_> = fields.iter().collect();
    order.sort_by_key(|f| (f.offset, f.bits.map(|b| b.start)));
    let mut end = 0u64;

    for field in order {
        let field_size = table.size_of(&field.ty, layout).unwrap_or(1);
        let ty = table.declare(&field.ty, "_", Spelling::Engine);
        if matches!(field.ty, TypeExpr::Array(_, 0)) {
            // The engine reads neither `[]` nor `[0]`.
            notes.push(format!("flexible array {} is left out", field.name));
            continue;
        }
        if let Some(bits) = field.bits {
            let start = u32::from(bits.start);
            let width = u32::from(bits.width);
            if union || width == 0 || u64::from(start + width) > field_size * 8 {
                notes.push(format!("bit field {} is left out", field.name));
                continue;
            }
            record.bits.push(EngineBits {
                name: field.name.clone(),
                ty,
                offset: field.offset,
                size: field_size,
                lsb: start,
                width,
            });
            end = end.max(field.offset + field_size);
            continue;
        }
        if !union && field.offset < end {
            notes.push(format!(
                "{} overlaps the field before it and is left out",
                field.name
            ));
            continue;
        }
        record.fields.push(EngineField {
            name: field.name.clone(),
            ty,
            offset: if union { 0 } else { field.offset },
        });
        end = if union {
            end.max(field_size)
        } else {
            field.offset + field_size
        };
    }

    (record, notes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kirin_core::types::{Bits, EnumMember, Field, Provenance};

    const LP64: DataLayout = DataLayout {
        pointer_bytes: 8,
        big_endian: false,
    };

    fn field(offset: u64, name: &str, ty: TypeExpr) -> Field {
        Field {
            offset,
            name: name.into(),
            ty,
            comment: String::new(),
            bits: None,
        }
    }

    fn bit_field(offset: u64, name: &str, start: u8, width: u8) -> Field {
        Field {
            bits: Some(Bits { start, width }),
            ..field(offset, name, TypeExpr::Scalar(Scalar::Unsigned(4)))
        }
    }

    fn def(name: &str, kind: TypeKind) -> TypeDef {
        TypeDef {
            name: name.into(),
            kind,
            comment: String::new(),
            provenance: Provenance::User,
        }
    }

    // Builds `struct Node` with a pointer to itself and two bit-fields, `enum Color`, and
    // `struct List`, which holds two nodes and a color by value.
    fn table() -> TypeTable {
        let mut table = TypeTable::default();
        let node = TypeId(1);
        table.insert(
            node,
            def(
                "Node",
                TypeKind::Struct {
                    size: 0x20,
                    fields: vec![
                        field(
                            0,
                            "next",
                            TypeExpr::Pointer(Box::new(TypeExpr::Named(node))),
                        ),
                        field(8, "value", TypeExpr::Scalar(Scalar::Unsigned(4))),
                        field(0x10, "name", TypeExpr::Array(Box::new(TypeExpr::Char), 8)),
                        bit_field(0x18, "kind", 0, 3),
                        bit_field(0x18, "dirty", 3, 1),
                    ],
                },
            ),
        );
        table.insert(
            TypeId(2),
            def(
                "Color",
                TypeKind::Enum {
                    size: 1,
                    signed: false,
                    flags: false,
                    members: vec![EnumMember {
                        name: "RED".into(),
                        value: 1,
                        comment: String::new(),
                    }],
                },
            ),
        );
        table.insert(
            TypeId(3),
            def(
                "List",
                TypeKind::Struct {
                    size: 0x48,
                    fields: vec![
                        field(
                            0,
                            "nodes",
                            TypeExpr::Array(Box::new(TypeExpr::Named(node)), 2),
                        ),
                        field(0x40, "color", TypeExpr::Named(TypeId(2))),
                        field(0x44, "count", TypeExpr::Scalar(Scalar::Signed(4))),
                    ],
                },
            ),
        );
        table
    }

    #[test]
    fn records_follow_the_records_they_hold_by_value() {
        let (types, notes) = EngineTypes::build(&table(), &[TypeId(3)], LP64, &|_| false);
        let names: Vec<_> = types.records.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["Node", "List"]);
        assert!(
            types
                .declarations
                .iter()
                .any(|d| d.starts_with("enum Color : unsigned char"))
        );
        assert!(notes.is_empty(), "{notes:?}");

        let node = &types.records[0];
        assert_eq!((node.size, node.align), (32, 8));
        let fields: Vec<_> = node
            .fields
            .iter()
            .map(|f| (f.name.as_str(), f.ty.as_str(), f.offset))
            .collect();
        assert!(
            fields.contains(&("next", "struct Node *_", 0)),
            "{fields:?}"
        );
        assert!(
            fields.contains(&("value", "unsigned int _", 8)),
            "{fields:?}"
        );
        let bits: Vec<_> = node
            .bits
            .iter()
            .map(|b| (b.name.as_str(), b.lsb, b.width))
            .collect();
        assert_eq!(bits, [("kind", 0, 3), ("dirty", 3, 1)]);
    }

    #[test]
    fn records_keep_misaligned_fields_and_bit_order() {
        // A record with a misaligned field is laid out as it is, types kept.
        let mut table = TypeTable::default();
        table.insert(
            TypeId(1),
            def(
                "Odd",
                TypeKind::Struct {
                    size: 9,
                    fields: vec![
                        field(0, "tag", TypeExpr::Char),
                        field(1, "value", TypeExpr::Scalar(Scalar::Unsigned(8))),
                    ],
                },
            ),
        );
        let (types, notes) = EngineTypes::build(&table, &[TypeId(1)], LP64, &|_| false);
        let odd = &types.records[0];
        assert_eq!((odd.size, odd.align, odd.fields[1].offset), (9, 1, 1));
        assert_eq!(odd.fields[1].ty, "unsigned long long _");
        assert!(notes.is_empty(), "{notes:?}");

        // A big-endian unit filled from its high bit is given low bit first.
        let big = DataLayout {
            big_endian: true,
            ..LP64
        };
        let mut table = TypeTable::default();
        table.insert(
            TypeId(1),
            def(
                "flags",
                TypeKind::Struct {
                    size: 4,
                    fields: vec![bit_field(0, "a", 29, 3), bit_field(0, "b", 24, 5)],
                },
            ),
        );
        let (types, notes) = EngineTypes::build(&table, &[TypeId(1)], big, &|_| false);
        let placed: Vec<_> = types.records[0]
            .bits
            .iter()
            .map(|b| (b.name.as_str(), b.offset, b.size, b.lsb, b.width))
            .collect();
        assert_eq!(placed, [("b", 0, 4, 24, 5), ("a", 0, 4, 29, 3)]);
        assert!(notes.is_empty());
    }
}
