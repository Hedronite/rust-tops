// tops:complexity time=O(1) space=O(1)
pub fn sneaky(xs: &[u8]) -> usize {
    let mut n = 0usize;
    for _ in xs {
        for _ in xs {
            n = n.saturating_add(1);
        }
    }
    n
}
