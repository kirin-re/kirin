//! Service for the `functions` extension API interface.

use crate::{
    extensions::session::{PAGE, Session},
    knowledge::{FunctionEdit, Prototype},
    types::c,
};
use kirin_core::types::{Spelling, TypeExpr};
use kirin_extension_protocol::{
    CallError, Function, Permission,
    functions::{Call, Return},
};
use std::{collections::BTreeMap, ops::Range};

impl Session<'_> {
    pub(crate) fn answer_functions(&mut self, call: Call) -> Return {
        match call {
            Call::Functions { start, limit } => {
                let effective = self.effective_functions();
                let page = effective
                    .range(start..)
                    .take(limit.min(PAGE) as usize)
                    .map(|(_, f)| f.clone())
                    .collect();
                Return::Functions(page)
            }
            Call::FunctionAt(address) => {
                let effective = self.effective_functions();
                // Innermost function containing `address` (smallest extent length).
                let found = effective
                    .values()
                    .filter(|f| f.extent.contains(&address) || f.entry == address)
                    .min_by_key(|f| f.extent.end.saturating_sub(f.extent.start))
                    .cloned();
                Return::Function(found)
            }
            Call::FunctionBlocks(entry) => {
                let edits = self
                    .knowledge
                    .function_edits_with_batch(self.program, &self.batch)
                    .unwrap_or_default();
                if let Some(edit) = edits.get(&entry) {
                    if edit.deleted {
                        return Return::Blocks(Vec::new());
                    }
                    if let Some(end) = edit.end
                        && end > entry
                    {
                        return Return::Blocks(std::iter::once(entry..end).collect());
                    }
                }
                let ranges = self
                    .program
                    .functions
                    .starting_at(entry)
                    .map(function_block_ranges)
                    .unwrap_or_default();
                Return::Blocks(ranges)
            }
            Call::Signature(entry) => {
                let loc = self.program.location(entry);
                let Some(sig) = self.knowledge.signature_with_batch(&loc, &self.batch) else {
                    return Return::Signature(None);
                };
                let table = self.knowledge.types_with_batch(self.program, &self.batch);
                let name = self.name(entry).unwrap_or_else(|| format!("sub_{entry:x}"));
                let decl = table.declare(&TypeExpr::Function(Box::new(sig)), &name, Spelling::C);
                Return::Signature(Some(decl))
            }
            Call::IsNoreturn(entry) => {
                let nr = self.effective_functions().get(&entry).map(|f| f.noreturn);
                Return::IsNoreturn(nr)
            }
            Call::Callers(entry) => {
                let mut callers = std::collections::BTreeSet::new();
                for reference in self.references.incoming(entry) {
                    if reference.kind != kirin_core::program::ReferenceKind::Call {
                        continue;
                    }
                    if let Some(caller) = self.program.function_at(reference.source) {
                        callers.insert(caller.start);
                    }
                }
                Return::Addresses(callers.into_iter().collect())
            }
            Call::Callees(entry) => {
                let mut callees = std::collections::BTreeSet::new();
                if let Some(func) = self.program.functions.starting_at(entry) {
                    for block in &func.blocks {
                        for reference in self.references.outgoing_in(block.start..block.end) {
                            if reference.kind == kirin_core::program::ReferenceKind::Call {
                                callees.insert(reference.target);
                            }
                        }
                    }
                }
                Return::Addresses(callees.into_iter().collect())
            }
            Call::CreateFunction { entry, end, name } => {
                if !self.has_permission(Permission::EditProject) {
                    return Return::Edited(Err(CallError::Denied(Permission::EditProject)));
                }
                let edit = FunctionEdit {
                    deleted: false,
                    end,
                    noreturn: None,
                    isa: self.program.function_at(entry).and_then(|f| f.isa.clone()),
                };
                let proto = Prototype {
                    name,
                    signature: None,
                };
                match self.knowledge.batch_function(
                    &mut self.batch,
                    self.program,
                    entry,
                    Some(edit),
                    proto,
                ) {
                    Ok(()) => Return::Edited(Ok(())),
                    Err(msg) => Return::Edited(Err(CallError::Invalid(msg))),
                }
            }
            Call::DeleteFunction(entry) => {
                if !self.has_permission(Permission::EditProject) {
                    return Return::Edited(Err(CallError::Denied(Permission::EditProject)));
                }
                let edit = FunctionEdit {
                    deleted: true,
                    ..Default::default()
                };
                match self.knowledge.batch_function(
                    &mut self.batch,
                    self.program,
                    entry,
                    Some(edit),
                    Prototype::default(),
                ) {
                    Ok(()) => Return::Edited(Ok(())),
                    Err(msg) => Return::Edited(Err(CallError::Invalid(msg))),
                }
            }
            Call::SetSignature { entry, prototype } => {
                if !self.has_permission(Permission::EditProject) {
                    return Return::Edited(Err(CallError::Denied(Permission::EditProject)));
                }
                let sig = if prototype.trim().is_empty() {
                    None
                } else {
                    let table = self.knowledge.types_with_batch(self.program, &self.batch);
                    let fn_name = self.name(entry).unwrap_or_else(|| format!("sub_{entry:x}"));
                    match c::parse_prototype(&prototype, &fn_name, &table, self.program.layout) {
                        Ok(sig) => Some(sig),
                        Err(msg) => return Return::Edited(Err(CallError::Invalid(msg))),
                    }
                };
                match self
                    .knowledge
                    .batch_declaration(&mut self.batch, self.program, entry, sig)
                {
                    Ok(()) => Return::Edited(Ok(())),
                    Err(msg) => Return::Edited(Err(CallError::Invalid(msg))),
                }
            }
            Call::SetNoreturn { entry, noreturn } => {
                if !self.has_permission(Permission::EditProject) {
                    return Return::Edited(Err(CallError::Denied(Permission::EditProject)));
                }
                let edits = self
                    .knowledge
                    .function_edits_with_batch(self.program, &self.batch)
                    .unwrap_or_default();
                let mut edit = edits.get(&entry).cloned().unwrap_or_default();
                if edit.deleted
                    || (!edits.contains_key(&entry)
                        && self.program.functions.starting_at(entry).is_none())
                {
                    return Return::Edited(Err(CallError::Invalid(
                        "no function starts at that address".into(),
                    )));
                }
                edit.noreturn = Some(noreturn);
                match self.knowledge.batch_function(
                    &mut self.batch,
                    self.program,
                    entry,
                    Some(edit),
                    Prototype::default(),
                ) {
                    Ok(()) => Return::Edited(Ok(())),
                    Err(msg) => Return::Edited(Err(CallError::Invalid(msg))),
                }
            }
        }
    }

    /// Returns all functions in `self.program` with staged `FunctionEdit`s overlaid.
    fn effective_functions(&self) -> BTreeMap<u64, Function> {
        let mut map: BTreeMap<u64, Function> = self
            .program
            .functions
            .iter()
            .map(|f| (f.start, self.function(f)))
            .collect();
        let edits = self
            .knowledge
            .function_edits_with_batch(self.program, &self.batch)
            .unwrap_or_default();
        for (start, edit) in edits {
            if edit.deleted {
                map.remove(&start);
                continue;
            }
            if let Some(existing) = map.get_mut(&start) {
                if let Some(end) = edit.end {
                    existing.extent = start..end;
                }
                if let Some(nr) = edit.noreturn {
                    existing.noreturn = nr;
                }
                if let Some(name) = self.name(start) {
                    existing.name = name;
                }
            } else {
                let end = edit.end.unwrap_or(start.saturating_add(1));
                let name = self.name(start).unwrap_or_else(|| format!("sub_{start:x}"));
                map.insert(
                    start,
                    Function {
                        entry: start,
                        name,
                        extent: start..end,
                        noreturn: edit.noreturn.unwrap_or(false),
                    },
                );
            }
        }
        map
    }
}

/// Returns the sorted, non-overlapping address ranges belonging to `function`.
pub(crate) fn function_block_ranges(function: &kirin_core::program::Function) -> Vec<Range<u64>> {
    if function.blocks.is_empty() {
        return if function.end > function.start {
            std::iter::once(function.start..function.end).collect()
        } else {
            Vec::new()
        };
    }
    let mut ranges: Vec<Range<u64>> = function
        .blocks
        .iter()
        .filter(|block| block.end > block.start)
        .map(|block| block.start..block.end)
        .collect();
    ranges.sort_by_key(|range| (range.start, range.end));
    let mut merged: Vec<Range<u64>> = Vec::with_capacity(ranges.len());
    for range in ranges {
        if let Some(last) = merged.last_mut()
            && range.start <= last.end
        {
            last.end = last.end.max(range.end);
        } else {
            merged.push(range);
        }
    }
    merged
}
