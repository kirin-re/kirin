//! Lazy raw SLEIGH P-code cache and on-demand syntax-highlighted formatting.

use std::collections::BTreeMap;
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

use kirin_analysis::pcode::LiftedPcode;
use kirin_analysis::{Cancellation, Engine};
use kirin_core::pcode::{Opcode, PcodeOp, Space, Varnode};
use kirin_core::program::{Instruction, Program};

use crate::assembly::{Kind, Line};
use crate::knowledge::Knowledge;

/// Architectural register names keyed by `(offset, size)` in the SLEIGH register space.
pub type Registers = BTreeMap<(u64, u64), String>;

/// Instruction representation shown in a program view.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Representation {
    /// Disassembled native machine instructions.
    #[default]
    Assembly,
    /// Lifted SLEIGH raw P-code operations.
    Pcode,
}

/// One formatted P-code line with any clickable target address ranges.
#[derive(Clone, Debug)]
pub struct PcodeLine {
    pub line: Line,
    pub links: Vec<(Range<usize>, u64)>,
}

/// Raw SLEIGH P-code lifted on demand for an image, keyed by instruction start address.
///
/// Stores compact [`PcodeOp`] slices and architectural register names without caching formatted
/// text, so user edits to `Knowledge` (names, comments) take effect immediately without re-lifting.
#[derive(Clone, Debug, Default)]
pub struct Pcode {
    instructions: BTreeMap<u64, Arc<[PcodeOp]>>,
    registers: Registers,
}

impl Pcode {
    /// Returns `true` if P-code has been lifted for the instruction at `address`.
    pub fn contains(&self, address: u64) -> bool {
        self.instructions.contains_key(&address)
    }

    /// Returns `true` if no instructions have been lifted yet.
    pub fn is_empty(&self) -> bool {
        self.instructions.is_empty()
    }

    /// Returns the raw P-code operations lifted for the instruction at `address`.
    pub fn ops(&self, address: u64) -> Option<&[PcodeOp]> {
        self.instructions.get(&address).map(Arc::as_ref)
    }

    /// Returns the number of listing rows the instruction at `address` occupies in P-code mode
    /// (at least 1 so zero-op instructions render as `(nop)`).
    pub fn row_count(&self, address: u64) -> Option<u64> {
        self.instructions
            .get(&address)
            .map(|ops| ops.len().max(1) as u64)
    }

    /// Returns the architectural register map collected while lifting this image.
    pub fn registers(&self) -> &Registers {
        &self.registers
    }

    /// Inserts raw P-code operations for the instruction at `address`.
    pub fn insert_ops(&mut self, address: u64, ops: Arc<[PcodeOp]>) {
        self.instructions.insert(address, ops);
    }

    /// Inserts an architectural register name for `(offset, size)`.
    pub fn insert_register(&mut self, offset: u64, size: u64, name: String) {
        self.registers.insert((offset, size), name);
    }

    /// Merges newly lifted ranges into the cache. Returns `true` if any new instruction or
    /// register name was added.
    pub fn merge(&mut self, lifted: LiftedPcode) -> bool {
        let mut changed = false;
        for (key, name) in lifted.registers {
            if self.registers.get(&key).map(String::as_str) != Some(name.as_str()) {
                self.registers.insert(key, name);
                changed = true;
            }
        }
        for (address, ops) in lifted.instructions {
            if self.instructions.insert(address, ops).is_none() {
                changed = true;
            }
        }
        changed
    }

    /// Formats the `op_index`-th P-code line for the instruction at `address`, or returns `None` if
    /// `address` has not been lifted.
    pub fn format_op(
        &self,
        program: &Program,
        knowledge: Option<&Knowledge>,
        address: u64,
        op_index: usize,
    ) -> Option<PcodeLine> {
        let ops = self.instructions.get(&address)?;
        let instruction = program
            .instructions
            .binary_search_by_key(&address, |i| i.address)
            .ok()
            .map(|idx| &program.instructions[idx]);
        if let Some(op) = ops.get(op_index) {
            Some(format_op(
                op,
                program,
                knowledge,
                &self.registers,
                instruction,
            ))
        } else {
            Some(nop_line())
        }
    }

    /// Formats all P-code lines for the instruction at `address`, or returns `None` if `address`
    /// has not been lifted.
    pub fn format_instruction(
        &self,
        program: &Program,
        knowledge: Option<&Knowledge>,
        address: u64,
    ) -> Option<Vec<PcodeLine>> {
        let ops = self.instructions.get(&address)?;
        let instruction = program
            .instructions
            .binary_search_by_key(&address, |i| i.address)
            .ok()
            .map(|idx| &program.instructions[idx]);
        Some(format_ops(
            ops,
            program,
            knowledge,
            &self.registers,
            instruction,
        ))
    }
}

/// Lifts raw SLEIGH P-code for `ranges` in `program` using the discovered analysis engine.
pub fn lift_ranges(
    source: &Path,
    program: &Program,
    ranges: &[Range<u64>],
) -> kirin_analysis::Result<LiftedPcode> {
    let engine = Engine::discover();
    let cancel = Cancellation::default();
    engine.lift_pcode(source, program, ranges, &cancel)
}

/// Returns a `(nop)` placeholder line for zero-op instructions.
pub fn nop_line() -> PcodeLine {
    PcodeLine {
        line: Line {
            text: "(nop)".to_owned(),
            tokens: vec![(0..5, Kind::Comment)],
        },
        links: Vec::new(),
    }
}

/// Formats the P-code operations of one instruction into highlighted lines.
///
/// Resolves architectural register names from `registers`, and resolves `Space::Ram` and known
/// instruction target addresses against `program` and `knowledge`. Produces a single `(nop)` line
/// when `ops` is empty so every instruction keeps at least one row.
pub fn format_ops(
    ops: &[PcodeOp],
    program: &Program,
    knowledge: Option<&Knowledge>,
    registers: &Registers,
    instruction: Option<&Instruction>,
) -> Vec<PcodeLine> {
    if ops.is_empty() {
        return vec![nop_line()];
    }
    ops.iter()
        .map(|op| format_op(op, program, knowledge, registers, instruction))
        .collect()
}

/// Formats a single [`PcodeOp`] into a syntax-highlighted [`PcodeLine`].
pub fn format_op(
    op: &PcodeOp,
    program: &Program,
    knowledge: Option<&Knowledge>,
    registers: &Registers,
    instruction: Option<&Instruction>,
) -> PcodeLine {
    let ctx = FormatContext {
        program,
        knowledge,
        registers,
        instruction,
    };
    let mut text = String::new();
    let mut tokens = Vec::new();
    let mut links = Vec::new();
    let branch_like = matches!(op.opcode, Opcode::Branch | Opcode::Cbranch | Opcode::Call);

    if let Some(output) = op.output {
        push_varnode(&mut text, &mut tokens, &mut links, output, &ctx, false);
        push_token(&mut text, &mut tokens, " = ", Kind::Punctuation);
    }

    push_token(&mut text, &mut tokens, op.opcode.name(), Kind::Keyword);

    if !op.inputs.is_empty() {
        text.push(' ');
        for (index, input) in op.inputs.iter().enumerate() {
            if index > 0 {
                push_token(&mut text, &mut tokens, ", ", Kind::Punctuation);
            }
            push_varnode(
                &mut text,
                &mut tokens,
                &mut links,
                *input,
                &ctx,
                branch_like && index == 0,
            );
        }
    }

    PcodeLine {
        line: Line { text, tokens },
        links,
    }
}

struct FormatContext<'a> {
    program: &'a Program,
    knowledge: Option<&'a Knowledge>,
    registers: &'a Registers,
    instruction: Option<&'a Instruction>,
}

fn push_token(text: &mut String, tokens: &mut Vec<(Range<usize>, Kind)>, s: &str, kind: Kind) {
    let start = text.len();
    text.push_str(s);
    tokens.push((start..text.len(), kind));
}

fn push_varnode(
    text: &mut String,
    tokens: &mut Vec<(Range<usize>, Kind)>,
    links: &mut Vec<(Range<usize>, u64)>,
    varnode: Varnode,
    ctx: &FormatContext<'_>,
    is_branch_target: bool,
) {
    match varnode.space {
        Space::Register => {
            if let Some(name) = ctx
                .registers
                .get(&(varnode.offset, u64::from(varnode.size)))
            {
                push_token(text, tokens, name, Kind::Register);
            } else {
                let label = format!("reg_{:x}:{}", varnode.offset, varnode.size);
                push_token(text, tokens, &label, Kind::Register);
            }
        }
        Space::Unique => {
            let label = format!("u_{:x}:{}", varnode.offset, varnode.size);
            push_token(text, tokens, &label, Kind::Register);
        }
        Space::Const => {
            let mut linked = false;
            let start = text.len();
            if let Some(instr) = ctx.instruction {
                let target_match = instr.target == Some(varnode.offset)
                    || instr
                        .memory_references
                        .iter()
                        .any(|r| r.address == varnode.offset);
                if target_match {
                    if let Some(name) =
                        crate::symbols::name(ctx.program, ctx.knowledge, varnode.offset)
                    {
                        push_token(text, tokens, name, Kind::Symbol);
                        links.push((start..text.len(), varnode.offset));
                        return;
                    }
                    linked = true;
                }
            }
            let label = format!("0x{:x}:{}", varnode.offset, varnode.size);
            push_token(
                text,
                tokens,
                &label,
                if linked { Kind::Symbol } else { Kind::Number },
            );
            if linked {
                links.push((start..text.len(), varnode.offset));
            }
        }
        Space::Ram => {
            let addr = varnode.offset;
            let start = text.len();
            if let Some(name) = crate::symbols::name(ctx.program, ctx.knowledge, addr) {
                push_token(text, tokens, name, Kind::Symbol);
                links.push((start..text.len(), addr));
            } else {
                let label = if is_branch_target {
                    format!("0x{addr:x}")
                } else {
                    format!("ram[0x{addr:x}:{}]", varnode.size)
                };
                push_token(text, tokens, &label, Kind::Symbol);
                if ctx.program.contains_range(&(addr..addr.saturating_add(1))) {
                    links.push((start..text.len(), addr));
                }
            }
        }
        Space::Other => {
            let label = format!("space_{:x}:{}", varnode.offset, varnode.size);
            push_token(text, tokens, &label, Kind::Register);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kirin_core::program::sample;

    #[test]
    fn formats_empty_and_arithmetic_ops_with_register_names() {
        let program = sample();
        let mut regs = Registers::new();
        regs.insert((0x10, 8), "RSP".to_owned());

        let empty = format_ops(&[], &program, None, &regs, None);
        assert_eq!(empty.len(), 1);
        assert_eq!(empty[0].line.text, "(nop)");

        let ops = vec![PcodeOp {
            opcode: Opcode::IntSub,
            output: Some(Varnode {
                space: Space::Register,
                offset: 0x10,
                size: 8,
            }),
            inputs: vec![
                Varnode {
                    space: Space::Register,
                    offset: 0x10,
                    size: 8,
                },
                Varnode {
                    space: Space::Const,
                    offset: 8,
                    size: 8,
                },
            ]
            .into_boxed_slice(),
        }];
        let lines = format_ops(&ops, &program, None, &regs, None);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].line.text, "RSP = INT_SUB RSP, 0x8:8");
    }

    #[test]
    fn resolves_ram_function_names_into_symbol_links() {
        let program = sample();
        let regs = Registers::new();
        let target = program.functions[0].start;
        let expected_name = program.functions[0].name.clone();
        let ops = vec![PcodeOp {
            opcode: Opcode::Call,
            output: None,
            inputs: vec![Varnode {
                space: Space::Ram,
                offset: target,
                size: 8,
            }]
            .into_boxed_slice(),
        }];
        let lines = format_ops(&ops, &program, None, &regs, None);
        assert_eq!(lines[0].line.text, format!("CALL {expected_name}"));
        assert_eq!(lines[0].links.len(), 1);
        assert_eq!(lines[0].links[0].1, target);
    }
}
