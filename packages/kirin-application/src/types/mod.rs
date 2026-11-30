//! User types beyond the domain model: C text in and out, engine suggestions.
pub mod c;
pub mod complete;
pub mod debug;
pub mod dwarf;
pub mod pdb;
pub mod separate;
pub mod suggest;

use kirin_domain::{
    data::DataType,
    program::Program,
    types::{TypeExpr, TypeId, TypeTable},
};

/// A field of a user type, as a listing row or address names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldTarget {
    /// The structure or union declaring the field.
    pub owner: TypeId,
    pub index: usize,
    /// The listing path, such as `header.flags`.
    pub path: String,
}

/// The typed item containing `address`, and its type as an expression.
fn item_at(
    program: &Program,
    address: u64,
) -> Option<(&kirin_domain::program::DefinedData, TypeExpr)> {
    let index = program.data.partition_point(|d| d.address <= address);
    let item = program.data[..index].last()?;
    if address - item.address >= item.bytes.len() as u64 {
        return None;
    }
    let ty = match item.kind {
        DataType::Typed { id, count: 1 } => TypeExpr::Named(id),
        DataType::Typed { id, count } => TypeExpr::Array(Box::new(TypeExpr::Named(id)), count),
        _ => return None,
    };
    Some((item, ty))
}

/// The innermost named field starting at `address`, inside a typed item but
/// not at its start (the start is the item itself).
pub fn field_at(program: &Program, table: &TypeTable, address: u64) -> Option<FieldTarget> {
    let (item, _) = item_at(program, address)?;
    if address == item.address {
        return None;
    }
    let DataType::Typed { id, .. } = item.kind else {
        return None;
    };
    let element = table.def_size(id, program.layout).ok()?.max(1);
    let relative = address - item.address;
    let offset = relative % element;
    let line = table
        .lines(id, program.layout)
        .into_iter()
        .filter(|line| line.offset == offset && !line.path.is_empty())
        .max_by_key(|line| line.depth)?;
    let (owner, index) = table.field_owner(&TypeExpr::Named(id), &line.path)?;
    Some(FieldTarget {
        owner,
        index,
        path: line.path,
    })
}

/// The field a listing row names: `path` inside the item at `item`.
pub fn field_by_path(
    program: &Program,
    table: &TypeTable,
    item: u64,
    path: &str,
) -> Option<FieldTarget> {
    let (_, ty) = item_at(program, item)?;
    let (owner, index) = table.field_owner(&ty, path)?;
    Some(FieldTarget {
        owner,
        index,
        path: path.to_owned(),
    })
}
pub mod uses;
