//! Forces a union field at a data-flow edge (Ghidra's "Force Union Field").
//!
//! Where code reads or writes a union, the cast pass picks one of its fields for each data-flow
//! edge (an op and one of its slots), and the printer shows that field. A facet is the field to
//! read at one edge. The edge is given as the data-flow hash of its op, and that hash also
//! encodes the slot. The next decompile maps a union facet Symbol over the edge, and
//! the cast pass does not change its locked resolution.

use std::collections::BTreeMap;
use std::rc::Rc;

use kirin_core::decompiler::{UnionEdge, UnionField};
use kuna_console::engine::ConsoleProgram;
use kuna_decomp::context::OpId;
use kuna_decomp::database::{DynamicSymbolSpec, symbol_category};
use kuna_decomp::dtype::{Datatype, type_metatype};
use kuna_decomp::dynamic::DynamicHash;
use kuna_decomp::funcdata::Funcdata;
use kuna_decomp::kuna_srcmap::CodeToken;
use kuna_decomp::prettyprint::TokenKind;
use kuna_decomp::unionresolve::kirin_unionfacet::edge_hash;
use kuna_decomp::varnode::varnode_flags;

use super::{TokenMarks, anchor};

pub(super) fn seeds(prog: &ConsoleProgram, facets: &[UnionField]) -> Vec<DynamicSymbolSpec> {
    facets
        .iter()
        .filter_map(|facet| {
            let dtype = union_type(prog, &facet.union)?;
            let field = i32::try_from(facet.field)
                .ok()
                .filter(|&field| field < dtype.num_depend())?;
            let addr = anchor(prog, facet.address)?;
            Some(DynamicSymbolSpec {
                // Same name that the engine's `map unionfacet` command uses.
                name: format!("unionfacet{}_{:x}", field + 1, addr.get_offset()),
                dtype,
                flags: varnode_flags::namelock | varnode_flags::typelock,
                addr,
                hash: facet.hash,
                category: symbol_category::UNION_FACET,
                dispflags: 0,
                equate_value: None,
                union_facet: Some((field, false)),
            })
        })
        .collect()
}

// Returns, for each facet, whether the cast pass resolved its edge to the forced field.
pub(super) fn outcomes(
    prog: &ConsoleProgram,
    fd: &mut Funcdata,
    facets: &[UnionField],
) -> Vec<bool> {
    facets
        .iter()
        .map(|facet| {
            let (Some(dtype), Some(at)) =
                (union_type(prog, &facet.union), anchor(prog, facet.address))
            else {
                return false;
            };
            let holds = |fd: &Funcdata, time: u32, slot: i32| {
                fd.kirin_union_edges(time).iter().any(|&(id, s, field)| {
                    id == dtype.get_id() && s == slot && u32::try_from(field) == Ok(facet.field)
                })
            };
            // The field of a pointer is read on the PTRSUB the cast pass inserted.
            let ptrsubs = fd.kirin_noted_ptrsubs(facet.hash);
            if !ptrsubs.is_empty() {
                return ptrsubs.iter().any(|&time| holds(fd, time, -1));
            }
            let Some(op) = DynamicHash::new().find_op(fd, &at, facet.hash) else {
                return false;
            };
            let slot = DynamicHash::get_slot_from_hash(facet.hash);
            fd.obank()
                .get(op)
                .is_some_and(|o| holds(fd, o.get_time(), slot))
        })
        .collect()
}

// Marks each field token of a union with the edge whose field can be forced there.
pub(super) fn mark(
    prog: &ConsoleProgram,
    fd: &mut Funcdata,
    ops: &BTreeMap<u64, OpId>,
    tokens: &[CodeToken],
    marks: &mut [TokenMarks],
) {
    // Tokens of one op that print a field of one union share an edge.
    let mut edges: BTreeMap<(u64, &str), Option<UnionEdge>> = BTreeMap::new();
    for (token, marks) in tokens.iter().zip(marks) {
        if token.kind != TokenKind::Field {
            continue;
        }
        let (Some(time), Some(union)) = (token.opref, token.type_text.as_deref()) else {
            continue;
        };
        marks.facet = edges
            .entry((time, union))
            .or_insert_with(|| edge(prog, fd, ops, time, union))
            .clone();
    }
}

fn edge(
    prog: &ConsoleProgram,
    fd: &mut Funcdata,
    ops: &BTreeMap<u64, OpId>,
    time: u64,
    union: &str,
) -> Option<UnionEdge> {
    let dtype = union_type(prog, union)?;
    let op = *ops.get(&time)?;
    let time = u32::try_from(time).expect("op times are 32-bit");
    let mut slots: Vec<i32> = fd
        .kirin_union_edges(time)
        .into_iter()
        .filter(|&(id, _, _)| id == dtype.get_id())
        .map(|(_, slot, _)| slot)
        .collect();
    slots.sort_unstable();
    slots.dedup();
    let [slot] = slots[..] else { return None };
    // A field the cast pass placed on a PTRSUB it inserted is forced at the edge as it was
    // before the insertion.
    let (hash, at) = match fd.kirin_ptrsub_edge(time) {
        Some(noted) if slot == -1 => noted.hash?,
        _ => edge_hash(fd, op, slot)?,
    };
    let fields = (0..dtype.num_depend())
        .map(|i| {
            dtype
                .get_field(i)
                .map_or_else(String::new, |field| field.name.clone())
        })
        .collect();
    Some(UnionEdge {
        address: prog.output_code_offset(at.get_offset()),
        hash,
        union: union.to_owned(),
        fields,
    })
}

fn union_type(prog: &ConsoleProgram, name: &str) -> Option<Rc<Datatype>> {
    prog.arch()
        .types()
        .find_by_name(name)
        .ok()
        .flatten()
        .filter(|t| t.get_metatype() == type_metatype::TYPE_UNION)
}
