//! Shared byte buffers.
//!
//! [`Bytes`] is an immutable byte buffer that can be shared between threads.
//!
//! The bytes are either an owned buffer or a range of a larger backing. A memory-mapped source file
//! is the usual backing. Cloning or slicing a `Bytes` value never copies the bytes.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::{fmt, ops::Range, sync::Arc};

/// Shared owner of the bytes behind a [`Bytes`] value.
///
/// The owner must return the same slice for as long as it lives.
pub type Backing = Arc<dyn AsRef<[u8]> + Send + Sync>;

/// Shared immutable byte buffer backed by an owned allocation or a file mapping.
#[derive(Clone)]
pub struct Bytes {
    backing: Backing,
    range: Range<usize>,
}

impl Bytes {
    /// Creates a `Bytes` view spanning the entire `backing`.
    pub fn new(backing: Backing) -> Self {
        let length = (*backing).as_ref().len();
        Self {
            backing,
            range: 0..length,
        }
    }

    /// Returns the bytes in `range` as a value with the same backing.
    ///
    /// Returns `None` if `range` is out of bounds.
    pub fn slice(&self, range: Range<usize>) -> Option<Self> {
        if range.start > range.end || range.end > self.len() {
            return None;
        }
        Some(Self {
            backing: self.backing.clone(),
            range: self.range.start + range.start..self.range.start + range.end,
        })
    }
}

impl std::ops::Deref for Bytes {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &(*self.backing).as_ref()[self.range.clone()]
    }
}

impl AsRef<[u8]> for Bytes {
    fn as_ref(&self) -> &[u8] {
        self
    }
}

impl Default for Bytes {
    fn default() -> Self {
        Vec::new().into()
    }
}

impl From<Vec<u8>> for Bytes {
    fn from(bytes: Vec<u8>) -> Self {
        Self::new(Arc::new(bytes))
    }
}

impl From<&[u8]> for Bytes {
    fn from(bytes: &[u8]) -> Self {
        bytes.to_vec().into()
    }
}

impl From<Arc<[u8]>> for Bytes {
    fn from(bytes: Arc<[u8]>) -> Self {
        Self::new(Arc::new(bytes))
    }
}

impl<const N: usize> From<[u8; N]> for Bytes {
    fn from(bytes: [u8; N]) -> Self {
        bytes.to_vec().into()
    }
}

impl PartialEq for Bytes {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl Eq for Bytes {}
impl fmt::Debug for Bytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Bytes({} bytes)", self.len())
    }
}

impl Serialize for Bytes {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.iter())
    }
}

impl<'de> Deserialize<'de> for Bytes {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Vec::<u8>::deserialize(deserializer).map(Into::into)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn slices_share_their_backing_and_reject_out_of_range_windows() {
        let bytes = Bytes::from(vec![0, 1, 2, 3, 4, 5]);
        let middle = bytes.slice(1..5).unwrap();
        assert_eq!(&*middle, &[1, 2, 3, 4]);
        assert_eq!(&*middle.slice(1..3).unwrap(), &[2, 3]);
        assert!(middle.slice(2..5).is_none());
        assert!(Arc::ptr_eq(&bytes.backing, &middle.backing));
        let json = serde_json::to_string(&middle).unwrap();
        assert_eq!(json, "[1,2,3,4]");
        assert_eq!(serde_json::from_str::<Bytes>(&json).unwrap(), middle);
    }
}
