//! Writes and reads messages as length-prefixed frames on a byte stream.
//!
//! Each frame starts with its length in bytes as a little-endian `u32`. The postcard encoding
//! of the message follows.

use serde::{Serialize, de::DeserializeOwned};
use std::io::{self, Read, Write};

/// Largest frame in bytes that [`encode`] produces and [`read`] accepts.
///
/// [`read`] checks the length prefix before it allocates the frame, so a corrupt prefix
/// cannot cause a large allocation.
pub const MAX_FRAME: u32 = 1 << 30;

/// Encodes `message` as one frame.
///
/// # Panics
///
/// Panics if the encoded message is longer than [`MAX_FRAME`].
pub fn encode<T: Serialize>(message: &T) -> Vec<u8> {
    let mut bytes = vec![0; 4];
    postcard::to_io(message, &mut bytes).expect("encoding into memory");
    let length = u32::try_from(bytes.len() - 4)
        .ok()
        .filter(|&length| length <= MAX_FRAME)
        .expect("a message within the frame limit");
    bytes[..4].copy_from_slice(&length.to_le_bytes());
    bytes
}

/// Writes `message` as one frame and flushes `writer`.
///
/// # Errors
///
/// Returns any error from writing or flushing.
///
/// # Panics
///
/// Panics if the encoded message is longer than [`MAX_FRAME`].
pub fn write<T: Serialize>(writer: &mut impl Write, message: &T) -> io::Result<()> {
    writer.write_all(&encode(message))?;
    writer.flush()
}

/// Reads one frame and decodes it.
///
/// # Returns
///
/// Returns `Ok(None)` if the stream ends before the first byte of a frame.
///
/// # Errors
///
/// - `InvalidData` if the frame is longer than [`MAX_FRAME`] or does not decode as `T`.
/// - `UnexpectedEof` if the stream ends inside a frame.
pub fn read<T: DeserializeOwned>(reader: &mut impl Read) -> io::Result<Option<T>> {
    let mut prefix = [0; 4];
    let mut filled = 0;
    while filled < prefix.len() {
        match reader.read(&mut prefix[filled..])? {
            0 if filled == 0 => return Ok(None),
            0 => return Err(io::ErrorKind::UnexpectedEof.into()),
            n => filled += n,
        }
    }
    let length = u32::from_le_bytes(prefix);
    if length > MAX_FRAME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("a frame of {length} bytes exceeds the limit"),
        ));
    }
    let mut bytes = vec![0; length as usize];
    reader.read_exact(&mut bytes)?;
    decode(&bytes).map(Some)
}

/// Decodes the body of one frame.
///
/// `bytes` must not include the length prefix.
///
/// # Errors
///
/// Returns `InvalidData` if the bytes do not decode as `T`.
pub fn decode<T: DeserializeOwned>(bytes: &[u8]) -> io::Result<T> {
    postcard::from_bytes(bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_trip_and_end_cleanly() {
        let mut stream = Vec::new();
        write(&mut stream, &("first".to_owned(), 7u64)).unwrap();
        write(&mut stream, &vec![Some(1u8), None]).unwrap();
        let mut reader = stream.as_slice();

        assert_eq!(
            read::<(String, u64)>(&mut reader).unwrap(),
            Some(("first".to_owned(), 7))
        );
        assert_eq!(
            read::<Vec<Option<u8>>>(&mut reader).unwrap(),
            Some(vec![Some(1), None])
        );
        assert_eq!(read::<u8>(&mut reader).unwrap(), None);
    }

    #[test]
    fn a_stream_cut_inside_a_frame_is_an_error() {
        let stream = encode(&"text".to_owned());
        let error = read::<String>(&mut &stream[..stream.len() - 1]).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof);
    }

    #[test]
    fn an_oversized_length_is_refused_before_reading_it() {
        let stream = (MAX_FRAME + 1).to_le_bytes();
        let error = read::<String>(&mut &stream[..]).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
    }
}
