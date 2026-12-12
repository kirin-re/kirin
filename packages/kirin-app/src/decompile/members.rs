//! Structure members in decompiled code.
//!
//! Kirin resolves structure members in decompiled code (e.g. `list->next` or `cfg.mode`) to
//! the user type that declares them. The user can then rename a member wherever the code reads it.
//!
//! The engine identifies the owner of each field token by its own spelling of the type. Only user
//! structures and unions are resolved. An engine-made record such as `struct_2` has no field to
//! rename until the user adopts it.

use kirin_core::{
    decompiler::{DecompilerOutput, TokenKind},
    types::{TypeExpr, TypeId, TypeKind, TypeTable},
};
use std::ops::Range;

/// Member name in decompiled text that refers to a field of a user type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    /// Byte range of the member name in the decompiled text.
    pub range: Range<usize>,

    /// Structure or union that declares the field.
    pub owner: TypeId,

    /// Position of the field in the declaring type.
    pub index: usize,
}

/// Returns the member names in `result` that refer to a field of a user type.
///
/// The owner type is resolved through typedefs. A token for a bit-field has no offset, so only its
/// name is compared. For a union, the token contains a member position instead of an offset.
pub fn members(result: &DecompilerOutput, table: &TypeTable) -> Vec<Member> {
    let owner = |name: &str| {
        let mut id = table.by_name(name)?;

        for _ in 0..8 {
            match &table.get(id)?.kind {
                TypeKind::Typedef(TypeExpr::Named(next)) => id = *next,
                TypeKind::Struct { .. } | TypeKind::Union { .. } => return Some(id),
                _ => return None,
            }
        }
        None
    };

    result
        .tokens
        .iter()
        .filter(|token| token.kind == TokenKind::Field)
        .filter_map(|token| {
            let id = owner(token.ty.as_deref()?)?;
            let text = &result.code[token.range.clone()];
            let fields = table.get(id)?.kind.fields();
            let union = matches!(table.get(id)?.kind, TypeKind::Union { .. });

            // The engine may read a layout differently from Kirin (its fused `anon_struct_*`, for
            // example). Kirin then has no field there to rename.
            let index = fields.iter().enumerate().position(|(index, field)| {
                field.name == text
                    && match token.field {
                        // A bit-field token has no offset.
                        None => true,
                        Some(at) if union => at == index as i64,
                        Some(at) => at == field.offset as i64,
                    }
            })?;
            Some(Member {
                range: token.range.clone(),
                owner: id,
                index,
            })
        })
        .collect()
}

/// Checks that `name` can replace field `index` of `owner`.
///
/// # Errors
///
/// Returns a user-facing message if `name` is not a C identifier, if the type or the field no
/// longer exists, or if another field of the type already has `name`.
pub fn validate_rename(
    table: &TypeTable,
    owner: TypeId,
    index: usize,
    name: &str,
) -> Result<(), String> {
    if !kirin_core::types::identifier(name) {
        return Err("Field names are C identifiers, such as next or flags_2".into());
    }
    let def = table.get(owner).ok_or("The type no longer exists")?;
    let fields = def.kind.fields();
    if index >= fields.len() {
        return Err("The field no longer exists".into());
    }
    if fields
        .iter()
        .enumerate()
        .any(|(other, field)| other != index && field.name == name)
    {
        return Err(format!("{} already has a field named {name}", def.name));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kirin_core::{
        data::Scalar,
        program::sample,
        types::{Field, Provenance, TypeDef},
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

    fn record(name: &str, fields: Vec<Field>) -> TypeDef {
        TypeDef {
            name: name.into(),
            kind: TypeKind::Struct { size: 16, fields },
            provenance: Provenance::User,
            comment: String::new(),
        }
    }

    fn table() -> TypeTable {
        let long = TypeExpr::Scalar(Scalar::Signed(8));
        let node = TypeExpr::Pointer(Box::new(TypeExpr::Named(TypeId(1))));
        let mut table = TypeTable::default();
        table.insert(
            TypeId(1),
            record(
                "Node",
                vec![
                    field(0, "val", long.clone()),
                    field(8, "next", node.clone()),
                ],
            ),
        );

        table.insert(
            TypeId(2),
            record(
                "Pair",
                vec![
                    field(0, "val", long.clone()),
                    field(8, "head", node),
                    field(16, "bits", long.clone()),
                ],
            ),
        );

        table
    }

    fn result(code: &str) -> DecompilerOutput {
        DecompilerOutput {
            tokens: Vec::new(),
            rejected: Vec::new(),
            types: Vec::new(),
            body: Vec::new(),
            identifiers: Default::default(),
            function: sample().location(0x1000),
            revision: 0,
            name: "walk".into(),
            language: "c".into(),
            code: code.into(),
            mappings: vec![],
            warnings: vec![],
            comments: vec![],
            variables: vec![],
        }
    }

    #[test]
    fn field_tokens_resolve_through_their_owner() {
        let code = "long walk(Node *list, Pair *pair)\n{\n  return list->val + pair->head->next + pair->bits + list->other + list->val;\n}\n";
        let mut result = result(code);
        let field = |word: &str, nth: usize, owner: &str, offset: Option<i64>| {
            let mut token =
                super::super::fixtures::word_tokens(code, word, TokenKind::Field).remove(nth);
            token.ty = Some(owner.into());
            token.field = offset;
            token
        };
        result.tokens = vec![
            field("val", 0, "Node", Some(0)),
            field("head", 0, "Pair", Some(8)),
            field("next", 0, "Node", Some(8)),
            // A bit-field with no offset, matched by name alone.
            field("bits", 0, "Pair", None),
            // The engine read another layout or field than Kirin declares.
            field("other", 0, "Node", Some(8)),
            field("val", 1, "Node", Some(8)),
        ];

        assert_eq!(
            members(&result, &table())
                .into_iter()
                .map(|m| (code[m.range].to_owned(), m.owner.0, m.index))
                .collect::<Vec<_>>(),
            [
                ("val".into(), 1, 0),
                ("head".into(), 2, 1),
                ("next".into(), 1, 1),
                ("bits".into(), 2, 2),
            ]
        );
    }

    #[test]
    fn renames_must_be_new_identifiers() {
        let table = table();
        assert!(validate_rename(&table, TypeId(1), 0, "value").is_ok());
        assert!(validate_rename(&table, TypeId(1), 0, "next").is_err());
        assert!(validate_rename(&table, TypeId(1), 0, "two words").is_err());
        assert!(validate_rename(&table, TypeId(1), 5, "value").is_err());
    }
}
