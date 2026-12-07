//! Defines the JSON types that Kuna prints from its CLI commands and servers.

use crate::{Error, Result};
use serde::Deserialize;

/// Output of `kuna functions --json`.
#[derive(Clone, Deserialize)]
pub struct Inventory {
    /// Engine language the program loaded in.
    ///
    /// `None` only for the empty inventory that stands in when discovery found no functions.
    pub target: Option<String>,
    pub error: Option<String>,
    pub functions: Vec<Function>,
}

/// Output of `kuna functions --json --load-facts`, which analysis runs once per program.
#[derive(Clone, Deserialize)]
pub struct Discovery {
    #[serde(flatten)]
    pub inventory: Inventory,
    pub load_facts: LoadFacts,
}

/// What the engine learned about a program while loading it.
#[derive(Clone, Default, Deserialize)]
pub struct LoadFacts {
    pub fixups: Fixups,
    pub data_pointers: DataPointers,

    /// Sorted starts of the functions that never return, such as the import stub of `exit`.
    pub noreturn: Vec<u64>,

    /// Sorted `[start, end)` extents of single functions or fragments from the unwind tables.
    pub function_bodies: Vec<(u64, u64)>,
}

/// Load-time fixup slots whose bytes in the engine's load image differ from the file's.
#[derive(Clone, Default, Deserialize)]
pub struct Fixups {
    /// Metadata that could not be read, whose slots then hold the file's bytes.
    pub reason: Option<String>,
    pub slots: Vec<FixupSlot>,
}

/// Words of the image that hold its own addresses, as its relocation metadata lists them.
#[derive(Clone, Default, Deserialize)]
pub struct DataPointers {
    /// Metadata source, or `none`, `partial` or `unsupported` when the list is not complete.
    pub coverage: String,

    /// Why the list is not complete.
    pub reason: Option<String>,

    /// Each pointer as `[slot, target, width]`, sorted by slot.
    pub pointers: Vec<(u64, u64, u8)>,
}

impl DataPointers {
    /// Returns `true` if the list holds every pointer the image stores.
    pub fn complete(&self) -> bool {
        !matches!(
            self.coverage.as_str(),
            "" | "none" | "partial" | "unsupported"
        )
    }
}

/// Bytes that the loader writes over the file at one slot.
#[derive(Clone, Deserialize)]
pub struct FixupSlot {
    pub address: u64,
    pub image_bytes: String,
}

impl Fixups {
    /// Returns the slots as fixups sorted by address.
    pub fn load_fixups(&self) -> Result<Vec<kirin_core::program::LoadFixup>> {
        let mut fixups = self
            .slots
            .iter()
            .map(|slot| {
                Ok(kirin_core::program::LoadFixup {
                    address: slot.address,
                    bytes: hex_bytes(&slot.image_bytes)?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        fixups.sort_by_key(|f| f.address);
        Ok(fixups)
    }
}

/// A function in the engine's inventory.
#[derive(Clone, Deserialize)]
pub struct Function {
    pub name: String,
    pub address: u64,
    pub size: u64,

    /// Section and offset in a relocatable object, or `None` for an external.
    #[serde(default)]
    pub object_location: Option<crate::load::relocatable::ObjectLocation>,
}

/// Output of `kuna raw-pcode --json`.
#[derive(Clone, Deserialize)]
pub struct Disassembly {
    pub error: Option<DecodeError>,
    pub stop_reason: Option<String>,
    pub instructions: Vec<Instruction>,
    pub truncated: bool,
    pub notes: Vec<String>,

    /// Units that did not lift and that the walk continued past.
    ///
    /// Only filled with `--past-undecodable`.
    #[serde(default)]
    pub skipped: Vec<DecodeError>,
}

/// Output of `kuna disassemble --json`, instructions without p-code.
#[derive(Clone, Deserialize)]
pub struct PlainListing {
    pub instructions: Vec<PlainInstruction>,
}

/// An instruction from the engine without p-code.
#[derive(Clone, Deserialize)]
pub struct PlainInstruction {
    pub address: u64,
    pub size: u64,
    pub mnemonic: String,
    pub operands: String,
}

/// A unit that the engine could not decode.
#[derive(Clone, Deserialize)]
pub struct DecodeError {
    pub address: u64,
    pub message: String,
}

/// A decoded instruction with its p-code operations.
#[derive(Clone, Deserialize)]
pub struct Instruction {
    pub address: u64,
    pub size: u64,
    pub bytes: String,
    pub mnemonic: String,
    pub operands: String,
    pub ops: Vec<Op>,

    /// Number of decoding-context writes the lift committed (`--context-commits`).
    ///
    /// SLEIGH writes some effects as context instead of p-code, such as the conditions a
    /// Thumb `it` sets for the instructions after it.
    #[serde(default)]
    pub context_commits: u32,
}

/// Parses a hex byte string from engine output, ignoring whitespace.
pub fn hex_bytes(hex: &str) -> Result<Vec<u8>> {
    let hex: String = hex.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    if !hex.len().is_multiple_of(2) || !hex.is_ascii() {
        return Err(Error::Protocol("Invalid instruction byte string".into()));
    }
    (0..hex.len())
        .step_by(2)
        .map(|i| {
            u8::from_str_radix(&hex[i..i + 2], 16)
                .map_err(|_| Error::Protocol("Invalid instruction byte string".into()))
        })
        .collect()
}

/// Interned p-code opcode or address space name.
///
/// A listing holds a few dozen distinct names over millions of ops, so each name is
/// allocated once per thread and shared. Reading a window allocates less, and a window kept
/// for later resumes (`--past-undecodable`) holds far less memory.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Name(std::sync::Arc<str>);

impl Name {
    /// Returns the name as a string slice.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for Name {
    fn from(text: &str) -> Self {
        Name(text.into())
    }
}

impl PartialEq<str> for Name {
    fn eq(&self, other: &str) -> bool {
        &*self.0 == other
    }
}

impl PartialEq<&str> for Name {
    fn eq(&self, other: &&str) -> bool {
        &*self.0 == *other
    }
}

impl std::fmt::Debug for Name {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl<'de> Deserialize<'de> for Name {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        struct Visitor;
        impl serde::de::Visitor<'_> for Visitor {
            type Value = Name;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a name")
            }

            fn visit_str<E: serde::de::Error>(self, text: &str) -> std::result::Result<Name, E> {
                thread_local! {
                    static NAMES: std::cell::RefCell<std::collections::HashSet<std::sync::Arc<str>>> =
                        Default::default();
                }
                Ok(Name(NAMES.with_borrow_mut(|names| {
                    if let Some(name) = names.get(text) {
                        return name.clone();
                    }
                    let name: std::sync::Arc<str> = text.into();
                    names.insert(name.clone());
                    name
                })))
            }
        }

        deserializer.deserialize_str(Visitor)
    }
}

/// One p-code operation.
#[derive(Clone, Deserialize)]
pub struct Op {
    pub opcode: Name,
    pub output: Option<Varnode>,
    pub inputs: Vec<Varnode>,
}

/// One input or output of a p-code operation.
#[derive(Clone, Deserialize)]
pub struct Varnode {
    pub space: Name,
    pub offset: u64,
    #[serde(default)]
    pub size: u64,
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
                && op.opcode == "COPY"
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
                let control_target =
                    index == 0 && matches!(op.opcode.as_str(), "CALL" | "BRANCH" | "CBRANCH");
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
            .filter(|op| !matches!(op.opcode.as_str(), "BRANCH" | "CBRANCH" | "CALL"))
            .flat_map(|op| {
                // LOAD and STORE name their address space with a constant.
                let skip = usize::from(matches!(op.opcode.as_str(), "LOAD" | "STORE"));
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
            match (op.opcode.as_str(), op.inputs.as_slice(), &op.output) {
                ("INT_ADD", [a, b], Some(out)) if out.space == "unique" => {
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
                ("LOAD", [_, address], Some(out)) if address.space == "unique" => {
                    if let Some(base) = sums.get(&address.offset) {
                        accesses.push((*base, false, out.size));
                    }
                }
                ("STORE", [_, address, value], _) if address.space == "unique" => {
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
            matches!(op.opcode.as_str(), "BRANCH" | "CBRANCH")
                && op
                    .inputs
                    .first()
                    .is_some_and(|input| input.space != "ram" || input.offset == next)
        });

        if local {
            for op in self.ops.iter().rev() {
                let target = op
                    .inputs
                    .first()
                    .filter(|input| input.space == "ram")
                    .map(|input| input.offset);
                match (op.opcode.as_str(), target) {
                    ("CALL", Some(target)) => return Flow::Call(target),
                    ("BRANCH" | "CBRANCH", Some(target)) => return Flow::Conditional(target),
                    ("RETURN", _) => return Flow::ConditionalReturn,
                    ("BRANCHIND", _) => return Flow::Indirect,
                    _ => {}
                }
            }
            return Flow::Next;
        }

        for op in self.ops.iter().rev() {
            let target = op
                .inputs
                .first()
                .filter(|input| input.space == "ram")
                .map(|input| input.offset);
            match (op.opcode.as_str(), target) {
                ("CALL", Some(target)) => return Flow::Call(target),
                ("BRANCH", Some(target)) => return Flow::Jump(target),
                ("CBRANCH", Some(target)) => return Flow::Conditional(target),
                ("RETURN", _) => return Flow::Stop,
                ("BRANCHIND", _) => return Flow::Indirect,
                _ => {}
            }
        }

        Flow::Next
    }
}

/// Output of `kuna strings --json`.
#[derive(Clone, Deserialize)]
pub struct Strings {
    pub strings: Vec<StringEntry>,
}

/// A string in the engine's string inventory.
#[derive(Clone, Deserialize)]
pub struct StringEntry {
    pub address: u64,
    pub byte_length: u64,
    #[serde(default)]
    pub encoding: String,
    #[serde(default)]
    pub nul_terminated: bool,
    #[serde(default)]
    pub text: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn constants_and_indexed_bases_exclude_space_ids_and_return_addresses() {
        let instruction: Instruction = serde_json::from_value(serde_json::json!({
            "address":4096,"size":8,"bytes":"0000000000000000","mnemonic":"fixture","operands":"",
            "ops":[
                // value = [0x8108 + rdx + rdx*1]; the base is added first.
                {"opcode":"INT_ADD","inputs":[{"space":"register","offset":16,"size":8},{"space":"const","offset":0x8108,"size":8}],"output":{"space":"unique","offset":1,"size":8}},
                {"opcode":"INT_ADD","inputs":[{"space":"unique","offset":1,"size":8},{"space":"register","offset":16,"size":8}],"output":{"space":"unique","offset":2,"size":8}},
                {"opcode":"LOAD","inputs":[{"space":"const","offset":0x5555,"size":8},{"space":"unique","offset":2,"size":8}],"output":{"space":"register","offset":0,"size":2}},
                // [rbx + 0x20] has the same shape; callers filter by mapping.
                {"opcode":"INT_ADD","inputs":[{"space":"register","offset":24,"size":8},{"space":"const","offset":0x20,"size":8}],"output":{"space":"unique","offset":3,"size":8}},
                {"opcode":"STORE","inputs":[{"space":"const","offset":0x5555,"size":8},{"space":"unique","offset":3,"size":8},{"space":"register","offset":0,"size":4}]},
                // A pushed return address is not a data reference.
                {"opcode":"COPY","inputs":[{"space":"const","offset":4104,"size":8}],"output":{"space":"unique","offset":4,"size":8}},
                {"opcode":"COPY","inputs":[{"space":"const","offset":0x80a3,"size":4}],"output":{"space":"register","offset":56,"size":4}},
                {"opcode":"BRANCHIND","inputs":[{"space":"register","offset":0,"size":8}]}
            ]
        })).unwrap();
        assert_eq!(
            instruction.indexed_accesses(),
            [(0x8108, false, 2), (0x20, true, 4)]
        );
        assert_eq!(instruction.constant_addresses(), [0x20, 0x80a3, 0x8108]);
        assert!(matches!(
            instruction.flow(),
            crate::decode::flow::Flow::Indirect
        ));
    }

    #[test]
    fn memory_references_use_ram_varnodes_not_constants_or_flow_targets() {
        use kirin_core::program::{MemoryReference, ReferenceKind};
        let instruction: Instruction = serde_json::from_value(serde_json::json!({
            "address":4096,"size":4,"bytes":"00000000","mnemonic":"fixture","operands":"",
            "ops":[
                {"opcode":"COPY","inputs":[{"space":"const","offset":8192}],"output":{"space":"register","offset":0}},
                {"opcode":"CALL","inputs":[{"space":"ram","offset":12288}]},
                {"opcode":"COPY","inputs":[{"space":"ram","offset":8192,"size":2}],"output":{"space":"register","offset":0}},
                {"opcode":"INT_ADD","inputs":[{"space":"ram","offset":8192,"size":4},{"space":"const","offset":1}],"output":{"space":"ram","offset":8192,"size":4}}
            ]
        })).unwrap();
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
        let mut instruction: Instruction = serde_json::from_value(serde_json::json!({
            "address":29068,"size":7,"bytes":"488d35d2bdffff","mnemonic":"LEA","operands":"RSI,[0x2f65]",
            "ops":[{"opcode":"COPY","inputs":[{"space":"const","offset":12133}],"output":{"space":"register","offset":48}}]
        })).unwrap();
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
    fn invalid_byte_encodings_are_rejected() {
        assert!(hex_bytes("0").is_err());
        assert!(hex_bytes("zz").is_err());
        assert!(hex_bytes("é").is_err());
        assert_eq!(hex_bytes("48 89 e5").unwrap(), [0x48, 0x89, 0xe5]);
    }

    #[test]
    fn instruction_local_conditions_continue_to_the_next_instruction() {
        let instruction: Instruction = serde_json::from_value(serde_json::json!({
            "address":4096,"size":4,"bytes":"00000000","mnemonic":"conditional-return","operands":"",
            "ops":[{"opcode":"CBRANCH","inputs":[{"space":"const","offset":2}]},{"opcode":"RETURN","inputs":[{"space":"register","offset":0}]}]
        })).unwrap();
        assert!(matches!(
            instruction.flow(),
            crate::decode::flow::Flow::ConditionalReturn
        ));
        let predicated = |ops: serde_json::Value| -> crate::decode::flow::Flow {
            serde_json::from_value::<Instruction>(serde_json::json!({
                "address":4096,"size":4,"bytes":"00000000","mnemonic":"predicated","operands":"",
                "ops": ops
            }))
            .unwrap()
            .flow()
        };
        let skip = serde_json::json!({"opcode":"CBRANCH","inputs":[{"space":"const","offset":2}]});
        assert!(matches!(
            predicated(
                serde_json::json!([skip, {"opcode":"BRANCH","inputs":[{"space":"ram","offset":8192}]}])
            ),
            crate::decode::flow::Flow::Conditional(8192)
        ));
        assert!(matches!(
            predicated(
                serde_json::json!([skip, {"opcode":"CALL","inputs":[{"space":"ram","offset":8192}]}])
            ),
            crate::decode::flow::Flow::Call(8192)
        ));

        // Skipping to the next instruction's address is the same predicate.
        assert!(matches!(
            predicated(serde_json::json!([
                {"opcode":"CBRANCH","inputs":[{"space":"ram","offset":4100}]},
                {"opcode":"RETURN","inputs":[{"space":"register","offset":0}]}
            ])),
            crate::decode::flow::Flow::ConditionalReturn
        ));

        // A repeat loop inside one instruction continues to the next.
        assert!(matches!(
            predicated(
                serde_json::json!([{"opcode":"BRANCH","inputs":[{"space":"const","offset":0}]}])
            ),
            crate::decode::flow::Flow::Next
        ));
    }
}
