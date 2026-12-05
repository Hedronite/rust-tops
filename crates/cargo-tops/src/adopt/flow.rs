//! The gate, `baseline --init` and the gate again, one member at a time: the
//! members of a workspace report into one directory.
//!
//! A first gate may fail only on what the ledger records as debt. Any other
//! failure stops the run, and no ledger this run wrote is left.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result};
use serde_json::Value;

use super::workspace::Member;
use crate::{baseline, laws};

/// The layers whose failures `baseline --init` records.
const DEBT: [&str; 3] = ["static-lint", "coverage", "crap"];

/// Why the run stopped, and the exit code that says so.
#[derive(Debug)]
pub(super) struct Stop {
    pub(super) code: u8,
    pub(super) why: String,
}

impl Stop {
    fn at(code: u8, why: String) -> Option<Self> {
        Some(Self { code, why })
    }
}

/// Take every member to a green gate with a ledger, or say why not.
pub(super) fn prove(members: &[&Member]) -> Result<Option<Stop>> {
    let tops = std::env::current_exe().context("find this binary")?;
    let mut written = Vec::new();
    for member in members {
        if let Some(stop) = one(&tops, member, &mut written)? {
            for ledger in written {
                fs::remove_file(ledger).ok();
            }
            return Ok(Some(stop));
        }
    }
    Ok(None)
}

fn one(tops: &Path, member: &Member, written: &mut Vec<PathBuf>) -> Result<Option<Stop>> {
    let name = &member.name;
    let code = gate(tops, &member.dir)?;
    if code > 1 {
        let why = format!("{name}: the gate could not run (exit {code}); no baseline is written");
        return Ok(Stop::at(code, why));
    }
    let hard = hard_failures(&member.dir)?;
    if !hard.is_empty() {
        let why = format!("{name}: {} failed; no baseline is written", hard.join(", "));
        return Ok(Stop::at(1, why));
    }
    let cfg = crate::load_config(&member.dir)?;
    let ledger = baseline::path(&member.dir, &cfg);
    if ledger.exists() {
        println!("{name}: keeping the baseline that is there");
    } else if run(tops, &["baseline", "--init"], &member.dir)? == 0 {
        written.push(ledger);
    } else {
        let why = format!("{name}: `baseline --init` refused; no baseline is written");
        return Ok(Stop::at(1, why));
    }
    let code = gate(tops, &member.dir)?;
    if code == 0 {
        return Ok(None);
    }
    let failed = failed_layers(&member.dir)?;
    let why = format!(
        "{name}: the gate still fails with the baseline ({}); no baseline is left",
        failed.join(", ")
    );
    Ok(Stop::at(code, why))
}

fn gate(tops: &Path, dir: &Path) -> Result<u8> {
    run(tops, &["gate", "--max-tier", "1"], dir)
}

/// This binary again, on `dir`, printing as it goes.
fn run(tops: &Path, args: &[&str], dir: &Path) -> Result<u8> {
    println!(
        "\n=== cargo tops {} --path {}",
        args.join(" "),
        dir.display()
    );
    let status = Command::new(tops)
        .args(args)
        .arg("--path")
        .arg(dir)
        .status()
        .with_context(|| format!("run cargo tops {}", args.join(" ")))?;
    Ok(status
        .code()
        .and_then(|code| u8::try_from(code).ok())
        .unwrap_or(3))
}

/// The failed layers of the last gate that a ledger cannot record.
fn hard_failures(dir: &Path) -> Result<Vec<String>> {
    let mut failed = failed_layers(dir)?;
    failed.retain(|layer| !DEBT.contains(&layer.as_str()));
    Ok(failed)
}

fn failed_layers(dir: &Path) -> Result<Vec<String>> {
    laws::begin_gate();
    let report = laws::artifact_dir(dir).join("report.json");
    let raw = fs::read_to_string(dir.join(&report))
        .with_context(|| format!("read {}", report.display()))?;
    let doc: Value = serde_json::from_str(&raw).context("report.json is not JSON")?;
    Ok(failed_in(&doc))
}

fn failed_in(report: &Value) -> Vec<String> {
    report
        .get("layers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|row| {
            matches!(
                row.get("verdict").and_then(Value::as_str),
                Some("fail" | "not-run" | "tool-missing" | "tool-mismatch")
            )
        })
        .filter_map(|row| row.get("id")?.as_str().map(str::to_string))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::failed_in;
    use serde_json::json;

    #[test]
    fn a_layer_failed_when_it_did_not_pass_for_a_reason() {
        let row = |id: &str, verdict: &str| json!({"id": id, "verdict": verdict});
        let report = json!({"layers": [
            row("a", "pass"), row("b", "fail"), row("c", "not-run"), row("d", "tool-missing"),
            row("e", "tool-mismatch"), row("f", "exempt"), row("g", "vacuous"),
            row("h", "not-evaluated"),
        ]});
        assert_eq!(failed_in(&report), ["b", "c", "d", "e"]);
        assert_eq!(failed_in(&json!({})), Vec::<String>::new());
    }
}
