//! Fixture.
/// Narrows a value.
#[expect(clippy::cast_possible_truncation)]
pub fn narrow(x: u16) -> u8 {
    x as u8
}
