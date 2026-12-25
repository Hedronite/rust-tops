use super::annotation::Order;
use super::{analyze_crate, analyze_sources, Confidence, FunctionReport};
use crate::config::TopsConfig;
use crate::scratch::Scratch;
use std::fs;

fn one(src: &str) -> FunctionReport {
    let report = analyze_sources(&[("src/lib.rs".into(), vec![], src.into())]).expect("analyze");
    report.functions.into_iter().next().expect("one fn")
}

fn kinds(report: &FunctionReport) -> Vec<&str> {
    report.findings.iter().map(|f| f.kind.as_str()).collect()
}

#[test]
fn constant_and_constant_bound_loops_stay_o1() {
    let f = one(r#"
        fn fixed(arr: [u8; 3]) -> usize {
            let mut sum = 0;
            for _ in 0..4 { sum += 1; }
            for _ in 0..=8 { sum += 1; }
            for _ in [1, 2, 3] { sum += 1; }
            sum + arr.len()
        }
        "#);
    assert_eq!(f.time, Order::Constant);
    assert_eq!(f.space, Order::Constant);
    assert!(f.findings.is_empty());
}

#[test]
fn linear_quadratic_cubic_loops() {
    let lin = one("fn lin(xs: &[u8]) { for _ in xs {} }");
    assert_eq!(lin.time, Order::Linear);
    assert!(lin.findings.is_empty());

    let quad = one("fn quad(xs: &[u8]) { for _ in xs { for _ in xs {} } }");
    assert_eq!(quad.time, Order::Quadratic);
    assert_eq!(kinds(&quad), vec!["nested-loop"]);
    let first = quad.findings.first().expect("nested finding");
    assert_eq!(first.confidence, Confidence::Structural);
    assert_eq!(first.confidence.as_str(), "structural");
    assert!(!first.hint.is_empty());

    let cubic = one("fn cube(xs: &[u8]) { for _ in xs { while false { loop { break; } } } }");
    assert_eq!(cubic.time, Order::Cubic);
    assert!(kinds(&cubic).contains(&"nested-loop"));
}

#[test]
fn sort_shift_and_alloc_in_loop() {
    let solo = one("fn s(xs: &mut [u8]) { xs.sort_unstable(); }");
    assert_eq!(solo.time, Order::Linearithmic);
    assert!(solo.findings.is_empty());

    let sort_loop = one("fn sl(xs: &mut [Vec<u8>]) { for row in xs { row.sort_by_key(|x| *x); } }");
    assert_eq!(sort_loop.time, Order::Quadratic);
    assert_eq!(kinds(&sort_loop), vec!["sort-in-loop"]);

    let shift = one("fn sh(v: &mut Vec<u8>) { while !v.is_empty() { v.remove(0); } }");
    assert_eq!(shift.time, Order::Quadratic);
    assert_eq!(kinds(&shift), vec!["shift-in-loop"]);

    let insert0 = one("fn ins(v: &mut Vec<u8>, xs: &[u8]) { for x in xs { v.insert(0, *x); } }");
    assert_eq!(insert0.time, Order::Quadratic);
    assert_eq!(kinds(&insert0), vec!["shift-in-loop"]);

    let alloc = one(r#"
        fn al(xs: &[String]) {
            for x in xs {
                let _ = x.clone();
                let _ = x.to_owned();
                let _ = x.to_string();
                let _ = format!("{x}");
                let _ = x.chars().collect::<Vec<_>>();
            }
        }
        "#);
    assert_eq!(alloc.space, Order::Linear);
    assert_eq!(
        alloc
            .findings
            .iter()
            .filter(|f| f.kind == "alloc-in-loop")
            .count(),
        5
    );
}

#[test]
fn untyped_contains_does_not_raise_structural_order() {
    let f = one(r#"
        // tops:complexity time=O(n) space=O(1)
        fn has_any(keys: &[&str], set: &std::collections::BTreeSet<&str>) -> bool {
            for k in keys {
                if set.contains(k) { return true; }
            }
            false
        }
        "#);
    assert_eq!(f.time, Order::Linear);
    assert_eq!(kinds(&f), vec!["contains-in-loop"]);
    let first = f.findings.first().expect("contains finding");
    assert_eq!(first.confidence, Confidence::UntypedHeuristic);
    assert_eq!(first.confidence.as_str(), "untyped-heuristic");
}

#[test]
fn recursion_mutual_and_exponential() {
    let direct = one("fn down(n: usize) { if n > 0 { down(n - 1); } }");
    assert_eq!(direct.time, Order::Linear);
    assert_eq!(kinds(&direct), vec!["recursion"]);

    let exp = one("fn fib(n: usize) -> usize { if n < 2 { n } else { fib(n - 1) + fib(n - 2) } }");
    assert_eq!(exp.time, Order::Exponential);
    assert_eq!(kinds(&exp), vec!["exponential-recursion"]);

    let mutual = analyze_sources(&[(
        "src/lib.rs".into(),
        vec![],
        "fn a(n: usize) { if n > 0 { b(n - 1); } }\nfn b(n: usize) { if n > 0 { a(n - 1); } }"
            .into(),
    )])
    .expect("mutual");
    assert_eq!(mutual.functions.len(), 2);
    assert!(kinds(mutual.functions.first().expect("a")).contains(&"mutual-recursion"));
    assert!(kinds(mutual.functions.get(1).expect("b")).contains(&"mutual-recursion"));
}

#[test]
fn unknown_reasons_cover_async_dyn_macro_and_cross_mod() {
    let f = one(r#"
        macro_rules! rep { ($b:block) => { loop { $b break; } }; }
        async fn work(x: &dyn std::fmt::Debug) {
            let _ = std::mem::size_of_val(x);
            foo::bar();
            rep!({ loop { break; } });
        }
        "#);
    assert!(f
        .unknown_reasons
        .contains(&"async-state-machine".to_string()));
    assert!(f
        .unknown_reasons
        .contains(&"dyn-trait-dispatch".to_string()));
    assert!(f.unknown_reasons.contains(&"cross-module-call".to_string()));
    assert!(f.unknown_reasons.contains(&"macro-loop".to_string()));
}

#[test]
fn annotations_validate_and_flag_underclaims() {
    let valid = one(r#"
        // tops:complexity time=O(n log n) space=O(1)
        fn ok(xs: &mut [u8]) { xs.sort(); }
        "#);
    assert!(valid.findings.is_empty());

    let under_time = one(r#"
        // tops:complexity time=O(n) space=O(1)
        fn bad(xs: &[u8]) { for _ in xs { for _ in xs {} } }
        "#);
    assert!(kinds(&under_time).contains(&"complexity-underclaim"));

    let under_space = one(r#"
        // tops:complexity time=O(n) space=O(1)
        fn bad_space(xs: &[String]) { for x in xs { let _ = x.clone(); } }
        "#);
    assert!(kinds(&under_space).contains(&"complexity-underclaim"));

    for bad_src in [
        "// tops:complexity\nfn a() {}",
        "// tops:complexity bogus=O(1)\nfn a() {}",
        "// tops:complexity time=O(n^9)\nfn a() {}",
        "// tops:complexity time=O(1) time=O(n)\nfn a() {}",
        "// tops:complexity time=O(1)\n// tops:complexity space=O(1)\nfn a() {}",
        "// tops:complexity time\nfn a() {}",
    ] {
        let err = analyze_sources(&[("src/lib.rs".into(), vec![], bad_src.into())])
            .expect_err("should fail closed");
        assert!(err.starts_with("src/lib.rs:"), "bad error: {err}");
    }
}

#[test]
fn skips_cfg_test_and_cfg_kani_and_orders_deterministically() {
    let tmp = Scratch::new("complexity");
    fs::create_dir_all(tmp.join("src")).expect("src");
    fs::write(
        tmp.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .expect("toml");
    fs::write(
        tmp.join("src/lib.rs"),
        r#"
        pub fn zeta(xs: &[u8]) { for _ in xs {} }
        pub fn alpha() {}
        #[cfg(test)]
        mod tests {
            fn ignored(xs: &[u8]) { for _ in xs { for _ in xs {} } }
        }
        #[cfg(kani)]
        mod kani_proofs {
            #[kani::proof]
            fn proof(xs: &[u8]) { for _ in xs { for _ in xs {} } }
        }
        "#,
    )
    .expect("lib");
    let cfg: TopsConfig =
        serde_saphyr::from_str(include_str!("../../templates/rust-tops.example.yaml"))
            .expect("cfg");
    let report = analyze_crate(&tmp, &cfg).expect("crate");
    let names: Vec<&str> = report.functions.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, vec!["zeta", "alpha"]);
}

#[test]
fn order_lattice_covers_all_tokens() {
    for (tok, ord) in [
        ("O(1)", Order::Constant),
        ("O(log n)", Order::Logarithmic),
        ("O(n)", Order::Linear),
        ("O(n log n)", Order::Linearithmic),
        ("O(n^2)", Order::Quadratic),
        ("O(n^3)", Order::Cubic),
        ("O(2^n)", Order::Exponential),
        ("unknown", Order::Unknown),
    ] {
        assert_eq!(Order::parse(tok), Some(ord));
        assert_eq!(ord.as_str(), tok);
    }
    assert_eq!(Order::parse("O(n!)"), None);
    assert!(!Order::Unknown.exceeds_claim(Order::Constant));
    assert!(!Order::Exponential.exceeds_claim(Order::Unknown));
    assert_eq!(Order::Linear.mul_n(), Order::Quadratic);
    assert_eq!(Order::Cubic.mul_n(), Order::Cubic);
    assert_eq!(Order::Exponential.mul_n(), Order::Exponential);
    assert_eq!(Order::Unknown.mul_n(), Order::Unknown);
}

#[test]
fn deep_nesting_sort_and_alloc_raise_to_cubic_and_quadratic() {
    let deep = one(r#"
        fn deep(xs: &mut [Vec<Vec<u8>>]) {
            for a in xs {
                for b in a {
                    b.sort();
                    let _ = format!("{}", b.len());
                }
            }
        }
        "#);
    assert_eq!(deep.time, Order::Cubic);
    assert_eq!(deep.space, Order::Quadratic);
    assert!(kinds(&deep).contains(&"sort-in-loop"));
    assert!(kinds(&deep).contains(&"alloc-in-loop"));
}

#[test]
fn self_calls_mutual_impl_trait_defaults_and_parse_errors() {
    let all = analyze_sources(&[(
        "src/lib.rs".into(),
        vec![],
        r#"
        struct S;
        impl S {
            fn go(n: usize) { if n > 0 { Self::go(n - 1); } }
            fn ping(n: usize) { if n > 0 { Self::pong(n - 1); } }
            fn pong(n: usize) { if n > 0 { Self::ping(n - 1); } }
            fn indirect(f: fn()) { (f)(); }
        }
        trait T {
            fn def(xs: &[u8]) { for _ in (0..4) {} for _ in &[1, 2] {} for _ in xs {} }
        }
        #[cfg(test)]
        impl S { fn test_only(xs: &[u8]) { for _ in xs { for _ in xs {} } } }
        "#
        .into(),
    )])
    .expect("all");
    assert!(all
        .functions
        .iter()
        .any(|f| f.name == "S::go" && kinds(f).contains(&"recursion")));
    assert!(all
        .functions
        .iter()
        .any(|f| f.name == "S::ping" && kinds(f).contains(&"mutual-recursion")));
    assert!(all.functions.iter().any(
        |f| f.name == "S::indirect" && f.unknown_reasons.contains(&"indirect-call".to_string())
    ));
    assert!(all
        .functions
        .iter()
        .any(|f| f.name == "def" && f.time == Order::Linear));
    assert!(!all.functions.iter().any(|f| f.name.ends_with("test_only")));

    let err = analyze_sources(&[("src/bad.rs".into(), vec![], "fn broken( {".into())])
        .expect_err("parse err");
    assert!(err.starts_with("src/bad.rs:"));
}
