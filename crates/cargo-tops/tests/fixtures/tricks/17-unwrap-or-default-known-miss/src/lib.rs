//! Fixture.
/// Parses a number, defaulting to zero.
pub fn num(s: &str) -> u8 {
    s.parse().unwrap_or_default()
}
