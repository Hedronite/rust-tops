//! The workspace `adopt` runs in, and the class it guesses for each member.
//!
//! The members are what `cargo metadata --no-deps` names. A virtual root is no
//! member, so it gets no instance (`docs/ADOPT-gates.md`).
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use serde_json::Value;

use crate::init_meta;
use crate::suppressions::strip_comments_and_strings;

/// One workspace member.
#[derive(Debug)]
pub(super) struct Member {
    pub(super) name: String,
    pub(super) dir: PathBuf,
    /// `dir` from the root, `/`-separated; empty for a root package.
    pub(super) rel: String,
    targets: Vec<Product>,
}

/// A library or binary target of a member.
#[derive(Debug)]
struct Product {
    bin: bool,
    crate_types: Vec<String>,
    src: PathBuf,
}

impl Member {
    /// Whether the member builds a binary.
    pub(super) fn has_bin(&self) -> bool {
        self.targets.iter().any(|target| target.bin)
    }

    /// `file` of this member, as a path from the workspace root.
    pub(super) fn shown(&self, file: &str) -> String {
        if self.rel.is_empty() {
            return file.to_string();
        }
        format!("{}/{file}", self.rel)
    }
}

#[derive(Debug)]
pub(super) struct Workspace {
    pub(super) root: PathBuf,
    /// In name order.
    pub(super) members: Vec<Member>,
    /// The highest `rust-version` a member declares.
    pub(super) msrv: Option<String>,
}

/// The workspace whose root is `dir`.
pub(super) fn discover(dir: &Path) -> Result<Workspace> {
    let manifest = dir.join("Cargo.toml");
    if !manifest.is_file() {
        bail!(
            "{} has no Cargo.toml; run `cargo tops adopt` at a workspace root",
            dir.display()
        );
    }
    let here = dir
        .canonicalize()
        .with_context(|| format!("resolve {}", dir.display()))?;
    let doc = init_meta::metadata(&here.join("Cargo.toml"))?;
    from_metadata(&doc, &here)
}

fn from_metadata(doc: &Value, here: &Path) -> Result<Workspace> {
    let root = doc
        .get("workspace_root")
        .and_then(Value::as_str)
        .map(PathBuf::from)
        .ok_or_else(|| anyhow!("cargo metadata names no workspace root"))?;
    if root.canonicalize().ok().as_deref() != Some(here) {
        bail!(
            "{} is inside the workspace at {}; run `cargo tops adopt` there",
            here.display(),
            root.display()
        );
    }
    let packages = doc
        .get("packages")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow!("cargo metadata names no package"))?;
    let mut members = packages
        .iter()
        .map(|package| member(package, &root))
        .collect::<Result<Vec<_>>>()?;
    members.sort_by(|a, b| a.name.cmp(&b.name));
    let msrv = packages
        .iter()
        .filter_map(|package| package.get("rust_version").and_then(Value::as_str))
        .max_by_key(|version| init_meta::version_key(version))
        .map(str::to_string);
    Ok(Workspace {
        root,
        members,
        msrv,
    })
}

fn member(package: &Value, root: &Path) -> Result<Member> {
    let text =
        |value: &Value, key: &str| value.get(key).and_then(Value::as_str).map(str::to_string);
    let name = text(package, "name").ok_or_else(|| anyhow!("a package with no name"))?;
    let manifest = text(package, "manifest_path")
        .map(PathBuf::from)
        .ok_or_else(|| anyhow!("{name} has no manifest path"))?;
    let dir = manifest.parent().unwrap_or(root).to_path_buf();
    let rel = dir
        .strip_prefix(root)
        .map_err(|_| anyhow!("{name} is outside the workspace root"))?
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/");
    let targets = package
        .get("targets")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(product)
        .collect();
    Ok(Member {
        name,
        dir,
        rel,
        targets,
    })
}

/// A target that ships: not a test, bench, example or build script.
fn product(target: &Value) -> Option<Product> {
    let words = |key: &str| -> Vec<String> {
        target
            .get(key)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect()
    };
    let kinds = words("kind");
    let ships = !kinds
        .iter()
        .any(|kind| matches!(kind.as_str(), "test" | "bench" | "example" | "custom-build"));
    let src = target.get("src_path").and_then(Value::as_str)?;
    ships.then(|| Product {
        bin: kinds.iter().any(|kind| kind == "bin"),
        crate_types: words("crate_types"),
        src: PathBuf::from(src),
    })
}

/// The class chosen for a member, and why.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Guess {
    pub(super) class: String,
    pub(super) reason: String,
}

impl Guess {
    fn of(class: &str, reason: impl Into<String>) -> Self {
        Self {
            class: class.to_string(),
            reason: reason.into(),
        }
    }
}

/// The first rule that holds, in order: `no_std`, a C library, `unsafe` that
/// is not forbidden, only binaries, and otherwise a core library.
/// `parser-codec` and `library-util` are never guessed.
pub(super) fn guess(member: &Member) -> Guess {
    if let Some(file) = no_std_root(member) {
        return Guess::of("no-std-embedded", format!("{file} is no_std"));
    }
    if let Some(kind) = c_library(member) {
        return Guess::of("ffi-bridge", format!("it builds a {kind}"));
    }
    if let Some(file) = open_unsafe(member) {
        return Guess::of(
            "unsafe-kernel",
            format!("{file} has an unsafe block and unsafe_code is not forbidden"),
        );
    }
    if only_binaries(member) {
        return Guess::of("binary-cli", "its only targets are binaries");
    }
    Guess::of("library-core", "it is a library and no other rule holds")
}

fn only_binaries(member: &Member) -> bool {
    !member.targets.is_empty() && member.targets.iter().all(|target| target.bin)
}

/// The library root, when it says `no_std`, outright or behind `cfg_attr`.
fn no_std_root(member: &Member) -> Option<String> {
    member
        .targets
        .iter()
        .filter(|target| !target.bin)
        .find(|target| fs::read_to_string(&target.src).is_ok_and(|text| says_no_std(&text)))
        .map(|target| shown(member, &target.src))
}

fn says_no_std(source: &str) -> bool {
    let code: String = strip_comments_and_strings(source)
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    code.contains("#![no_std]")
        || code.split("#![cfg_attr(").skip(1).any(|rest| {
            rest.split(")]")
                .next()
                .is_some_and(|inside| inside.ends_with(",no_std"))
        })
}

fn c_library(member: &Member) -> Option<&str> {
    member
        .targets
        .iter()
        .flat_map(|target| &target.crate_types)
        .find(|kind| matches!(kind.as_str(), "cdylib" | "staticlib"))
        .map(String::as_str)
}

/// The first source file with an `unsafe` block, when the member's lints do
/// not forbid unsafe code.
fn open_unsafe(member: &Member) -> Option<String> {
    let level = init_meta::lint_level(&member.dir.join("Cargo.toml"));
    if level.as_deref() == Some("forbid") {
        return None;
    }
    rust_files(&member.dir.join("src"))
        .into_iter()
        .find(|file| fs::read_to_string(file).is_ok_and(|text| has_unsafe_block(&text)))
        .map(|file| shown(member, &file))
}

/// Whether `unsafe` is followed by a `{` outside comments and strings.
fn has_unsafe_block(source: &str) -> bool {
    let code = strip_comments_and_strings(source);
    let word = |c: char| c.is_alphanumeric() || c == '_';
    code.match_indices("unsafe").any(|(at, found)| {
        let before = code.get(..at).and_then(|head| head.chars().next_back());
        let after = code.get(at + found.len()..).unwrap_or_default();
        !before.is_some_and(word) && after.trim_start().starts_with('{')
    })
}

/// Every `.rs` file under `dir`, in path order.
pub(super) fn rust_files(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut open = vec![dir.to_path_buf()];
    while let Some(next) = open.pop() {
        for entry in fs::read_dir(&next).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                open.push(path);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

/// `file` as a path from the workspace root.
fn shown(member: &Member, file: &Path) -> String {
    let rel = file.strip_prefix(&member.dir).unwrap_or(file);
    member.shown(&rel.display().to_string())
}

#[cfg(test)]
mod tests {
    use super::{has_unsafe_block, says_no_std};

    #[test]
    fn no_std_is_read_outright_or_behind_cfg_attr_and_not_from_text() {
        for yes in [
            "#![no_std]\n",
            "#! [ no_std ]",
            "#![cfg_attr(not(feature = \"std\"), no_std)]",
        ] {
            assert!(says_no_std(yes), "{yes}");
        }
        for no in [
            "// #![no_std]\n",
            "const A: &str = \"#![no_std]\";",
            "#![cfg_attr(docsrs, feature(doc_cfg))]\nfn no_std() {}",
            "#![cfg_attr(no_std, allow(dead_code))]",
        ] {
            assert!(!says_no_std(no), "{no}");
        }
    }

    #[test]
    fn an_unsafe_block_is_a_block_and_not_a_name_or_a_comment() {
        assert!(has_unsafe_block("fn f() { unsafe { g() } }"));
        assert!(has_unsafe_block("let x = unsafe\n{ g() };"));
        for no in [
            "// unsafe { }",
            "const S: &str = \"unsafe {\";",
            "#![forbid(unsafe_code)] fn f() {}",
            "struct not_unsafe {}",
            "unsafe impl Send for X {}",
            "unsafe fn f();",
        ] {
            assert!(!has_unsafe_block(no), "{no}");
        }
    }
}
