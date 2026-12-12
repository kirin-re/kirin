//! The engine marks call sites on the token map here.
//!
//! Each token of a call expression is marked with the call instruction and the prototype against
//! which the call is decompiled. A caller edits the prototype and sends it back as a `callproto`
//! directive to override it, as Ghidra's "Override Signature" does.

use std::collections::BTreeMap;

use kirin_core::decompiler::CallSite;
use kuna_console::engine::ConsoleProgram;
use kuna_decomp::context::OpId;
use kuna_decomp::funcdata::Funcdata;
use kuna_decomp::kuna_srcmap::CodeToken;
use kuna_decomp::printc::kirin_callsite::prototype;

use super::TokenMarks;

// Marks each token of a call expression with its call.
pub(super) fn mark(
    prog: &ConsoleProgram,
    fd: &Funcdata,
    ops: &BTreeMap<u64, OpId>,
    tokens: &[CodeToken],
    marks: &mut [TokenMarks],
) {
    let mut calls: BTreeMap<u64, Option<CallSite>> = BTreeMap::new();
    for (token, marks) in tokens.iter().zip(marks) {
        let Some(time) = token.opref else { continue };
        let Some(&op) = ops.get(&time) else { continue };
        marks.call = calls
            .entry(time)
            .or_insert_with(|| call(prog, fd, op))
            .clone();
    }
}

// Returns `None` if `op` makes no call.
fn call(prog: &ConsoleProgram, fd: &Funcdata, op: OpId) -> Option<CallSite> {
    let prototype = prototype(fd, prog.arch(), op)?;
    let address = fd.obank().get(op)?.get_addr().get_offset();
    Some(CallSite {
        address: prog.output_code_offset(address),
        prototype,
    })
}
