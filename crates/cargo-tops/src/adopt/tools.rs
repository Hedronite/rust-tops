//! The tool pins an adoption writes, and whether the host has those tools.
//!
//! The cargo plugins keep the kit's pins, the versions the configs `adopt`
//! writes are for. `rustc`, `clippy` and `rustfmt` are pinned to what the
//! toolchain that will apply prints. A gate holds each pin, so a tool an
//! enabled layer needs that is missing or at another version stops `adopt`
//! before anything is written.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use anyhow::{anyhow, Context, Result};

use crate::lock::{self, Line, Probe, Verdict};
use crate::{facts, init_meta, profiles};

/// The tools the toolchain brings.
const RUST: [&str; 3] = ["rustc", "clippy", "rustfmt"];

pub(super) struct Tools {
    /// The lock to write.
    pub(super) lock: String,
    /// A line for each needed tool or component the host lacks, or has at
    /// another version.
    pub(super) unready: Vec<String>,
    /// The toolchain the runs of `adopt` use: the exact one to be written, or
    /// the channel of the file that applies.
    pub(super) toolchain: Option<String>,
}

/// The lock to write for `instances`, and what the host lacks to run them.
/// `writing` is the channel of the toolchain file `adopt` is about to write,
/// when none applies yet.
pub(super) fn check(root: &Path, writing: Option<&str>, instances: &[&str]) -> Result<Tools> {
    // One that applies is the one `rustup` reads; one to be written has to be
    // said, and both are asked with installs off.
    let mut under;
    let mut plain;
    let probe: &mut Probe<'_> = match writing {
        Some(channel) => {
            under = lock::probe_under(root, channel);
            &mut under
        }
        None => {
            plain = lock::probe_in(root);
            &mut plain
        }
    };
    let channel = writing.map(str::to_string).or_else(|| applying(root));
    let lock = lock_text(channel.as_deref(), probe)?;
    let pins = pins_of(&lock)?;
    let toolchain = toolchain_of(root, writing, &pins);
    let needed = needed(instances)?;
    let lines = lock::verify(&pins, Some(&needed), probe);
    // Every other check goes through the toolchain, so each would fail too.
    let absent = lines
        .iter()
        .any(|line| line.key == "rustc" && matches!(line.verdict, Verdict::Missing { .. }));
    let mut unready: Vec<String> = lines
        .iter()
        .filter(|line| !absent || line.key == "rustc")
        .filter_map(complaint)
        .collect();
    unready.extend(components(&needed, toolchain.as_deref(), probe));
    Ok(Tools {
        lock,
        unready,
        toolchain,
    })
}

/// The toolchain to be written: exactly what `rustc` printed for the channel,
/// which the lock pins. Otherwise the channel of the file that applies.
fn toolchain_of(
    root: &Path,
    writing: Option<&str>,
    pins: &BTreeMap<String, String>,
) -> Option<String> {
    match writing {
        Some(_) => pins.get("rustc").cloned(),
        None => file_channel(root),
    }
}

/// A line when the toolchain lacks the `llvm-tools` component, which the
/// coverage layer's `cargo llvm-cov` would otherwise stop to ask for. Without
/// `rustup` the toolchain is not one it keeps, and nothing is said.
fn components(needed: &[&str], toolchain: Option<&str>, probe: &mut Probe<'_>) -> Option<String> {
    if !needed.contains(&"cargo-llvm-cov") {
        return None;
    }
    let installed = probe(&["rustup", "component", "list", "--installed"]).ok()?;
    if installed.lines().any(|line| line.starts_with("llvm-tools")) {
        return None;
    }
    let on = toolchain.map(|toolchain| format!(" --toolchain {toolchain}"));
    Some(format!(
        "llvm-tools: the coverage layer needs it; run `rustup component add llvm-tools-preview{}`",
        on.unwrap_or_default()
    ))
}

fn pins_of(text: &str) -> Result<BTreeMap<String, String>> {
    lock::read_lock(text)?.ok_or_else(|| anyhow!("the lock template has no [tools]"))
}

/// A line when the toolchain file that applies to `dir` names a toolchain the
/// host lacks, which no `cargo` run there could say without installing it.
pub(super) fn kept_toolchain(dir: &Path) -> Option<String> {
    let channel = file_channel(dir)?;
    let why = lock::probe_in(dir)(&["rustc", "--version"]).err()?;
    Some(format!(
        "rustc: the adoption needs {channel}, `rustc --version` {why}; {}",
        install("rustc", &channel)
    ))
}

/// The channel of the toolchain file that applies to `root`.
fn file_channel(root: &Path) -> Option<String> {
    let file = init_meta::toolchain_file(root, None)?;
    let raw = fs::read_to_string(file).ok()?;
    facts::toolchain_channel(&raw)
}

/// That channel, when it is a version.
fn applying(root: &Path) -> Option<String> {
    file_channel(root).filter(|channel| lock::is_dotted_digits(channel))
}

/// The lock template with the Rust tools' pins for `channel`.
fn lock_text(channel: Option<&str>, probe: &mut Probe<'_>) -> Result<String> {
    let template = profiles::LOCK_TEMPLATE;
    let mut asked = pins_of(template)?;
    asked.retain(|tool, _| RUST.contains(&tool.as_str()));
    let found = lock::found_versions(&asked, probe);
    lock::write_values(template, &rust_pins(channel, &found)).context("write the Rust pins")
}

/// What each Rust tool printed, or the channel itself when it printed no
/// version of it. With no channel, what it printed.
fn rust_pins(channel: Option<&str>, found: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    let of_channel = |version: &&str| channel.is_some_and(|c| lock::pin_matches(c, version));
    // What `rustc` printed for the channel is the toolchain's exact version.
    let exact = found.get("rustc").map(String::as_str).filter(of_channel);
    RUST.iter()
        .filter_map(|tool| {
            let printed = found.get(*tool).map(String::as_str);
            let pin = match channel {
                Some(channel) => printed.filter(of_channel).or(exact).or(Some(channel)),
                None => printed,
            };
            Some(((*tool).to_string(), pin?.to_string()))
        })
        .collect()
}

/// The tools the enabled layers at tier 0 and 1 of any instance need.
fn needed(instances: &[&str]) -> Result<Vec<&'static str>> {
    let configs = instances
        .iter()
        .map(|yaml| crate::parse_config(Path::new("rust-tops.yaml"), yaml))
        .collect::<Result<Vec<_>>>()?;
    Ok(lock::tools_for(
        configs.iter().flat_map(|cfg| lock::layers_in_range(cfg, 1)),
    ))
}

/// A line for a needed tool the host lacks or has at another version.
fn complaint(line: &Line) -> Option<String> {
    let said = match &line.verdict {
        Verdict::Mismatch { found } => format!("found {found}"),
        Verdict::Missing { asked, why } => format!("`{asked}` {why}"),
        Verdict::Ok { .. } | Verdict::Skipped { .. } | Verdict::Unknown => return None,
    };
    Some(format!(
        "{}: the adoption needs {}, {said}; {}",
        line.key,
        line.pin,
        install(&line.key, &line.pin)
    ))
}

/// The command that installs `tool` at `version`: the toolchain with the
/// components the layers run, a component of it, or `cargo install` for a plugin.
fn install(tool: &str, version: &str) -> String {
    match tool {
        "rustc" => format!(
            "run `rustup toolchain install {version} --component clippy,rustfmt,llvm-tools-preview`"
        ),
        "clippy" | "rustfmt" => format!("run `rustup component add {tool} --toolchain {version}`"),
        _ => format!("run `cargo install --locked {tool}@{version}`"),
    }
}
