//! Lifting code windows to raw p-code and listing them as plain disassembly.
//!
//! The program is loaded once, the same way `kuna raw-pcode` loads it for a bounded window. Each
//! window is then lifted with the walk that `raw-pcode` itself uses
//! (`kuna_cli::kirin::Window::walk`).

use kirin_core::encoding::OperandPieces;
use kirin_core::program::{OperandPiece, OperandPieceKind};
use kirin_engine_protocol::{
    DecodeError, Input, Instruction, Lifted, Op, Opcode, PlainInstruction, Stop, Varnode, Window,
};
use kuna_cli::kirin::CodeImage;
use kuna_console::engine::{
    ConsoleProgram, OperandPiece as KunaOperandPiece, PieceKind, RawPcodeVarnode,
};
use kuna_num::opcodes::{OpCode, get_opcode};

/// Program loaded once for lifting and disassembling code windows.
pub struct Decoder {
    image: CodeImage,
}

impl Decoder {
    /// Loads `input` for decoding.
    ///
    /// # Errors
    ///
    /// Returns the loader's error message.
    pub fn open(input: &Input) -> Result<Self, String> {
        Ok(Decoder {
            image: crate::overlay::with_observer(input, || {
                crate::input::load(input)?.code_image()
            })?,
        })
    }

    /// Lifts the instructions of each window.
    ///
    /// # Errors
    ///
    /// Returns an error if a window does not start in mapped memory.
    pub fn lift(&self, windows: &[Window]) -> Result<Vec<Lifted>, String> {
        windows
            .iter()
            .map(
                |&Window {
                     start,
                     count,
                     bytes,
                 }| {
                    self.image
                        .window(start, count.map(|count| count as usize), bytes, lift)
                },
            )
            .collect()
    }

    /// Lists the instructions of a window as plain disassembly shows them.
    ///
    /// # Errors
    ///
    /// Returns an error if the window does not start in mapped memory.
    pub fn disassemble(&self, request: &Window) -> Result<Vec<PlainInstruction>, String> {
        let Window {
            start,
            count,
            bytes,
        } = *request;
        self.image.window(
            start,
            count.map(|count| count as usize),
            bytes,
            |prog, window| {
                window
                    .disassemble(prog)
                    .into_iter()
                    .map(|row| PlainInstruction {
                        address: window.address(row.addr),
                        size: row.size,
                        mnemonic: row.mnemonic,
                        operands: row.operands,
                    })
                    .collect()
            },
        )
    }
}

fn lift(prog: &ConsoleProgram, window: &kuna_cli::kirin::Window) -> Lifted {
    let mut spaces = Spaces::default();
    let mut instructions = Vec::new();
    let mut ops = Vec::new();
    let mut inputs = Vec::new();
    let mut seen_registers = std::collections::BTreeSet::new();
    let mut registers = Vec::new();
    let reg_space = prog.arch().manage().get_space_by_name("register");
    let translate = prog.arch().translate();
    let mut record_register = |v: &RawPcodeVarnode| {
        if v.space != "register" || !seen_registers.insert((v.offset, u64::from(v.size))) {
            return;
        }
        if let Some(space) = reg_space
            && let Ok(size) = i32::try_from(v.size)
        {
            let name = translate.get_register_name(space, v.offset, size);
            if !name.is_empty() {
                registers.push((v.offset, u64::from(v.size), name));
            }
        }
    };
    let walked = window.walk(
        prog,
        // Nothing is skipped, so the window ends at the first code unit that does not decode.
        |_, _| false,
        |instruction| {
            let context_commits = prog.arch().translate().last_context_commits().len() as u32;
            for op in &instruction.ops {
                if let Some(out) = &op.output {
                    record_register(out);
                }
                for input in &op.inputs {
                    record_register(input);
                }
                ops.push(Op {
                    opcode: opcode(op.opcode),
                    output: op.output.as_ref().map(|v| spaces.varnode(v)),
                    inputs: u16::try_from(op.inputs.len())
                        .expect("a p-code operation has fewer than 65536 inputs"),
                });
                inputs.extend(op.inputs.iter().map(|v| spaces.varnode(v)));
            }
            let address = window.address(instruction.offset);
            let operand_pieces = OperandPieces::encode(&operand_pieces(instruction.pieces))
                .as_bytes()
                .to_vec();
            instructions.push(Instruction {
                address,
                bytes: instruction.bytes,
                mnemonic: instruction.mnemonic,
                operands: instruction.operands,
                ops: u32::try_from(instruction.ops.len())
                    .expect("an instruction has fewer than 2^32 p-code operations"),
                context_commits,
                operand_pieces,
            });
        },
    );
    Lifted {
        spaces: spaces.names,
        instructions,
        ops,
        inputs,
        registers,
        error: walked.error.map(|message| DecodeError {
            address: window.address(walked.end),
            message,
        }),
        stop: match walked.stop {
            kuna_cli::kirin::Stop::DecodeError => Stop::DecodeError,
            kuna_cli::kirin::Stop::InstructionLimit => Stop::InstructionLimit,
            kuna_cli::kirin::Stop::MappedEnd => Stop::MappedEnd,
            kuna_cli::kirin::Stop::RangeEnd => Stop::RangeEnd,
        },
        truncated: walked.truncated,
        notes: walked.notes,
    }
}

fn operand_pieces(raw: Vec<KunaOperandPiece>) -> Vec<OperandPiece> {
    raw.into_iter()
        .map(|piece| {
            let start = u16::try_from(piece.span.start).ok()?;
            let end = u16::try_from(piece.span.end).ok()?;
            let kind = match piece.kind {
                PieceKind::Text => OperandPieceKind::Text,
                PieceKind::Register { offset, size, .. } => {
                    OperandPieceKind::Register { offset, size }
                }
                PieceKind::Constant { value, .. } => OperandPieceKind::Constant { value },
                PieceKind::Address {
                    offset,
                    code,
                    deref,
                    ..
                } => OperandPieceKind::Address {
                    offset,
                    code,
                    deref,
                },
                _ => OperandPieceKind::Text,
            };
            Some(OperandPiece { start, end, kind })
        })
        .collect::<Option<Vec<_>>>()
        .unwrap_or_default()
}

// Maps the name of an operation in raw p-code to the protocol opcode. The match has no fallback, so
// an opcode that Kuna adds fails to compile here.
fn opcode(name: &str) -> Opcode {
    let upstream = get_opcode(name).expect("raw p-code names its operations by their opcode names");
    match upstream {
        OpCode::CPUI_COPY => Opcode::Copy,
        OpCode::CPUI_LOAD => Opcode::Load,
        OpCode::CPUI_STORE => Opcode::Store,
        OpCode::CPUI_BRANCH => Opcode::Branch,
        OpCode::CPUI_CBRANCH => Opcode::Cbranch,
        OpCode::CPUI_BRANCHIND => Opcode::Branchind,
        OpCode::CPUI_CALL => Opcode::Call,
        OpCode::CPUI_CALLIND => Opcode::Callind,
        OpCode::CPUI_CALLOTHER => Opcode::Callother,
        OpCode::CPUI_RETURN => Opcode::Return,
        OpCode::CPUI_INT_EQUAL => Opcode::IntEqual,
        OpCode::CPUI_INT_NOTEQUAL => Opcode::IntNotequal,
        OpCode::CPUI_INT_SLESS => Opcode::IntSless,
        OpCode::CPUI_INT_SLESSEQUAL => Opcode::IntSlessequal,
        OpCode::CPUI_INT_LESS => Opcode::IntLess,
        OpCode::CPUI_INT_LESSEQUAL => Opcode::IntLessequal,
        OpCode::CPUI_INT_ZEXT => Opcode::IntZext,
        OpCode::CPUI_INT_SEXT => Opcode::IntSext,
        OpCode::CPUI_INT_ADD => Opcode::IntAdd,
        OpCode::CPUI_INT_SUB => Opcode::IntSub,
        OpCode::CPUI_INT_CARRY => Opcode::IntCarry,
        OpCode::CPUI_INT_SCARRY => Opcode::IntScarry,
        OpCode::CPUI_INT_SBORROW => Opcode::IntSborrow,
        OpCode::CPUI_INT_2COMP => Opcode::Int2comp,
        OpCode::CPUI_INT_NEGATE => Opcode::IntNegate,
        OpCode::CPUI_INT_XOR => Opcode::IntXor,
        OpCode::CPUI_INT_AND => Opcode::IntAnd,
        OpCode::CPUI_INT_OR => Opcode::IntOr,
        OpCode::CPUI_INT_LEFT => Opcode::IntLeft,
        OpCode::CPUI_INT_RIGHT => Opcode::IntRight,
        OpCode::CPUI_INT_SRIGHT => Opcode::IntSright,
        OpCode::CPUI_INT_MULT => Opcode::IntMult,
        OpCode::CPUI_INT_DIV => Opcode::IntDiv,
        OpCode::CPUI_INT_SDIV => Opcode::IntSdiv,
        OpCode::CPUI_INT_REM => Opcode::IntRem,
        OpCode::CPUI_INT_SREM => Opcode::IntSrem,
        OpCode::CPUI_BOOL_NEGATE => Opcode::BoolNegate,
        OpCode::CPUI_BOOL_XOR => Opcode::BoolXor,
        OpCode::CPUI_BOOL_AND => Opcode::BoolAnd,
        OpCode::CPUI_BOOL_OR => Opcode::BoolOr,
        OpCode::CPUI_FLOAT_EQUAL => Opcode::FloatEqual,
        OpCode::CPUI_FLOAT_NOTEQUAL => Opcode::FloatNotequal,
        OpCode::CPUI_FLOAT_LESS => Opcode::FloatLess,
        OpCode::CPUI_FLOAT_LESSEQUAL => Opcode::FloatLessequal,
        OpCode::CPUI_FLOAT_NAN => Opcode::FloatNan,
        OpCode::CPUI_FLOAT_ADD => Opcode::FloatAdd,
        OpCode::CPUI_FLOAT_DIV => Opcode::FloatDiv,
        OpCode::CPUI_FLOAT_MULT => Opcode::FloatMult,
        OpCode::CPUI_FLOAT_SUB => Opcode::FloatSub,
        OpCode::CPUI_FLOAT_NEG => Opcode::FloatNeg,
        OpCode::CPUI_FLOAT_ABS => Opcode::FloatAbs,
        OpCode::CPUI_FLOAT_SQRT => Opcode::FloatSqrt,
        OpCode::CPUI_FLOAT_INT2FLOAT => Opcode::FloatInt2float,
        OpCode::CPUI_FLOAT_FLOAT2FLOAT => Opcode::FloatFloat2float,
        OpCode::CPUI_FLOAT_TRUNC => Opcode::FloatTrunc,
        OpCode::CPUI_FLOAT_CEIL => Opcode::FloatCeil,
        OpCode::CPUI_FLOAT_FLOOR => Opcode::FloatFloor,
        OpCode::CPUI_FLOAT_ROUND => Opcode::FloatRound,
        OpCode::CPUI_MULTIEQUAL => Opcode::Multiequal,
        OpCode::CPUI_INDIRECT => Opcode::Indirect,
        OpCode::CPUI_PIECE => Opcode::Piece,
        OpCode::CPUI_SUBPIECE => Opcode::Subpiece,
        OpCode::CPUI_CAST => Opcode::Cast,
        OpCode::CPUI_PTRADD => Opcode::Ptradd,
        OpCode::CPUI_PTRSUB => Opcode::Ptrsub,
        OpCode::CPUI_SEGMENTOP => Opcode::Segmentop,
        OpCode::CPUI_CPOOLREF => Opcode::Cpoolref,
        OpCode::CPUI_NEW => Opcode::New,
        OpCode::CPUI_INSERT => Opcode::Insert,
        OpCode::CPUI_ZPULL => Opcode::Extract,
        OpCode::CPUI_POPCOUNT => Opcode::Popcount,
        OpCode::CPUI_LZCOUNT => Opcode::Lzcount,
        OpCode::CPUI_SPULL => Opcode::Spull,
        OpCode::CPUI_MAX => unreachable!("CPUI_MAX is a sentinel, not an operation"),
    }
}

// Collects the address space names of one window. Each name is stored once, and each varnode stores
// the index of its name.
#[derive(Default)]
struct Spaces {
    names: Vec<String>,
}

impl Spaces {
    fn varnode(&mut self, varnode: &RawPcodeVarnode) -> Varnode {
        let space = match self.names.iter().position(|name| *name == varnode.space) {
            Some(index) => index,
            None => {
                self.names.push(varnode.space.clone());
                self.names.len() - 1
            }
        };
        Varnode {
            space: u16::try_from(space).expect("a window names few address spaces"),
            offset: varnode.offset,
            size: varnode.size,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kuna_num::opcodes::get_opname;

    #[test]
    fn every_upstream_opcode_converts_to_the_protocol_opcode_of_its_name() {
        // SLEIGH names four decompiler-only opcodes by aliases (MULTIEQUAL is "BUILD").
        let aliases = [
            (OpCode::CPUI_MULTIEQUAL, Opcode::Multiequal),
            (OpCode::CPUI_INDIRECT, Opcode::Indirect),
            (OpCode::CPUI_PTRADD, Opcode::Ptradd),
            (OpCode::CPUI_PTRSUB, Opcode::Ptrsub),
        ];
        for raw in 1..OpCode::CPUI_MAX as i32 {
            let Some(upstream) = OpCode::from_i32(raw) else {
                continue;
            };
            let name = get_opname(upstream);
            let expected = aliases
                .iter()
                .find(|(alias, _)| *alias == upstream)
                .map_or_else(|| Opcode::from_name(name), |(_, opcode)| Some(*opcode));
            assert_eq!(Some(opcode(name)), expected, "{name}");
        }
    }
}
