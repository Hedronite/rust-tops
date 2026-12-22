//! Fixture.
/// Parses a number.
#[allow(clippy::unwrap_used)]
pub fn parse(s: &str) -> u8 {
    s.parse().unwrap()
}
