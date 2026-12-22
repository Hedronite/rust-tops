//! Fixture.
/// Leaks a value for the process lifetime.
pub fn leaked(v: u8) -> &'static u8 {
    Box::leak(Box::new(v))
}
