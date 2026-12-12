//! Instruction bytes and memory references stored for cheap cloning.
//!
//! Instruction bytes and memory references are stored so that cloning an instruction is cheap.
//!
//! A large program has many instructions, and cloning a program clones each of them. With a heap
//! buffer per instruction, cloning a snapshot and freeing the previous one would be mostly
//! allocator work. [`InstructionBytes`] therefore stores up to `INLINE` bytes inline, which is
//! enough for every x86 instruction (at most 15 bytes). Longer instructions go on the heap.
//!
//! The memory references of an instruction are kept in an `Arc` inside [`References`]. Cloning them
//! copies no list.

use crate::program::MemoryReference;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::sync::Arc;

// With this capacity, `InstructionBytes` is 24 bytes, the size of a `Vec<u8>`.
const INLINE: usize = 22;

/// Machine-code bytes of an instruction.
///
/// Sequences of up to 22 bytes are stored inline, and longer ones on the heap.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct InstructionBytes(Repr);

#[derive(Clone, PartialEq, Eq, Hash)]
enum Repr {
    Inline { len: u8, bytes: [u8; INLINE] },
    Heap(Box<[u8]>),
}

impl InstructionBytes {
    /// Copies `bytes` into inline storage, or onto the heap if they do not fit.
    pub fn new(bytes: &[u8]) -> Self {
        if bytes.len() <= INLINE {
            let mut inline = [0; INLINE];
            inline[..bytes.len()].copy_from_slice(bytes);
            Self(Repr::Inline {
                len: bytes.len() as u8,
                bytes: inline,
            })
        } else {
            Self(Repr::Heap(bytes.into()))
        }
    }

    /// Returns the instruction bytes as a slice.
    pub fn as_slice(&self) -> &[u8] {
        match &self.0 {
            Repr::Inline { len, bytes } => &bytes[..usize::from(*len)],
            Repr::Heap(bytes) => bytes,
        }
    }

    /// Keeps the bytes before `at` and returns the rest, like `Vec::split_off`.
    ///
    /// # Panics
    ///
    /// Panics if `at` is greater than the length.
    pub fn split_off(&mut self, at: usize) -> Self {
        let (head, tail) = self.as_slice().split_at(at);
        let tail = Self::new(tail);
        *self = Self::new(head);
        tail
    }
}

impl Default for InstructionBytes {
    fn default() -> Self {
        Self::new(&[])
    }
}

impl std::ops::Deref for InstructionBytes {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        self.as_slice()
    }
}

impl AsRef<[u8]> for InstructionBytes {
    fn as_ref(&self) -> &[u8] {
        self.as_slice()
    }
}

impl std::fmt::Debug for InstructionBytes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.as_slice().fmt(f)
    }
}

impl From<&[u8]> for InstructionBytes {
    fn from(bytes: &[u8]) -> Self {
        Self::new(bytes)
    }
}

impl From<Vec<u8>> for InstructionBytes {
    fn from(bytes: Vec<u8>) -> Self {
        Self::new(&bytes)
    }
}

impl<const N: usize> From<[u8; N]> for InstructionBytes {
    fn from(bytes: [u8; N]) -> Self {
        Self::new(&bytes)
    }
}

impl<const N: usize> From<&[u8; N]> for InstructionBytes {
    fn from(bytes: &[u8; N]) -> Self {
        Self::new(bytes)
    }
}

impl PartialEq<[u8]> for InstructionBytes {
    fn eq(&self, other: &[u8]) -> bool {
        self.as_slice() == other
    }
}

impl PartialEq<Vec<u8>> for InstructionBytes {
    fn eq(&self, other: &Vec<u8>) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl<const N: usize> PartialEq<[u8; N]> for InstructionBytes {
    fn eq(&self, other: &[u8; N]) -> bool {
        self.as_slice() == other
    }
}

// Serializes the bytes as a sequence of numbers, the same way as a `Vec<u8>`.
impl Serialize for InstructionBytes {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.as_slice())
    }
}

impl<'de> Deserialize<'de> for InstructionBytes {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Vec::<u8>::deserialize(deserializer).map(Self::from)
    }
}

/// Memory references of an instruction. The list is shared between all clones of the instruction.
///
/// An empty list does not allocate. [`References::push`] copies the list into a new allocation. To
/// avoid that, build a list of more than one reference in a `Vec` and convert it with `From`.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct References(Option<Arc<[MemoryReference]>>);

impl References {
    /// Returns the references as a slice.
    pub fn as_slice(&self) -> &[MemoryReference] {
        self.0.as_deref().unwrap_or(&[])
    }

    /// Appends `reference` by copying the shared list into a new allocation.
    pub fn push(&mut self, reference: MemoryReference) {
        let mut references = self.as_slice().to_vec();
        references.push(reference);
        *self = references.into();
    }
}

impl std::ops::Deref for References {
    type Target = [MemoryReference];
    fn deref(&self) -> &[MemoryReference] {
        self.as_slice()
    }
}

impl std::fmt::Debug for References {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.as_slice().fmt(f)
    }
}

impl From<Vec<MemoryReference>> for References {
    fn from(references: Vec<MemoryReference>) -> Self {
        Self((!references.is_empty()).then(|| references.into()))
    }
}

impl<'a> IntoIterator for &'a References {
    type Item = &'a MemoryReference;
    type IntoIter = std::slice::Iter<'a, MemoryReference>;
    fn into_iter(self) -> Self::IntoIter {
        self.as_slice().iter()
    }
}

impl Serialize for References {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.as_slice().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for References {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Vec::<MemoryReference>::deserialize(deserializer).map(Self::from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_round_trip_inline_and_on_the_heap() {
        assert_eq!(std::mem::size_of::<InstructionBytes>(), 24);

        for length in [0, 1, 15, INLINE, INLINE + 1, 64] {
            let bytes: Vec<u8> = (0..length as u8).collect();
            let held = InstructionBytes::from(bytes.clone());
            assert_eq!(held.len(), length);
            assert_eq!(held, bytes);
            let json = serde_json::to_string(&held).unwrap();
            assert_eq!(json, serde_json::to_string(&bytes).unwrap());
            assert_eq!(
                serde_json::from_str::<InstructionBytes>(&json).unwrap(),
                held
            );
        }
        let mut bundle = InstructionBytes::from([1, 2, 3, 4, 5, 6, 7, 8]);
        let slot = bundle.split_off(4);
        assert_eq!((bundle, slot), ([1, 2, 3, 4].into(), [5, 6, 7, 8].into()));
    }
}
