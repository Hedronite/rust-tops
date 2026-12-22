//! Fixture.
/// Reads a value.
pub fn expect(v: Option<u8>) -> u8 {
    v.expect("")
}
