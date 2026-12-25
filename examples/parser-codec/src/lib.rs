//! Minimal length-prefixed frame codec used as a Rust-TOPS fixture.
//!
//! Contract:
//! - A frame is `[len:u8][payload]` where `len == payload.len()` and `len > 0`.
//! - `len == 0` is invalid.
//! - Payload is opaque bytes; the codec does not interpret it.
//! - `decode` returns the payload and any remaining unparsed input.
mod varint;

#[cfg(kani)]
mod kani_proofs;

pub use varint::{decode_varint, encode_varint, VarIntError};

/// A frame decoding or encoding failure.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum FrameError {
    /// The frame was empty or its length byte was zero.
    Empty,
    /// The input ended before the declared payload length.
    Truncated {
        /// Declared payload length in bytes.
        expected: usize,
        /// Remaining input length in bytes.
        actual: usize,
    },
}

/// Decode one frame. `Ok((payload, rest))` borrows from `input`.
///
/// # Errors
///
/// Returns [`FrameError::Empty`] for an empty input or zero length byte, and
/// [`FrameError::Truncated`] when fewer than the declared bytes remain.
pub fn decode_frame(input: &[u8]) -> Result<(&[u8], &[u8]), FrameError> {
    let (len, rest) = input.split_first().ok_or(FrameError::Empty)?;
    let len = *len as usize;
    if len == 0 {
        return Err(FrameError::Empty);
    }
    if rest.len() < len {
        return Err(FrameError::Truncated {
            expected: len,
            actual: rest.len(),
        });
    }
    let (payload, rest) = rest.split_at(len);
    Ok((payload, rest))
}

/// Encode `payload` as a single frame into `out`.
///
/// # Errors
///
/// Returns [`FrameError::Empty`] if `payload` is empty or longer than 255 bytes.
pub fn encode_frame(out: &mut Vec<u8>, payload: &[u8]) -> Result<(), FrameError> {
    if payload.is_empty() || payload.len() > 255 {
        return Err(FrameError::Empty);
    }
    let len = u8::try_from(payload.len()).map_err(|_| FrameError::Empty)?;
    out.push(len);
    out.extend_from_slice(payload);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_one_byte() {
        let mut buf = Vec::new();
        encode_frame(&mut buf, b"A").unwrap();
        let (payload, rest) = decode_frame(&buf).unwrap();
        assert_eq!(payload, b"A");
        assert!(rest.is_empty());
    }

    #[test]
    fn rejects_empty() {
        assert_eq!(decode_frame(&[]), Err(FrameError::Empty));
        assert_eq!(decode_frame(&[0]), Err(FrameError::Empty));
    }

    #[test]
    fn rejects_truncated() {
        assert_eq!(
            decode_frame(&[3, b'a', b'b']),
            Err(FrameError::Truncated {
                expected: 3,
                actual: 2
            })
        );
    }

    #[test]
    fn frame_boundaries_zero_one_and_max() {
        assert_eq!(encode_frame(&mut Vec::new(), &[]), Err(FrameError::Empty));
        let mut one = Vec::new();
        encode_frame(&mut one, b"x").unwrap();
        assert_eq!(decode_frame(&one).unwrap(), (&b"x"[..], &[][..]));
        let payload = vec![0xab; 255];
        let mut max = Vec::new();
        encode_frame(&mut max, &payload).unwrap();
        assert_eq!(decode_frame(&max).unwrap(), (payload.as_slice(), &[][..]));
        assert_eq!(
            decode_frame(&[255, 0xab]),
            Err(FrameError::Truncated {
                expected: 255,
                actual: 1
            })
        );
        assert_eq!(
            encode_frame(&mut Vec::new(), &vec![0u8; 256]),
            Err(FrameError::Empty)
        );
    }
}
