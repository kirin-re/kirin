//! Indexes cross-references from decoded instructions and typed pointer data.

use kirin_core::{
    data::{DataType, Scalar},
    program::Program,
};

/// Reference from an instruction or a pointer in data to a target address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reference {
    /// Address of the referring instruction or pointer element.
    pub source: u64,
    pub target: u64,
    pub origin: Origin,

    /// Size in bytes of the referring object that starts at `source`.
    pub length: u64,
    pub kind: kirin_core::program::ReferenceKind,
}

/// Referring object, as an index into `Program::instructions` or `Program::data`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Instruction(usize),
    Data(usize),
}

impl Reference {
    /// Returns the display label of the reference kind, such as `Read` or `Call`.
    ///
    /// A reference of unknown kind from an instruction is labeled with its mnemonic.
    pub fn label(&self, program: &Program) -> String {
        use kirin_core::program::ReferenceKind;

        match self.kind {
            ReferenceKind::Read => "Read".into(),
            ReferenceKind::Write => "Write".into(),
            ReferenceKind::Address => "Address".into(),
            ReferenceKind::Pointer => "Pointer".into(),
            ReferenceKind::Call => "Call".into(),
            ReferenceKind::Branch => "Branch".into(),
            ReferenceKind::ConditionalBranch => "Conditional branch".into(),
            ReferenceKind::Unknown => match self.origin {
                Origin::Instruction(index) => {
                    format!("Direct target ({})", program.instructions[index].mnemonic)
                }
                Origin::Data(_) => "Direct target".into(),
            },
        }
    }

    /// Returns the text of the referring object without symbol substitution.
    ///
    /// The text is the assembly of an instruction or the label and type of a data item.
    pub fn source_text(&self, program: &Program) -> String {
        match self.origin {
            Origin::Instruction(index) => {
                let instruction = &program.instructions[index];
                format!("{} {}", instruction.mnemonic, instruction.operands)
            }
            Origin::Data(index) => {
                let data = &program.data[index];
                format!("{}: {}", data.label, data.kind)
            }
        }
    }
}

/// Index of every reference in a program, searchable by source and by target.
///
/// Every reference is stored twice:
///
/// - sorted by source, keeping references from one source in the order they were found;
///
/// - sorted by target, then by source.
///
/// The lists are sorted vectors instead of maps because a large program has about a
/// million references and each program snapshot rebuilds the index.
#[derive(Default)]
pub struct Index {
    pub branches: crate::program_view::branch_arrows::Index,
    incoming: Vec<Reference>,
    outgoing: Vec<Reference>,
}

impl Index {
    /// Builds the index from the instructions and the pointer data of `program`.
    pub fn new(program: &Program) -> Self {
        let mut index = Self {
            branches: crate::program_view::branch_arrows::Index::new(program),
            incoming: Vec::new(),
            outgoing: Vec::with_capacity(program.instructions.len()),
        };

        for (instruction, item) in program.instructions.iter().enumerate() {
            let direct = item.target.map(|target| (target, item.reference_kind));

            for (target, kind) in direct.into_iter().chain(
                item.memory_references
                    .iter()
                    .map(|reference| (reference.address, reference.kind)),
            ) {
                index.insert(Reference {
                    source: item.address,
                    target,
                    origin: Origin::Instruction(instruction),
                    length: item.bytes.len() as u64,
                    kind,
                });
            }
        }

        // Stored pointers become references only when they point into mapped
        // memory; null and sentinel words are ordinary values.
        let size = Scalar::Pointer.size(program.layout);

        for (position, data) in program.data.iter().enumerate() {
            let count = match data.kind {
                DataType::Scalar(Scalar::Pointer) => 1,
                DataType::Array {
                    element: Scalar::Pointer,
                    count,
                } => u64::from(count),
                _ => continue,
            };

            for element in 0..count {
                let offset = (element * size) as usize;
                let Some(target) = data
                    .bytes
                    .get(offset..)
                    .and_then(|bytes| Scalar::Pointer.read(bytes, program.layout))
                    .filter(|target| {
                        *target != 0 && program.regions.iter().any(|r| r.contains(*target))
                    })
                else {
                    continue;
                };
                index.insert(Reference {
                    source: data.address + element * size,
                    target,
                    origin: Origin::Data(position),
                    length: size,
                    kind: kirin_core::program::ReferenceKind::Pointer,
                });
            }
        }

        // Stable sorts keep each source's references in the order found.
        index.outgoing.sort_by_key(|reference| reference.source);
        index.incoming = index.outgoing.clone();
        index
            .incoming
            .sort_by_key(|reference| (reference.target, reference.source));

        index
    }

    fn insert(&mut self, reference: Reference) {
        self.outgoing.push(reference);
    }

    // Returns the references of `list`, sorted by `key`, whose key lies in `range`.
    fn within(
        list: &[Reference],
        key: impl Fn(&Reference) -> u64,
        range: std::ops::Range<u64>,
    ) -> &[Reference] {
        let start = list.partition_point(|reference| key(reference) < range.start);
        let end = start + list[start..].partition_point(|reference| key(reference) < range.end);
        &list[start..end]
    }

    // Returns the references of `list`, sorted by `key`, whose key equals `value`.
    fn equal(list: &[Reference], key: impl Fn(&Reference) -> u64, value: u64) -> &[Reference] {
        let start = list.partition_point(|reference| key(reference) < value);
        let end = start + list[start..].partition_point(|reference| key(reference) == value);
        &list[start..end]
    }

    /// Returns the outgoing references of the instruction or pointer element that
    /// contains `address`.
    pub fn containing(&self, address: u64) -> &[Reference] {
        let end = self
            .outgoing
            .partition_point(|reference| reference.source <= address);
        let Some(last) = end.checked_sub(1).map(|index| &self.outgoing[index]) else {
            return &[];
        };
        let source = last.source;
        let start = self.outgoing[..end].partition_point(|reference| reference.source < source);
        let references = &self.outgoing[start..end];
        if address - source < references[0].length {
            references
        } else {
            &[]
        }
    }

    /// Returns one reference per distinct target from the object that contains `address`.
    pub fn targets(&self, _program: &Program, address: u64) -> Vec<Reference> {
        let references = self.containing(address);
        let mut seen = std::collections::BTreeSet::new();
        references
            .iter()
            .copied()
            .filter(|reference| seen.insert(reference.target))
            .collect()
    }

    /// Returns the references whose target is exactly `address`, ordered by source.
    pub fn incoming(&self, address: u64) -> &[Reference] {
        Self::equal(&self.incoming, |r| r.target, address)
    }

    /// Returns the incoming references of the item that starts at `address`.
    ///
    /// For a data item, the result also includes references into its interior, which
    /// Ghidra calls offcut references, such as a constant index or a field offset. They
    /// are ordered by target, so references to the item start come first. Loops over an
    /// array usually address its base, so most array references are exact.
    pub fn incoming_item(&self, program: &Program, address: u64) -> Vec<Reference> {
        let item = program
            .data
            .binary_search_by_key(&address, |data| data.address)
            .ok()
            .map(|index| &program.data[index]);
        match item.and_then(|data| data.address.checked_add(data.bytes.len() as u64)) {
            Some(end) if end > address + 1 => {
                Self::within(&self.incoming, |r| r.target, address..end).to_vec()
            }
            _ => self.incoming(address).to_vec(),
        }
    }

    /// Returns the references whose source is exactly `address`, in the order found.
    pub fn outgoing(&self, address: u64) -> &[Reference] {
        Self::equal(&self.outgoing, |r| r.source, address)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn memory_reads_and_writes_are_indexed_in_both_directions() {
        use kirin_core::program::{MemoryReference, ReferenceKind};
        let mut program = kirin_core::program::sample();
        program.instructions[0].memory_references = vec![
            MemoryReference {
                address: 0x2000,
                kind: ReferenceKind::Read,
                size: 0,
            },
            MemoryReference {
                address: 0x2000,
                kind: ReferenceKind::Write,
                size: 0,
            },
        ]
        .into();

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
        let mut value = serde_json::to_value(kirin_core::program::sample()).unwrap();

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
            kirin_core::program::ReferenceKind::Unknown
        );
        assert_eq!(
            index.outgoing(0x1009)[0].label(&program),
            "Direct target (call)"
        );
    }

    #[test]
    fn direct_references_keep_direction_order_and_unmapped_destinations() {
        let mut program = kirin_core::program::sample();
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
        program.instructions[0].reference_kind = kirin_core::program::ReferenceKind::Unknown;
        let index = Index::new(&program);
        assert_eq!(index.incoming(0xdeadbeef)[0].source, 0x1040);
        assert_eq!(
            index.incoming(0xdeadbeef)[0].label(&program),
            "Direct target (call)"
        );
    }
}
