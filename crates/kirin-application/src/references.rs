//! Direct references reported by analysis; no operand-text inference or invented data references.
use kirin_domain::program::Program;
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reference {
    pub source: u64,
    pub target: u64,
    pub instruction: usize,
    pub kind: kirin_domain::program::ReferenceKind,
}

impl Reference {
    pub fn label(&self, program: &Program) -> String {
        use kirin_domain::program::ReferenceKind;
        match self.kind {
            ReferenceKind::Read => "Read".into(),
            ReferenceKind::Write => "Write".into(),
            ReferenceKind::Address => "Address".into(),
            ReferenceKind::Call => "Call".into(),
            ReferenceKind::Branch => "Branch".into(),
            ReferenceKind::ConditionalBranch => "Conditional branch".into(),
            ReferenceKind::Unknown => format!(
                "Direct target · {}",
                program.instructions[self.instruction].mnemonic
            ),
        }
    }
}

#[derive(Default)]
pub struct Index {
    incoming: BTreeMap<u64, Vec<Reference>>,
    outgoing: BTreeMap<u64, Vec<Reference>>,
}
impl Index {
    pub fn new(program: &Program) -> Self {
        let mut index = Self::default();
        for (instruction, item) in program.instructions.iter().enumerate() {
            let direct = item.target.map(|target| (target, item.reference_kind));
            for (target, kind) in direct.into_iter().chain(
                item.memory_references
                    .iter()
                    .map(|reference| (reference.address, reference.kind)),
            ) {
                let reference = Reference {
                    source: item.address,
                    target,
                    instruction,
                    kind,
                };
                index.incoming.entry(target).or_default().push(reference);
                index
                    .outgoing
                    .entry(item.address)
                    .or_default()
                    .push(reference);
            }
        }
        for references in index.incoming.values_mut() {
            references.sort_by_key(|reference| reference.source);
        }
        index
    }
    /// Distinct destinations from the instruction containing this byte address.
    pub fn targets(&self, program: &Program, address: u64) -> Vec<Reference> {
        let Some((source, references)) = self.outgoing.range(..=address).next_back() else {
            return Vec::new();
        };
        let instruction = &program.instructions[references[0].instruction];
        if address - source >= instruction.bytes.len() as u64 {
            return Vec::new();
        }
        let mut seen = std::collections::BTreeSet::new();
        references
            .iter()
            .copied()
            .filter(|reference| seen.insert(reference.target))
            .collect()
    }
    pub fn incoming(&self, address: u64) -> &[Reference] {
        self.incoming.get(&address).map_or(&[], Vec::as_slice)
    }
    pub fn outgoing(&self, address: u64) -> &[Reference] {
        self.outgoing.get(&address).map_or(&[], Vec::as_slice)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn memory_reads_and_writes_are_indexed_in_both_directions() {
        use kirin_domain::program::{MemoryReference, ReferenceKind};
        let mut program = kirin_domain::program::sample();
        program.instructions[0].memory_references = vec![
            MemoryReference {
                address: 0x2000,
                kind: ReferenceKind::Read,
            },
            MemoryReference {
                address: 0x2000,
                kind: ReferenceKind::Write,
            },
        ];
        let index = Index::new(&program);
        assert_eq!(index.incoming(0x2000).len(), 2);
        assert_eq!(index.outgoing(0x1000).len(), 2);
        assert_eq!(index.incoming(0x2000)[0].label(&program), "Read");
        assert_eq!(index.incoming(0x2000)[1].label(&program), "Write");
        assert_eq!(index.incoming(0x2000)[0].source, 0x1000);
        assert_eq!(index.targets(&program, 0x1000).len(), 1);
        assert!(index.targets(&program, 0x1001).is_empty());
        assert_eq!(index.targets(&program, 0x100a)[0].target, 0x1040);
        assert!(index.targets(&program, 0x100e).is_empty());
    }
    #[test]
    fn snapshots_without_reference_kinds_stay_unknown() {
        let mut value = serde_json::to_value(kirin_domain::program::sample()).unwrap();
        for instruction in value["instructions"].as_array_mut().unwrap() {
            instruction
                .as_object_mut()
                .unwrap()
                .remove("reference_kind");
        }
        let program: Program = serde_json::from_value(value).unwrap();
        let index = Index::new(&program);
        assert_eq!(
            index.outgoing(0x1009)[0].kind,
            kirin_domain::program::ReferenceKind::Unknown
        );
        assert_eq!(
            index.outgoing(0x1009)[0].label(&program),
            "Direct target · call"
        );
    }
    #[test]
    fn direct_references_keep_direction_order_and_unmapped_destinations() {
        let mut program = kirin_domain::program::sample();
        let mut extra = program
            .instructions
            .iter()
            .find(|i| i.address == 0x1009)
            .unwrap()
            .clone();
        extra.address = 0x1040;
        program.instructions.insert(0, extra);
        let index = Index::new(&program);
        assert_eq!(
            index
                .incoming(0x1040)
                .iter()
                .map(|r| r.source)
                .collect::<Vec<_>>(),
            vec![0x1009, 0x1040]
        );
        assert_eq!(index.outgoing(0x1009)[0].target, 0x1040);
        assert_eq!(index.outgoing(0x1009)[0].label(&program), "Call");
        assert_eq!(
            index.incoming(0x1012)[0].label(&program),
            "Conditional branch"
        );
        assert_eq!(index.incoming(0x1012)[0].source, 0x1007);
        assert!(index.incoming(0x2000).is_empty());
        program.instructions[0].target = Some(0xdeadbeef);
        program.instructions[0].reference_kind = kirin_domain::program::ReferenceKind::Unknown;
        let index = Index::new(&program);
        assert_eq!(index.incoming(0xdeadbeef)[0].source, 0x1040);
        assert_eq!(
            index.incoming(0xdeadbeef)[0].label(&program),
            "Direct target · call"
        );
    }
}
