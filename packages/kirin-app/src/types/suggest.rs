//! Records that the engine recovers (`struct_N`), offered as types to adopt.
//!
//! The engine numbers these records anew in every run. A name such as `struct_0` is therefore
//! meaningful only within one result, and a suggestion belongs to the result it was made from. When
//! a project type already contains every field of a recovered record, adopting the suggestion
//! applies that type instead of creating one.
use std::ops::Range;

use super::c;
use crate::decompile::fields::local_fields;
use kirin_core::{
    data::{DataLayout, Scalar},
    decompiler::{DecompilerOutput, TokenKind, Variable},
    types::{Field, Provenance, TypeDef, TypeExpr, TypeId, TypeKind, TypeTable},
};

/// Record that the engine recovered, offered as a project type.
#[derive(Clone, Debug, PartialEq)]
pub struct Suggestion {
    /// Engine name of the record in this result (e.g. `struct_0`).
    pub engine_name: String,

    /// Record as a project type under a proposed name, or the existing type that it matches.
    pub def: TypeDef,

    /// Size of `def` in bytes, or 0 if it cannot be computed.
    pub size: u64,

    /// Printed names of the locals in the result that use the record.
    pub users: Vec<String>,

    /// Project type that already contains every field that the engine found.
    ///
    /// When set, adopting the suggestion applies this type instead of creating one.
    pub existing: Option<TypeId>,
}

/// Field name in the shown code that belongs to a record the engine recovered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecoveredMember {
    /// Byte range of the field name in the shown code.
    pub range: Range<usize>,

    /// Engine name of the record (e.g. `struct_0`).
    pub engine_name: String,

    /// Index of the field in the suggestion's type definition.
    pub index: usize,
}

/// Returns the field names in `display` that belong to records in `suggestions`.
///
/// The suggestions are made from `baseline`. `display` comes from a separate engine run, which may
/// number its records differently, so a record is matched only when both outputs define it with
/// the same text.
///
/// A recovered record field's token stores its index in the engine definition, which counts filler
/// fields that the suggestion drops. The field is therefore looked up by its name in the engine
/// definition. When the suggestion creates a type, the field keeps that name. When it uses an
/// existing type, the matching field at the same offset is used.
pub fn recovered_members(
    display: &DecompilerOutput,
    baseline: &DecompilerOutput,
    suggestions: &[Suggestion],
    layout: DataLayout,
) -> Vec<RecoveredMember> {
    let Some((engine, ids)) = engine_table(baseline, layout) else {
        return Vec::new();
    };
    display
        .tokens
        .iter()
        .filter(|token| token.kind == TokenKind::Field)
        .filter_map(|token| {
            let name = token.ty.as_deref()?;
            let suggestion = suggestions.iter().find(|s| s.engine_name == name)?;
            if !same_record(display, baseline, name) {
                return None;
            }
            let text = display.code.get(token.range.clone())?;
            let engine_id = ids.iter().find(|(engine_name, _)| engine_name == name)?.1;
            let engine_field = engine
                .get(engine_id)?
                .kind
                .fields()
                .iter()
                .find(|field| field.name == text)?;
            let index = suggestion.def.kind.fields().iter().position(|field| {
                if suggestion.existing.is_some() {
                    field.offset == engine_field.offset && field.bits == engine_field.bits
                } else {
                    field.name == text
                }
            })?;
            Some(RecoveredMember {
                range: token.range.clone(),
                engine_name: name.to_owned(),
                index,
            })
        })
        .collect()
}

/// Returns the suggestion for the record whose name or field name `display` shows at `offset`.
///
/// A type-name token contains the full printed type, such as `struct_0 *`, so the record name is
/// matched as a whole word within it. As in [`recovered_members`], the record must have the same
/// definition
/// in both outputs.
pub fn recovered_at<'a>(
    display: &DecompilerOutput,
    baseline: &DecompilerOutput,
    suggestions: &'a [Suggestion],
    offset: usize,
) -> Option<&'a Suggestion> {
    let token = display
        .tokens
        .iter()
        .find(|token| token.range.contains(&offset))?;
    let suggestion = match token.kind {
        TokenKind::Field => {
            let name = token.ty.as_deref()?;
            suggestions.iter().find(|s| s.engine_name == name)?
        }
        TokenKind::Type => {
            let text = display.code.get(token.range.clone())?;
            suggestions.iter().find(|s| names(text, &s.engine_name))?
        }
        _ => return None,
    };
    same_record(display, baseline, &suggestion.engine_name).then_some(suggestion)
}

// Returns `true` if `display` and `baseline` define the record `name` with the same text. The
// engine numbers records anew in each run, so only then is `name` the same record in both.
fn same_record(display: &DecompilerOutput, baseline: &DecompilerOutput, name: &str) -> bool {
    let definition = |result: &DecompilerOutput| {
        result
            .types
            .iter()
            .find(|t| t.name == name)
            .map(|t| t.definition.clone())
    };
    definition(display).is_some_and(|shown| definition(baseline) == Some(shown))
}

/// Returns a suggestion for each record that the engine synthesized in `result`.
///
/// Records whose fields cannot be translated into project types are left out. A record that an
/// existing project type already covers is offered as that type.
pub fn suggestions(
    result: &DecompilerOutput,
    table: &TypeTable,
    layout: DataLayout,
) -> Vec<Suggestion> {
    let Some((engine, ids)) = engine_table(result, layout) else {
        return Vec::new();
    };
    let next = table.next_id();
    let printed = local_fields(result).unwrap_or_default();
    let mut out = Vec::new();

    for (name, engine_id) in ids {
        let Some(def) = adopted(&engine, engine_id, next, table, &name, result, layout) else {
            continue;
        };

        // Chooses the smallest project type that contains every field that the engine found.
        let existing = table
            .iter()
            .filter(|(_, existing)| contains(existing, &def, table, layout))
            .min_by_key(|(id, existing)| {
                (
                    table.def_size(*id, layout).unwrap_or(u64::MAX),
                    existing.name.clone(),
                )
            })
            .map(|(id, existing)| (id, existing.clone()));
        let (def, size) = match existing.clone() {
            Some((id, existing)) => (existing, table.def_size(id, layout).unwrap_or(0)),
            None => {
                let size = table_with(table, next, &def)
                    .def_size(next, layout)
                    .unwrap_or(0);
                (def, size)
            }
        };

        // Users are named as the code prints them (`a0`), not by their inventory names.
        let users = result
            .variables
            .iter()
            .enumerate()
            .filter(|(_, v)| v.ty.as_deref().is_some_and(|ty| names(ty, &name)))
            .map(|(index, v)| {
                printed
                    .iter()
                    .find(|field| field.variable == index)
                    .map_or_else(|| v.name.clone(), |field| field.selector.clone())
            })
            .collect();
        out.push(Suggestion {
            engine_name: name,
            def,
            size,
            users,
            existing: existing.map(|(id, _)| id),
        });
    }
    out
}

/// Computes the local-variable changes needed to adopt `suggestion` in `baseline`.
///
/// Returns the identity of the type to create or reuse, with the locals to retype. Each local is
/// given as its printed selector and its new type.
pub fn adoption(
    baseline: &DecompilerOutput,
    suggestion: &Suggestion,
    table: &TypeTable,
    layout: DataLayout,
) -> (TypeId, Vec<(Variable, String, TypeExpr)>) {
    let id = suggestion.existing.unwrap_or_else(|| table.next_id());
    let mut locals = Vec::new();
    let Some((engine, ids)) = engine_table(baseline, layout) else {
        return (id, locals);
    };
    let Some(engine_id) = ids
        .iter()
        .find(|(name, _)| *name == suggestion.engine_name)
        .map(|(_, id)| *id)
    else {
        return (id, locals);
    };
    let fields = local_fields(baseline).unwrap_or_default();

    for (index, variable) in baseline.variables.iter().enumerate() {
        let Some(text) = &variable.ty else {
            continue;
        };
        if !names(text, &suggestion.engine_name) {
            continue;
        }
        let Ok(ty) = c::parse_type(text, &engine, layout) else {
            continue;
        };
        let Some(ty) = map(&ty, &engine, engine_id, id, table, layout, true) else {
            continue;
        };
        let Some(selector) = fields
            .iter()
            .find(|field| field.variable == index)
            .map(|field| field.selector.clone())
        else {
            continue;
        };
        locals.push((variable.clone(), selector, ty));
    }
    (id, locals)
}

// Parses `result`'s types into a separate table and returns it with the synthesized record IDs.
fn engine_table(
    result: &DecompilerOutput,
    layout: DataLayout,
) -> Option<(TypeTable, Vec<(String, TypeId)>)> {
    let text: String = result
        .types
        .iter()
        .map(|t| t.definition.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    if text.trim().is_empty() {
        return None;
    }
    let empty = TypeTable::default();
    let parsed = c::parse(&text, &empty, layout, Provenance::User).ok()?;
    let engine = parsed.merged(&empty);
    let ids = result
        .types
        .iter()
        .filter(|t| synthesized(&t.name))
        .filter_map(|t| engine.by_name(&t.name).map(|id| (t.name.clone(), id)))
        .collect();
    Some((engine, ids))
}

fn synthesized(name: &str) -> bool {
    name.strip_prefix("struct_")
        .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
}

// Returns `true` if the printed type `ty` contains `name` as a whole word.
fn names(ty: &str, name: &str) -> bool {
    ty.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .any(|word| word == name)
}

// Converts the engine record `engine_id` into a project type definition. References to the
// record itself use the identity `new`.
// The name comes from the function name, or from the address when that is not an identifier.
// It is made unique in `table`.
fn adopted(
    engine: &TypeTable,
    engine_id: TypeId,
    new: TypeId,
    table: &TypeTable,
    name: &str,
    result: &DecompilerOutput,
    layout: DataLayout,
) -> Option<TypeDef> {
    let def = engine.get(engine_id)?;
    let (TypeKind::Struct { size, fields } | TypeKind::Union { size, fields }) = &def.kind else {
        return None;
    };
    let mut adopted = Vec::new();

    for field in fields {
        // The engine fills unread bytes with fields such as `char field_0x5[1]`. These fields are
        // dropped, so the bytes remain undefined.
        if field.name.starts_with("field_0x")
            && matches!(&field.ty, TypeExpr::Array(element, _) if matches!(**element, TypeExpr::Char | TypeExpr::Scalar(Scalar::Unsigned(1)) | TypeExpr::Scalar(Scalar::Signed(1))))
        {
            continue;
        }
        let ty = map(&field.ty, engine, engine_id, new, table, layout, false)?;
        adopted.push(Field {
            ty,
            ..field.clone()
        });
    }
    let stem = if kirin_core::types::identifier(&result.name) {
        format!("{}_rec", result.name)
    } else {
        format!("rec_{:x}", result.function.virtual_address)
    };
    let index = name.trim_start_matches("struct_");
    let base = format!("{stem}{index}");
    let unique = (1..)
        .map(|n| {
            if n == 1 {
                base.clone()
            } else {
                format!("{base}_{n}")
            }
        })
        .find(|candidate| table.by_name(candidate).is_none())?;
    let kind = match def.kind {
        TypeKind::Union { .. } => TypeKind::Union {
            size: *size,
            fields: adopted,
        },
        _ => TypeKind::Struct {
            size: *size,
            fields: adopted,
        },
    };
    Some(TypeDef {
        name: unique,
        kind,
        comment: tr!("type-recovered-comment", name = name),
        provenance: Provenance::Adopted(name.to_owned()),
    })
}

// Translates an engine type into project terms:
//
// - The adopted record itself becomes `new`.
// - Another record with a project type of the same name uses that project type.
// - Any other record becomes `void` behind a pointer, or a byte array by value.
fn map(
    ty: &TypeExpr,
    engine: &TypeTable,
    record: TypeId,
    new: TypeId,
    table: &TypeTable,
    layout: DataLayout,
    behind_pointer: bool,
) -> Option<TypeExpr> {
    Some(match ty {
        TypeExpr::Named(id) if *id == record => TypeExpr::Named(new),
        TypeExpr::Named(id) => {
            let def = engine.get(*id)?;
            if let Some(existing) = table.by_name(&def.name) {
                TypeExpr::Named(existing)
            } else if behind_pointer {
                TypeExpr::Void
            } else {
                let size = engine.def_size(*id, layout).ok()?;
                TypeExpr::Array(
                    Box::new(TypeExpr::Scalar(Scalar::Unsigned(1))),
                    u32::try_from(size).ok()?,
                )
            }
        }
        TypeExpr::Pointer(inner) => TypeExpr::Pointer(Box::new(map(
            inner, engine, record, new, table, layout, true,
        )?)),
        TypeExpr::Array(inner, count) => TypeExpr::Array(
            Box::new(map(
                inner,
                engine,
                record,
                new,
                table,
                layout,
                behind_pointer,
            )?),
            *count,
        ),
        TypeExpr::Function(_) => TypeExpr::Pointer(Box::new(TypeExpr::Void)),
        other => other.clone(),
    })
}

fn table_with(table: &TypeTable, id: TypeId, def: &TypeDef) -> TypeTable {
    let mut table = table.clone();
    table.insert(id, def.clone());
    table
}

// Returns `true` if `outer` is at least as large as `inner` and has every field of `inner` at the
// same offset and size. In that case, the engine measured only part of a record that the project
// already describes.
//
// `inner` needs at least two fields. With one field, the check would match too many unrelated
// types.
fn contains(outer: &TypeDef, inner: &TypeDef, table: &TypeTable, layout: DataLayout) -> bool {
    let shape = |def: &TypeDef| -> Option<(u64, Vec<(u64, u64)>)> {
        let (TypeKind::Struct { size, fields } | TypeKind::Union { size, fields }) = &def.kind
        else {
            return None;
        };
        Some((
            *size,
            fields
                .iter()
                .filter(|f| f.bits.is_none())
                .map(|f| {
                    (
                        f.offset,
                        // Pointers are compared by size regardless of pointee type so that a self
                        // pointer matches.
                        if matches!(f.ty, TypeExpr::Pointer(_)) {
                            u64::from(layout.pointer_bytes)
                        } else {
                            table.size_of(&f.ty, layout).unwrap_or(0)
                        },
                    )
                })
                .collect(),
        ))
    };
    let (Some((outer_size, outer)), Some((inner_size, inner))) = (shape(outer), shape(inner))
    else {
        return false;
    };

    inner.len() >= 2 && inner_size <= outer_size && inner.iter().all(|field| outer.contains(field))
}

/// Returns the first unadopted engine-recovered record name (such as `struct_0`) that appears as a
/// whole word in `text`, is absent from `table`, and is defined in `display`.
pub fn unadopted_in_text(
    display: &DecompilerOutput,
    table: &TypeTable,
    text: &str,
) -> Option<String> {
    display
        .types
        .iter()
        .filter(|t| synthesized(&t.name) && table.by_name(&t.name).is_none())
        .find(|t| names(text, &t.name))
        .map(|t| t.name.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kirin_core::{Location, decompiler::EngineType};

    fn result(types: Vec<EngineType>, variables: Vec<Variable>) -> DecompilerOutput {
        crate::decompile::fixtures::c_tokens(DecompilerOutput {
            tokens: Vec::new(),
            function: Location {
                program: "test".into(),
                address_space: "ram".into(),
                virtual_address: 0x1000,
            },
            revision: 1,
            name: "score".into(),
            code: "long score(struct_0 *a0)\n{\n  return a0->field_0x10;\n}\n".into(),
            language: "c".into(),
            mappings: vec![],
            body: vec![],
            variables,
            comments: vec![],
            warnings: vec![],
            types,
            rejected: vec![],
            identifiers: Default::default(),
        })
    }

    #[test]
    fn synthesized_records_are_offered_once_by_layout() {
        let layout = DataLayout {
            pointer_bytes: 8,
            big_endian: false,
        };
        let engine = vec![EngineType {
            name: "struct_0".into(),
            definition: "struct struct_0 {\n    int field_0x0;\n    char field_0x4[4];\n    char *field_0x8;\n    long field_0x10;\n    struct struct_0 *field_0x18;\n};\n".into(),
            size: 32,
        }];
        let variable = Variable {
            name: "param_1".into(),
            kind: "arg".into(),
            arg_index: Some(0),
            stack_offset: None,
            size: 8,
            line_numbers: vec![1],
            addresses: vec![0x1000],
            ty: Some("struct_0 *".into()),
        };
        let result = result(engine, vec![variable]);
        let table = TypeTable::default();
        let offered = suggestions(&result, &table, layout);
        assert_eq!(offered.len(), 1);
        let suggestion = &offered[0];
        assert_eq!(suggestion.def.name, "score_rec0");
        assert_eq!(suggestion.size, 32);
        assert_eq!(suggestion.users, ["a0"]);
        let TypeKind::Struct { fields, .. } = &suggestion.def.kind else {
            panic!()
        };

        // The filler bytes remain undefined. The self pointer points to the new type.
        assert_eq!(
            fields.iter().map(|f| f.offset).collect::<Vec<_>>(),
            [0, 8, 0x10, 0x18]
        );
        assert_eq!(
            fields[3].ty,
            TypeExpr::Pointer(Box::new(TypeExpr::Named(table.next_id())))
        );

        // Once a project type contains those fields, the suggestion applies that type.
        let mut adopted = table.clone();
        let mut named = suggestion.def.clone();
        named.name = "Item".into();
        adopted.insert(table.next_id(), named);
        let again = suggestions(&result, &adopted, layout);
        assert_eq!(again.len(), 1);
        assert_eq!(again[0].existing, Some(table.next_id()));
        assert_eq!(again[0].def.name, "Item");
        let (id, locals) = adoption(&result, &again[0], &adopted, layout);
        assert_eq!(id, table.next_id());
        assert_eq!(
            locals[0].2,
            TypeExpr::Pointer(Box::new(TypeExpr::Named(id)))
        );

        // The printed selector comes from the code, not the inventory name.
        let (id, locals) = adoption(&result, suggestion, &table, layout);
        assert_eq!(id, table.next_id());
        assert_eq!(locals.len(), 1);
        assert_eq!(locals[0].1, "a0");
        assert_eq!(
            locals[0].2,
            TypeExpr::Pointer(Box::new(TypeExpr::Named(id)))
        );
    }
}
