//! The engine marks integer constants on the token map here.
//!
//! A caller can name a constant with an equate or a format.

use std::collections::BTreeMap;

use kirin_core::decompiler::Constant;
use kuna_console::engine::ConsoleProgram;
use kuna_decomp::context::OpId;
use kuna_decomp::funcdata::Funcdata;
use kuna_decomp::kuna_srcmap::CodeToken;
use kuna_decomp::prettyprint::TokenKind;

use super::TokenMarks;

// Marks each value token that prints a constant input of its op. A constant is identified by the
// address of the op, the value, and the size.
pub(super) fn mark(
    prog: &ConsoleProgram,
    fd: &Funcdata,
    ops: &BTreeMap<u64, OpId>,
    tokens: &[CodeToken],
    marks: &mut [TokenMarks],
) {
    for (token, marks) in tokens.iter().zip(marks) {
        marks.constant = constant(prog, fd, ops, token);
    }
}

fn constant(
    prog: &ConsoleProgram,
    fd: &Funcdata,
    ops: &BTreeMap<u64, OpId>,
    token: &CodeToken,
) -> Option<Constant> {
    if token.kind != TokenKind::Value {
        return None;
    }
    let op = fd.obank().get(*ops.get(&token.opref?)?)?;
    let varref = token.varref?;
    let vn = (0..op.num_input())
        .filter_map(|slot| fd.vbank().get(op.get_in(slot)?))
        .find(|v| v.is_constant() && u64::from(v.get_create_index()) == varref)?;
    Some(Constant {
        address: prog.output_code_offset(op.get_addr().get_offset()),
        value: vn.get_offset(),
        size: u32::try_from(vn.get_size()).expect("varnode sizes are positive"),
    })
}
