//! Instruction bytes and memory references stored for cheap cloning.
//!
//! A large program has many instructions, and cloning a program clones each of them. With a heap
//! buffer per instruction, cloning a snapshot and freeing the previous one would be mostly
//! allocator work. [`InstructionBytes`] therefore stores up to `INLINE` bytes inline, which is
//! enough for every x86 instruction (at most 15 bytes). Longer instructions go on the heap.
//!
//! The memory references of an instruction are shared via an `Arc` inside [`References`]. Cloning
//! them copies no list.

use crate::program::{MemoryReference, OperandPiece, OperandPieceKind};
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

/// Compact encoded list of [`OperandPiece`] values for an instruction.
///
/// Up to 22 encoded bytes are stored inline (matching [`InstructionBytes`]), so most
/// instructions allocate nothing on the heap. Longer sequences go on the heap.
///
/// Each piece starts with one tag byte:
/// - bits `0..=1`: kind (`0` = `Text`, `1` = `Register`, `2` = `Constant`, `3` = `Address`)
/// - bits `2..=3`: flags (for `Address`: bit 2 = `code`, bit 3 = `deref`)
/// - bits `4..=7`: piece byte length (`0..=14`), or `15` when followed by an LEB128 length
///
/// Payloads follow in order:
/// - `Text`: none
/// - `Register`: `offset` (LEB128), `size` (LEB128)
/// - `Constant`: `value` (zigzag LEB128)
/// - `Address`: `offset` (LEB128)
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct OperandPieces(Repr);

impl OperandPieces {
    /// Returns an empty inline piece list.
    pub fn empty() -> Self {
        Self(Repr::Inline {
            len: 0,
            bytes: [0; INLINE],
        })
    }

    /// Creates a piece list from already-encoded bytes.
    pub fn from_bytes(bytes: &[u8]) -> Self {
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

    /// Encodes `pieces` into compact inline or heap storage.
    ///
    /// Returns an empty list if any piece does not immediately follow the previous one.
    pub fn encode(pieces: &[OperandPiece]) -> Self {
        let mut out = Vec::with_capacity(pieces.len() * 3);
        let mut cursor = 0u16;
        for piece in pieces {
            if piece.start != cursor || piece.end < piece.start {
                return Self::empty();
            }
            let piece_len = u64::from(piece.end - piece.start);
            cursor = piece.end;
            let (kind_bits, flags) = match piece.kind {
                OperandPieceKind::Text => (0u8, 0u8),
                OperandPieceKind::Register { .. } => (1u8, 0u8),
                OperandPieceKind::Constant { .. } => (2u8, 0u8),
                OperandPieceKind::Address { code, deref, .. } => {
                    (3u8, (u8::from(code) << 2) | (u8::from(deref) << 3))
                }
            };
            let len_nibble = if piece_len < 15 { piece_len as u8 } else { 15 };
            out.push(kind_bits | flags | (len_nibble << 4));
            if piece_len >= 15 {
                push_uleb128(&mut out, piece_len);
            }
            match piece.kind {
                OperandPieceKind::Text => {}
                OperandPieceKind::Register { offset, size } => {
                    push_uleb128(&mut out, offset);
                    push_uleb128(&mut out, u64::from(size));
                }
                OperandPieceKind::Constant { value } => {
                    let zigzag = ((value << 1) ^ (value >> 63)) as u64;
                    push_uleb128(&mut out, zigzag);
                }
                OperandPieceKind::Address { offset, .. } => {
                    push_uleb128(&mut out, offset);
                }
            }
        }
        Self::from_bytes(&out)
    }

    /// Returns the raw encoded bytes.
    pub fn as_bytes(&self) -> &[u8] {
        match &self.0 {
            Repr::Inline { len, bytes } => &bytes[..usize::from(*len)],
            Repr::Heap(bytes) => bytes,
        }
    }

    /// Returns `true` if no pieces are stored.
    pub fn is_empty(&self) -> bool {
        self.as_bytes().is_empty()
    }

    /// Returns an iterator over the decoded [`OperandPiece`] values.
    pub fn iter(&self) -> OperandPieceIter<'_> {
        OperandPieceIter {
            bytes: self.as_bytes(),
            pos: 0,
            cursor: 0,
        }
    }
}

impl Default for OperandPieces {
    fn default() -> Self {
        Self::empty()
    }
}

impl std::fmt::Debug for OperandPieces {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

impl Serialize for OperandPieces {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.as_bytes().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for OperandPieces {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Vec::<u8>::deserialize(deserializer).map(|bytes| Self::from_bytes(&bytes))
    }
}

/// Zero-allocation iterator over an [`OperandPieces`] buffer.
pub struct OperandPieceIter<'a> {
    bytes: &'a [u8],
    pos: usize,
    cursor: u16,
}

impl Iterator for OperandPieceIter<'_> {
    type Item = OperandPiece;

    fn next(&mut self) -> Option<Self::Item> {
        let tag = *self.bytes.get(self.pos)?;
        self.pos += 1;
        let kind_bits = tag & 0x03;
        let len_nibble = tag >> 4;
        let piece_len = if len_nibble < 15 {
            u64::from(len_nibble)
        } else {
            read_uleb128(self.bytes, &mut self.pos)?
        };
        let len_u16 = u16::try_from(piece_len).ok()?;
        let start = self.cursor;
        let end = start.checked_add(len_u16)?;
        self.cursor = end;
        let kind = match kind_bits {
            0 => OperandPieceKind::Text,
            1 => {
                let offset = read_uleb128(self.bytes, &mut self.pos)?;
                let size = u32::try_from(read_uleb128(self.bytes, &mut self.pos)?).ok()?;
                OperandPieceKind::Register { offset, size }
            }
            2 => {
                let zigzag = read_uleb128(self.bytes, &mut self.pos)?;
                let value = ((zigzag >> 1) as i64) ^ -((zigzag & 1) as i64);
                OperandPieceKind::Constant { value }
            }
            3 => {
                let offset = read_uleb128(self.bytes, &mut self.pos)?;
                OperandPieceKind::Address {
                    offset,
                    code: tag & 0x04 != 0,
                    deref: tag & 0x08 != 0,
                }
            }
            _ => unreachable!("2-bit kind"),
        };
        Some(OperandPiece { start, end, kind })
    }
}

fn push_uleb128(out: &mut Vec<u8>, mut value: u64) {
    loop {
        let mut byte = (value & 0x7f) as u8;
        value >>= 7;
        if value != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if value == 0 {
            break;
        }
    }
}

fn read_uleb128(bytes: &[u8], pos: &mut usize) -> Option<u64> {
    let mut result = 0u64;
    let mut shift = 0u32;
    loop {
        let byte = *bytes.get(*pos)?;
        *pos += 1;
        if shift == 63 && byte > 1 {
            return None;
        }
        result |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some(result);
        }
        shift += 7;
        if shift >= 64 {
            return None;
        }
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

    #[test]
    fn operand_pieces_round_trip_inline_and_on_the_heap() {
        assert_eq!(std::mem::size_of::<OperandPieces>(), 24);
        let pieces = vec![
            OperandPiece {
                start: 0,
                end: 3,
                kind: OperandPieceKind::Register {
                    offset: 0,
                    size: 8,
                },
            },
            OperandPiece {
                start: 3,
                end: 20,
                kind: OperandPieceKind::Text,
            },
            OperandPiece {
                start: 20,
                end: 24,
                kind: OperandPieceKind::Constant { value: -16 },
            },
            OperandPiece {
                start: 24,
                end: 36,
                kind: OperandPieceKind::Address {
                    offset: 0x1400_0123_0000,
                    code: false,
                    deref: true,
                },
            },
        ];
        let encoded = OperandPieces::encode(&pieces);
        assert!(encoded.as_bytes().len() <= INLINE);
        assert_eq!(encoded.iter().collect::<Vec<_>>(), pieces);

        let big: Vec<_> = (0..10u16)
            .map(|i| OperandPiece {
                start: i * 4,
                end: i * 4 + 4,
                kind: OperandPieceKind::Address {
                    offset: 0x1000_0000_0000 + u64::from(i),
                    code: i % 2 == 0,
                    deref: i % 2 == 1,
                },
            })
            .collect();
        let encoded_big = OperandPieces::encode(&big);
        assert!(encoded_big.as_bytes().len() > INLINE);
        assert_eq!(encoded_big.iter().collect::<Vec<_>>(), big);

        let json = serde_json::to_string(&encoded_big).unwrap();
        assert_eq!(
            serde_json::from_str::<OperandPieces>(&json).unwrap(),
            encoded_big
        );
    }
}
