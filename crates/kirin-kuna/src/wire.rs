//! Tolerate additive fields, reject missing fields that determine semantic meaning.
use crate::{Error, Result};
use serde::Deserialize;
#[derive(Deserialize)]
pub struct Inventory {
    pub error: Option<String>,
    pub functions: Vec<Function>,
}
#[derive(Deserialize)]
pub struct Function {
    pub name: String,
    pub address: u64,
    pub size: u64,
}
#[derive(Deserialize)]
pub struct Disassembly {
    pub error: Option<DecodeError>,
    pub stop_reason: Option<String>,
    pub instructions: Vec<Instruction>,
    pub truncated: bool,
    pub notes: Vec<String>,
}
#[derive(Deserialize)]
pub struct DecodeError {
    pub address: u64,
    pub message: String,
}
#[derive(Deserialize)]
pub struct Instruction {
    pub address: u64,
    pub size: u64,
    pub bytes: String,
    pub mnemonic: String,
    pub operands: String,
    pub ops: Vec<Op>,
}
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

#[derive(Deserialize)]
pub struct Op {
    pub opcode: String,
    pub output: Option<Varnode>,
    pub inputs: Vec<Varnode>,
}
#[derive(Deserialize)]
pub struct Varnode {
    pub space: String,
    pub offset: u64,
    #[serde(default)]
    pub size: u64,
}
impl Instruction {
    /// Explicit RAM varnodes are memory accesses. Constants are not assumed to be pointers.
    pub fn memory_references(
        &self,
        architecture: &str,
    ) -> Vec<kirin_domain::program::MemoryReference> {
        use kirin_domain::program::{MemoryReference, ReferenceKind};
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
            // x86 LEA forms an address. Use the lifted constant, not the display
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

    pub fn flow(&self) -> crate::flow::Flow {
        use crate::flow::Flow;
        // P-code-local branches need an instruction-internal CFG. Do not present
        // a predicated return or call as an unconditional machine-code edge.
        if self.ops.iter().any(|op| {
            matches!(op.opcode.as_str(), "BRANCH" | "CBRANCH")
                && op.inputs.first().is_some_and(|input| input.space != "ram")
        }) {
            return Flow::Unknown;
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
                ("RETURN" | "BRANCHIND", _) => return Flow::Stop,
                _ => {}
            }
        }
        Flow::Next
    }
}

#[derive(Deserialize)]
pub struct Strings {
    pub strings: Vec<StringEntry>,
}
#[derive(Deserialize)]
pub struct StringEntry {
    pub address: u64,
    pub byte_length: u64,
    #[serde(default)]
    pub encoding: String,
    #[serde(default)]
    pub nul_terminated: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn memory_references_use_ram_varnodes_not_constants_or_flow_targets() {
        use kirin_domain::program::{MemoryReference, ReferenceKind};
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
        assert_eq!(refs[0].kind, kirin_domain::program::ReferenceKind::Address);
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
    fn instruction_local_condition_does_not_become_an_unconditional_return() {
        let instruction: Instruction = serde_json::from_value(serde_json::json!({
            "address":4096,"size":4,"bytes":"00000000","mnemonic":"conditional-return","operands":"",
            "ops":[{"opcode":"CBRANCH","inputs":[{"space":"const","offset":2}]},{"opcode":"RETURN","inputs":[{"space":"register","offset":0}]}]
        })).unwrap();
        assert!(matches!(instruction.flow(), crate::flow::Flow::Unknown));
    }
}
