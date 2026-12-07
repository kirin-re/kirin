//! Lifted instructions as decoding reads them: the engine's raw p-code, with each address
//! space named.
//!
//! The engine sends the space of a varnode as an index into the space names of its window.
//! An instruction here carries the names, so it keeps its meaning outside its window, such
//! as in a window kept for later resumes (`window::Window::serve`).

use kirin_engine_protocol::{Lifted, Opcode};
use std::sync::Arc;

/// Lifted instruction with its raw p-code.
#[derive(Clone, Debug)]
pub(crate) struct Instruction {
    pub address: u64,
    pub size: u64,
    pub bytes: Vec<u8>,
    pub mnemonic: String,
    pub operands: String,
    pub ops: Vec<Op>,

    /// Number of context writes the instruction committed, such as a Thumb `it`.
    pub context_commits: u32,
}

/// P-code operation.
#[derive(Clone, Debug)]
pub(crate) struct Op {
    pub opcode: Opcode,
    pub output: Option<Varnode>,
    pub inputs: Vec<Varnode>,
}

/// Input or output of a p-code operation.
#[derive(Clone, Debug)]
pub(crate) struct Varnode {
    pub space: Space,
    pub offset: u64,
    pub size: u64,
}

/// Name of an address space, such as `ram`, `register`, `unique` or `const`.
///
/// A window names a few spaces over thousands of varnodes, so each name is allocated once
/// per window and shared.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) struct Space(Arc<str>);

impl Space {
    /// Returns the name as a string slice.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for Space {
    fn from(text: &str) -> Self {
        Space(text.into())
    }
}

impl PartialEq<&str> for Space {
    fn eq(&self, other: &&str) -> bool {
        &*self.0 == *other
    }
}

impl std::fmt::Debug for Space {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

/// Window of instructions the engine lifted, as decoding reads it.
pub(crate) struct Listing {
    pub instructions: Vec<Instruction>,

    /// Where and why the engine stopped early.
    pub error: Option<(u64, String)>,
    pub truncated: bool,
    pub notes: Vec<String>,

    /// Code units that did not lift, with why, which a run past undecodable units skipped.
    pub skipped: Vec<(u64, String)>,
}

impl Listing {
    /// Converts a lifted window, naming the space of each varnode.
    ///
    /// # Errors
    ///
    /// Returns `Error::Protocol` if a varnode names a space the window does not list.
    pub fn of(lifted: Lifted) -> crate::Result<Self> {
        let spaces: Vec<Space> = lifted
            .spaces
            .iter()
            .map(|name| Space::from(name.as_str()))
            .collect();
        let varnode = |varnode: kirin_engine_protocol::Varnode| {
            Ok(Varnode {
                space: spaces
                    .get(usize::from(varnode.space))
                    .ok_or_else(|| {
                        crate::Error::Protocol("A varnode names an unlisted address space".into())
                    })?
                    .clone(),
                offset: varnode.offset,
                size: u64::from(varnode.size),
            })
        };
        let instructions = lifted
            .instructions
            .into_iter()
            .map(|instruction| {
                let ops = instruction
                    .ops
                    .into_iter()
                    .map(|op| {
                        Ok(Op {
                            opcode: op.opcode,
                            output: op.output.map(varnode).transpose()?,
                            inputs: op
                                .inputs
                                .into_iter()
                                .map(varnode)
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
                })
            })
            .collect::<crate::Result<_>>()?;
        Ok(Listing {
            instructions,
            error: lifted.error.map(|error| (error.address, error.message)),
            truncated: lifted.truncated,
            notes: lifted.notes,
            skipped: lifted
                .skipped
                .into_iter()
                .map(|skip| (skip.address, skip.message))
                .collect(),
        })
    }
}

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
                    .is_some_and(|out| out.space == "register")
                && let [input] = op.inputs.as_slice()
                && input.space == "const"
            {
                push(input.offset, ReferenceKind::Address, 0);
            }

            for (index, input) in op.inputs.iter().enumerate() {
                let control_target = index == 0
                    && matches!(op.opcode, Opcode::Call | Opcode::Branch | Opcode::Cbranch);
                if input.space == "ram" && !control_target {
                    push(input.offset, ReferenceKind::Read, input.size);
                }
            }

            if let Some(output) = &op.output
                && output.space == "ram"
            {
                push(output.offset, ReferenceKind::Write, output.size);
            }
        }

        references
    }

    /// Returns constant inputs that may be absolute addresses, sorted and deduplicated.
    ///
    /// Code without position independence can load a string address as an immediate or
    /// index a table at a constant base. Branch and call targets are excluded, and so is
    /// the return address a call pushes.
    pub fn constant_addresses(&self) -> Vec<u64> {
        let next = self.address.saturating_add(self.size);
        let mut constants: Vec<u64> = self
            .ops
            .iter()
            .filter(|op| !matches!(op.opcode, Opcode::Branch | Opcode::Cbranch | Opcode::Call))
            .flat_map(|op| {
                // LOAD and STORE name their address space with a constant.
                let skip = usize::from(matches!(op.opcode, Opcode::Load | Opcode::Store));
                op.inputs.iter().skip(skip)
            })
            .filter(|input| input.space == "const" && input.offset != next)
            .map(|input| input.offset)
            .collect();
        constants.sort_unstable();
        constants.dedup();

        constants
    }

    /// Returns loads and stores at a constant plus a computed offset, such as `[table + i*4]`.
    ///
    /// Each entry is `(constant, is_write, access_size)`. A field access off a base register
    /// has the same shape, so callers must check that the constant is a mapped address.
    pub fn indexed_accesses(&self) -> Vec<(u64, bool, u64)> {
        let mut sums = std::collections::BTreeMap::new();
        let mut accesses = Vec::new();

        for op in &self.ops {
            match (op.opcode, op.inputs.as_slice(), &op.output) {
                (Opcode::IntAdd, [a, b], Some(out)) if out.space == "unique" => {
                    // Tracks a constant plus a computed offset, or such a sum plus more
                    // computed offset, as in `[base + i + i*1]`.
                    let carried = |v: &Varnode| {
                        (v.space == "unique")
                            .then(|| sums.get(&v.offset).copied())
                            .flatten()
                    };
                    let constant = match (a.space.as_str(), b.space.as_str()) {
                        ("const", "const") => None,
                        ("const", _) => Some(a.offset),
                        (_, "const") => Some(b.offset),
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
                (Opcode::Load, [_, address], Some(out)) if address.space == "unique" => {
                    if let Some(base) = sums.get(&address.offset) {
                        accesses.push((*base, false, out.size));
                    }
                }
                (Opcode::Store, [_, address, value], _) if address.space == "unique" => {
                    if let Some(base) = sums.get(&address.offset) {
                        accesses.push((*base, true, value.size));
                    }
                }
                (_, _, Some(out)) if out.space == "unique" => {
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

        // A p-code-local branch skips part of the instruction. That is either a predicated
        // body, such as ARM condition codes or Thumb IT blocks, or a repeat loop. Either way
        // the instruction can continue to the next one, so a return or branch in its body is
        // conditional and never an unconditional edge. Lifters spell the skip as a
        // p-code-relative branch or as a branch to the address after this instruction.
        let next = self.address.saturating_add(self.size);
        let local = self.ops.iter().any(|op| {
            matches!(op.opcode, Opcode::Branch | Opcode::Cbranch)
                && op
                    .inputs
                    .first()
                    .is_some_and(|input| input.space != "ram" || input.offset == next)
        });
        let target = |op: &Op| {
            op.inputs
                .first()
                .filter(|input| input.space == "ram")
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

/// Builders of lifted instructions for tests.
#[cfg(test)]
pub(crate) mod build {
    use super::*;

    /// Returns a varnode in `space`.
    pub fn v(space: &str, offset: u64, size: u64) -> Varnode {
        Varnode {
            space: space.into(),
            offset,
            size,
        }
    }

    /// Returns an op with the SLEIGH opcode `opcode`, such as `INT_ADD`.
    pub fn op(opcode: &str, output: Option<Varnode>, inputs: Vec<Varnode>) -> Op {
        Op {
            opcode: Opcode::from_name(opcode).expect("a p-code opcode"),
            output,
            inputs,
        }
    }

    /// Returns an instruction of `size` bytes at `address` that lifts to `ops`.
    pub fn insn(address: u64, size: u64, ops: Vec<Op>) -> Instruction {
        Instruction {
            address,
            size,
            bytes: vec![0; size as usize],
            mnemonic: String::new(),
            operands: String::new(),
            ops,
            context_commits: 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::build::{insn, op, v};
    use super::*;
    use crate::decode::flow::Flow;

    #[test]
    fn constants_and_indexed_bases_exclude_space_ids_and_return_addresses() {
        let instruction = insn(
            4096,
            8,
            vec![
                // value = [0x8108 + rdx + rdx*1]; the base is added first.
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
                // [rbx + 0x20] has the same shape; callers filter by mapping.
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
        instruction.ops[0].inputs[0].space = "unique".into();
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

        // Skipping to the next instruction's address is the same predicate.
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
    fn listings_name_the_space_of_each_varnode() {
        use kirin_engine_protocol as protocol;
        let varnode = |space, offset| protocol::Varnode {
            space,
            offset,
            size: 4,
        };
        let lifted = |space| Lifted {
            spaces: vec!["ram".into(), "register".into()],
            instructions: vec![protocol::Instruction {
                address: 0x1000,
                bytes: vec![0x90, 0x90],
                mnemonic: "MOV".into(),
                operands: String::new(),
                ops: vec![protocol::Op {
                    opcode: Opcode::Copy,
                    output: Some(varnode(1, 8)),
                    inputs: vec![varnode(space, 0x2000)],
                }],
                context_commits: 0,
            }],
            skipped: vec![],
            error: None,
            stop: protocol::Stop::RangeEnd,
            truncated: false,
            notes: vec![],
        };
        let listing = Listing::of(lifted(0)).unwrap();
        let instruction = &listing.instructions[0];
        assert_eq!(instruction.size, 2);
        assert!(instruction.ops[0].inputs[0].space == "ram");
        assert!(instruction.ops[0].output.as_ref().unwrap().space == "register");
        assert!(Listing::of(lifted(2)).is_err());
    }
}
