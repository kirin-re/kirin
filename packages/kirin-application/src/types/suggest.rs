//! Engine-recovered records (`struct_N`) offered as types to adopt. The
//! engine numbers them per run, so a suggestion is identified by its layout,
//! never by its name, and one whose layout a project type already has is not
//! offered again.
use super::c;
use crate::decompile::fields::local_fields;
use kirin_domain::{
    data::{DataLayout, Scalar},
    decompiler::{DecompilerOutput, Variable},
    types::{Field, Provenance, TypeDef, TypeExpr, TypeId, TypeKind, TypeTable},
};

#[derive(Clone, Debug, PartialEq)]
pub struct Suggestion {
    /// The engine's name in this result, such as `struct_0`.
    pub engine_name: String,
    /// The record as a project type, under a proposed name.
    pub def: TypeDef,
    pub size: u64,
    /// Locals of the result typed with the record, by printed name.
    pub users: Vec<String>,
    /// A project type that already holds every field the engine found: the
    /// suggestion applies it instead of creating a type.
    pub existing: Option<TypeId>,
}

/// Records `result` synthesized that no project type already describes.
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
        // The smallest project type holding every field the engine found.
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
        // As the code prints them (`a0`), not as the inventory names them.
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

/// Adopting `suggestion` from `baseline`: the identity to create and the
/// locals to retype, each with its printed selector and new type.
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

/// The result's types parsed on their own, and its synthesized records.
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
/// Whether a printed type names `name` as a whole word.
fn names(ty: &str, name: &str) -> bool {
    ty.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .any(|word| word == name)
}

/// The engine record `engine_id` as a project type with identity `new`.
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
        // The engine fills bytes nobody read with `char field_0x5[1]`; those
        // are undefined bytes here.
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
    let stem = if kirin_domain::types::identifier(&result.name) {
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
        comment: format!("Recovered by the decompiler as {name}"),
        provenance: Provenance::Adopted(name.to_owned()),
    })
}

/// An engine type in project terms: the record itself becomes `new`, other
/// records the project names alike keep the project's identity, and the rest
/// become `void *` behind a pointer or bytes by value.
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

/// Whether `outer` holds every field of `inner` at the same offset and
/// size, and is at least as large: the engine measured a subset of a record
/// the project already describes. Two fields at least, so two words that
/// begin many unrelated records do not match.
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
                        // A self pointer has the pointer's size whatever it names.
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

#[cfg(test)]
mod tests {
    use super::*;
    use kirin_domain::{Location, decompiler::EngineType};

    fn result(types: Vec<EngineType>, variables: Vec<Variable>) -> DecompilerOutput {
        DecompilerOutput {
            tokens: Vec::new(),
            function: Location {
                image: "test".into(),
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
        }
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
        // The filler is undefined; the self pointer names the new type.
        assert_eq!(
            fields.iter().map(|f| f.offset).collect::<Vec<_>>(),
            [0, 8, 0x10, 0x18]
        );
        assert_eq!(
            fields[3].ty,
            TypeExpr::Pointer(Box::new(TypeExpr::Named(table.next_id())))
        );
        // Once a type holds those fields, the suggestion applies it.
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
