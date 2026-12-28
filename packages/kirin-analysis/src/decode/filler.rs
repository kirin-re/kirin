//! Recognition of filler instructions from their p-code on any instruction set.
//!
//! Filler is what an assembler or linker puts into alignment gaps. It consists of instructions that
//! do nothing and traps that stop execution. Because the check reads only p-code, no instruction
//! set needs a list of its padding instructions.

use super::pcode::{Instruction, Op, Space, Varnode};
use kirin_engine_protocol::Opcode;

/// Returns `true` if `instruction` only fills space, judged from its p-code.
///
/// An instruction that writes decoding context (e.g. a Thumb `it`) is never filler, even if
/// it has no p-code. Otherwise two kinds of instruction count:
///
/// - An instruction that changes no register, flag, or memory. Examples are `nop`, RISC-V `c.nop`,
///   a register moved to itself (`mov r0,r0`), and a register combined with an identity constant
///   (PowerPC `ori r0,r0,0`).
/// - A trap that ends execution (x86 `int3` and `ud2`, ARM `udf`, and AArch64 `brk`).
///
/// Hints such as `yield` or a prefetch go through a user-defined operation and are not filler. A
/// system call is not filler either, because execution continues after it.
pub(super) fn fills(instruction: &Instruction) -> bool {
    instruction.context_commits == 0
        && (changes_nothing(&instruction.ops) || traps(&instruction.ops))
}

/// Symbolic value of a varnode while the ops of a single instruction run.
#[derive(Clone, Copy, PartialEq)]
enum Value {
    /// The value the varnode had before the instruction.
    Original(Key),
    Constant(u64),
    Unknown,
}

/// Storage location of a varnode. Varnodes with equal keys are the same storage.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Key {
    space: SpaceKind,
    offset: u64,
    size: u64,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum SpaceKind {
    // Temporaries of the instruction. They are discarded when the instruction ends.
    Unique,
    Register,
    Memory,
}

impl Key {
    fn of(varnode: &Varnode) -> Option<Self> {
        let space = match varnode.space {
            Space::Const => return None,
            Space::Unique => SpaceKind::Unique,
            Space::Register => SpaceKind::Register,
            _ => SpaceKind::Memory,
        };
        Some(Key {
            space,
            offset: varnode.offset,
            size: varnode.size,
        })
    }
}

// Runs the ops symbolically and checks that each register or memory location that they write ends
// up with its original value.
//
// Only a copy, or arithmetic with an identity constant such as `x | 0` or `x << 0`, leaves a value
// unchanged. Any other write to a register or memory counts as a change. A store, a branch, a load,
// and a user-defined operation also count, even when the result goes to a temporary. A load can
// reach memory-mapped I/O, and a user-defined operation can do anything.
fn changes_nothing(ops: &[Op]) -> bool {
    let mut written: Vec<(Key, Value)> = Vec::new();
    let value_at = |written: &[(Key, Value)], key: Key| {
        written
            .iter()
            .rev()
            .find(|(at, _)| *at == key)
            .map_or(Value::Original(key), |(_, value)| *value)
    };

    for op in ops {
        if matches!(op.opcode, Opcode::Load | Opcode::Callother) {
            return false;
        }
        let Some(output) = &op.output else {
            return false;
        };
        let Some(key) = Key::of(output) else {
            return false;
        };
        let inputs: Vec<Value> = op
            .inputs
            .iter()
            .map(|varnode| {
                Key::of(varnode).map_or(Value::Constant(varnode.offset), |key| {
                    value_at(&written, key)
                })
            })
            .collect();
        let all_ones = if output.size >= 8 {
            u64::MAX
        } else {
            (1u64 << (output.size * 8)) - 1
        };
        let identity = |kept: Value, other: Value, neutral: u64| {
            (other == Value::Constant(neutral)).then_some(kept)
        };
        let value = match (op.opcode, inputs.as_slice()) {
            (Opcode::Copy, [a]) => Some(*a),
            (Opcode::IntOr | Opcode::IntXor | Opcode::IntAdd, [a, b]) => {
                identity(*a, *b, 0).or_else(|| identity(*b, *a, 0))
            }
            (Opcode::IntSub | Opcode::IntLeft | Opcode::IntRight | Opcode::IntSright, [a, b]) => {
                identity(*a, *b, 0)
            }
            (Opcode::IntAnd, [a, b]) => {
                identity(*a, *b, all_ones).or_else(|| identity(*b, *a, all_ones))
            }
            (Opcode::IntMult, [a, b]) => identity(*a, *b, 1).or_else(|| identity(*b, *a, 1)),
            _ => None,
        };
        written.push((key, value.unwrap_or(Value::Unknown)));
    }

    written
        .iter()
        .filter(|(key, _)| key.space != SpaceKind::Unique)
        .all(|(key, _)| value_at(&written, *key) == Value::Original(*key))
}

// Returns `true` for an instruction that only raises a trap and never continues.
//
// SLEIGH models a trap as a user-defined operation that yields the handler address, followed
// by an indirect branch or call to that address. A trap that ends execution, such as `ud2`,
// ends with the branch. A trap modelled as a call into the handler, such as `int3`, ends
// with a return. A system call continues after the call, so it does not count.
fn traps(ops: &[Op]) -> bool {
    if !ops
        .last()
        .is_some_and(|op| matches!(op.opcode, Opcode::Branchind | Opcode::Return))
    {
        return false;
    }
    let mut handlers: Vec<Key> = Vec::new();
    let mut entered = false;

    for op in ops {
        match op.opcode {
            Opcode::Callother => match op.output.as_ref().and_then(Key::of) {
                Some(key) => handlers.push(key),
                None => return false,
            },
            Opcode::Branchind | Opcode::Callind => {
                let Some(target) = op.inputs.first().and_then(Key::of) else {
                    return false;
                };
                if !handlers.contains(&target) {
                    return false;
                }
                entered = true;
            }
            Opcode::Return if entered => {}
            _ => return false,
        }
    }
    entered
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lifted(ops: Vec<Op>, context_commits: u32) -> Instruction {
        Instruction {
            address: 0,
            size: 4,
            bytes: vec![0; 4],
            mnemonic: String::new(),
            operands: String::new(),
            ops,
            context_commits,
            operand_pieces: Default::default(),
        }
    }

    // Parses ops in the text form that `kuna raw-pcode` prints. An op is written `out=OPCODE(in,
    // ...)`, and a varnode `space:offset:size`.
    fn ops(text: &str) -> Vec<Op> {
        let varnode = |text: &str| {
            let mut parts = text.trim().split(':');
            let space = parts.next().unwrap();
            let offset = u64::from_str_radix(parts.next().unwrap().trim_start_matches("0x"), 16);
            Varnode {
                space: Space::named(space),
                offset: offset.unwrap(),
                size: parts.next().unwrap().parse().unwrap(),
            }
        };
        text.split(';')
            .filter(|op| !op.trim().is_empty())
            .map(|op| {
                let (output, call) = op.split_once('=').unwrap();
                let (opcode, inputs) = call.trim_end_matches(')').split_once('(').unwrap();
                Op {
                    opcode: Opcode::from_name(opcode.trim()).expect("a p-code opcode"),
                    output: (output.trim() != "None").then(|| varnode(output)),
                    inputs: inputs
                        .split(',')
                        .filter(|i| !i.trim().is_empty())
                        .map(varnode)
                        .collect(),
                }
            })
            .collect()
    }

    #[test]
    fn padding_of_each_instruction_set_is_filler() {
        for (instruction, pcode) in [
            ("nop", ""),
            (
                "x86 nop word ptr [rax+rax]",
                "unique:0x9300:8=INT_MULT(register:0x0:8, const:0x1:8); unique:0x9500:8=INT_ADD(register:0x0:8, unique:0x9300:8)",
            ),
            (
                "RISC-V c.nop",
                "unique:0x29900:1=COPY(const:0x0:1); unique:0x29900:1=COPY(unique:0x29900:1)",
            ),
            ("ARMv5 mov r0,r0", "register:0x20:4=COPY(register:0x20:4)"),
            ("x86 lea rsi,[rsi]", "register:0x30:8=COPY(register:0x30:8)"),
            (
                "PowerPC ori r0,r0,0",
                "register:0x0:8=INT_OR(register:0x0:8, const:0x0:8)",
            ),
            (
                "AArch64 orr x2,x2,xzr",
                "register:0x4010:8=INT_OR(register:0x4010:8, const:0x0:8)",
            ),
            (
                "x86 int3",
                "unique:0x9c600:8=CALLOTHER(const:0x12:4, const:0x3:1); None=CALLIND(unique:0x9c600:8); None=RETURN(const:0x0:1)",
            ),
            (
                "x86 ud2",
                "unique:0xe1c00:8=CALLOTHER(const:0x4f:4); None=BRANCHIND(unique:0xe1c00:8)",
            ),
            (
                "AArch64 brk",
                "register:0x0:8=CALLOTHER(const:0x54:4, const:0x0:2, const:0x400008:8); None=BRANCHIND(register:0x0:8)",
            ),
        ] {
            assert!(fills(&lifted(ops(pcode), 0)), "{instruction}");
        }
    }

    #[test]
    fn instructions_with_an_effect_are_not_filler() {
        for (instruction, pcode) in [
            (
                "x86 mov eax,eax, which clears the upper half",
                "register:0x0:4=COPY(register:0x0:4); register:0x0:8=INT_ZEXT(register:0x0:4)",
            ),
            (
                "ARM movs r0,r0, which sets flags",
                "register:0x68:1=COPY(register:0x62:1); register:0x20:4=COPY(register:0x20:4)",
            ),
            (
                "MIPS or a1,zero,zero",
                "register:0x14:4=INT_OR(const:0x0:4, const:0x0:4)",
            ),
            ("AArch64 yield", "None=CALLOTHER(const:0x7e:4)"),
            (
                "AArch64 prfm",
                "unique:0xc800:8=COPY(register:0x4000:8); None=CALLOTHER(const:0x42:4, unique:0xc800:8)",
            ),
            (
                "x86 int 0x80, which continues",
                "unique:0x9c900:8=CALLOTHER(const:0x12:4, const:0x80:1); None=CALLIND(unique:0x9c900:8)",
            ),
            ("PowerPC blr", "None=RETURN(register:0x1040:8)"),
            (
                "x86 jmp rax",
                "unique:0x100:8=COPY(register:0x0:8); None=BRANCHIND(unique:0x100:8)",
            ),
            (
                "a load into a temporary",
                "unique:0x100:8=LOAD(const:0x1b1:8, register:0x20:8)",
            ),
            (
                "a user-defined operation into a temporary",
                "unique:0x100:8=CALLOTHER(const:0x7e:4)",
            ),
            (
                "a store of a register to its own address",
                "None=STORE(const:0x1b1:8, register:0x20:8, register:0x20:8)",
            ),
        ] {
            assert!(!fills(&lifted(ops(pcode), 0)), "{instruction}");
        }
    }

    #[test]
    fn an_instruction_that_writes_decoding_context_is_not_filler() {
        // Thumb `it` lifts to no p-code but writes decoding context for the instructions that
        // follow it.
        assert!(fills(&lifted(Vec::new(), 0)));
        assert!(!fills(&lifted(Vec::new(), 1)));
    }
}
