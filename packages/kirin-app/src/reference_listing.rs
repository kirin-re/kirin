//! Rows of the References table.
//!
//! The References table lists the references to and from the selected address.
//!
//! Each row shows the exact address of its reference. A reference into the middle of an item is
//! labeled as an offcut reference and is not moved to the start of the item.

use crate::{knowledge::Knowledge, references::Index, symbols};
use kirin_core::program::Program;

/// Reference to or from the selected address, as listed in the References table.
#[derive(Clone)]
pub struct Row {
    /// If true, the reference points to the selection. Otherwise it points away from it.
    pub incoming: bool,

    /// Address at the other end of the reference. It is the source of an incoming reference and the
    /// target of an outgoing one.
    pub address: u64,

    /// Display label of the reference kind. It has an offcut suffix for an offcut reference.
    pub kind: String,

    /// Kind of the reference. The table uses it for presentation (e.g. the color).
    pub reference: kirin_core::program::ReferenceKind,

    /// Name of `address`. An address without a name inside a function is spelled `function+0xN`.
    /// Otherwise the symbol is empty.
    pub symbol: String,

    /// Assembly of the referring instruction, or the source text of a data reference.
    pub instruction: String,

    /// Byte length of the leading mnemonic when `instruction` is assembly.
    pub mnemonic: Option<usize>,

    /// If true, `address` lies inside a memory region.
    pub mapped: bool,
}

impl Row {
    /// Returns the lowercase text that the table filter matches against.
    pub fn search_text(&self) -> String {
        format!(
            "{} 0x{:x} {} {} {}",
            if self.incoming { "from" } else { "to" },
            self.address,
            self.kind,
            self.symbol,
            self.instruction
        )
        .to_lowercase()
    }
}

/// Returns the incoming rows and then the outgoing rows for `address`.
///
/// If a data item starts at `address`, the incoming rows include every reference into the item.
/// Otherwise they include only the references to `address` itself. If `targets_only` is true, only
/// outgoing rows are returned.
pub fn rows(
    program: &Program,
    index: &Index,
    address: u64,
    targets_only: bool,
    knowledge: Option<&Knowledge>,
) -> Vec<Row> {
    let selected = address;
    let outgoing = index.containing(address);
    let incoming = if targets_only {
        vec![]
    } else {
        index.incoming_item(program, address)
    };
    incoming
        .iter()
        .map(|r| (true, r))
        .chain(outgoing.iter().map(|r| (false, r)))
        .map(|(incoming, reference)| {
            let address = if incoming {
                reference.source
            } else {
                reference.target
            };
            let symbol = symbols::name(program, knowledge, address)
                .map(str::to_owned)
                .or_else(|| {
                    program.function_at(address).map(|function| {
                        let name = symbols::name(program, knowledge, function.start)
                            .unwrap_or(&function.name);
                        format!("{name}+0x{:x}", address - function.start)
                    })
                })
                .unwrap_or_default();
            let (mnemonic, instruction) = match reference.origin {
                crate::references::Origin::Instruction(Some(index)) => {
                    let instruction = &program.instructions[index];
                    let text = format!(
                        "{} {}",
                        instruction.mnemonic,
                        symbols::operands(
                            program,
                            knowledge,
                            instruction.address,
                            &instruction.operands,
                            instruction.target
                        )
                    );
                    (Some(instruction.mnemonic.len()), text)
                }
                crate::references::Origin::Instruction(None)
                | crate::references::Origin::Data(_) => (None, reference.source_text(program)),
            };
            let mut kind = reference.label(program);
            if incoming && reference.target != selected {
                // The reference points inside the item (e.g. at `table[2]` or a field).
                kind = tr!(
                    "reference-kind-offcut",
                    kind = kind,
                    offset = format!("+0x{:x}", reference.target - selected)
                );
            }
            Row {
                incoming,
                address,
                kind,
                reference: reference.kind,
                symbol,
                instruction: instruction.trim_end().into(),
                mnemonic,
                mapped: program.regions.iter().any(|r| r.contains(address)),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rows_preserve_direction_kind_and_interior_instruction_targets() {
        let program = kirin_core::program::sample();
        let index = Index::new(&program);
        let incoming = rows(&program, &index, 0x1040, false, None);
        assert!(
            incoming
                .iter()
                .any(|r| r.incoming && r.address == 0x1009 && r.instruction.contains("call"))
        );
        let outgoing = rows(&program, &index, 0x100a, true, None);
        assert_eq!(outgoing.len(), 1);
        assert_eq!(outgoing[0].address, 0x1040);
        assert!(!outgoing[0].incoming);
        assert!(outgoing[0].mapped);
        assert_eq!(outgoing[0].symbol, "helper");
    }

    #[test]
    fn data_items_list_interior_references_as_offcut() {
        use kirin_core::program::{InstructionReference, MemoryReference, ReferenceKind};
        let mut program = kirin_core::program::sample();
        let access = |address, kind| MemoryReference {
            address,
            kind,
            size: 1,
        };

        program.instructions[0].memory_references = vec![
            access(0x2000, ReferenceKind::Address),
            access(0x2003, ReferenceKind::Read),
        ]
        .into();
        program.references.extend(
            program.instructions[0]
                .memory_references
                .iter()
                .map(|access| InstructionReference {
                    source: 0x1000,
                    target: access.address,
                    kind: access.kind,
                })
                .collect(),
        );

        let index = Index::new(&program);
        let greeting = rows(&program, &index, 0x2000, false, None);
        let kinds: Vec<_> = greeting
            .iter()
            .filter(|row| row.incoming)
            .map(|row| row.kind.as_str())
            .collect();
        assert_eq!(kinds, ["Address", "Read (offcut +0x3)"]);
        assert_eq!(index.incoming_item(&program, 0x2000).len(), 2);

        // An interior address is still looked up exactly.
        assert_eq!(index.incoming_item(&program, 0x2003).len(), 1);
        assert_eq!(index.incoming_item(&program, 0x2001).len(), 0);
    }

    #[test]
    fn reads_and_writes_to_one_destination_remain_distinct_and_unmapped_targets_remain_visible() {
        use kirin_core::program::{InstructionReference, MemoryReference, ReferenceKind};
        let mut program = kirin_core::program::sample();
        let instruction = &mut program.instructions[0];
        let address = instruction.address;

        instruction.target = None;
        instruction.memory_references = vec![
            MemoryReference {
                address: 0xdeadbeef,
                kind: ReferenceKind::Read,
                size: 0,
            },
            MemoryReference {
                address: 0xdeadbeef,
                kind: ReferenceKind::Write,
                size: 0,
            },
        ]
        .into();
        let walked = |kind| InstructionReference {
            source: address,
            target: 0xdeadbeef,
            kind,
        };
        program.references.extend(vec![
            walked(ReferenceKind::Read),
            walked(ReferenceKind::Write),
        ]);

        let index = Index::new(&program);
        let outgoing = rows(&program, &index, address, true, None);
        assert_eq!(outgoing.len(), 2);
        assert_eq!(outgoing[0].kind, "Read");
        assert_eq!(outgoing[1].kind, "Write");
        assert!(outgoing.iter().all(|row| !row.mapped));
        assert!(outgoing[0].search_text().contains("0xdeadbeef"));
        let incoming = rows(&program, &index, 0xdeadbeef, false, None);
        assert_eq!(incoming.len(), 2);
        assert!(
            incoming
                .iter()
                .all(|row| row.incoming && row.mapped && row.address == address)
        );
    }
}
