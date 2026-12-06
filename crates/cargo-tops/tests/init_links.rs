//! Every relative link `init` writes resolves in the tree it wrote: `doctor`'s
//! link check, run on real output, with and without the skills.
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

fn tops(dir: &Path, args: &[&str]) -> Vec<u8> {
    Command::new(env!("CARGO_BIN_EXE_cargo-tops"))
        .arg("tops")
        .args(args)
        .arg("--path")
        .arg(dir)
        .output()
        .expect("spawn cargo-tops")
        .stdout
}

/// `init` into a fresh directory, then the `link` lines `doctor` reports.
fn initialized(name: &str, extra: &[&str]) -> (PathBuf, Vec<String>, Vec<String>) {
    let dir = std::env::temp_dir().join(format!("cargo-tops-links-{name}-{}", std::process::id()));
    fs::remove_dir_all(&dir).ok();
    fs::create_dir_all(&dir).expect("mkdir");
    let mut args = vec!["init"];
    args.extend(extra);
    tops(&dir, &args);
    let doc: Value = serde_json::from_slice(&tops(&dir, &["doctor", "--json"])).expect("JSON");
    let links = |key: &str| {
        doc.get(key)
            .and_then(Value::as_array)
            .expect("an array")
            .iter()
            .filter(|row| row.get("check").and_then(Value::as_str) == Some("link"))
            .map(|row| {
                row.get("detail")
                    .and_then(Value::as_str)
                    .expect("detail")
                    .to_string()
            })
            .collect::<Vec<_>>()
    };
    let (dangling, resolved) = (links("findings"), links("ok"));
    (dir, dangling, resolved)
}

fn kit(path: &str) -> String {
    format!(
        "](https://github.com/Hedronite/rust-tops/blob/v{}/{path})",
        env!("CARGO_PKG_VERSION")
    )
}

fn read(dir: &Path, rel: &str) -> String {
    fs::read_to_string(dir.join(rel)).expect("written")
}

#[test]
fn plain_init_pins_every_kit_file_it_does_not_write() {
    let (dir, dangling, resolved) = initialized("plain", &[]);
    assert_eq!(dangling, [""; 0]);
    assert_eq!(
        resolved,
        [
            "AGENTS.md: 1 relative link(s) resolve",
            "RUST-TOPS.md: 0 relative link(s) resolve",
        ]
    );
    let agents = read(&dir, "AGENTS.md");
    for file in ["PROTOCOL.md", "POLICIES.md", "docs/REVIEW.md"] {
        assert!(agents.contains(&kit(file)), "{file}: {agents}");
    }
    fs::remove_dir_all(&dir).ok();
}

#[test]
fn init_with_skills_links_the_review_file_it_writes() {
    let (dir, dangling, _) = initialized("skills", &["--skills"]);
    assert_eq!(dangling, [""; 0]);
    let agents = read(&dir, "AGENTS.md");
    assert!(agents.contains("](docs/REVIEW.md)"), "{agents}");
    assert!(!agents.contains(&kit("docs/REVIEW.md")), "{agents}");
    assert!(agents.contains(&kit("PROTOCOL.md")), "{agents}");
    let review = read(&dir, "docs/REVIEW.md");
    assert!(review.contains(&kit("PROTOCOL.md")), "{review}");
    fs::remove_dir_all(&dir).ok();
}
