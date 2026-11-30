//! A record's layout from how one function uses a pointer: Ghidra's
//! *Create structure from uses* and *Auto fill*.
//!
//! The function is decompiled with the pointer retyped `void *`, which makes
//! the decompiler spell every access through it as a cast at a constant
//! offset (`((int *)a0)[4]`, `*(short *)&v1[5]`, `*(int *)((long)a0 + 1)`).
//! Those spellings are a small closed set, read here: copies of the pointer
//! (`v1 = a0;`) are the same base, a variable index is an array and is not a
//! field, and a pointer loaded and stored back into the base is a link to the
//! record itself.
use super::c;
use crate::decompile::fields::local_fields;
use kirin_domain::{
    data::{DataLayout, Scalar},
    decompiler::DecompilerOutput,
    types::{Field, Provenance, TypeDef, TypeExpr, TypeId, TypeKind, TypeTable},
};
use std::collections::{BTreeMap, BTreeSet};

/// One constant-offset access through the pointer.
#[derive(Clone, Debug, PartialEq)]
pub struct Access {
    pub offset: u64,
    pub size: u64,
    pub ty: TypeExpr,
    /// The loaded value is stored back into the pointer: a link to the
    /// record itself (`n = n->next`).
    pub link: bool,
}

/// The accesses `result` makes through the local printed as `selector`.
pub fn accesses(
    result: &DecompilerOutput,
    selector: &str,
    table: &TypeTable,
    layout: DataLayout,
) -> Vec<Access> {
    // Printed locals and their element sizes (`char *v1` → 1).
    let printed: BTreeMap<String, Option<String>> = local_fields(result)
        .unwrap_or_default()
        .into_iter()
        .map(|field| {
            let ty = result
                .variables
                .get(field.variable)
                .and_then(|v| v.ty.clone());
            (field.selector, ty)
        })
        .collect();
    let element = |name: &str| -> Option<u64> {
        let ty = printed.get(name)?.as_deref()?;
        let pointee = ty.trim().strip_suffix('*')?.trim();
        if pointee == "void" {
            return Some(1);
        }
        size_of_text(pointee, table, layout)
    };
    let code = &result.code;
    // The pointer and its copies.
    let mut bases: BTreeSet<String> = BTreeSet::from([selector.to_owned()]);
    loop {
        let before = bases.len();
        for line in code.lines() {
            let Some((target, value)) = assignment(line) else {
                continue;
            };
            let value = strip_casts(value);
            if bases.contains(value) && printed.contains_key(target) {
                bases.insert(target.to_owned());
            }
        }
        if bases.len() == before {
            break;
        }
    }
    let mut found = Vec::new();
    for line in code.lines() {
        let target = assignment(line).map(|(target, _)| target);
        for base in &bases {
            for (start, _) in line.match_indices(base.as_str()) {
                let end = start + base.len();
                if !boundary(line, start, end) {
                    continue;
                }
                if let Some(mut access) = access_at(line, start, end, element(base), table, layout)
                {
                    // `a0 = *(void **)a0;`: the whole right side is this load.
                    access.link = target.is_some_and(|t| bases.contains(t))
                        && matches!(access.ty, TypeExpr::Pointer(_))
                        && line.trim_end().ends_with(';')
                        && assignment(line).is_some_and(|(_, value)| {
                            value.contains(base.as_str()) && value.matches(['[', '+']).count() <= 1
                        });
                    found.push(access);
                }
            }
        }
    }
    found
}

/// Decompile `baseline`'s function with the local printed as `selector`
/// typed `void *`, and read its accesses. The engine's own record for the
/// local, if it made one, no longer hides the offsets.
pub fn measure(
    request: &crate::decompile::DecompileRequest,
    source: &std::path::Path,
    program: &kirin_domain::program::Program,
    baseline: &DecompilerOutput,
    selector: &str,
    table: &TypeTable,
) -> Result<Vec<Access>, String> {
    let probe = request.like(baseline).run_with_annotations(
        source,
        program,
        baseline.function.virtual_address,
        &crate::decompile::engine_types(program, table),
        &[kirin_domain::decompiler::Annotation::Retype {
            selector: selector.to_owned(),
            declaration: "void *".into(),
            advisory: false,
        }],
    )?;
    let found = accesses(&probe, selector, table, program.layout);
    if found.is_empty() {
        return Err(format!(
            "{} has no constant-offset reads or writes through {selector}",
            baseline.name
        ));
    }
    Ok(found)
}

/// A new structure laid out from `accesses`: the widest access at an
/// offset wins, an access overlapping a kept one is dropped, and links point
/// at the structure itself (`id`).
pub fn structure(
    name: &str,
    id: TypeId,
    accesses: &[Access],
    table: &TypeTable,
    layout: DataLayout,
) -> Option<TypeDef> {
    let fields = merge(&[], accesses, id, table, layout).0;
    if fields.is_empty() {
        return None;
    }
    let mut table = table.clone();
    let mut def = TypeDef {
        name: name.to_owned(),
        kind: TypeKind::Struct { size: 1, fields },
        comment: "Created from how the decompiled code uses a pointer".into(),
        provenance: Provenance::User,
    };
    let end = def
        .kind
        .fields()
        .iter()
        .map(|f| f.offset + table.size_of(&f.ty, layout).unwrap_or(1))
        .max()
        .unwrap_or(1);
    let align = def
        .kind
        .fields()
        .iter()
        .map(|f| table.align_of(&f.ty, layout))
        .max()
        .unwrap_or(1)
        .max(1);
    if let TypeKind::Struct { size, .. } = &mut def.kind {
        *size = end.div_ceil(align) * align;
    }
    table.insert(id, def.clone());
    Some(def)
}

/// What auto fill does to an existing structure.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fill {
    pub def: Option<TypeDef>,
    /// Fields added in undefined bytes.
    pub added: usize,
    /// Accesses that disagree with an existing field, for the user to read.
    pub conflicts: Vec<String>,
}

/// Merge `accesses` into structure `id`: new fields go into undefined
/// bytes, an access matching a field is already known, anything else is a
/// conflict and is listed, not forced. The structure grows to hold an access
/// past its end.
pub fn fill(id: TypeId, accesses: &[Access], table: &TypeTable, layout: DataLayout) -> Fill {
    let Some(def) = table.get(id) else {
        return Fill::default();
    };
    let TypeKind::Struct { size, fields } = &def.kind else {
        return Fill {
            conflicts: vec![format!("{} is not a structure", def.name)],
            ..Fill::default()
        };
    };
    let (merged, conflicts) = merge(fields, accesses, id, table, layout);
    let added = merged.len() - fields.len();
    let mut def = def.clone();
    let end = merged
        .iter()
        .map(|f| f.offset + table.size_of(&f.ty, layout).unwrap_or(1))
        .max()
        .unwrap_or(0);
    def.kind = TypeKind::Struct {
        size: (*size).max(end),
        fields: merged,
    };
    Fill {
        def: (added > 0 || end > *size).then_some(def),
        added,
        conflicts,
    }
}

fn merge(
    existing: &[Field],
    accesses: &[Access],
    id: TypeId,
    table: &TypeTable,
    layout: DataLayout,
) -> (Vec<Field>, Vec<String>) {
    let mut fields = existing.to_vec();
    let mut conflicts = Vec::new();
    let span = |f: &Field| {
        let size = table.size_of(&f.ty, layout).unwrap_or(1).max(1);
        f.offset..f.offset + size
    };
    // Widest first, so a wide access claims its bytes before narrow ones.
    let mut ordered: Vec<&Access> = accesses.iter().collect();
    ordered.sort_by_key(|a| (std::cmp::Reverse(a.size), a.offset));
    let mut seen = BTreeSet::new();
    for access in ordered {
        if !seen.insert((access.offset, access.size)) {
            continue;
        }
        let range = access.offset..access.offset + access.size;
        let ty = if access.link {
            TypeExpr::Pointer(Box::new(TypeExpr::Named(id)))
        } else {
            access.ty.clone()
        };
        if let Some(field) = fields
            .iter()
            .find(|f| f.offset == access.offset && span(f) == range)
        {
            let _ = field;
            continue;
        }
        if let Some(field) = fields
            .iter()
            .find(|f| span(f).start < range.end && range.start < span(f).end)
        {
            // Inside a field already found by this pass is a narrower read
            // of it; only fields that were there before are conflicts.
            if existing
                .iter()
                .any(|e| e.offset == field.offset && e.name == field.name)
            {
                conflicts.push(format!(
                    "0x{:x}: read as {} but {} is {}",
                    access.offset,
                    table.declare(&ty, "", kirin_domain::types::Spelling::Short),
                    field.name,
                    table.declare(&field.ty, "", kirin_domain::types::Spelling::Short),
                ));
            }
            continue;
        }
        fields.push(Field {
            offset: access.offset,
            name: format!("field_0x{:x}", access.offset),
            ty,
            comment: String::new(),
            bits: None,
        });
    }
    fields.sort_by_key(|f| f.offset);
    (fields, conflicts)
}

/// `target = value;` for a simple assignment line.
fn assignment(line: &str) -> Option<(&str, &str)> {
    let line = line.trim().strip_suffix(';')?;
    let (target, value) = line.split_once(" = ")?;
    let target = target.trim();
    target
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_')
        .then_some((target, value.trim()))
}

/// `(char *)a0` → `a0`.
fn strip_casts(mut value: &str) -> &str {
    while let Some(rest) = value.strip_prefix('(') {
        let Some(close) = rest.find(')') else { break };
        value = rest[close + 1..].trim_start();
    }
    value
}

fn boundary(line: &str, start: usize, end: usize) -> bool {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    !line[..start].chars().next_back().is_some_and(word)
        && !line[end..].chars().next().is_some_and(word)
}

/// The access through the base at `line[start..end]`, if it is one.
fn access_at(
    line: &str,
    start: usize,
    end: usize,
    element: Option<u64>,
    table: &TypeTable,
    layout: DataLayout,
) -> Option<Access> {
    let before = &line[..start];
    let after = &line[end..];
    let make = |ty_text: &str, offset: u64| -> Option<Access> {
        let ty = type_of_text(ty_text, table, layout)?;
        let size = table.size_of(&ty, layout).ok()?;
        (size > 0).then_some(Access {
            offset,
            size,
            ty,
            link: false,
        })
    };
    // `((T *)base)[k]`
    if let Some(text) = cast(before, "((")
        && let Some(index) = after.strip_prefix(')').and_then(constant_index)
    {
        let size = size_of_text(text, table, layout)?;
        return make(text, index.checked_mul(size)?);
    }
    // `*(T *)&base[k]`
    if let Some(text) = before.strip_suffix('&').and_then(|b| cast(b, "*("))
        && let Some(index) = constant_index(after)
    {
        return make(text, index.checked_mul(element?)?);
    }
    // `*(T *)((long)base + N)`, `*(T *)((char *)base + N)`
    if let Some(inner) = before.strip_suffix(')')
        && let Some(open) = inner.rfind("((")
        && let Some(text) = cast(&inner[..open], "*(")
        && let Some(offset) = after
            .strip_prefix(" + ")
            .and_then(|rest| rest.split_once(')'))
            .and_then(|(number, _)| number_literal(number))
    {
        return make(text, offset);
    }
    // `*(T *)base` (not indexed)
    if let Some(text) = cast(before, "*(")
        && !after.starts_with('[')
        && !after.trim_start().starts_with('+')
    {
        return make(text, 0);
    }
    None
}

/// The pointee of a pointer cast ending `before`: `*(int *)` and `((void **)`
/// (with `opener` `*(` or `((`) give `int` and `void *`.
fn cast<'a>(before: &'a str, opener: &str) -> Option<&'a str> {
    let inner = before.strip_suffix(')')?;
    let open = inner.rfind(opener)?;
    let text = &inner[open + opener.len()..];
    if text.contains('(') || text.contains(')') {
        return None;
    }
    let pointee = text.trim_end().strip_suffix('*')?.trim_end();
    (!pointee.is_empty()).then_some(pointee)
}

/// `[k]` at the start of `text` with a constant `k`.
fn constant_index(text: &str) -> Option<u64> {
    let inner = text.strip_prefix('[')?;
    let (number, _) = inner.split_once(']')?;
    number_literal(number)
}

fn number_literal(text: &str) -> Option<u64> {
    let text = text.trim();
    match text.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(hex, 16).ok(),
        None => text.parse().ok(),
    }
}

/// A type the decompiler printed, as a project type expression. The
/// engine's `undefinedN` is N bytes.
fn type_of_text(text: &str, table: &TypeTable, layout: DataLayout) -> Option<TypeExpr> {
    let text = text.trim();
    if let Some(width) = text
        .strip_prefix("undefined")
        .and_then(|n| n.parse::<u8>().ok())
    {
        return Some(TypeExpr::Scalar(Scalar::Unsigned(width)));
    }
    let ty = c::parse_type(text, table, layout).ok()?;
    // Engine records unknown to the project are only bytes here.
    Some(match ty {
        TypeExpr::Pointer(_) if text.contains("struct_") => {
            TypeExpr::Pointer(Box::new(TypeExpr::Void))
        }
        ty => ty,
    })
}

fn size_of_text(text: &str, table: &TypeTable, layout: DataLayout) -> Option<u64> {
    let ty = type_of_text(text, table, layout)?;
    table.size_of(&ty, layout).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use kirin_domain::{Location, decompiler::Variable};

    const LP64: DataLayout = DataLayout {
        pointer_bytes: 8,
        big_endian: false,
    };

    fn result(code: &str, variables: Vec<(&str, &str, Option<u64>)>) -> DecompilerOutput {
        DecompilerOutput {
            tokens: Vec::new(),
            function: Location {
                image: "test".into(),
                address_space: "ram".into(),
                virtual_address: 0x1000,
            },
            revision: 1,
            name: "walk".into(),
            code: code.into(),
            language: "c".into(),
            mappings: vec![],
            body: vec![],
            variables: variables
                .into_iter()
                .enumerate()
                .map(|(i, (name, ty, arg))| Variable {
                    name: name.into(),
                    kind: if arg.is_some() { "arg" } else { "local" }.into(),
                    arg_index: arg,
                    stack_offset: None,
                    size: 8,
                    line_numbers: vec![],
                    addresses: vec![0x1000 + i as u64],
                    ty: Some(ty.into()),
                })
                .collect(),
            comments: vec![],
            warnings: vec![],
            types: vec![],
            rejected: vec![],
            identifiers: Default::default(),
        }
    }

    fn shape(accesses: &[Access]) -> Vec<(u64, u64, bool)> {
        let mut shape: Vec<_> = accesses
            .iter()
            .map(|a| (a.offset, a.size, a.link))
            .collect();
        shape.sort_by_key(|s| (s.0, s.1));
        shape.dedup();
        shape
    }

    /// `struct Node { struct Node *next; long val; int kind; short tag; }`
    /// walked in a loop, as Kuna prints it with `type a0 void *`.
    #[test]
    fn loop_walkers_give_fields_and_a_self_link() {
        let code = "long walk(void *a0)\n{\n  long v1; // rax\n  \n  v1 = 0;\n  while (a0) {\n    if (((int *)a0)[4] == 3)\n      v1 += ((short *)a0)[10];\n    v1 += ((long *)a0)[1];\n    a0 = *(void **)a0;\n  }\n  return v1;\n}\n";
        let result = result(
            code,
            vec![("param_1", "void *", Some(0)), ("v1", "long", None)],
        );
        let table = TypeTable::default();
        let found = accesses(&result, "a0", &table, LP64);
        assert_eq!(
            shape(&found),
            [
                (0, 8, true),
                (8, 8, false),
                (0x10, 4, false),
                (0x14, 2, false)
            ]
        );
        let id = TypeId(1);
        let def = structure("walk_a0", id, &found, &table, LP64).unwrap();
        let TypeKind::Struct { size, fields } = &def.kind else {
            panic!()
        };
        assert_eq!(*size, 0x18);
        assert_eq!(
            fields[0].ty,
            TypeExpr::Pointer(Box::new(TypeExpr::Named(id)))
        );
        assert_eq!(fields.len(), 4);
    }

    /// A packed record read through a `char *` copy, with a variable index
    /// that is an array rather than a field.
    #[test]
    fn copies_and_byte_offsets_and_arrays() {
        let code = "long rd(void *a0,int a1)\n{\n  char *v1; // rdi | rdx\n  \n  v1 = a0;\n  while (*(char *)v1) {\n    a0 = *(void **)&v1[7];\n    *(int *)&v1[1] = (int)((char *)a0)[a1] + (int)*(short *)&v1[5] + *(int *)&v1[1];\n    v1 = a0;\n  }\n  return *(int *)((long)a0 + 1);\n}\n";
        let result = result(
            code,
            vec![
                ("param_1", "void *", Some(0)),
                ("param_2", "int", Some(1)),
                ("v1", "char *", None),
            ],
        );
        let table = TypeTable::default();
        let found = accesses(&result, "a0", &table, LP64);
        assert_eq!(
            shape(&found),
            [(0, 1, false), (1, 4, false), (5, 2, false), (7, 8, true)]
        );
        // Auto fill: an existing structure gains the fields it lacked, and an
        // access disagreeing with a field is listed.
        let mut table = TypeTable::default();
        let id = TypeId(1);
        table.insert(
            id,
            TypeDef {
                name: "P".into(),
                kind: TypeKind::Struct {
                    size: 4,
                    fields: vec![Field {
                        offset: 0,
                        name: "flag".into(),
                        ty: TypeExpr::Scalar(Scalar::Unsigned(2)),
                        comment: String::new(),
                        bits: None,
                    }],
                },
                comment: String::new(),
                provenance: Provenance::User,
            },
        );
        let filled = fill(id, &found, &table, LP64);
        // 0x0 (u8) and 0x1 (u32) both overlap the u16 `flag`.
        assert_eq!(filled.added, 2);
        assert_eq!(filled.conflicts.len(), 2, "{:?}", filled.conflicts);
        let def = filled.def.unwrap();
        assert_eq!(
            def.kind
                .fields()
                .iter()
                .map(|f| f.offset)
                .collect::<Vec<_>>(),
            [0, 5, 7]
        );
        assert!(matches!(def.kind, TypeKind::Struct { size: 15, .. }));
    }
}
