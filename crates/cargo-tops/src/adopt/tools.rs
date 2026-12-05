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
use crate::{doctor, facts, init_meta, profiles};

/// The tools the toolchain brings.
const RUST: [&str; 3] = ["rustc", "clippy", "rustfmt"];

pub(super) struct Tools {
    /// The lock to write.
    pub(super) lock: String,
    /// A line for each needed tool the host lacks or has at another version.
    pub(super) unready: Vec<String>,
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
    let unready = lock::verify(&pins, Some(&needed(instances)?), probe)
        .iter()
        .filter_map(complaint)
        .collect();
    Ok(Tools { lock, unready })
}

fn pins_of(text: &str) -> Result<BTreeMap<String, String>> {
    lock::read_lock(text)?.ok_or_else(|| anyhow!("the lock template has no [tools]"))
}

/// The channel of the toolchain file that applies to `root`, when it is a
/// version.
fn applying(root: &Path) -> Option<String> {
    let file = init_meta::toolchain_file(root, None)?;
    let raw = fs::read_to_string(file).ok()?;
    facts::toolchain_channel(&raw).filter(|channel| lock::is_dotted_digits(channel))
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
    RUST.iter()
        .filter_map(|tool| {
            let printed = found.get(*tool).map(String::as_str);
            let pin = match channel {
                Some(channel) => printed
                    .filter(|version| lock::pin_matches(channel, version))
                    .or(Some(channel)),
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

/// The command that installs `tool` at `version`: the toolchain for what it
/// brings, `cargo install` for a plugin.
fn install(tool: &str, version: &str) -> String {
    if RUST.contains(&tool) {
        return doctor::install(tool, version);
    }
    format!("run `cargo install --locked {tool}@{version}`")
}
