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

#[test]
fn order_lattice_parses_renders_and_ranks_all_tokens() {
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
fn cli_and_renderers_cover_crate_json_and_text() {
    let tmp = demo_crate(
        "cv1-g1-1",
        "// tops:complexity time=O(n)\npub fn z() {}\npub fn a() {}\n",
    );
    let cfg: TopsConfig =
        serde_saphyr::from_str(include_str!("../../templates/rust-tops.example.yaml"))
            .expect("cfg");
    let entries = scan_crate(&tmp, &cfg).expect("crate");
    assert_eq!(entries.len(), 2);
    assert_eq!(entries.first().expect("z").name, "z");
    assert_eq!(entries.get(1).expect("a").name, "a");

    let json = render_json(&entries).expect("json");
    let parsed: serde_json::Value = serde_json::from_str(&json).expect("parse");
    assert_eq!(parsed.get("annotations"), Some(&serde_json::json!(1)));
    assert_eq!(
        render_text(&entries),
        "complexity: 2 function(s), 1 annotation(s)\n"
    );

    let json_args = ComplexityArgs {
        path: tmp.0.clone(),
        json: true,
    };
    let text_args = ComplexityArgs {
        path: tmp.0.clone(),
        json: false,
    };
    assert_eq!(command(&json_args).expect("json cmd"), ExitCode::SUCCESS);
    assert_eq!(command(&text_args).expect("text cmd"), ExitCode::SUCCESS);
    let bad = demo_crate(
        "cv1-g1-1-bad",
        "// tops:complexity bogus=O(1)\npub fn x() {}\n",
    );
    let bad_args = ComplexityArgs {
        path: bad.0.clone(),
        json: false,
    };
    assert!(command(&bad_args).is_err());
}
