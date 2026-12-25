//! Bounded Kani proofs for the parser-codec varint hot path.

/// Encoding any `u64` yields 1..=10 bytes that decode back unchanged.
#[kani::proof]
#[kani::unwind(12)]
fn varint_roundtrip_and_length() {
    let value: u64 = kani::any();
    let mut buf = Vec::with_capacity(10);
    crate::encode_varint(&mut buf, value);
    assert!(buf.len() >= 1, "encoded varint must be at least one byte");
    assert!(buf.len() <= 10, "encoded varint must fit ten bytes");
    let decoded = crate::decode_varint(&buf);
    assert!(decoded.is_ok(), "encoded varint must decode");
    let Ok((got, rest)) = decoded else {
        return;
    };
    assert!(got == value, "decoded value must equal encoded value");
    assert!(rest.is_empty(), "canonical encoding must consume all bytes");
}

/// Any 0..=10-byte input decodes without panic; a decoded prefix is canonical
/// and re-encodes to exactly the bytes it consumed.
#[kani::proof]
#[kani::unwind(12)]
fn decode_any_ten_bytes_is_panic_free_and_canonical() {
    let raw: [u8; 10] = kani::any();
    let len: usize = kani::any();
    kani::assume(len <= 10);
    let slice = &raw[..len];
    if let Ok((value, rest)) = crate::decode_varint(slice) {
        assert!(
            rest.len() < slice.len(),
            "decoded varint must consume bytes"
        );
        let consumed = slice.len() - rest.len();
        let mut re = Vec::with_capacity(10);
        crate::encode_varint(&mut re, value);
        assert!(
            re.as_slice() == &slice[..consumed],
            "re-encoding must match the consumed bytes"
        );
        let decoded_again = crate::decode_varint(&re);
        assert!(
            decoded_again == Ok((value, &[][..])),
            "re-encoded varint must decode to the same value"
        );
    }
}
