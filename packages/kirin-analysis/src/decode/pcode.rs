//! Raw p-code of lifted instructions.
//!
//! The address space of each varnode is classified here.
//!
//! In the engine's output, a varnode's space is an index into the window's space names.
//! All operations of a window are in one list. Kirin splits them up so that each
//! instruction has its own operations with the kind of each space. An instruction can then be read
//! outside its window.

use std::collections::BTreeMap;
use std::sync::Arc;

use kirin_core::note::Note;
use kirin_core::pcode as core_pcode;
use kirin_engine_protocol::{Lifted, Opcode};
use smallvec::SmallVec;

//
// MARK: Listings
//

/// Lifted instruction with its raw p-code.
#[derive(Clone, Debug)]
pub(crate) struct Instruction {
    pub address: u64,
    pub size: u64,
    pub bytes: Vec<u8>,
    pub mnemonic: String,
    pub operands: String,
    pub ops: Vec<Op>,

    /// Number of decoding context writes that the instruction committed (e.g. by a Thumb
    /// `it`).
    pub context_commits: u32,
    pub operand_pieces: kirin_core::encoding::OperandPieces,
}

/// P-code operation.
#[derive(Clone, Debug)]
pub struct Op {
    pub opcode: Opcode,
    pub output: Option<Varnode>,

    // Nearly every operation has at most three inputs, and up to three inputs are stored without an
    // allocation.
    pub inputs: SmallVec<[Varnode; 3]>,
}

/// Input or output of a p-code operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Varnode {
    pub space: Space,
    pub offset: u64,
    pub size: u64,
}

/// Kind of address space that decoding distinguishes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Space {
    Const,

    /// Temporaries of a single instruction.
    Unique,
    Register,

    /// The `ram` space, where code and data have their addresses.
    Ram,

    /// Any other space (e.g. the separate code or I/O space of some processors).
    Other,
}

impl Space {
    /// Returns the kind of the space named `name`.
    pub fn named(name: &str) -> Self {
        match name {
            "const" => Space::Const,
            "unique" => Space::Unique,
            "register" => Space::Register,
            "ram" => Space::Ram,
            _ => Space::Other,
        }
    }
}

/// Raw SLEIGH p-code lifted for one or more address ranges, together with architectural register
/// names keyed by `(offset, size)`.
#[derive(Clone, Debug, Default)]
pub struct LiftedPcode {
    pub instructions: BTreeMap<u64, Arc<[core_pcode::PcodeOp]>>,
    pub registers: BTreeMap<(u64, u64), String>,
}

impl LiftedPcode {
    /// Returns `true` if no instructions or register names were lifted.
    pub fn is_empty(&self) -> bool {
        self.instructions.is_empty() && self.registers.is_empty()
    }
}

impl Op {
    /// Converts this internal decode operation into a compact [`core_pcode::PcodeOp`].
    pub(crate) fn into_core(self) -> core_pcode::PcodeOp {
        let convert_varnode = |v: Varnode| core_pcode::Varnode {
            space: match v.space {
                Space::Const => core_pcode::Space::Const,
                Space::Unique => core_pcode::Space::Unique,
                Space::Register => core_pcode::Space::Register,
                Space::Ram => core_pcode::Space::Ram,
                Space::Other => core_pcode::Space::Other,
            },
            offset: v.offset,
            size: u32::try_from(v.size).unwrap_or(u32::MAX),
        };
        core_pcode::PcodeOp {
            opcode: self.opcode,
            output: self.output.map(convert_varnode),
            inputs: self
                .inputs
                .into_iter()
                .map(convert_varnode)
                .collect::<Vec<_>>()
                .into_boxed_slice(),
        }
    }
}

/// Window of instructions that the engine lifted, converted for decoding.
pub(crate) struct Listing {
    /// Instructions of the window.
    pub instructions: Vec<Instruction>,

    /// Architectural register names for `(offset, size)`.
    pub registers: std::collections::BTreeMap<(u64, u64), String>,

    /// Address and message of the decode failure that stopped the window early. It is `None` if no
    /// failure stopped the window.
    pub error: Option<(u64, String)>,

    /// If true, the window ended before it reached the bounds of the request.
    pub truncated: bool,

    /// Notes that the engine recorded about the window.
    pub notes: Vec<Note>,
}

impl Listing {
    /// Converts a lifted window and assigns each instruction its own operations.
    ///
    /// # Errors
    ///
    /// Returns `Error::Protocol` if a varnode has a space index outside the window's space names,
    /// or if the window has more or fewer operations or inputs than its instructions need.
    pub fn of(lifted: Lifted) -> crate::Result<Self> {
        let malformed = |message: &str| crate::Error::Protocol(message.into());
        let spaces: Vec<Space> = lifted
            .spaces
            .iter()
            .map(|name| Space::named(name))
            .collect();
        let varnode = |varnode: &kirin_engine_protocol::Varnode| {
            Ok(Varnode {
                space: *spaces
                    .get(usize::from(varnode.space))
                    .ok_or_else(|| malformed("A varnode names an unlisted address space"))?,
                offset: varnode.offset,
                size: u64::from(varnode.size),
            })
        };
        let mut ops = lifted.ops.iter();
        let mut inputs = lifted.inputs.iter();
        let instructions = lifted
            .instructions
            .into_iter()
            .map(|instruction| {
                let ops = (0..instruction.ops)
                    .map(|_| {
                        let op = ops
                            .next()
                            .ok_or_else(|| malformed("The engine listed too few operations"))?;
                        Ok(Op {
                            opcode: op.opcode,
                            output: op.output.as_ref().map(varnode).transpose()?,
                            inputs: (0..op.inputs)
                                .map(|_| {
                                    varnode(inputs.next().ok_or_else(|| {
                                        malformed("The engine listed too few inputs")
                                    })?)
                                })
                                .collect::<crate::Result<_>>()?,
                        })
                    })
                    .collect::<crate::Result<_>>()?;
                Ok(Instruction {
                    address: instruction.address,
                    size: instruction.bytes.len() as u64,
                    bytes: instruction.bytes,
                    mnemonic: instruction.mnemonic,
                    operands: instruction.operands,
                    ops,
                    context_commits: instruction.context_commits,
                    operand_pieces: kirin_core::encoding::OperandPieces::from_bytes(
                        &instruction.operand_pieces,
                    ),
                })
            })
            .collect::<crate::Result<_>>()?;
        if ops.next().is_some() || inputs.next().is_some() {
            return Err(malformed("The engine listed too many operations or inputs"));
        }
        let registers = lifted
            .registers
            .into_iter()
            .map(|(offset, size, name)| ((offset, size), name))
            .collect();
        Ok(Listing {
            instructions,
            registers,
            error: lifted.error.map(|error| (error.address, error.message)),
            truncated: lifted.truncated,
            notes: lifted.notes.into_iter().map(Note::Engine).collect(),
        })
    }
}

//
// MARK: References and flow
//

impl Instruction {
    /// Returns the memory references of the instruction.
    ///
    /// Explicit RAM varnodes are memory accesses. Constants are not assumed to be pointers,
    /// except the address an x86 `LEA` forms. Control-flow targets are not references.
    pub fn memory_references(
        &self,
        architecture: &str,
    ) -> Vec<kirin_core::program::MemoryReference> {
        use kirin_core::program::{MemoryReference, ReferenceKind};
        let mut references: Vec<MemoryReference> = Vec::new();
        let mut push = |address: u64, kind: ReferenceKind, size: u64| {
            let size = u8::try_from(size).unwrap_or(0);

            match references
                .iter_mut()
                .find(|r| r.address == address && r.kind == kind)
            {
                Some(existing) => existing.size = existing.size.max(size),
                None => references.push(MemoryReference {
                    address,
                    kind,
                    size,
                }),
            }
        };

        for op in &self.ops {
            // x86 `LEA` forms an address. The lifted constant is used, not the display
            // operand or a scalar immediate from an unrelated instruction.
            if matches!(architecture, "X86_64" | "I386")
                && self.mnemonic.eq_ignore_ascii_case("lea")
                && op.opcode == Opcode::Copy
                && op
                    .output
                    .as_ref()
                    .is_some_and(|out| out.space == Space::Register)
                && let [input] = op.inputs.as_slice()
                && input.space == Space::Const
            {
                push(input.offset, ReferenceKind::Address, 0);
            }

            for (index, input) in op.inputs.iter().enumerate() {
                let control_target = index == 0
                    && matches!(op.opcode, Opcode::Call | Opcode::Branch | Opcode::Cbranch);
                if input.space == Space::Ram && !control_target {
                    push(input.offset, ReferenceKind::Read, input.size);
                }
            }

            if let Some(output) = &op.output
                && output.space == Space::Ram
            {
                push(output.offset, ReferenceKind::Write, output.size);
            }
        }

        references
    }

    /// Returns the sorted, deduplicated constant inputs that may be absolute addresses.
    ///
    /// In code that is not position independent, constants can be addresses (e.g. a string
    /// address loaded as an immediate, or the base of a table). Branch and call targets are
    /// excluded. The address of the next instruction is excluded too, because a call pushes it as
    /// its return address.
    pub fn constant_addresses(&self) -> Vec<u64> {
        let next = self.address.saturating_add(self.size);
        let mut constants: Vec<u64> = self
            .ops
            .iter()
            .filter(|op| !matches!(op.opcode, Opcode::Branch | Opcode::Cbranch | Opcode::Call))
            .flat_map(|op| {
                // The first input of LOAD and STORE is a constant that selects the address space.
                let skip = usize::from(matches!(op.opcode, Opcode::Load | Opcode::Store));
                op.inputs.iter().skip(skip)
            })
            .filter(|input| input.space == Space::Const && input.offset != next)
            .map(|input| input.offset)
            .collect();
        constants.sort_unstable();
        constants.dedup();

        constants
    }

    /// Returns loads and stores at a constant plus a computed offset (e.g. `[table +
    /// i*4]`).
    ///
    /// Each entry is `(constant, is_write, access_size)`. A field access off a base register has
    /// the same shape, so callers must check that the constant is a mapped address.
    pub fn indexed_accesses(&self) -> Vec<(u64, bool, u64)> {
        let mut sums = std::collections::BTreeMap::new();
        let mut accesses = Vec::new();

        for op in &self.ops {
            match (op.opcode, op.inputs.as_slice(), &op.output) {
                (Opcode::IntAdd, [a, b], Some(out)) if out.space == Space::Unique => {
                    // Tracks a constant plus a computed offset. More computed offsets may be added
                    // to the sum, as in `[base + i + i*1]`.
                    let carried = |v: &Varnode| {
                        (v.space == Space::Unique)
                            .then(|| sums.get(&v.offset).copied())
                            .flatten()
                    };
                    let constant = match (a.space, b.space) {
                        (Space::Const, Space::Const) => None,
                        (Space::Const, _) => Some(a.offset),
                        (_, Space::Const) => Some(b.offset),
                        _ => match (carried(a), carried(b)) {
                            (Some(base), None) | (None, Some(base)) => Some(base),
                            _ => None,
                        },
                    };

                    match constant {
                        Some(constant) => sums.insert(out.offset, constant),
                        None => sums.remove(&out.offset),
                    };
                }
                (Opcode::Load, [_, address], Some(out)) if address.space == Space::Unique => {
                    if let Some(base) = sums.get(&address.offset) {
                        accesses.push((*base, false, out.size));
                    }
                }
                (Opcode::Store, [_, address, value], _) if address.space == Space::Unique => {
                    if let Some(base) = sums.get(&address.offset) {
                        accesses.push((*base, true, value.size));
                    }
                }
                (_, _, Some(out)) if out.space == Space::Unique => {
                    sums.remove(&out.offset);
                }
                _ => {}
            }
        }

        accesses
    }

    /// Returns how control leaves the instruction, judged from its p-code.
    pub fn flow(&self) -> crate::decode::flow::Flow {
        use crate::decode::flow::Flow;

        // A p-code-local branch skips part of the instruction. The skipped part is either a
        // predicated body (ARM condition codes or Thumb IT blocks) or a repeat loop. Either way,
        // the instruction can continue to the next one, so any return or branch in its body is
        // conditional rather than unconditional. Lifters express the skip as a p-code-relative
        // branch or as a branch to the address after the instruction.
        let next = self.address.saturating_add(self.size);
        let local = self.ops.iter().any(|op| {
            matches!(op.opcode, Opcode::Branch | Opcode::Cbranch)
                && op
                    .inputs
                    .first()
                    .is_some_and(|input| input.space != Space::Ram || input.offset == next)
        });
        let target = |op: &Op| {
            op.inputs
                .first()
                .filter(|input| input.space == Space::Ram)
                .map(|input| input.offset)
        };

        if local {
            for op in self.ops.iter().rev() {
                match (op.opcode, target(op)) {
                    (Opcode::Call, Some(target)) => return Flow::Call(target),
                    (Opcode::Branch | Opcode::Cbranch, Some(target)) => {
                        return Flow::Conditional(target);
                    }
                    (Opcode::Return, _) => return Flow::ConditionalReturn,
                    (Opcode::Branchind, _) => return Flow::Indirect,
                    _ => {}
                }
            }
            return Flow::Next;
        }

        for op in self.ops.iter().rev() {
            match (op.opcode, target(op)) {
                (Opcode::Call, Some(target)) => return Flow::Call(target),
                (Opcode::Branch, Some(target)) => return Flow::Jump(target),
                (Opcode::Cbranch, Some(target)) => return Flow::Conditional(target),
                (Opcode::Return, _) => return Flow::Stop,
                (Opcode::Branchind, _) => return Flow::Indirect,
                _ => {}
            }
        }

        Flow::Next
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decode::flow::Flow;

    #[test]
    fn constants_and_indexed_bases_exclude_space_ids_and_return_addresses() {
        let instruction = insn(
            4096,
            8,
            vec![
                // Reads value = [0x8108 + rdx + rdx*1]. The base is added first.
                op(
                    "INT_ADD",
                    Some(v("unique", 1, 8)),
                    vec![v("register", 16, 8), v("const", 0x8108, 8)],
                ),
                op(
                    "INT_ADD",
                    Some(v("unique", 2, 8)),
                    vec![v("unique", 1, 8), v("register", 16, 8)],
                ),
                op(
                    "LOAD",
                    Some(v("register", 0, 2)),
                    vec![v("const", 0x5555, 8), v("unique", 2, 8)],
                ),
                // [rbx + 0x20] has the same shape. Callers filter it out by checking the mapping.
                op(
                    "INT_ADD",
                    Some(v("unique", 3, 8)),
                    vec![v("register", 24, 8), v("const", 0x20, 8)],
                ),
                op(
                    "STORE",
                    None,
                    vec![
                        v("const", 0x5555, 8),
                        v("unique", 3, 8),
                        v("register", 0, 4),
                    ],
                ),
                // A pushed return address is not a data reference.
                op("COPY", Some(v("unique", 4, 8)), vec![v("const", 4104, 8)]),
                op(
                    "COPY",
                    Some(v("register", 56, 4)),
                    vec![v("const", 0x80a3, 4)],
                ),
                op("BRANCHIND", None, vec![v("register", 0, 8)]),
            ],
        );
        assert_eq!(
            instruction.indexed_accesses(),
            [(0x8108, false, 2), (0x20, true, 4)]
        );
        assert_eq!(instruction.constant_addresses(), [0x20, 0x80a3, 0x8108]);
        assert!(matches!(instruction.flow(), Flow::Indirect));
    }

    #[test]
    fn memory_references_use_ram_varnodes_not_constants_or_flow_targets() {
        use kirin_core::program::{MemoryReference, ReferenceKind};
        let instruction = insn(
            4096,
            4,
            vec![
                op("COPY", Some(v("register", 0, 0)), vec![v("const", 8192, 0)]),
                op("CALL", None, vec![v("ram", 12288, 0)]),
                op("COPY", Some(v("register", 0, 0)), vec![v("ram", 8192, 2)]),
                op(
                    "INT_ADD",
                    Some(v("ram", 8192, 4)),
                    vec![v("ram", 8192, 4), v("const", 1, 0)],
                ),
            ],
        );
        assert_eq!(
            instruction.memory_references("X86_64"),
            vec![
                MemoryReference {
                    address: 8192,
                    kind: ReferenceKind::Read,
                    size: 4,
                },
                MemoryReference {
                    address: 8192,
                    kind: ReferenceKind::Write,
                    size: 4,
                },
            ]
        );
    }

    #[test]
    fn address_formation_is_not_a_read_or_a_scalar_pointer_guess() {
        let mut instruction = insn(
            29068,
            7,
            vec![op(
                "COPY",
                Some(v("register", 48, 8)),
                vec![v("const", 12133, 8)],
            )],
        );
        instruction.mnemonic = "LEA".into();
        let refs = instruction.memory_references("X86_64");
        assert_eq!(refs.len(), 1);
        assert_eq!(refs[0].address, 12133);
        assert_eq!(refs[0].kind, kirin_core::program::ReferenceKind::Address);
        assert!(instruction.memory_references("Unknown").is_empty());
        instruction.mnemonic = "MOV".into();
        assert!(instruction.memory_references("X86_64").is_empty());
        instruction.mnemonic = "LEA".into();
        instruction.ops[0].inputs[0].space = Space::Unique;
        assert!(instruction.memory_references("X86_64").is_empty());
    }

    #[test]
    fn instruction_local_conditions_continue_to_the_next_instruction() {
        let skip = || op("CBRANCH", None, vec![v("const", 2, 0)]);
        let conditional_return = insn(
            4096,
            4,
            vec![skip(), op("RETURN", None, vec![v("register", 0, 0)])],
        );
        assert!(matches!(conditional_return.flow(), Flow::ConditionalReturn));
        let predicated = |ops: Vec<Op>| insn(4096, 4, ops).flow();
        assert!(matches!(
            predicated(vec![skip(), op("BRANCH", None, vec![v("ram", 8192, 0)])]),
            Flow::Conditional(8192)
        ));
        assert!(matches!(
            predicated(vec![skip(), op("CALL", None, vec![v("ram", 8192, 0)])]),
            Flow::Call(8192)
        ));

        // A branch to the address of the next instruction is also a predicate.
        assert!(matches!(
            predicated(vec![
                op("CBRANCH", None, vec![v("ram", 4100, 0)]),
                op("RETURN", None, vec![v("register", 0, 0)]),
            ]),
            Flow::ConditionalReturn
        ));

        // A repeat loop inside one instruction continues to the next.
        assert!(matches!(
            predicated(vec![op("BRANCH", None, vec![v("const", 0, 0)])]),
            Flow::Next
        ));
    }

    #[test]
    fn listings_give_each_instruction_its_operations_with_their_spaces() {
        use kirin_engine_protocol as protocol;
        let varnode = |space, offset| protocol::Varnode {
            space,
            offset,
            size: 4,
        };
        let instruction = |address, ops| protocol::Instruction {
            address,
            bytes: vec![0x90, 0x90],
            mnemonic: "MOV".into(),
            operands: String::new(),
            ops,
            context_commits: 0,
            operand_pieces: Vec::new(),
        };
        let op = |inputs| protocol::Op {
            opcode: Opcode::Copy,
            output: Some(varnode(1, 8)),
            inputs,
        };
        let lifted = |space| Lifted {
            spaces: vec!["ram".into(), "register".into()],
            instructions: vec![instruction(0x1000, 1), instruction(0x1002, 2)],
            ops: vec![op(1), op(0), op(2)],
            inputs: vec![varnode(space, 0x2000), varnode(1, 0), varnode(0, 0x3000)],
            registers: vec![],
            error: None,
            stop: protocol::Stop::RangeEnd,
            truncated: false,
            notes: vec![],
        };
        let listing = Listing::of(lifted(0)).unwrap();
        let [first, second] = listing.instructions.as_slice() else {
            panic!("two instructions");
        };
        assert_eq!(first.size, 2);
        assert_eq!(first.ops.len(), 1);
        assert_eq!(first.ops[0].inputs[0].space, Space::Ram);
        assert_eq!(first.ops[0].output.unwrap().space, Space::Register);
        assert_eq!(second.ops.len(), 2);
        assert!(second.ops[0].inputs.is_empty());
        assert_eq!(
            second.ops[1].inputs.as_slice(),
            [
                Varnode {
                    space: Space::Register,
                    offset: 0,
                    size: 4
                },
                Varnode {
                    space: Space::Ram,
                    offset: 0x3000,
                    size: 4
                }
            ]
        );
        assert!(Listing::of(lifted(2)).is_err());
    }

    // Returns a varnode in `space`.
    fn v(space: &str, offset: u64, size: u64) -> Varnode {
        Varnode {
            space: Space::named(space),
            offset,
            size,
        }
    }

    // Returns an op with the SLEIGH opcode `opcode` (e.g. `INT_ADD`).
    fn op(opcode: &str, output: Option<Varnode>, inputs: Vec<Varnode>) -> Op {
        Op {
            opcode: Opcode::from_name(opcode).expect("a p-code opcode"),
            output,
            inputs: inputs.into(),
        }
    }

    // Returns an instruction of `size` bytes at `address` that lifts to `ops`.
    fn insn(address: u64, size: u64, ops: Vec<Op>) -> Instruction {
        Instruction {
            address,
            size,
            bytes: vec![0; size as usize],
            mnemonic: String::new(),
            operands: String::new(),
            ops,
            context_commits: 0,
            operand_pieces: Default::default(),
        }
    }
}
