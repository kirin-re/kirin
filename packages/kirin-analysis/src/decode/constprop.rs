//! Symbolic propagation over straight-line p-code, enough to resolve calls
//! and jumps through registers:
//!
//! - a target built from constants: RISC-V `auipc`+`jalr`, AArch64
//!   `adrp`+`add`+`blr`, MIPS `lui`+`addiu`+`jalr`, PowerPC
//!   `lis`+`addi`+`mtctr`+`bctrl`, ARM `movw`+`movt`+`blx`;
//! - a switch's dispatch through a table: the target is an expression of
//!   an index that a conditional branch just before bounded (`cmp; ja`,
//!   `bltu`, `b.hi`...). The bound is read from the branch condition by
//!   evaluating it, not by matching instruction patterns, so flag-based
//!   compares and any table shape (absolute, relative, scaled offsets,
//!   tables of branches) resolve alike.
//!
//! Along the way it notes the addresses an instruction forms from values
//! earlier ones set (`Propagator::formed`): AArch64 `adrp`+`add` or
//! `adrp`+`ldr`, MIPS `lui`+`addiu`, PowerPC `lis`+`addi`, ARM
//! `movw`+`movt`. That is how such code names its strings and globals.
//!
//! Register values are expressions over symbols, which stand for values
//! not known here (a register read before any write). Values are known
//! only within a run of instructions flow passes in order: a gap in the
//! listing, an unconditional transfer or a call starts over. A conditional
//! branch keeps them, since its fall-through continues the run.

use crate::kuna::wire::{Instruction, Varnode};
use std::{collections::HashMap, ops::Range, rc::Rc};

/// A computed transfer the propagated values resolve.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resolved {
    Call(u64),
    Jump(u64),

    /// A direct branch made a call by a return address set just before it,
    /// as ARM's `mov lr, pc; b f`.
    LinkedJump(u64),

    /// A dispatch through a table: every target, and the runs of bytes its
    /// entries occupy (none when the targets are computed without one). A
    /// two-level dispatch, an index byte selecting a pointer, reads two
    /// tables that may lie far apart, with code between them.
    Table {
        targets: Vec<u64>,
        bytes: Vec<Range<u64>>,
    },

    /// A jump through a pointer read from a fixed address, such as an import slot.
    ///
    /// It leaves the function as a tail call does. A switch reads its target through an
    /// index instead, so it never resolves this way.
    Exit,
}

/// An address an instruction formed from propagated values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Formed {
    /// Bytes read at this address.
    Read(u64, u64),

    /// Bytes written at this address.
    Write(u64, u64),

    /// Computed into a register (`add x1, x1, #0x9c3` after an `adrp`).
    Address(u64),
}

// Returns `loads` as sorted runs, joining only those that touch or overlap.
fn runs(mut loads: Vec<Range<u64>>) -> Vec<Range<u64>> {
    loads.sort_unstable_by_key(|r| r.start);
    let mut runs: Vec<Range<u64>> = Vec::new();

    for load in loads {
        match runs.last_mut() {
            Some(last) if load.start <= last.end => last.end = last.end.max(load.end),
            _ => runs.push(load),
        }
    }

    runs
}

/// Maximum number of entries that a table is read for.
const MAX_ENTRIES: u64 = 1024;

/// Expressions grow per op; past this many nodes a value is opaque.
const MAX_NODES: u32 = 96;

/// Bounding conditions remembered within a run.
const MAX_CONDITIONS: usize = 8;

//
// MARK: Expressions
//
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Code {
    Add,
    Sub,
    Mult,
    And,
    Or,
    Xor,
    Left,
    Right,
    SRight,
    Negate,
    TwosComp,
    ZExt,
    SExt,
    SubPiece,
    Piece,
    Less,
    LessEqual,
    SLess,
    SLessEqual,
    Equal,
    NotEqual,
    Carry,
    SCarry,
    SBorrow,
    BoolNegate,
    BoolAnd,
    BoolOr,
    BoolXor,
    Load,
}

impl Code {
    fn of(opcode: &str) -> Option<Code> {
        Some(match opcode {
            "INT_ADD" | "PTRADD" => Code::Add,
            "INT_SUB" | "PTRSUB" => Code::Sub,
            "INT_MULT" => Code::Mult,
            "INT_AND" => Code::And,
            "INT_OR" => Code::Or,
            "INT_XOR" => Code::Xor,
            "INT_LEFT" => Code::Left,
            "INT_RIGHT" => Code::Right,
            "INT_SRIGHT" => Code::SRight,
            "INT_NEGATE" => Code::Negate,
            "INT_2COMP" => Code::TwosComp,
            "INT_ZEXT" => Code::ZExt,
            "INT_SEXT" => Code::SExt,
            "SUBPIECE" => Code::SubPiece,
            "PIECE" => Code::Piece,
            "INT_LESS" => Code::Less,
            "INT_LESSEQUAL" => Code::LessEqual,
            "INT_SLESS" => Code::SLess,
            "INT_SLESSEQUAL" => Code::SLessEqual,
            "INT_EQUAL" => Code::Equal,
            "INT_NOTEQUAL" => Code::NotEqual,
            "INT_CARRY" => Code::Carry,
            "INT_SCARRY" => Code::SCarry,
            "INT_SBORROW" => Code::SBorrow,
            "BOOL_NEGATE" => Code::BoolNegate,
            "BOOL_AND" => Code::BoolAnd,
            "BOOL_OR" => Code::BoolOr,
            "BOOL_XOR" => Code::BoolXor,
            _ => return None,
        })
    }

    fn compares(self) -> bool {
        matches!(
            self,
            Code::Less
                | Code::LessEqual
                | Code::SLess
                | Code::SLessEqual
                | Code::Equal
                | Code::NotEqual
                | Code::Carry
                | Code::SCarry
                | Code::SBorrow
        )
    }
}

#[derive(Debug, PartialEq, Eq, Hash)]
enum Expr {
    Const(u64, u64),
    Symbol(u32, u64),
    Op {
        code: Code,
        size: u64,
        nodes: u32,
        args: Vec<Rc<Expr>>,
    },
}

impl Expr {
    fn size(&self) -> u64 {
        match self {
            Expr::Const(_, size) | Expr::Symbol(_, size) | Expr::Op { size, .. } => *size,
        }
    }

    fn nodes(&self) -> u32 {
        match self {
            Expr::Op { nodes, .. } => *nodes,
            _ => 1,
        }
    }

    fn constant(&self) -> Option<u64> {
        match self {
            Expr::Const(value, _) => Some(*value),
            _ => None,
        }
    }

    // Returns `true` for a value read from a constant address.
    fn loaded_from_constant(&self) -> bool {
        matches!(
            self,
            Expr::Op { code: Code::Load, args, .. }
                if args.first().is_some_and(|address| address.constant().is_some())
        )
    }

    fn contains(self: &Rc<Self>, needle: &Rc<Expr>) -> bool {
        if Rc::ptr_eq(self, needle) || **self == **needle {
            return true;
        }
        match &**self {
            Expr::Op { args, .. } => args.iter().any(|arg| arg.contains(needle)),
            _ => false,
        }
    }
}

fn mask(value: u64, size: u64) -> u64 {
    if size >= 8 {
        value
    } else {
        value & ((1u64 << (size * 8)) - 1)
    }
}

fn sign_extend(value: u64, size: u64) -> u64 {
    if size >= 8 || size == 0 {
        return value;
    }
    let shift = 64 - size * 8;
    (((value << shift) as i64) >> shift) as u64
}

//
// MARK: Evaluation
//
/// Reads `size` bytes at an address as the image's integer.
pub type Memory<'a> = &'a dyn Fn(u64, u64) -> Option<u64>;

/// Applies `code` to evaluated arguments.
fn apply(code: Code, size: u64, args: &[(u64, u64)], memory: Option<Memory>) -> Option<u64> {
    let arg = |index: usize| args.get(index).copied();
    let (a, a_size) = arg(0)?;
    let b = arg(1).map(|(value, _)| value);
    let signed = |value: u64, size: u64| sign_extend(value, size) as i64;
    let bit = |value: bool| u64::from(value);
    let value = match code {
        Code::Add => a.wrapping_add(b?),
        Code::Sub => a.wrapping_sub(b?),
        Code::Mult => a.wrapping_mul(b?),
        Code::And => a & b?,
        Code::Or => a | b?,
        Code::Xor => a ^ b?,
        Code::Left => a.checked_shl(u32::try_from(b?).ok()?).unwrap_or(0),
        Code::Right => a.checked_shr(u32::try_from(b?).ok()?).unwrap_or(0),
        Code::SRight => {
            let shift = b?.min(63) as u32;
            (signed(a, a_size) >> shift) as u64
        }
        Code::Negate => !a,
        Code::TwosComp => a.wrapping_neg(),
        Code::ZExt => a,
        Code::SExt => sign_extend(a, a_size),
        Code::SubPiece => a
            .checked_shr(u32::try_from(b?.checked_mul(8)?).ok()?)
            .unwrap_or(0),
        Code::Piece => {
            let (low, low_size) = arg(1)?;
            a.checked_shl((low_size * 8) as u32).unwrap_or(0) | low
        }
        Code::Less => bit(a < b?),
        Code::LessEqual => bit(a <= b?),
        Code::SLess => bit(signed(a, a_size) < signed(b?, a_size)),
        Code::SLessEqual => bit(signed(a, a_size) <= signed(b?, a_size)),
        Code::Equal => bit(a == b?),
        Code::NotEqual => bit(a != b?),
        Code::Carry => bit(mask(a.wrapping_add(b?), a_size) < a),
        Code::SCarry => {
            let (x, y) = (signed(a, a_size), signed(b?, a_size));
            let sum = signed(mask(x.wrapping_add(y) as u64, a_size), a_size);
            bit((x >= 0) == (y >= 0) && (sum >= 0) != (x >= 0))
        }
        Code::SBorrow => {
            let (x, y) = (signed(a, a_size), signed(b?, a_size));
            let difference = signed(mask(x.wrapping_sub(y) as u64, a_size), a_size);
            bit((x >= 0) != (y >= 0) && (difference >= 0) != (x >= 0))
        }
        Code::BoolNegate => bit(a == 0),
        Code::BoolAnd => bit(a != 0 && b? != 0),
        Code::BoolOr => bit(a != 0 || b? != 0),
        Code::BoolXor => bit((a != 0) != (b? != 0)),
        Code::Load => memory?(a, size)?,
    };

    Some(mask(value, size))
}

/// Evaluates `expr` with `index` standing for `value`.
fn evaluate(
    expr: &Rc<Expr>,
    index: &Rc<Expr>,
    value: u64,
    memory: Memory,
    loads: &mut Vec<Range<u64>>,
) -> Option<u64> {
    if Rc::ptr_eq(expr, index) || **expr == **index {
        return Some(mask(value, expr.size()));
    }
    match &**expr {
        Expr::Const(value, _) => Some(*value),
        Expr::Symbol(..) => None,
        Expr::Op {
            code, size, args, ..
        } => {
            let values = args
                .iter()
                .map(|arg| Some((evaluate(arg, index, value, memory, loads)?, arg.size())))
                .collect::<Option<Vec<_>>>()?;
            let result = apply(*code, *size, &values, Some(memory))?;
            if *code == Code::Load {
                let address = values[0].0;
                loads.push(address..address.saturating_add(*size));
            }

            Some(result)
        }
    }
}

// Collects the subexpressions a condition compares as candidates for a bounded index.
fn compared(expr: &Rc<Expr>, out: &mut Vec<Rc<Expr>>) {
    if let Expr::Op { code, args, .. } = &**expr {
        if code.compares() {
            for arg in args {
                if arg.constant().is_none() && !out.contains(arg) {
                    out.push(arg.clone());
                }

                // A flag computed from a difference compares its operands.
                if let Expr::Op {
                    code: Code::Sub | Code::Add,
                    args: inner,
                    ..
                } = &**arg
                {
                    for inner in inner {
                        if inner.constant().is_none() && !out.contains(inner) {
                            out.push(inner.clone());
                        }
                    }
                }
            }
        }

        for arg in args {
            compared(arg, out);
        }
    }
}

// Returns how many index values fall through a branch on `condition`, which is taken
// when nonzero.
//
// Returns `n` when exactly `0..n` values do, or `None` when the condition depends on
// anything else or does not bound the index from above.
fn bound(condition: &Rc<Expr>, index: &Rc<Expr>, memory: Memory) -> Option<u64> {
    let mut loads = Vec::new();
    let mut taken =
        |value: u64| evaluate(condition, index, value, memory, &mut loads).map(|r| r != 0);
    if taken(0)? || !taken(MAX_ENTRIES)? {
        return None;
    }

    // The first taken value, assuming the fall-through values are a prefix;
    // then checked around the edge and at a spread of values.
    let (mut low, mut high) = (0, MAX_ENTRIES);

    while high - low > 1 {
        let middle = (low + high) / 2;
        if taken(middle)? {
            high = middle;
        } else {
            low = middle;
        }
    }
    let count = high;
    let checks = (0..count)
        .step_by((count as usize / 16).max(1))
        .chain([count - 1]);

    for value in checks {
        if taken(value)? {
            return None;
        }
    }

    for value in (count..=MAX_ENTRIES)
        .step_by(61)
        .chain([count, MAX_ENTRIES])
    {
        if !taken(value)? {
            return None;
        }
    }

    Some(count)
}

//
// MARK: Propagation
//
/// Symbolic propagation state for one straight-line run.
pub struct Propagator {
    big_endian: bool,

    /// Register values, keyed by (offset, size).
    registers: HashMap<(u64, u64), Rc<Expr>>,

    /// Conditions of the branches the run fell through, latest last.
    conditions: Vec<Rc<Expr>>,

    /// Where the previous instruction ended, to notice gaps.
    next: Option<u64>,
    symbols: u32,

    /// Values formed by the last stepped instruction.
    formed: Vec<Formed>,

    /// Known register values the instruction being stepped read.
    read_constants: Vec<u64>,
}

impl Propagator {
    /// Creates a propagator for an image of the given endianness.
    pub fn new(big_endian: bool) -> Self {
        Self {
            big_endian,
            registers: HashMap::new(),
            conditions: Vec::new(),
            next: None,
            symbols: 0,
            formed: Vec::new(),
            read_constants: Vec::new(),
        }
    }

    /// Returns the addresses that the last stepped instruction formed from values
    /// propagated into it.
    ///
    /// A constant that the instruction holds itself, such as an `adrp` page or an
    /// immediate, is not included.
    pub fn formed(&self) -> &[Formed] {
        &self.formed
    }

    fn reset(&mut self) {
        self.registers.clear();
        self.conditions.clear();
        self.next = None;
    }

    fn symbol(&mut self, size: u64) -> Rc<Expr> {
        self.symbols = self.symbols.wrapping_add(1);
        Rc::new(Expr::Symbol(self.symbols, size))
    }

    fn op(&mut self, code: Code, size: u64, args: Vec<Rc<Expr>>) -> Rc<Expr> {
        if code != Code::Load {
            let constants: Option<Vec<(u64, u64)>> = args
                .iter()
                .map(|arg| Some((arg.constant()?, arg.size())))
                .collect();
            if let Some(values) = constants {
                return match apply(code, size, &values, None) {
                    Some(value) => Rc::new(Expr::Const(value, size)),
                    None => self.symbol(size),
                };
            }
        }

        // The low part of an extension is the value extended.
        if code == Code::SubPiece
            && args.get(1).and_then(|a| a.constant()) == Some(0)
            && let Expr::Op {
                code: Code::ZExt | Code::SExt,
                args: inner,
                ..
            } = &*args[0]
            && inner[0].size() == size
        {
            return inner[0].clone();
        }
        let nodes = 1 + args.iter().map(|a| a.nodes()).sum::<u32>();

        if nodes > MAX_NODES {
            return self.symbol(size);
        }
        Rc::new(Expr::Op {
            code,
            size,
            nodes,
            args,
        })
    }

    fn read(&mut self, varnode: &Varnode, unique: &HashMap<(u64, u64), Rc<Expr>>) -> Rc<Expr> {
        let key = (varnode.offset, varnode.size);

        match varnode.space.as_str() {
            "const" => Rc::new(Expr::Const(
                mask(varnode.offset, varnode.size),
                varnode.size,
            )),
            "unique" => unique
                .get(&key)
                .cloned()
                .unwrap_or_else(|| self.symbol(varnode.size)),
            "register" => {
                if let Some(value) = self.registers.get(&key) {
                    if let Some(constant) = value.constant() {
                        self.read_constants.push(constant);
                    }
                    return value.clone();
                }

                // Part of a wider register's value.
                let cover = self
                    .registers
                    .iter()
                    .find(|((offset, size), _)| {
                        *offset <= varnode.offset && varnode.offset + varnode.size <= offset + size
                    })
                    .map(|(&(offset, size), value)| (offset, size, value.clone()));

                if let Some((offset, size, value)) = cover {
                    let shift = if self.big_endian {
                        (offset + size) - (varnode.offset + varnode.size)
                    } else {
                        varnode.offset - offset
                    };
                    return self.op(
                        Code::SubPiece,
                        varnode.size,
                        vec![value, Rc::new(Expr::Const(shift, 4))],
                    );
                }

                // Unknown here: a symbol, the same for every later read.
                let symbol = self.symbol(varnode.size);
                self.registers.insert(key, symbol.clone());
                symbol
            }

            // Memory at a fixed address, as x86 `jmp qword ptr [0x2fc8]` reads its slot.
            "ram" => self.op(
                Code::Load,
                varnode.size,
                vec![Rc::new(Expr::Const(varnode.offset, 8))],
            ),
            _ => self.symbol(varnode.size),
        }
    }

    fn write(
        &mut self,
        output: &Varnode,
        value: Rc<Expr>,
        unique: &mut HashMap<(u64, u64), Rc<Expr>>,
    ) {
        let key = (output.offset, output.size);

        match output.space.as_str() {
            "unique" => {
                unique.insert(key, value);
            }
            "register" => {
                // A write replaces every value it overlaps.
                let end = output.offset + output.size;
                self.registers
                    .retain(|(offset, size), _| offset + size <= output.offset || *offset >= end);
                self.registers.insert(key, value);
            }
            _ => {}
        }
    }

    // Returns the targets of a computed jump to `target`, an expression of an index
    // that a remembered condition bounds.
    fn table(&self, target: &Rc<Expr>, memory: Memory) -> Option<Resolved> {
        for condition in self.conditions.iter().rev() {
            let mut candidates = Vec::new();
            compared(condition, &mut candidates);

            for index in candidates.iter().filter(|index| target.contains(index)) {
                let Some(count) = bound(condition, index, memory) else {
                    continue;
                };
                let mut loads = Vec::new();
                let targets = (0..count)
                    .map(|value| evaluate(target, index, value, memory, &mut loads))
                    .collect::<Option<Vec<_>>>()?;
                return Some(Resolved::Table {
                    targets,
                    bytes: runs(loads),
                });
            }
        }

        None
    }

    /// Learns from `instruction` and resolves its computed call or jump, if any.
    ///
    /// Steps must be made in listing order. `memory` reads table entries.
    pub fn step(&mut self, instruction: &Instruction, memory: Memory) -> Option<Resolved> {
        if self.next != Some(instruction.address) {
            self.reset();
        }
        let next = instruction.address.saturating_add(instruction.size);
        self.next = Some(next);
        self.formed.clear();
        self.read_constants.clear();

        // Registers this instruction wrote, with their last values.
        let mut written: Vec<((u64, u64), Rc<Expr>)> = Vec::new();
        let mut unique = HashMap::new();
        let mut resolved = None;
        let mut transfers = false;

        // After a branch within the instruction (a predicated body), writes
        // may not happen, so their values are unknown.
        let mut predicated = false;

        for op in &instruction.ops {
            let output_size = op.output.as_ref().map_or(1, |o| o.size);
            let value = match (op.opcode.as_str(), op.inputs.as_slice()) {
                ("COPY", [input]) => Some(self.read(input, &unique)),
                ("LOAD", [_, address]) => {
                    let address = self.read(address, &unique);
                    if let Some(at) = address.constant() {
                        self.formed.push(Formed::Read(at, output_size));
                    }
                    Some(self.op(Code::Load, output_size, vec![address]))
                }
                ("STORE", [_, address, value]) => {
                    if let Some(at) = self.read(address, &unique).constant() {
                        self.formed.push(Formed::Write(at, value.size));
                    }
                    None
                }
                ("CBRANCH", [target, condition]) => {
                    if target.space != "ram" || target.offset == next {
                        predicated = true;
                    } else {
                        let condition = self.read(condition, &unique);
                        if self.conditions.len() == MAX_CONDITIONS {
                            self.conditions.remove(0);
                        }
                        self.conditions.push(condition);
                    }

                    None
                }
                ("CALLIND" | "BRANCHIND", [target, ..]) => {
                    transfers = true;
                    let target = self.read(target, &unique);
                    let call = op.opcode == "CALLIND";
                    resolved = match (target.constant(), call) {
                        (Some(address), true) => Some(Resolved::Call(address)),
                        (Some(address), false) => Some(Resolved::Jump(address)),
                        (None, false) => self
                            .table(&target, memory)
                            .or_else(|| target.loaded_from_constant().then_some(Resolved::Exit)),
                        (None, true) => None,
                    };

                    None
                }
                ("BRANCH", [target]) if target.space == "ram" => {
                    transfers = true;

                    // A register holding the address after this branch is
                    // the return address of a call.
                    let linked = self
                        .registers
                        .values()
                        .any(|value| value.constant() == Some(next));
                    if linked {
                        resolved = Some(Resolved::LinkedJump(target.offset));
                    }

                    None
                }
                ("CALL" | "BRANCH" | "RETURN", _) => {
                    transfers = true;
                    None
                }
                (opcode, inputs) => match Code::of(opcode) {
                    Some(code) if op.output.is_some() => {
                        let args = inputs
                            .iter()
                            .map(|input| self.read(input, &unique))
                            .collect();
                        Some(self.op(code, output_size, args))
                    }
                    _ => None,
                },
            };

            if let Some(output) = &op.output {
                let value = match value {
                    Some(value) if !predicated => value,
                    _ => self.symbol(output.size),
                };
                if output.space == "register" {
                    let key = (output.offset, output.size);
                    written.retain(|(k, _)| *k != key);
                    written.push((key, value.clone()));
                }
                self.write(output, value, &mut unique);
            }
        }

        // A register given a new constant computed from a known one is an
        // address formed (`add x1, x1, #0x9c3`); flags are too narrow to be
        // one, a copy keeps a value read, and a call's return address
        // (`jalr` to a known target) is the next instruction.
        if !self.read_constants.is_empty() {
            for ((_, size), value) in &written {
                if let Some(at) = value.constant()
                    && *size >= 2
                    && at != next
                    && !self.read_constants.contains(&at)
                    && !self.formed.contains(&Formed::Address(at))
                {
                    self.formed.push(Formed::Address(at));
                }
            }
        }

        // Flow comes back after a call with registers clobbered, and the
        // instruction after a jump is reached from elsewhere.
        if transfers {
            self.reset();
        }
        resolved
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kuna::wire::Op;

    fn v(space: &str, offset: u64, size: u64) -> Varnode {
        Varnode {
            space: space.into(),
            offset,
            size,
        }
    }

    fn op(opcode: &str, output: Option<Varnode>, inputs: Vec<Varnode>) -> Op {
        Op {
            opcode: opcode.into(),
            output,
            inputs,
        }
    }

    fn insn(address: u64, size: u64, ops: Vec<Op>) -> Instruction {
        Instruction {
            address,
            size,
            bytes: String::new(),
            mnemonic: String::new(),
            operands: String::new(),
            ops,
            context_commits: 0,
        }
    }

    fn no_memory(_: u64, _: u64) -> Option<u64> {
        None
    }

    #[test]
    fn auipc_then_jalr_calls_the_sum() {
        let ra = v("register", 0x2008, 8);
        let mut p = Propagator::new(false);
        let auipc = insn(
            0x10032,
            4,
            vec![
                op(
                    "INT_LEFT",
                    Some(v("unique", 0x1100, 8)),
                    vec![v("const", 1, 8), v("const", 12, 4)],
                ),
                op(
                    "INT_ADD",
                    Some(ra.clone()),
                    vec![v("unique", 0x1100, 8), v("const", 0x10032, 8)],
                ),
            ],
        );
        assert_eq!(p.step(&auipc, &no_memory), None);
        let jalr = insn(
            0x10036,
            4,
            vec![
                op(
                    "COPY",
                    Some(v("unique", 0xd00, 8)),
                    vec![v("const", (-0x5a6i64) as u64, 8)],
                ),
                op(
                    "INT_ADD",
                    Some(v("unique", 0x4200, 8)),
                    vec![ra.clone(), v("unique", 0xd00, 8)],
                ),
                op(
                    "INT_NEGATE",
                    Some(v("unique", 0x4300, 8)),
                    vec![v("const", 1, 8)],
                ),
                op(
                    "INT_AND",
                    Some(v("unique", 0x4500, 8)),
                    vec![v("unique", 0x4200, 8), v("unique", 0x4300, 8)],
                ),
                op("COPY", Some(ra), vec![v("const", 0x1003a, 8)]),
                op("CALLIND", None, vec![v("unique", 0x4500, 8)]),
            ],
        );
        assert_eq!(p.step(&jalr, &no_memory), Some(Resolved::Call(0x10a8c)));
    }

    #[test]
    fn adrp_then_add_or_ldr_forms_the_address() {
        let x0 = v("register", 0x4000, 8);
        let x1 = v("register", 0x4008, 8);
        let mut p = Propagator::new(false);
        let adrp = |address, register: &Varnode| {
            insn(
                address,
                4,
                vec![op(
                    "COPY",
                    Some(register.clone()),
                    vec![v("const", 0x4000, 8)],
                )],
            )
        };

        // The page alone is not an address formed.
        p.step(&adrp(0x100, &x1), &no_memory);
        assert_eq!(p.formed(), []);

        // add x1, x1, #0x9c3: through a temporary, with flags.
        let add = insn(
            0x104,
            4,
            vec![
                op(
                    "COPY",
                    Some(v("unique", 0x100, 8)),
                    vec![v("const", 0x9c3, 8)],
                ),
                op(
                    "INT_CARRY",
                    Some(v("register", 0x105, 1)),
                    vec![x1.clone(), v("unique", 0x100, 8)],
                ),
                op(
                    "INT_ADD",
                    Some(v("unique", 0x200, 8)),
                    vec![x1.clone(), v("unique", 0x100, 8)],
                ),
                op("COPY", Some(x1.clone()), vec![v("unique", 0x200, 8)]),
            ],
        );
        p.step(&add, &no_memory);
        assert_eq!(p.formed(), [Formed::Address(0x49c3)]);

        // mov x0, x1 copies it: nothing new.
        p.step(
            &insn(
                0x108,
                4,
                vec![op("COPY", Some(x0.clone()), vec![x1.clone()])],
            ),
            &no_memory,
        );
        assert_eq!(p.formed(), []);

        // adrp x0, page; ldr x0, [x0, #0x80] reads a slot.
        p.step(&adrp(0x10c, &x0), &no_memory);
        let ldr = insn(
            0x110,
            4,
            vec![
                op(
                    "INT_ADD",
                    Some(v("unique", 0x300, 8)),
                    vec![x0.clone(), v("const", 0x80, 8)],
                ),
                op(
                    "LOAD",
                    Some(x0),
                    vec![v("const", 0, 8), v("unique", 0x300, 8)],
                ),
            ],
        );
        p.step(&ldr, &no_memory);
        assert_eq!(p.formed(), [Formed::Read(0x4080, 8)]);
    }

    #[test]
    fn a_jump_through_a_fixed_slot_exits_and_an_indexed_one_does_not() {
        let target = v("unique", 0x100, 8);

        // x86-64 PLT entry: jmp qword ptr [0x24c28] reads the slot as a `ram` input.
        let jmp = insn(
            0x1000,
            6,
            vec![op("BRANCHIND", None, vec![v("ram", 0x24c28, 8)])],
        );
        assert_eq!(
            Propagator::new(false).step(&jmp, &no_memory),
            Some(Resolved::Exit)
        );

        // AArch64 PLT entry: adrp x16, page; ldr x17, [x16, #0x18]; br x17.
        let (x16, x17) = (v("register", 0x4080, 8), v("register", 0x4088, 8));
        let mut p = Propagator::new(false);
        p.step(
            &insn(
                0x2000,
                4,
                vec![op("COPY", Some(x16.clone()), vec![v("const", 0x30000, 8)])],
            ),
            &no_memory,
        );
        p.step(
            &insn(
                0x2004,
                4,
                vec![
                    op(
                        "INT_ADD",
                        Some(v("unique", 0x200, 8)),
                        vec![x16, v("const", 0x18, 8)],
                    ),
                    op(
                        "LOAD",
                        Some(x17.clone()),
                        vec![v("const", 0, 8), v("unique", 0x200, 8)],
                    ),
                ],
            ),
            &no_memory,
        );
        let br = insn(0x2008, 4, vec![op("BRANCHIND", None, vec![x17])]);
        assert_eq!(p.step(&br, &no_memory), Some(Resolved::Exit));

        // An unbounded switch dispatch: jmp qword ptr [0x3000 + rax*8].
        let rax = v("register", 0, 8);
        let dispatch = insn(
            0x3000,
            7,
            vec![
                op(
                    "INT_MULT",
                    Some(v("unique", 0x300, 8)),
                    vec![rax, v("const", 8, 8)],
                ),
                op(
                    "INT_ADD",
                    Some(v("unique", 0x308, 8)),
                    vec![v("unique", 0x300, 8), v("const", 0x3000, 8)],
                ),
                op(
                    "LOAD",
                    Some(target.clone()),
                    vec![v("const", 0, 8), v("unique", 0x308, 8)],
                ),
                op("BRANCHIND", None, vec![target]),
            ],
        );
        assert_eq!(Propagator::new(false).step(&dispatch, &no_memory), None);
    }

    #[test]
    fn a_gap_forgets_values() {
        let r = v("register", 0x10, 4);
        let mut p = Propagator::new(false);
        p.step(
            &insn(
                0x100,
                4,
                vec![op("COPY", Some(r.clone()), vec![v("const", 0x2000, 4)])],
            ),
            &no_memory,
        );
        let call = insn(0x200, 4, vec![op("CALLIND", None, vec![r])]);
        assert_eq!(p.step(&call, &no_memory), None);
    }

    #[test]
    fn a_partial_write_clobbers() {
        let wide = v("register", 0x10, 8);
        let mut p = Propagator::new(false);
        p.step(
            &insn(
                0x100,
                4,
                vec![op("COPY", Some(wide.clone()), vec![v("const", 0x2000, 8)])],
            ),
            &no_memory,
        );
        p.step(
            &insn(
                0x104,
                4,
                vec![op("CALLOTHER", Some(v("register", 0x10, 4)), vec![])],
            ),
            &no_memory,
        );
        assert_eq!(
            p.step(
                &insn(0x108, 4, vec![op("CALLIND", None, vec![wide])]),
                &no_memory
            ),
            None
        );
    }

    #[test]
    fn a_branch_after_setting_the_return_address_is_a_call() {
        let lr = v("register", 0x58, 4);
        let mut p = Propagator::new(false);
        p.step(
            &insn(
                0x101b0,
                4,
                vec![op("COPY", Some(lr), vec![v("const", 0x101b8, 4)])],
            ),
            &no_memory,
        );
        let b = insn(
            0x101b4,
            4,
            vec![op("BRANCH", None, vec![v("ram", 0x101b8, 4)])],
        );
        assert_eq!(p.step(&b, &no_memory), Some(Resolved::LinkedJump(0x101b8)));
    }

    /// `bltu a3, a2, default` with a3 = 9, then `jr` through
    /// `table[a2]` (sign-extended words), as RISC-V switches compile.
    #[test]
    fn a_bounded_index_reads_its_table() {
        let (a2, a3) = (v("register", 0x2060, 8), v("register", 0x2068, 8));
        let table = 0x3000u64;
        let memory = move |address: u64, size: u64| {
            (size == 4 && (table..table + 40).contains(&address))
                .then(|| 0x1000 + (address - table) * 2)
        };
        let mut p = Propagator::new(false);
        let mut step = |i: Instruction| p.step(&i, &memory);
        step(insn(
            0x100,
            2,
            vec![op("COPY", Some(a3.clone()), vec![v("const", 9, 8)])],
        ));
        step(insn(
            0x102,
            4,
            vec![
                op("INT_LESS", Some(v("unique", 1, 1)), vec![a3, a2.clone()]),
                op("CBRANCH", None, vec![v("ram", 0x200, 8), v("unique", 1, 1)]),
            ],
        ));
        step(insn(
            0x106,
            2,
            vec![op(
                "INT_LEFT",
                Some(a2.clone()),
                vec![a2.clone(), v("const", 2, 4)],
            )],
        ));
        step(insn(
            0x108,
            4,
            vec![op(
                "INT_ADD",
                Some(a2.clone()),
                vec![a2.clone(), v("const", table, 8)],
            )],
        ));
        step(insn(
            0x10c,
            2,
            vec![
                op(
                    "LOAD",
                    Some(v("unique", 2, 4)),
                    vec![v("const", 0, 8), a2.clone()],
                ),
                op("INT_SEXT", Some(a2.clone()), vec![v("unique", 2, 4)]),
            ],
        ));
        let resolved = step(insn(0x10e, 2, vec![op("BRANCHIND", None, vec![a2])]));
        assert_eq!(
            resolved,
            Some(Resolved::Table {
                targets: (0..10).map(|i| 0x1000 + i * 8).collect(),
                bytes: std::iter::once(table..table + 40).collect(),
            })
        );
    }

    #[test]
    fn table_bytes_keep_distant_tables_apart() {
        // glibc's vfprintf: an index byte table in .rodata selects an entry
        // of a pointer table in .data.rel.ro, with all the code between.
        assert_eq!(
            runs(vec![
                0x112ec8..0x112ed0,
                0x20221..0x20222,
                0x20220..0x20221,
                0x112ec0..0x112ec8,
                0x20224..0x20225,
            ]),
            vec![0x20220..0x20222, 0x20224..0x20225, 0x112ec0..0x112ed0]
        );
    }
}
