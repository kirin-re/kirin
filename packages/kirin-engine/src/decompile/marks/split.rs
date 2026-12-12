//! Splits a merged local at one of its values (Ghidra's "Split Out As New Variable").
//!
//! The merge pass joins values that share storage into one variable when their lives do not
//! overlap. Each value has the merge group it was given, so a variable whose values belong to
//! several groups is one that the pass chose to merge.
//!
//! A split is given as the data-flow hash of one value and the address that the hash is anchored
//! at. The next decompile maps an unnamed, isolated Symbol over that value without a type lock. The
//! merge pass then gives the value its own variable. Any values that must stay with it join that
//! variable. The naming pass numbers that variable, and type inference types it.

use std::collections::{BTreeMap, BTreeSet};

use kirin_core::decompiler::Split;
use kuna_console::engine::ConsoleProgram;
use kuna_decomp::context::{HighVariableId, VarnodeId};
use kuna_decomp::database::{DynamicSymbolSpec, symbol_category, symbol_dispflags};
use kuna_decomp::dtype::type_metatype::TYPE_UNKNOWN;
use kuna_decomp::dynamic::{DynamicHash, dynamic_unique_hash};
use kuna_decomp::funcdata::Funcdata;
use kuna_decomp::kuna_dynamichashmax::MAX_DUPLICATES;
use kuna_decomp::kuna_srcmap::CodeToken;

use super::{TokenMarks, anchor};

pub(super) fn seeds(prog: &ConsoleProgram, splits: &[Split]) -> Vec<DynamicSymbolSpec> {
    splits
        .iter()
        .filter_map(|split| {
            let size = i32::try_from(split.size).ok()?;
            Some(DynamicSymbolSpec {
                name: String::new(),
                dtype: prog.arch().types().get_base(size, TYPE_UNKNOWN).ok()?,
                flags: 0,
                addr: anchor(prog, split.address)?,
                hash: split.hash,
                category: symbol_category::NO_CATEGORY,
                dispflags: symbol_dispflags::ISOLATE,
                equate_value: None,
                union_facet: None,
            })
        })
        .collect()
}

// Returns, for each split, whether the variable of its value has no value of another merge
// group.
pub(super) fn outcomes(prog: &ConsoleProgram, fd: &mut Funcdata, splits: &[Split]) -> Vec<bool> {
    splits
        .iter()
        .map(|split| {
            let Some(at) = anchor(prog, split.address) else {
                return false;
            };
            let Some(vn) = DynamicHash::new().find_varnode(fd, &at, split.hash) else {
                return false;
            };
            let Some(v) = fd.vbank().get(vn) else {
                return false;
            };
            let group = v.get_merge_group();
            let Some(high) = v.get_high().and_then(|high| fd.high_bank().get(high)) else {
                return false;
            };
            (0..high.num_instances())
                .filter_map(|i| fd.vbank().get(high.get_instance(i)))
                .all(|v| v.is_constant() || v.get_merge_group() == group)
        })
        .collect()
}

// Marks each variable token whose values belong to more than one merge group with
// the split that separates its value.
pub(super) fn mark(
    prog: &ConsoleProgram,
    fd: &mut Funcdata,
    tokens: &[CodeToken],
    marks: &mut [TokenMarks],
) {
    let wanted: BTreeSet<u64> = tokens.iter().filter_map(|t| t.varref).collect();
    if wanted.is_empty() {
        return;
    }
    let mut by_index = BTreeMap::new();
    for id in fd.vbank().iter_loc() {
        if let Some(v) = fd.vbank().get(id) {
            let index = u64::from(v.get_create_index());
            if !v.is_constant() && wanted.contains(&index) {
                by_index.insert(index, id);
            }
        }
    }
    let mut splits = BTreeMap::new();
    // Each merge group of a variable is anchored once, for all its tokens.
    let mut anchors = BTreeMap::new();
    for (&index, &vn) in &by_index {
        let Some(v) = fd.vbank().get(vn) else {
            continue;
        };
        let group = v.get_merge_group();
        let Some(high) = v.get_high() else { continue };
        let Some(h) = fd.high_bank().get(high) else {
            continue;
        };
        let merged = (0..h.num_instances())
            .filter_map(|i| fd.vbank().get(h.get_instance(i)))
            .any(|v| !v.is_constant() && v.get_merge_group() != group);
        if !merged {
            continue;
        }
        let split = match anchors.get(&(high, group)) {
            Some(split) => *split,
            None => {
                let split = group_split(prog, fd, high, group);
                anchors.insert((high, group), split);
                split
            }
        };
        if let Some(split) = split {
            splits.insert(index, split);
        }
    }
    for (token, marks) in tokens.iter().zip(marks) {
        marks.split = token.varref.and_then(|index| splits.get(&index).copied());
    }
}

// The merge pass splits out a whole merge group as one variable, so the split is anchored at the
// earliest value of the group whose hash leads back to it. A later value (the output of a call, for
// example) may not exist yet when the next decompile maps the Symbol, and the merge would then go
// on without it.
fn group_split(
    prog: &ConsoleProgram,
    fd: &mut Funcdata,
    high: HighVariableId,
    group: i16,
) -> Option<Split> {
    let h = fd.high_bank().get(high)?;
    let mut members: Vec<(u32, VarnodeId)> = (0..h.num_instances())
        .map(|i| h.get_instance(i))
        .filter_map(|id| fd.vbank().get(id).map(|v| (v, id)))
        .filter(|(v, _)| !v.is_constant() && v.get_merge_group() == group)
        .map(|(v, id)| (v.get_create_index(), id))
        .collect();
    members.sort_unstable();
    members.into_iter().find_map(|(_, member)| {
        let (hash, at) = dynamic_unique_hash(member, MAX_DUPLICATES, fd).ok()?;
        let found = hash != 0
            && at.get_space().is_some()
            && DynamicHash::new().find_varnode(fd, &at, hash) == Some(member);
        if !found {
            return None;
        }
        Some(Split {
            address: prog.output_code_offset(at.get_offset()),
            hash,
            size: u32::try_from(fd.vbank().get(member)?.get_size()).ok()?,
        })
    })
}
