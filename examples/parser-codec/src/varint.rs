//! Unsigned LEB128-style varint. Minimal encoder/decoder for the fixture.

/// A varint encoding or decoding failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum VarIntError {
    /// The input ended before a terminating byte.
    Truncated,
    /// The encoded value does not fit in a `u64`.
    Overflow,
    /// The encoding is valid but not the shortest representation.
    NonCanonical,
}

/// Encode `value` as an unsigned LEB128-style varint appended to `out`.
pub fn encode_varint(out: &mut Vec<u8>, mut value: u64) {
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

/// Decode one unsigned LEB128-style varint from `input`.
///
/// Returns the decoded value and the remaining unparsed input.
///
/// # Errors
///
/// Returns [`VarIntError::Truncated`] if the input ends mid-value,
/// [`VarIntError::Overflow`] if the value exceeds `u64::MAX`, or
/// [`VarIntError::NonCanonical`] for an overlong zero encoding.
pub fn decode_varint(input: &[u8]) -> Result<(u64, &[u8]), VarIntError> {
    let mut value = 0u64;
    let mut shift = 0u32;
    for (index, byte) in input.iter().copied().enumerate() {
        let piece = piece_at(byte, shift)?;
        value |= piece << shift;
        if byte & 0x80 == 0 {
            check_canonical(byte, index)?;
            let rest = input.get(index + 1..).unwrap_or_default();
            return Ok((value, rest));
        }
        shift += 7;
    }
    Err(VarIntError::Truncated)
}

/// One 7-bit piece at `shift`, refusing positions and values beyond `u64`.
fn piece_at(byte: u8, shift: u32) -> Result<u64, VarIntError> {
    if shift >= 64 {
        return Err(VarIntError::Overflow);
    }
    let piece = u64::from(byte & 0x7f);
    if shift == 63 && piece > 1 {
        return Err(VarIntError::Overflow);
    }
    Ok(piece)
}

/// Refuse a zero terminating byte after the first byte (overlong zero).
fn check_canonical(byte: u8, index: usize) -> Result<(), VarIntError> {
    if byte == 0 && index > 0 {
        return Err(VarIntError::NonCanonical);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const CASES: &[(u64, &[u8])] = &[
        (0, &[0x00]),
        (1, &[0x01]),
        (127, &[0x7f]),
        (128, &[0x80, 0x01]),
        (300, &[0xac, 0x02]),
    ];

    #[test]
    fn canonical_table() {
        for &(n, bytes) in CASES {
            let mut out = Vec::new();
            encode_varint(&mut out, n);
            assert_eq!(out, bytes, "encode {n}");
            let (got, rest) = decode_varint(bytes).unwrap();
            assert_eq!(got, n);
            assert!(rest.is_empty());
        }
    }

    #[test]
    fn max_u64_uses_ten_bytes() {
        let mut out = Vec::new();
        encode_varint(&mut out, u64::MAX);
        let mut expected = vec![0xff; 9];
        expected.push(0x01);
        assert_eq!(out.len(), 10, "max u64 length");
        assert_eq!(out, expected, "max u64 bytes");
        let (got, rest) = decode_varint(&out).unwrap();
        assert_eq!(got, u64::MAX);
        assert!(rest.is_empty());
    }

    #[test]
    fn overflow_at_shift_sixty_three() {
        let mut input = vec![0x80; 9];
        input.push(0x02);
        assert_eq!(decode_varint(&input), Err(VarIntError::Overflow));
    }

    #[test]
    fn eleven_byte_continuation_overflows() {
        let mut input = vec![0x80; 10];
        input.push(0x01);
        assert_eq!(decode_varint(&input), Err(VarIntError::Overflow));
    }

    #[test]
    fn truncated() {
        assert_eq!(decode_varint(&[0x80]), Err(VarIntError::Truncated));
        assert_eq!(
            decode_varint(&[0xff, 0xff]),
            Err(VarIntError::Truncated)
        );
    }

    #[test]
    fn non_canonical_zero() {
        assert_eq!(decode_varint(&[0x80, 0x00]), Err(VarIntError::NonCanonical));
        assert_eq!(
            decode_varint(&[0x81, 0x00]),
            Err(VarIntError::NonCanonical)
        );
    }
}
