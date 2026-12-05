//! Structure members in decompiled C (`list->next`, `cfg.mode`) resolved to
//! the user type that declares them, so a member name can be renamed where it
//! is read. Only user structures and unions are resolved: an engine-made
//! record (`struct_2`) has no field to rename until it is adopted.
//!
//! The base expression's type comes from the function's own declarations and
//! casts, followed through members, dereferences and subscripts. Where that
//! fails (an engine-only type part way along), a member name declared by
//! exactly one user structure is taken as that one.

use crate::types::c;
use kirin_core::{
    data::DataLayout,
    decompiler::DecompilerOutput,
    types::{TypeExpr, TypeId, TypeKind, TypeTable},
};
use std::{collections::BTreeMap, ops::Range};
use tree_sitter::Node;

/// One member name in a result's text and the field it names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    /// Byte range of the member name in the result text.
    pub range: Range<usize>,
    /// The structure or union declaring the field.
    pub owner: TypeId,
    /// Position of the field in the declaring type.
    pub index: usize,
}

/// Returns every member name of a result that names a field of a user type.
///
/// Names come from the engine's token map when it gave one, for any output language, and
/// otherwise from the C text.
pub fn members(result: &DecompilerOutput, table: &TypeTable, layout: DataLayout) -> Vec<Member> {
    use kirin_core::decompiler::TokenKind;
    if table.is_empty() {
        return Vec::new();
    }

    if result.tokens.is_empty() {
        return from_text(result, table, layout);
    }

    let mut members = from_tokens(result, table);

    // The engine names no owner for a bit-field: the C text may.
    let ownerless: Vec<_> = result
        .tokens
        .iter()
        .filter(|token| token.kind == TokenKind::Field && token.ty.is_none())
        .map(|token| token.range.clone())
        .collect();

    if !ownerless.is_empty() {
        members.extend(
            from_text(result, table, layout)
                .into_iter()
                .filter(|member| ownerless.contains(&member.range)),
        );
        members.sort_by_key(|member| member.range.start);
    }

    members
}

/// Returns the members found from the C text, using the base expression's declared type.
fn from_text(result: &DecompilerOutput, table: &TypeTable, layout: DataLayout) -> Vec<Member> {
    if result.language != "c" {
        return Vec::new();
    }

    let Ok(tree) = super::syntax::parse(result, [result.name.as_str()]) else {
        return Vec::new();
    };
    let Ok(function) = super::syntax::function(result, &tree) else {
        return Vec::new();
    };
    let resolver = Resolver {
        code: &result.code,
        table,
        layout,
        locals: declarations(&result.code, function, table, layout),
    };
    let mut members = Vec::new();
    let mut pending = vec![function];

    while let Some(node) = pending.pop() {
        let mut cursor = node.walk();
        pending.extend(node.named_children(&mut cursor));
        if node.kind() != "field_expression" {
            continue;
        }
        let Some(name) = node.child_by_field_name("field") else {
            continue;
        };
        if let Some((owner, index)) = resolver.member(node) {
            members.push(Member {
                range: name.byte_range(),
                owner,
                index,
            });
        }
    }

    members.sort_by_key(|member| member.range.start);

    members
}

/// Returns the members found from the engine's field tokens.
///
/// A token names its owner as the engine spells it and the field's offset, which is a
/// union's member position. The owner is resolved through typedefs, then the field at
/// that offset.
fn from_tokens(result: &DecompilerOutput, table: &TypeTable) -> Vec<Member> {
    use kirin_core::decompiler::TokenKind;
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

            // The name must agree: a layout the engine read differently
            // (its fused `anon_struct_*`) names no field of Kirin's.
            let index = fields.iter().enumerate().position(|(index, field)| {
                field.name == text
                    && match token.field {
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

/// Checks whether `name` can replace field `index` of `owner`.
///
/// The name must be a C identifier that no other field of the type already has.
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

/// Returns each declared name's type, for parameters and locals as their text parses.
fn declarations(
    code: &str,
    function: Node<'_>,
    table: &TypeTable,
    layout: DataLayout,
) -> BTreeMap<String, TypeExpr> {
    let mut locals = BTreeMap::new();
    let mut pending = vec![function];

    while let Some(node) = pending.pop() {
        let mut cursor = node.walk();
        pending.extend(node.named_children(&mut cursor));
        if !matches!(node.kind(), "declaration" | "parameter_declaration") {
            continue;
        }
        let Some(ty) = node.child_by_field_name("type") else {
            continue;
        };

        // The specifiers, including qualifiers before the type word.
        let specifiers = &code[node.start_byte()..ty.end_byte()];
        let mut cursor = node.walk();

        for declarator in node.children_by_field_name("declarator", &mut cursor) {
            let declarator = if declarator.kind() == "init_declarator" {
                match declarator.child_by_field_name("declarator") {
                    Some(inner) => inner,
                    None => continue,
                }
            } else {
                declarator
            };
            if declarator.kind() == "function_declarator" {
                continue;
            }
            let text = format!("{specifiers} {}", &code[declarator.byte_range()]);
            if let Ok((name, ty)) = parse_declaration(&text, table, layout)
                && !name.is_empty()
            {
                locals.insert(name, ty);
            }
        }
    }

    locals
}

/// Parses a declaration as the engine spells it.
///
/// User structures appear by their bare names (`Node *list`) because Kirin declares them
/// with typedefs, so the tag form is tried when the bare form fails.
fn parse_declaration(
    text: &str,
    table: &TypeTable,
    layout: DataLayout,
) -> Result<(String, TypeExpr), String> {
    c::parse_declaration(text, table, layout).or_else(|error| {
        let tagged = tag(text, table).ok_or(error.clone())?;
        c::parse_declaration(&tagged, table, layout).map_err(|_| error)
    })
}

fn parse_type(text: &str, table: &TypeTable, layout: DataLayout) -> Option<TypeExpr> {
    c::parse_type(text, table, layout)
        .ok()
        .or_else(|| c::parse_type(&tag(text, table)?, table, layout).ok())
}

/// Rewrites `Node *list` as `struct Node *list` when its first word names a user
/// structure or union.
fn tag(text: &str, table: &TypeTable) -> Option<String> {
    let text = text.trim_start();
    let qualifiers = ["const ", "volatile "];
    let mut rest = text;
    let mut prefix = String::new();

    while let Some(q) = qualifiers.iter().find(|q| rest.starts_with(**q)) {
        prefix.push_str(q);
        rest = rest[q.len()..].trim_start();
    }

    let end = rest
        .find(|c: char| !(c.is_alphanumeric() || c == '_'))
        .unwrap_or(rest.len());
    let word = &rest[..end];
    let id = table.by_name(word)?;

    let keyword = match table.get(id)?.kind {
        TypeKind::Struct { .. } | TypeKind::Opaque { .. } => "struct",
        TypeKind::Union { .. } => "union",
        _ => return None,
    };

    Some(format!("{prefix}{keyword} {rest}"))
}

struct Resolver<'a> {
    code: &'a str,
    table: &'a TypeTable,
    layout: DataLayout,
    locals: BTreeMap<String, TypeExpr>,
}

impl Resolver<'_> {
    /// Returns the field that a member expression names.
    fn member(&self, node: Node<'_>) -> Option<(TypeId, usize)> {
        let name = &self.code[node.child_by_field_name("field")?.byte_range()];
        let resolved = node
            .child_by_field_name("argument")
            .and_then(|argument| self.type_of(argument, 0))
            .and_then(|base| {
                let arrow = node
                    .child_by_field_name("operator")
                    .is_some_and(|op| &self.code[op.byte_range()] == "->");
                let record = if arrow { self.pointee(&base)? } else { base };
                self.field(&record, name)
            });
        resolved.or_else(|| self.unique(name))
    }

    /// Returns the field `name` of a structure or union type.
    fn field(&self, ty: &TypeExpr, name: &str) -> Option<(TypeId, usize)> {
        let TypeExpr::Named(id) = self.table.resolve(ty) else {
            return None;
        };
        let (TypeKind::Struct { fields, .. } | TypeKind::Union { fields, .. }) =
            &self.table.get(*id)?.kind
        else {
            return None;
        };
        Some((*id, fields.iter().position(|f| f.name == name)?))
    }

    /// Returns the only user structure or union with a field called `name`.
    fn unique(&self, name: &str) -> Option<(TypeId, usize)> {
        let mut found = self.table.iter().filter_map(|(id, def)| {
            let index = match &def.kind {
                TypeKind::Struct { fields, .. } | TypeKind::Union { fields, .. } => {
                    fields.iter().position(|f| f.name == name)?
                }
                _ => return None,
            };
            Some((id, index))
        });
        let first = found.next()?;
        found.next().is_none().then_some(first)
    }

    fn pointee(&self, ty: &TypeExpr) -> Option<TypeExpr> {
        match self.table.resolve(ty) {
            TypeExpr::Pointer(inner) | TypeExpr::Array(inner, _) => Some((**inner).clone()),
            _ => None,
        }
    }

    fn type_of(&self, node: Node<'_>, depth: usize) -> Option<TypeExpr> {
        if depth > 32 {
            return None;
        }

        let child = |field: &str| node.child_by_field_name(field);

        match node.kind() {
            "identifier" => self.locals.get(&self.code[node.byte_range()]).cloned(),
            "parenthesized_expression" => self.type_of(node.named_child(0)?, depth + 1),
            "field_expression" => {
                let (owner, index) = self.member(node)?;
                Some(self.table.get(owner)?.kind.fields().get(index)?.ty.clone())
            }
            "subscript_expression" => self.pointee(&self.type_of(child("argument")?, depth + 1)?),
            "pointer_expression" => {
                let operand = self.type_of(child("argument")?, depth + 1)?;

                match &self.code[child("operator")?.byte_range()] {
                    "*" => self.pointee(&operand),
                    "&" => Some(TypeExpr::Pointer(Box::new(operand))),
                    _ => None,
                }
            }
            "cast_expression" => parse_type(
                &self.code[child("type")?.byte_range()],
                self.table,
                self.layout,
            ),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kirin_core::{
        data::Scalar,
        program::sample,
        types::{Field, Provenance, TypeDef},
    };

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
                vec![field(0, "val", long.clone()), field(8, "head", node)],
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

    fn named(code: &str) -> Vec<(String, u32, usize)> {
        members(&result(code), &table(), LP64)
            .into_iter()
            .map(|m| (code[m.range].to_owned(), m.owner.0, m.index))
            .collect()
    }

    #[test]
    fn members_follow_declared_types() {
        let code = "long walk(Node *list, Pair *pair)\n{\n  long s; // rax\n\n  s = list->val + pair->val;\n  s += pair->head->next->val;\n  s += (*list).val + list[1].next->val;\n  return s;\n}\n";
        assert_eq!(
            named(code),
            [
                ("val".into(), 1, 0),
                ("val".into(), 2, 0),
                ("head".into(), 2, 1),
                ("next".into(), 1, 1),
                ("val".into(), 1, 0),
                ("val".into(), 1, 0),
                ("next".into(), 1, 1),
                ("val".into(), 1, 0),
            ]
        );
    }

    #[test]
    fn casts_and_unique_names_resolve_engine_bases() {
        // `p` has an engine type; a cast or a name only one type declares
        // still finds the field. `val` alone is ambiguous.
        let code = "long walk(struct_2 *p)\n{\n  return ((struct Pair *)p)->val + p->head->val + p->next + p->val + p->other;\n}\n";
        assert_eq!(
            named(code),
            [
                ("val".into(), 2, 0),
                ("head".into(), 2, 1),
                ("val".into(), 1, 0),
                ("next".into(), 1, 1),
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
