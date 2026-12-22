//! Fixture.
/// Doubles a byte.
pub fn twice(p: *const u8) -> u8 {
    // SAFETY: caller guarantees p is valid for reads.
    unsafe { *p + *p }
}
