//! Deterministic zero-dependency decode/encode hot-path benchmark.
use parser_codec::{decode_frame, decode_varint, encode_frame, encode_varint};
use std::hint::black_box;

const VALUES: [u64; 7] = [0, 1, 127, 128, 300, 4_294_967_295, u64::MAX];
const PAYLOAD: [u8; 32] = [0x5a; 32];

fn main() {
    let mut varint = Vec::with_capacity(16);
    let mut frame = Vec::with_capacity(64);
    let mut checksum = 0u64;
    for _ in 0..10_000 {
        for value in VALUES {
            varint.clear();
            encode_varint(black_box(&mut varint), black_box(value));
            if let Ok((decoded, rest)) = decode_varint(black_box(&varint)) {
                checksum = checksum
                    .wrapping_add(decoded)
                    .wrapping_add(rest.len() as u64);
            }
        }
        frame.clear();
        if encode_frame(black_box(&mut frame), black_box(PAYLOAD.as_slice())).is_ok() {
            if let Ok((decoded, rest)) = decode_frame(black_box(&frame)) {
                checksum = checksum
                    .wrapping_add(decoded.len() as u64)
                    .wrapping_add(rest.len() as u64);
            }
        }
    }
    let _result = black_box(checksum);
}
