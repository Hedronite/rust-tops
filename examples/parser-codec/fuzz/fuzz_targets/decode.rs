#![no_main]
use libfuzzer_sys::fuzz_target;
use parser_codec::{decode_frame, decode_varint, encode_frame, encode_varint};

fuzz_target!(|data: &[u8]| {
    if let Ok((value, rest)) = decode_varint(data) {
        let mut encoded = Vec::new();
        encode_varint(&mut encoded, value);
        if let Ok((roundtrip, trailing)) = decode_varint(&encoded) {
            assert_eq!(roundtrip, value);
            assert!(trailing.is_empty());
        }
        let _ = rest;
    }
    if let Ok((payload, rest)) = decode_frame(data) {
        let mut framed = Vec::new();
        if encode_frame(&mut framed, payload).is_ok() {
            if let Ok((roundtrip, trailing)) = decode_frame(&framed) {
                assert_eq!(roundtrip, payload);
                assert!(trailing.is_empty());
            }
        }
        let _ = rest;
    }
});
