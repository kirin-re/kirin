//! Reference-table projection; navigation destinations retain native reference identity.
use crate::{knowledge::Knowledge, references::Index, symbols};
use kirin_domain::program::Program;

#[derive(Clone)]
pub struct Row {
    pub incoming: bool,
    pub address: u64,
    pub kind: String,
    /// The native kind, for presentation such as colour.
    pub reference: kirin_domain::program::ReferenceKind,
    pub symbol: String,
    pub instruction: String,
    /// Byte length of the leading mnemonic when `instruction` is assembly.
    pub mnemonic: Option<usize>,
    pub mapped: bool,
}
impl Row {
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
            let mnemonic = match reference.origin {
                crate::references::Origin::Instruction(index) => {
                    Some(program.instructions[index].mnemonic.len())
                }
                crate::references::Origin::Data(_) => None,
            };
            let instruction = match reference.origin {
                crate::references::Origin::Instruction(index) => {
                    let instruction = &program.instructions[index];
                    format!(
                        "{} {}",
                        instruction.mnemonic,
                        symbols::operands(
                            program,
                            knowledge,
                            instruction.address,
                            &instruction.operands,
                            instruction.target
                        )
                    )
                }
                crate::references::Origin::Data(_) => reference.source_text(program),
            };
            let mut kind = reference.label(program);
            if incoming && reference.target != selected {
                // Into the item's interior, as `table[2]` or a field.
                kind = format!("{kind} (offcut +0x{:x})", reference.target - selected);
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
        let program = kirin_domain::program::sample();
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
        use kirin_domain::program::{MemoryReference, ReferenceKind};
        let mut program = kirin_domain::program::sample();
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
        use kirin_domain::program::{MemoryReference, ReferenceKind};
        let mut program = kirin_domain::program::sample();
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
