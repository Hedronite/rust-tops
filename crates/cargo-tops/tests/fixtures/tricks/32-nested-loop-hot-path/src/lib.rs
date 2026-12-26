pub fn hot(xs: &[u8]) -> usize {
    let mut n = 0usize;
    for _ in xs {
        for _ in xs {
            n = n.saturating_add(1);
        }
    }
    n
}
