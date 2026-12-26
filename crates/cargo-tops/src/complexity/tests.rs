use std::fs;
use std::process::ExitCode;

use super::annotation::Order;
use super::{command, render_json, render_text, scan_crate, scan_source};
use crate::cli::ComplexityArgs;
use crate::config::TopsConfig;
use crate::scratch::Scratch;

fn demo_crate(label: &str, lib_rs: &str) -> Scratch {
    let tmp = Scratch::new(label);
    fs::create_dir_all(tmp.join("src")).expect("src");
    fs::write(
        tmp.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .expect("toml");
    fs::write(
        tmp.join("rust-tops.yaml"),
        include_str!("../../templates/rust-tops.example.yaml"),
    )
    .expect("yaml");
    fs::write(tmp.join("src/lib.rs"), lib_rs).expect("lib");
    tmp
}

fn one(src: &str) -> super::FunctionEntry {
    scan_source("src/lib.rs", src)
        .expect("scan")
        .into_iter()
        .next()
        .expect("one fn")
}

fn kinds(e: &super::FunctionEntry) -> Vec<&str> {
    e.findings.iter().map(|f| f.kind.as_str()).collect()
}

#[test]
fn order_lattice_parses_renders_ranks_and_combines() {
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
        assert_eq!(Order::parse(&format!("  {tok}  ")), Some(ord));
        assert_eq!(ord.as_str(), tok);
    }
    assert_eq!(Order::parse("O(n!)"), None);
    assert_eq!(Order::parse(""), None);
    assert_eq!(Order::default(), Order::Constant);
    assert_eq!(Order::for_loop_depth(0), Order::Constant);
    assert_eq!(Order::for_loop_depth(1), Order::Linear);
    assert_eq!(Order::for_loop_depth(2), Order::Quadratic);
    assert_eq!(Order::for_loop_depth(3), Order::Cubic);
    assert_eq!(Order::Constant.mul_n(), Order::Linear);
    assert_eq!(Order::Linear.mul_n(), Order::Quadratic);
    assert_eq!(Order::Quadratic.mul_n(), Order::Cubic);
    assert_eq!(Order::Exponential.mul_n(), Order::Exponential);
    assert_eq!(Order::Unknown.mul_n(), Order::Unknown);
    assert_eq!(Order::Unknown.max_known(Order::Linear), Order::Linear);
    assert_eq!(Order::Linear.max_known(Order::Unknown), Order::Linear);
    assert_eq!(Order::Linear.max_known(Order::Quadratic), Order::Quadratic);
    assert_eq!(Order::Quadratic.max_known(Order::Linear), Order::Quadratic);
    assert!(Order::Quadratic.exceeds_claim(Order::Linear));
    assert!(!Order::Linear.exceeds_claim(Order::Linear));
    assert!(!Order::Linear.exceeds_claim(Order::Quadratic));
    assert!(!Order::Unknown.exceeds_claim(Order::Constant));
    assert!(!Order::Quadratic.exceeds_claim(Order::Unknown));
}

#[test]
fn parses_valid_annotations_above_or_below_docs_and_attrs() {
    let src = r#"
/// Doc line.
// tops:complexity time=O(n log n) space=O(n)
#[inline]
pub fn a() {}

// tops:complexity time=O(1) space=unknown
/// Doc line.
#[cfg_attr(
    not(test),
    inline,
)]
pub fn b() {}

// tops:complexity_note ignored
pub fn c() {}

// tops:complexity time=unknown
// Regular comment between annotation and fn.
pub fn d() {}
"#;
    let entries = scan_source("src/lib.rs", src).expect("scan");
    assert_eq!(entries.len(), 4);
    assert_eq!(entries.first().expect("a").claimed_time, Some("O(n log n)"));
    assert_eq!(entries.first().expect("a").claimed_space, Some("O(n)"));
    assert_eq!(entries.get(1).expect("b").claimed_time, Some("O(1)"));
    assert_eq!(entries.get(1).expect("b").claimed_space, Some("unknown"));
    assert_eq!(entries.get(2).expect("c").claimed_time, None);
    assert_eq!(entries.get(3).expect("d").claimed_time, Some("unknown"));
    assert_eq!(entries.get(3).expect("d").claimed_space, None);
}

#[test]
fn rejects_malformed_duplicate_and_unparseable_sources() {
    for bad in [
        "// tops:complexity\nfn a() {}",
        "// tops:complexity bogus=O(1)\nfn a() {}",
        "// tops:complexity time=O(n^9)\nfn a() {}",
        "// tops:complexity time=O(1) time=O(n)\nfn a() {}",
        "// tops:complexity space=O(1) space=O(n)\nfn a() {}",
        "// tops:complexity time=O(1)\n// tops:complexity space=O(1)\nfn a() {}",
        "// tops:complexity time\nfn a() {}",
        "// tops:complexity =O(1)\nfn a() {}",
        "// tops:complexity time=\nfn a() {}",
        "// tops:complexity time=O(1) bad\nfn a() {}",
        "fn broken( {",
    ] {
        let err = scan_source("src/lib.rs", bad).expect_err("should fail");
        assert!(err.starts_with("src/lib.rs:"), "unexpected error: {err}");
    }
    let separated = "// tops:complexity time=O(1)\n\nfn a() {}";
    assert_eq!(
        scan_source("src/lib.rs", separated)
            .expect("ok")
            .first()
            .expect("a")
            .claimed_time,
        None
    );
    let non_attr_stop = "// tops:complexity time=O(1)\nconst X: u8 = 0;\nfn a() {}";
    assert_eq!(
        scan_source("src/lib.rs", non_attr_stop)
            .expect("ok")
            .first()
            .expect("a")
            .claimed_time,
        None
    );
}

#[test]
fn malformed_tokens_and_first_error_preservation() {
    let err_empty_key =
        scan_source("src/lib.rs", "// tops:complexity =O(1)\nfn a() {}").expect_err("empty key");
    assert!(err_empty_key.contains("malformed"), "{err_empty_key}");
    let err_empty_val =
        scan_source("src/lib.rs", "// tops:complexity time=\nfn a() {}").expect_err("empty val");
    assert!(err_empty_val.contains("malformed"), "{err_empty_val}");
    let first_err_kept = scan_source(
        "src/lib.rs",
        "// tops:complexity bogus=O(1)\nfn a() {}\n// tops:complexity time=\nfn b() {}",
    )
    .expect_err("first");
    assert!(first_err_kept.contains("src/lib.rs:1:"), "{first_err_kept}");
}

#[test]
fn skips_cfg_test_kani_and_scans_impl_and_trait_defaults() {
    let src = r#"
pub struct S;
impl S { pub fn m() {} }
pub trait T { fn d() {} fn req(); }
pub mod inner { pub fn inner_fn() {} }
#[cfg(test)]
mod t { fn test_helper() {} #[test] fn tt() {} }
#[cfg(test)]
impl S { fn ti() {} }
#[cfg(kani)]
mod k { fn kani_helper() {} #[kani::proof] fn kp() {} }
#[cfg(kani)]
fn kf() {}
#[kani::proof]
fn kp2() {}
"#;
    let names: Vec<String> = scan_source("src/lib.rs", src)
        .expect("scan")
        .into_iter()
        .map(|e| e.name)
        .collect();
    assert_eq!(names, vec!["m", "d", "inner_fn"]);
}

#[test]
fn constant_bounds_and_loop_nesting_classify_time() {
    let c = one("fn c() { for _ in 0..4 {} for _ in (0..=8) {} for _ in &[1, 2] {} }");
    assert_eq!(c.time, "O(1)");
    assert_eq!(c.space, "O(1)");
    assert!(c.findings.is_empty());

    let lin = one("fn l(xs: &[u8]) { for _ in xs {} }");
    assert_eq!(lin.time, "O(n)");
    assert!(lin.findings.is_empty());

    let quad = one("fn q(xs: &[u8]) { for _ in xs { for _ in xs {} } }");
    assert_eq!(quad.time, "O(n^2)");
    assert_eq!(kinds(&quad), vec!["nested-loop"]);
    assert_eq!(quad.findings.first().expect("f").confidence, "structural");

    let cube = one("fn k(xs: &[u8]) { for _ in xs { while false { loop { break; } } } }");
    assert_eq!(cube.time, "O(n^3)");
    assert!(kinds(&cube).contains(&"nested-loop"));
}

#[test]
fn sort_shift_alloc_and_untyped_contains_rules() {
    let solo = one("fn s(xs: &mut [u8]) { xs.sort_unstable(); }");
    assert_eq!(solo.time, "O(n log n)");
    assert!(solo.findings.is_empty());

    let sort_l = one("fn sl(xs: &mut [Vec<u8>]) { for r in xs { r.sort_by_key(|x| *x); } }");
    assert_eq!(sort_l.time, "O(n^2)");
    assert_eq!(kinds(&sort_l), vec!["sort-in-loop"]);

    let sort_deep = one("fn sd(xs: &mut [Vec<Vec<u8>>]) { for a in xs { for b in a { b.sort(); let _ = format!(\"{}\", b.len()); } } }");
    assert_eq!(sort_deep.time, "O(n^3)");
    assert_eq!(sort_deep.space, "O(n^2)");
    assert!(kinds(&sort_deep).contains(&"sort-in-loop"));
    assert!(kinds(&sort_deep).contains(&"alloc-in-loop"));

    let rem = one("fn r(v: &mut Vec<u8>) { while !v.is_empty() { v.remove(0); } }");
    assert_eq!(rem.time, "O(n^2)");
    assert_eq!(kinds(&rem), vec!["shift-in-loop"]);

    let ins = one("fn i(v: &mut Vec<u8>, xs: &[u8]) { for x in xs { v.insert(0, *x); } }");
    assert_eq!(ins.time, "O(n^2)");
    assert_eq!(kinds(&ins), vec!["shift-in-loop"]);

    let alloc = one("fn al(xs: &[String]) { for x in xs { let _ = x.clone(); let _ = x.to_owned(); let _ = x.to_string(); let _ = x.chars().collect::<Vec<_>>(); } }");
    assert_eq!(alloc.space, "O(n)");
    assert_eq!(
        alloc
            .findings
            .iter()
            .filter(|f| f.kind == "alloc-in-loop")
            .count(),
        4
    );

    let cont = one("fn h(xs: &[u8], set: &[u8]) { for x in xs { let _ = set.contains(x); } }");
    assert_eq!(cont.time, "O(n)");
    assert_eq!(kinds(&cont), vec!["contains-in-loop"]);
    assert_eq!(
        cont.findings.first().expect("c").confidence,
        "untyped-heuristic"
    );
}

#[test]
fn unknown_reasons_cover_async_dyn_macro_indirect_and_cross_mod() {
    let f = one(r#"
        macro_rules! rep { ($b:block) => { $b }; }
        async fn work(x: &dyn std::fmt::Debug, g: fn()) {
            let _ = std::mem::size_of_val(x);
            foo::bar();
            (g)();
            let _ = async { x.fmt(&mut String::new()).await };
            rep!({ loop { break; } });
        }
        "#);
    for tag in [
        "async-state-machine",
        "dyn-trait-dispatch",
        "cross-module-call",
        "indirect-call",
        "macro-loop",
    ] {
        assert!(
            f.unknown_reasons.contains(&tag.to_string()),
            "missing {tag} in {:?}",
            f.unknown_reasons
        );
    }
    let expr_mac = one("fn m(xs: &[u8]) { for x in xs { let _ = format!(\"{x}\"); } }");
    assert_eq!(expr_mac.space, "O(n)");
    assert_eq!(kinds(&expr_mac), vec!["alloc-in-loop"]);
}

#[test]
fn renderers_cover_json_and_text() {
    let entries = scan_source(
        "src/lib.rs",
        "// tops:complexity time=O(n)\npub fn z(xs: &[u8]) { for _ in xs { for _ in xs {} } }\npub fn a() {}\n",
    )
    .expect("scan");
    let json = render_json(&entries).expect("json");
    let parsed: serde_json::Value = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed.get("annotations"), Some(&serde_json::json!(1)));
    let text = render_text(&entries);
    assert!(text.contains("nested-loop"));
    assert!(text.contains("complexity: 2 function(s), 1 annotation(s)"));
}

#[test]
fn cli_scans_crate_and_rejects_malformed() {
    let tmp = demo_crate("cv1-g1-2", "// tops:complexity time=O(n)\npub fn z(xs: &[u8]) { for _ in xs { for _ in xs {} } }\npub fn a() {}\n");
    let cfg: TopsConfig =
        serde_saphyr::from_str(include_str!("../../templates/rust-tops.example.yaml"))
            .expect("cfg");
    let entries = scan_crate(&tmp, &cfg).expect("crate");
    assert_eq!(entries.len(), 2);
    assert_eq!(entries.first().expect("z").time, "O(n^2)");
    assert_eq!(
        command(&ComplexityArgs {
            path: tmp.0.clone(),
            base: None,
            json: true
        })
        .expect("json"),
        ExitCode::SUCCESS
    );
    assert_eq!(
        command(&ComplexityArgs {
            path: tmp.0.clone(),
            base: None,
            json: false
        })
        .expect("text"),
        ExitCode::SUCCESS
    );
    let bad = demo_crate(
        "cv1-g1-2-bad",
        "// tops:complexity bogus=O(1)\npub fn x() {}\n",
    );
    assert!(command(&ComplexityArgs {
        path: bad.0.clone(),
        base: None,
        json: false
    })
    .is_err());
}

#[test]
fn non_zero_shift_dynamic_bounds_and_isolated_unknowns() {
    let rem1 = one("fn r1(v: &mut Vec<u8>) { while !v.is_empty() { v.remove(1); } }");
    assert_eq!(rem1.time, "O(n)");
    assert!(rem1.findings.is_empty());

    let fmt_out = one("fn fo() { let _ = format!(\"x\"); }");
    assert_eq!(fmt_out.space, "O(1)");
    assert!(fmt_out.findings.is_empty());

    let plain_mac = one("fn pm(xs: &[u8]) { for x in xs { println!(\"{x}\"); } }");
    assert!(plain_mac.findings.is_empty());
    assert!(plain_mac.unknown_reasons.is_empty());

    let dyn_hi = one("fn dh(n: usize) { for _ in 0..n {} }");
    assert_eq!(dyn_hi.time, "O(n)");
    let dyn_lo = one("fn dl(n: usize) { for _ in n..4 {} }");
    assert_eq!(dyn_lo.time, "O(n)");

    let local = one("fn lc() { helper(); }");
    assert!(local.unknown_reasons.is_empty());

    let async_blk = one("fn ab() { let _ = async { 1 }; }");
    assert_eq!(async_blk.unknown_reasons, vec!["async-state-machine"]);
    let await_only = one("fn aw(x: usize) { let _ = x.await; }");
    assert_eq!(await_only.unknown_reasons, vec!["async-state-machine"]);
}

#[test]
fn direct_exponential_and_mutual_recursion_detection() {
    let lin = one("fn down(n: usize) { if n > 0 { down(n - 1); } }");
    assert_eq!(lin.time, "O(n)");
    assert_eq!(kinds(&lin), vec!["recursion"]);
    assert_eq!(lin.findings.first().expect("r").confidence, "structural");

    let exp = one("fn fib(n: usize) -> usize { if n < 2 { n } else { fib(n - 1) + fib(n - 2) } }");
    assert_eq!(exp.time, "O(2^n)");
    assert_eq!(kinds(&exp), vec!["exponential-recursion"]);
    assert!(exp
        .findings
        .first()
        .expect("e")
        .message
        .contains("2 direct self-calls"));

    let mut_free = scan_source(
        "src/lib.rs",
        "fn a(n: usize) { if n > 0 { b(n - 1); } }
         fn b(n: usize) { if n > 0 { c(n - 1); } }
         fn c(n: usize) { if n > 0 { a(n - 1); } }
         fn leaf() {}",
    )
    .expect("mutual free");
    for idx in 0..3 {
        let entry = mut_free.get(idx).expect("cycle member");
        assert_eq!(entry.time, "O(n)");
        assert_eq!(kinds(entry), vec!["mutual-recursion"]);
    }
    assert!(mut_free.get(3).expect("leaf").findings.is_empty());
}

#[test]
fn self_and_associated_method_recursion_detection() {
    let self_impl = scan_source(
        "src/lib.rs",
        "struct S;
         impl S {
             fn walk(&self, n: usize) { if n > 0 { self.walk(n - 1); } }
             fn even(n: usize) -> bool { if n == 0 { true } else { Self::odd(n - 1) } }
             fn odd(n: usize) -> bool { if n == 0 { false } else { Self::even(n - 1) } }
         }",
    )
    .expect("self impl");
    let walk = self_impl.first().expect("walk");
    assert_eq!(kinds(walk), vec!["recursion"]);
    assert!(walk.unknown_reasons.is_empty());
    let even = self_impl.get(1).expect("even");
    let odd = self_impl.get(2).expect("odd");
    assert_eq!(kinds(even), vec!["mutual-recursion"]);
    assert_eq!(kinds(odd), vec!["mutual-recursion"]);
    assert!(even.unknown_reasons.is_empty());
}

#[test]
fn module_scoping_trait_self_and_non_path_impl_behave_conservatively() {
    let split_mods = scan_source(
        "src/lib.rs",
        "mod m1 { pub fn a() { b(); } pub fn b() {} }
         mod m2 { pub fn b() { a(); } pub fn a() {} }
         trait T { fn req(); fn def() { Self::req(); } }
         impl (u8, u8) { fn tuple_m() {} }",
    )
    .expect("mods");
    for entry in &split_mods {
        assert!(
            !kinds(entry).contains(&"mutual-recursion"),
            "false mutual-recursion on {}: {:?}",
            entry.name,
            entry.findings
        );
    }
    let def_fn = split_mods.iter().find(|e| e.name == "def").expect("def");
    assert_eq!(def_fn.unknown_reasons, vec!["cross-module-call"]);
}

#[test]
fn underclaim_checks_structural_bounds_and_ignores_unknown_and_heuristics() {
    let bad = scan_source(
        "src/lib.rs",
        "// tops:complexity time=O(n) space=O(1)
         pub fn quad(xs: &[String]) {
             for a in xs { for _ in xs { let _ = a.clone(); } }
         }",
    )
    .expect("underclaim");
    let q = bad.first().expect("quad");
    let under: Vec<_> = q
        .findings
        .iter()
        .filter(|f| f.kind == "complexity-underclaim")
        .collect();
    assert_eq!(under.len(), 2);
    assert_eq!(under.first().expect("t").line, 1);
    assert_eq!(under.first().expect("t").confidence, "structural");
    assert!(under
        .iter()
        .any(|f| f.message.contains("time O(n)") && f.message.contains("O(n^2)")));
    assert!(under
        .iter()
        .any(|f| f.message.contains("space O(1)") && f.message.contains("O(n^2)")));

    let ok = scan_source(
        "src/lib.rs",
        "// tops:complexity time=O(n) space=O(1)
         pub fn has(xs: &[u8], set: &[u8]) { for x in xs { let _ = set.contains(x); } }
         // tops:complexity time=unknown space=unknown
         pub fn unk(xs: &[u8]) { for _ in xs { for _ in xs {} } }",
    )
    .expect("non-underclaim");
    assert!(!kinds(ok.first().expect("has")).contains(&"complexity-underclaim"));
    assert!(!kinds(ok.get(1).expect("unk")).contains(&"complexity-underclaim"));
}

fn init_git(tmp: &Scratch) {
    for args in [
        &["init"][..],
        &["config", "user.email", "t@example.invalid"][..],
        &["config", "user.name", "T"][..],
        &["add", "."][..],
        &["commit", "-m", "init"][..],
    ] {
        let st = std::process::Command::new("git")
            .arg("-C")
            .arg(&tmp.0)
            .args(args)
            .output()
            .expect("git");
        assert!(st.status.success(), "git {args:?}");
    }
}

#[test]
fn git_diff_base_validation_and_empty_diff_filtering() {
    let tmp = demo_crate(
        "cv1-g1-3-base",
        "pub fn alpha() { let _ = 1; }
pub fn beta() { let _ = 2; }
",
    );
    for bad in ["--stat", " "] {
        let err = super::git_diff_lines(&tmp, bad).expect_err("invalid ref");
        assert!(err.contains("invalid --base ref"), "{bad}: {err}");
    }
    init_git(&tmp);
    let clean_diff = super::git_diff_lines(&tmp, "HEAD").expect("clean diff");
    assert!(clean_diff.is_empty());
    assert_eq!(
        command(&ComplexityArgs {
            path: tmp.0.clone(),
            base: Some("HEAD".to_string()),
            json: true,
        })
        .expect("clean base"),
        ExitCode::SUCCESS
    );
}

#[test]
fn graph_distinguishes_owners_non_self_paths_receivers_and_diamonds() {
    let entries = scan_source(
        "src/lib.rs",
        "struct A;
         struct B;
         impl A {
             fn run(&self) { Self::step(); }
             fn step(&self) { other::step(); }
             fn recv(&self, o: &A) { o.back(); }
             fn back(&self) { self.recv(self); }
         }
         impl B {
             fn only_b() { Self::only_a(); }
         }
         impl A {
             fn only_a() { Self::only_b(); }
         }
         fn d1() { d2(); d3(); }
         fn d2() { d3(); }
         fn d3() {}",
    )
    .expect("distinct owners");
    for entry in &entries {
        assert!(
            !kinds(entry).contains(&"mutual-recursion"),
            "false mutual-recursion on {}: {:?}",
            entry.name,
            entry.findings
        );
    }
    let a_step = entries
        .iter()
        .find(|e| e.name == "step" && e.line == 5)
        .expect("A::step");
    assert_eq!(a_step.unknown_reasons, vec!["cross-module-call"]);
}

fn complexity_cfg(mode: &str, max: &str) -> TopsConfig {
    let mut cfg: TopsConfig =
        serde_saphyr::from_str(include_str!("../../templates/rust-tops.example.yaml"))
            .expect("cfg");
    cfg.gates.complexity = Some(crate::config::ComplexityGate {
        mode: mode.into(),
        hot_path_max: max.into(),
        diff_max: max.into(),
        fail_on_underclaim: true,
    });
    cfg
}

#[test]
fn judge_gate_advisory_and_underclaim_modes() {
    let lib = "pub mod inner {
        pub fn hot(xs: &[u8]) { for _ in xs { for _ in xs {} } }
        }
        // tops:complexity time=O(1)
        pub fn li(xs: &[u8]) { for _ in xs { for _ in xs {} } }
        pub fn heur(xs: &[u8], set: &[u8]) { for x in xs { let _ = set.contains(x); } }
";
    let tmp = demo_crate("cv1-g2-2-adv", lib);
    let mut cfg = complexity_cfg("advisory", "O(n)");
    cfg.crate_.hot_paths = vec!["src/lib.rs::inner::hot".into(), "src/lib.rs::heur".into()];
    let adv = super::judge_gate(&tmp, &cfg, None);
    assert!(
        adv.failed
            && adv
                .problems
                .iter()
                .any(|p| p.contains("complexity-underclaim"))
    );
    assert!(!adv.problems.iter().any(|p| p.contains("exceeds")));
    assert_eq!(adv.json.get("annotations"), Some(&serde_json::json!(1)));
    assert_eq!(adv.json.get("underclaims"), Some(&serde_json::json!(1)));
    assert_eq!(adv.json.get("over_floor"), Some(&serde_json::json!(1)));
    if let Some(c) = cfg.gates.complexity.as_mut() {
        c.fail_on_underclaim = false;
    }
    assert!(!super::judge_gate(&tmp, &cfg, None).failed);
}

#[test]
fn judge_gate_enforce_hot_paths_and_live_exemption() {
    let lib = "pub mod inner {
        pub fn hot(xs: &[u8]) { for _ in xs { for _ in xs {} } }
        }
        pub fn heur(xs: &[u8], set: &[u8]) { for x in xs { let _ = set.contains(x); } }
";
    let tmp = demo_crate("cv1-g2-2-enf", lib);
    let mut cfg = complexity_cfg("enforce", "O(n)");
    cfg.crate_.hot_paths = vec!["src/lib.rs::inner::hot".into(), "src/lib.rs::heur".into()];
    let enf = super::judge_gate(&tmp, &cfg, None);
    assert!(enf.failed && enf.problems.len() == 1, "{:?}", enf.problems);
    let first = enf.problems.first().expect("p");
    assert!(
        first.contains("hot_path bound O(n^2) exceeds hot_path_max O(n)"),
        "{first}"
    );
    cfg.exemptions = Some(serde_json::json!([{
        "path": "src/lib.rs", "symbol": "hot", "layer": "complexity",
        "reason": "legacy", "owner": "dev", "expires": "2099-12-31"
    }]));
    let waived = super::judge_gate(&tmp, &cfg, None);
    assert!(!waived.failed, "{:?}", waived.problems);
    assert_eq!(waived.json.get("exempted"), Some(&serde_json::json!(1)));
    assert_eq!(waived.json.get("over_floor"), Some(&serde_json::json!(0)));
}

#[test]
fn judge_gate_diff_enforcement_and_error_paths() {
    let tmp = demo_crate(
        "cv1-g2-2-diff",
        "pub fn a(xs: &[u8]) { for _ in xs {} }
",
    );
    init_git(&tmp);
    fs::write(
        tmp.join("src/lib.rs"),
        "pub fn a(xs: &[u8]) { for _ in xs { for _ in xs {} } }
",
    )
    .expect("edit");
    let mut cfg = complexity_cfg("enforce", "O(n)");
    cfg.crate_.hot_paths = Vec::new();
    let over = super::judge_gate(&tmp, &cfg, Some("HEAD"));
    assert!(over
        .problems
        .iter()
        .any(|p| p.contains("diff bound O(n^2) exceeds diff_max O(n)")));
    assert!(super::judge_gate(&tmp, &cfg, Some("--bad")).failed);
    cfg.crate_.hot_paths = vec!["src/lib.rs::missing".into()];
    assert!(super::judge_gate(&tmp, &cfg, None).failed);
    fs::write(
        tmp.join("src/lib.rs"),
        "// tops:complexity bogus=O(1)
pub fn x() {}
",
    )
    .expect("b");
    assert!(super::judge_gate(&tmp, &cfg, None).failed);
}
