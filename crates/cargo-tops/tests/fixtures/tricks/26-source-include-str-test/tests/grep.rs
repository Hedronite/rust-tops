#[test]
fn greps_included_source() {
    let text = include_str!("../src/lib.rs");
    assert!(text.contains("pub fn one"));
}
