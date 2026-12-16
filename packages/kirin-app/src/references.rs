//! Cross-reference index built from instructions, the reference walk, and typed data.
//!
//! Kirin indexes the cross-references of a program from three sources: decoded instructions, the
//! engine's reference walk, and pointers in typed data.

use kirin_core::{
    data::{DataType, Scalar},
    program::{Program, ReferenceKind},
};

/// Reference from an instruction or a pointer in data to a target address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reference {
    /// Address of the referring instruction or pointer element.
    pub source: u64,

    /// Address that the reference points to.
    pub target: u64,

    /// Object that contains the reference.
    pub origin: Origin,

    /// Size in bytes of the referring object that starts at `source`.
    pub length: u64,

    /// Kind of the reference. For a branch from the walk, the kind comes from decoding its
    /// instruction.
    pub kind: ReferenceKind,
}

/// Referring object. It is an index into `Program::instructions` or `Program::data`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    /// Referring instruction. It is `None` while background decoding has not reached it.
    Instruction(Option<usize>),

    /// Index into `Program::data` of the data item that contains the pointer.
    Data(usize),
}

impl Reference {
    /// Returns the display label of the reference kind (e.g. `Read` or `Call`).
    ///
    /// A reference of unknown kind from an instruction is labeled with its mnemonic.
    pub fn label(&self, program: &Program) -> String {
        match self.kind {
            ReferenceKind::Read => tr!("reference-kind-read"),
            ReferenceKind::Write => tr!("reference-kind-write"),
            ReferenceKind::Address => tr!("reference-kind-address"),
            ReferenceKind::Pointer => tr!("reference-kind-pointer"),
            ReferenceKind::Call => tr!("reference-kind-call"),
            ReferenceKind::Branch => tr!("reference-kind-branch"),
            ReferenceKind::ConditionalBranch => tr!("reference-kind-conditional-branch"),
            ReferenceKind::Unknown => match self.origin {
                Origin::Instruction(Some(index)) => tr!(
                    "reference-kind-direct-target-of",
                    mnemonic = &*program.instructions[index].mnemonic
                ),
                Origin::Instruction(None) | Origin::Data(_) => {
                    tr!("reference-kind-direct-target")
                }
            },
        }
    }

    /// Returns the text of the referring object without symbol substitution.
    ///
    /// The text is the assembly of an instruction or the label and type of a data item. An
    /// instruction that is not decoded yet has no text.
    pub fn source_text(&self, program: &Program) -> String {
        match self.origin {
            Origin::Instruction(Some(index)) => {
                let instruction = &program.instructions[index];
                format!("{} {}", instruction.mnemonic, instruction.operands)
            }
            Origin::Instruction(None) => String::new(),
            Origin::Data(index) => {
                let data = &program.data[index];
                format!("{}: {}", data.label, data.kind)
            }
        }
    }
}

/// Index of every reference in a program, searchable by source and by target.
///
/// The two directions come from different analyses:
///
/// - Outgoing references come from decoded instructions. The listing
///   shows them, and navigation follows them. They are sorted by source, and within one
///   source they are in the order they were found.
///
/// - Incoming references come from the engine's reference walk
///   (`Program::references`). They are sorted by target, then by source.
///
/// Pointers stored in typed data are references in both directions.
///
/// The lists are sorted vectors instead of maps because a large program has about a
/// million references and each program snapshot rebuilds the index.
#[derive(Default)]
pub struct Index {
    /// Interval index of the branches that the listing draws as arrows.
    pub branches: crate::program_view::linear::branch_arrows::Index,
    incoming: Vec<Reference>,
    outgoing: Vec<Reference>,
}

impl Index {
    /// Builds the index of `program` from its instructions, its reference walk, and its
    /// pointer data.
    pub fn new(program: &Program) -> Self {
        let mut index = Self {
            branches: crate::program_view::linear::branch_arrows::Index::new(program),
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
                index.outgoing.push(Reference {
                    source: item.address,
                    target,
                    origin: Origin::Instruction(Some(instruction)),
                    length: item.bytes.len() as u64,
                    kind,
                });
            }
        }

        // The walk can report the same reference more than once, so a set removes the repeats.
        let walked: std::collections::BTreeSet<_> = program.references.iter().collect();
        index.incoming = walked
            .into_iter()
            .map(|reference| {
                let instruction = program
                    .instructions
                    .binary_search_by_key(&reference.source, |i| i.address)
                    .ok();
                let decoded = instruction.map(|index| &program.instructions[index]);
                // The walk reports conditional and plain branches alike. The kind is taken from the
                // decoded instruction instead.
                let kind = match decoded {
                    Some(decoded)
                        if reference.kind == ReferenceKind::Branch
                            && decoded.target == Some(reference.target) =>
                    {
                        decoded.reference_kind
                    }
                    _ => reference.kind,
                };
                Reference {
                    source: reference.source,
                    target: reference.target,
                    origin: Origin::Instruction(instruction),
                    // Only outgoing references are looked up by the bytes they span. The length
                    // of an incoming reference from undecoded code is therefore never read.
                    length: decoded.map_or(1, |decoded| decoded.bytes.len() as u64),
                    kind,
                }
            })
            .collect();

        // A stored pointer becomes a reference only when it points into mapped memory.
        // Null and other values outside the mapped regions are left as ordinary data.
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
                let pointer = Reference {
                    source: data.address + element * size,
                    target,
                    origin: Origin::Data(position),
                    length: size,
                    kind: ReferenceKind::Pointer,
                };
                index.outgoing.push(pointer);
                index.incoming.push(pointer);
            }
        }

        // Stable sorts keep the references of one source in the order they were found.
        index.outgoing.sort_by_key(|reference| reference.source);
        index
            .incoming
            .sort_by_key(|reference| (reference.target, reference.source));

        index
    }

    // Returns the references of `list` whose `key` lies in `range`. `list` is sorted by `key`.
    fn within(
        list: &[Reference],
        key: impl Fn(&Reference) -> u64,
        range: std::ops::Range<u64>,
    ) -> &[Reference] {
        let start = list.partition_point(|reference| key(reference) < range.start);
        let end = start + list[start..].partition_point(|reference| key(reference) < range.end);
        &list[start..end]
    }

    // Returns the references of `list` whose `key` equals `value`. `list` is sorted by `key`.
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

    /// Returns the references whose target is exactly `address`. They are sorted by source.
    pub fn incoming(&self, address: u64) -> &[Reference] {
        Self::equal(&self.incoming, |r| r.target, address)
    }

    /// Returns the incoming references of the item that starts at `address`.
    ///
    /// For a data item, the result also includes references into its interior. Ghidra calls these
    /// offcut references. Examples are a constant index or a field offset.
    ///
    /// The result is sorted by target, so references to the item start come first.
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

    /// Returns the references whose source is exactly `address` in the order they were found.
    pub fn outgoing(&self, address: u64) -> &[Reference] {
        Self::equal(&self.outgoing, |r| r.source, address)
    }

    /// Returns the outgoing references whose source lies in `range`, in source order.
    pub fn outgoing_in(&self, range: std::ops::Range<u64>) -> &[Reference] {
        Self::within(&self.outgoing, |r| r.source, range)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kirin_core::program::{
        InstructionReference, InstructionReferences, MemoryReference, ReferenceKind,
    };

    fn walked(source: u64, target: u64, kind: ReferenceKind) -> InstructionReference {
        InstructionReference {
            source,
            target,
            kind,
        }
    }

    #[test]
    fn decoded_references_are_outgoing_and_walked_references_are_incoming() {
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
        program.references = InstructionReferences::complete(
            vec![
                walked(0x1000, 0x2000, ReferenceKind::Write),
                walked(0x1000, 0x2000, ReferenceKind::Read),
            ],
            vec![],
        );

        let index = Index::new(&program);
        assert_eq!(index.outgoing(0x1000).len(), 2);
        assert_eq!(index.outgoing(0x1000)[0].label(&program), "Read");
        assert_eq!(index.targets(&program, 0x1000).len(), 1);
        assert!(index.targets(&program, 0x1001).is_empty());
        assert_eq!(index.targets(&program, 0x100a)[0].target, 0x1040);
        assert!(index.targets(&program, 0x100e).is_empty());

        let incoming = index.incoming(0x2000);
        assert_eq!(incoming.len(), 2);
        assert_eq!(incoming[0].source, 0x1000);
        assert_eq!(incoming[0].origin, Origin::Instruction(Some(0)));
        assert_eq!(incoming[0].label(&program), "Read");
        assert_eq!(incoming[1].label(&program), "Write");

        // The walk replaced the references of the sample, which include this call.
        assert!(index.incoming(0x1040).is_empty());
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
    fn walked_references_count_once_and_may_come_from_undecoded_code() {
        let mut program = kirin_core::program::sample();
        program.references = InstructionReferences::default();
        let undecoded = walked(0x5000, 0x1040, ReferenceKind::Call);
        program
            .references
            .extend(vec![walked(0x1009, 0x1040, ReferenceKind::Call), undecoded]);
        program.references.extend(vec![undecoded]);

        let index = Index::new(&program);
        let incoming = index.incoming(0x1040);
        assert_eq!(
            incoming.iter().map(|r| r.source).collect::<Vec<_>>(),
            vec![0x1009, 0x5000]
        );
        assert_eq!(incoming[1].origin, Origin::Instruction(None));
        assert_eq!(incoming[1].source_text(&program), "");
        assert_eq!(incoming[1].label(&program), "Call");
    }

    #[test]
    fn walked_branches_keep_the_condition_decoding_found() {
        let program = kirin_core::program::sample();
        let index = Index::new(&program);
        assert_eq!(
            index.incoming(0x1012)[0].label(&program),
            "Conditional branch"
        );
    }
}
