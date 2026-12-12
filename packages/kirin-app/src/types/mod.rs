//! Workflows on user types that the domain model in `kirin_core` does not cover.
//!
//! - `c` parses and prints C declarations.
//! - `complete` completes type names as the user types them.
//! - `debug` imports the types of DWARF and PDB debug info that `kirin_analysis::debug_info` reads.
//! - `problems` describes the problems that `kirin_core` finds in types, for the user.
//! - `suggest` offers the records that the engine recovers.
//! - `uses` recovers record layouts from how a function uses a pointer.
//!
//! The functions in this module find the typed field at an address or path.

pub mod c;
pub mod complete;
pub mod debug;
pub mod problems;
pub mod suggest;
pub mod uses;

use kirin_core::{
    data::DataType,
    program::Program,
    types::{TypeExpr, TypeId, TypeTable},
};

/// Field of a user type found by its address or by its listing path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldTarget {
    /// Structure or union that declares the field.
    pub owner: TypeId,

    /// Position of the field among the members of `owner`.
    pub index: usize,

    /// Listing path of the field (e.g. `header.flags`).
    pub path: String,
}

// Returns the typed data item that contains `address` and its type as an expression.
fn item_at(
    program: &Program,
    address: u64,
) -> Option<(&kirin_core::program::DefinedData, TypeExpr)> {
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

/// Returns the innermost named field that starts at `address` inside a typed item.
///
/// Returns `None` at the start of the item, because that address is the address of the item as a
/// whole. For arrays, the offset is taken within the element that contains `address`.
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

/// Returns the field at `path` inside the typed item that contains the address `item`.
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
