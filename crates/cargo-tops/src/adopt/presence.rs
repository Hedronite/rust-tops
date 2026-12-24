//! What `adopt` does about `property` and `acceptance` where a gate would find
//! no test (PROTOCOL.md §9.5, §19).
//!
//! The gate counts a test anywhere in the workspace whose nextest name has a
//! segment that starts with the layer's filter, so `adopt` lists the names the
//! same way and asks the same rule. Where a test would pass the layer, nothing
//! is written. Otherwise the member gets the `test_filter` its own structure
//! suggests, when that matches a listed test, or else a dated exemption.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{anyhow, bail, Context, Result};
use serde_json::{json, Value};

use super::evidence;
use super::workspace::Member;
use crate::evidence::matches;
use crate::exemptions::PRESENCE_LAYERS;
use crate::profile_data::class_profile;

/// What a member needs so that a layer with no matching test does not fail.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Fix {
    /// A `test_filter` from the member's structure, and how many listed tests
    /// it counts.
    Filter {
        layer: &'static str,
        prefix: String,
        counted: usize,
    },
    /// A dated exemption, with what was found.
    Record { layer: &'static str, reason: String },
}

/// Who owns the exemptions `adopt` writes, and when they expire.
pub(super) struct Terms<'a> {
    pub(super) owner: Option<&'a str>,
    pub(super) expires: String,
}

/// A `Cargo.lock` that listing the tests made, removed again unless the run
/// goes on to write.
pub(super) struct NewLock(Option<PathBuf>);

impl NewLock {
    pub(super) fn watch(root: &Path) -> Self {
        let lock = root.join("Cargo.lock");
        // A link with no target was there too.
        Self(fs::symlink_metadata(&lock).is_err().then_some(lock))
    }

    /// Keep it; the name of the file, when the listing made one.
    pub(super) fn keep(mut self) -> Option<&'static str> {
        self.0
            .take()
            .filter(|lock| lock.exists())
            .map(|_| "Cargo.lock")
    }
}

impl Drop for NewLock {
    fn drop(&mut self) {
        if let Some(lock) = &self.0 {
            fs::remove_file(lock).ok();
        }
    }
}

/// The name of every test the gate's run of the workspace at `root` would
/// count. This builds the tests.
pub(super) fn listed(root: &Path, toolchain: Option<&str>) -> Result<Vec<String>> {
    crate::lock::guard_rustup(root, toolchain).map_err(|why| anyhow!(why))?;
    let mut command = Command::new("cargo");
    // `cargo` handed down the toolchain it was started with, which beats a
    // toolchain file: the tests are built with the one adopt checked.
    if let Some(toolchain) = toolchain {
        command.env("RUSTUP_TOOLCHAIN", toolchain);
    }
    // One that is not there is said, never installed in the middle of a build.
    command.env("RUSTUP_AUTO_INSTALL", "0");
    command.args(["nextest", "list", "--workspace", "--all-features"]);
    if has_ci_profile(root) {
        command.args(["--profile", "ci"]);
    }
    let out = command
        .args(["--message-format", "json"])
        .current_dir(root)
        .stderr(Stdio::inherit())
        .output()
        .context("run `cargo nextest list`")?;
    if !out.status.success() {
        bail!(
            "`cargo nextest list` failed, so which layers have a test is not known; \
             nothing was written"
        );
    }
    names(&String::from_utf8_lossy(&out.stdout))
}

fn has_ci_profile(root: &Path) -> bool {
    fs::read_to_string(root.join(".config/nextest.toml"))
        .ok()
        .and_then(|raw| raw.parse::<toml::Table>().ok())
        .is_some_and(|config| {
            config
                .get("profile")
                .and_then(|profiles| profiles.get("ci"))
                .is_some()
        })
}

/// The tests of a `nextest list` report that a run would run: not ignored, and
/// not filtered out.
fn names(report: &str) -> Result<Vec<String>> {
    let doc: Value =
        serde_json::from_str(report).context("`cargo nextest list` printed no JSON")?;
    let suites = doc
        .get("rust-suites")
        .and_then(Value::as_object)
        .ok_or_else(|| anyhow!("`cargo nextest list` printed no `rust-suites`"))?;
    Ok(suites
        .values()
        .filter_map(|suite| suite.get("testcases")?.as_object())
        .flatten()
        .filter(|(_, case)| runs(case))
        .map(|(name, _)| name.clone())
        .collect())
}

fn runs(case: &Value) -> bool {
    case.get("ignored") != Some(&json!(true))
        && case.pointer("/filter-match/status") != Some(&json!("mismatch"))
}

fn counted(listed: &[String], filter: &str) -> usize {
    listed.iter().filter(|name| matches(name, filter)).count()
}

/// What `member`, of `class`, needs: nothing for a layer a listed test passes.
/// Only `property` and `acceptance` have a structure `adopt` can propose a
/// filter from; a `snapshot` or `compile-fail` absence is left to the adopter.
pub(super) fn fixes(member: &Member, class: &str, listed: &[String]) -> Vec<Fix> {
    PRESENCE_LAYERS
        .into_iter()
        .filter(|layer| matches!(*layer, "property" | "acceptance"))
        .filter(|layer| counted(listed, layer) == 0)
        .map(|layer| fix(member, class, layer, listed))
        .collect()
}

fn fix(member: &Member, class: &str, layer: &'static str, listed: &[String]) -> Fix {
    let found = evidence::structure(member, layer);
    if let Some(prefix) = found.prefix.as_ref() {
        let counted = counted(listed, prefix);
        if counted > 0 {
            return Fix::Filter {
                layer,
                prefix: prefix.clone(),
                counted,
            };
        }
    }
    Fix::Record {
        layer,
        reason: reason(class, layer, listed.len(), &found),
    }
}

/// Whether the class profile requires `layer`.
fn required(class: &str, layer: &str) -> bool {
    class_profile(class)
        .and_then(|profile| {
            profile
                .get(layer)
                .and_then(Value::as_str)
                .map(|want| want.starts_with("required"))
        })
        .unwrap_or(false)
}

/// The record's reason: the class, whether it requires the layer, and what
/// detection found.
fn reason(class: &str, layer: &str, listed: usize, found: &evidence::Structure) -> String {
    let requires = if required(class, layer) {
        "requires"
    } else {
        "does not require"
    };
    let mut reason = format!(
        "class {class} {requires} the {layer} layer; of the {listed} test(s) adopt listed in the \
         workspace, none has a name segment starting with `{layer}`"
    );
    if found.tests > 0 {
        write!(
            reason,
            "; {} of this crate's tests look like {layer} tests, with no prefix only they share",
            found.tests
        )
        .ok();
    }
    reason
}

/// One line for each thing `adopt` is about to write for a gap.
pub(super) fn line(member: &str, fix: &Fix, terms: &Terms<'_>) -> String {
    match fix {
        Fix::Filter {
            layer,
            prefix,
            counted,
        } => format!(
            "{member}: no test matches `{layer}`; will write gates.{}.test_filter: {prefix} \
             ({counted} test(s) match)",
            crate::config::gate_key(layer)
        ),
        Fix::Record { layer, reason } => format!(
            "{member}: no test would pass `{layer}`; will write an exemption (owner {}, expires {}): \
             {reason}",
            terms.owner.unwrap_or("<--owner>"),
            terms.expires
        ),
    }
}

/// `yaml`, an instance as `init` renders it, with each fix written in.
pub(super) fn render(yaml: &str, fixes: &[Fix], terms: &Terms<'_>) -> Result<String> {
    let mut text = yaml.to_string();
    let mut records = String::new();
    for fix in fixes {
        match fix {
            Fix::Filter { layer, prefix, .. } => text = with_filter(&text, layer, prefix)?,
            Fix::Record { layer, reason } => {
                let owner = terms
                    .owner
                    .ok_or_else(|| anyhow!("an exemption needs --owner"))?;
                writeln!(
                    records,
                    "  - path: \"**\"\n    layer: {}\n    reason: {}\n    owner: {}\n    expires: {}",
                    json!(layer),
                    json!(reason),
                    json!(owner),
                    json!(terms.expires)
                )?;
            }
        }
    }
    if records.is_empty() {
        return Ok(text);
    }
    replace_once(
        &text,
        "\nexemptions: []\n",
        &format!("\nexemptions:\n{records}"),
    )
}

/// `gates.<layer>.test_filter`, under the layer's key or a new one.
fn with_filter(yaml: &str, layer: &str, prefix: &str) -> Result<String> {
    let filter = format!("    test_filter: {}\n", json!(prefix));
    let key = format!("\n  {}:\n", crate::config::gate_key(layer));
    if yaml.contains(&key) {
        replace_once(yaml, &key, &format!("{key}{filter}"))
    } else {
        replace_once(
            yaml,
            "\ngates:\n",
            &format!("\ngates:\n  {layer}:\n{filter}"),
        )
    }
}

fn replace_once(text: &str, from: &str, to: &str) -> Result<String> {
    if text.matches(from).count() != 1 {
        bail!("the instance template has no single `{}`", from.trim());
    }
    Ok(text.replacen(from, to, 1))
}

#[cfg(test)]
mod tests {
    use super::{names, render, required, with_filter, Fix, NewLock, Terms};

    #[test]
    fn only_the_tests_a_run_would_run_are_listed() {
        let report = r#"{"rust-suites": {"a": {"testcases": {
            "one": {"ignored": false, "filter-match": {"status": "matches"}},
            "two": {"ignored": true, "filter-match": {"status": "matches"}},
            "three": {"ignored": false, "filter-match": {"status": "mismatch"}}}},
            "b": {"testcases": {"m::four": {"ignored": false}}}, "c": {}}}"#;
        assert_eq!(names(report).expect("names"), ["one", "m::four"]);
        assert!(names("{}").is_err());
        assert!(names("no").is_err());
    }

    #[test]
    fn only_a_cargo_lock_that_was_not_there_is_removed_and_only_if_not_kept() {
        let root = crate::scratch::Scratch::temp("cargo-tops-newlock").expect("scratch");
        std::fs::remove_dir_all(&root).ok();
        std::fs::create_dir_all(&root).expect("mkdir");
        let lock = root.join("Cargo.lock");
        let write = || std::fs::write(&lock, "x").expect("write");
        // Made during the watch, and not kept.
        let watch = NewLock::watch(&root);
        write();
        drop(watch);
        assert!(!lock.exists());
        // Made and kept.
        let watch = NewLock::watch(&root);
        write();
        assert_eq!(watch.keep(), Some("Cargo.lock"));
        assert!(lock.exists());
        // One that was there is never touched, a dangling link included.
        let watch = NewLock::watch(&root);
        assert_eq!(watch.keep(), None);
        drop(NewLock::watch(&root));
        assert!(lock.exists());
        std::fs::remove_file(&lock).expect("remove");
        std::os::unix::fs::symlink("nowhere", &lock).expect("link");
        drop(NewLock::watch(&root));
        assert!(std::fs::symlink_metadata(&lock).is_ok());
        // A watch under which none was made has none to name.
        std::fs::remove_file(&lock).expect("remove");
        assert_eq!(NewLock::watch(&root).keep(), None);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_class_requires_a_layer_when_its_profile_says_required() {
        assert!(required("library-core", "property"));
        assert!(!required("library-core", "acceptance"));
        assert!(required("binary-cli", "acceptance"));
        assert!(!required("binary-cli", "property"));
        assert!(!required("no-such-class", "property"));
    }

    const YAML: &str =
        "enforce: \"ratchet\"\nexemptions: []\ngates:\n  property:\n    cases_ci: 256\n";

    #[test]
    fn a_filter_goes_under_its_layers_gate_and_a_record_into_the_list() {
        let terms = Terms {
            owner: Some("o: \"quoted\""),
            expires: "2027-01-01".to_string(),
        };
        let fixes = [
            Fix::Filter {
                layer: "property",
                prefix: "rp_".to_string(),
                counted: 2,
            },
            Fix::Record {
                layer: "acceptance",
                reason: "none: found".to_string(),
            },
        ];
        let out = render(YAML, &fixes, &terms).expect("rendered");
        let doc = crate::facts::parse_yaml(&out).expect("yaml");
        let at = |pointer: &str| doc.pointer(pointer).cloned().unwrap_or_default();
        assert_eq!(at("/gates/property/test_filter"), "rp_");
        assert_eq!(at("/gates/property/cases_ci"), 256);
        assert_eq!(
            at("/exemptions"),
            serde_json::json!([{"path": "**", "layer": "acceptance", "reason": "none: found",
                "owner": "o: \"quoted\"", "expires": "2027-01-01"}])
        );
        let added = with_filter(YAML, "acceptance", "acc_").expect("added");
        let doc = crate::facts::parse_yaml(&added).expect("yaml");
        assert_eq!(
            doc.pointer("/gates/acceptance/test_filter")
                .and_then(serde_json::Value::as_str),
            Some("acc_")
        );
        assert!(with_filter("a: 1\n", "property", "p").is_err());
        let nobody = Terms {
            owner: None,
            expires: String::new(),
        };
        assert!(render(YAML, &fixes, &nobody).is_err());
        assert_eq!(render(YAML, &[], &nobody).expect("same"), YAML);
    }
}
