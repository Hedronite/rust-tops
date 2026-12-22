fn outer(a: bool, b: bool, c: bool) -> bool {
    let f = |x: bool| x && a || b && c || x && b || a && c;
    f(true)
}
