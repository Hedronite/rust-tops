//! Native `syn` static asymptotic complexity analyzer (`complexity-v1`).
//!
//! Walks production Rust sources through [`crate::hot_paths::walk_production`],
//! separates high-confidence `structural` findings from `untyped-heuristic`
//! warnings and explicit `unknown` markers, detects direct and same-module
//! mutual recursion, and verifies `// tops:complexity` annotations.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

pub(crate) mod annotation;
mod scan;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use annotation::Order;
use scan::RawFn;

use crate::config::TopsConfig;
use crate::hot_paths;

/// Confidence tier of a complexity finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Confidence {
    /// High-confidence AST structure (`nested-loop`, `sort-in-loop`,
    /// `shift-in-loop`, `alloc-in-loop`, recursion, under-claim).
    Structural,
    /// Advisory heuristic lacking type info (e.g., `.contains()` in loop).
    UntypedHeuristic,
}

impl Confidence {
    /// Canonical string label for JSON and human output.
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Structural => "structural",
            Self::UntypedHeuristic => "untyped-heuristic",
        }
    }
}

/// One actionable finding attached to a production function.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Finding {
    pub(crate) kind: String,
    pub(crate) confidence: Confidence,
    pub(crate) line: usize,
    pub(crate) order: Order,
    pub(crate) message: String,
    pub(crate) hint: String,
}

/// Static complexity summary for one production Rust function.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FunctionReport {
    pub(crate) file: String,
    pub(crate) module: Vec<String>,
    pub(crate) name: String,
    pub(crate) start_line: usize,
    pub(crate) time: Order,
    pub(crate) space: Order,
    pub(crate) findings: Vec<Finding>,
    pub(crate) unknown_reasons: Vec<String>,
}

/// Aggregated complexity report for a crate or fixture set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CrateReport {
    pub(crate) functions: Vec<FunctionReport>,
}

/// Analyze every production `.rs` file of `dir` using `Scope::production`.
///
/// # Errors
/// Returns `path:line: ...` on unreadable, non-UTF-8, unparseable source, or
/// malformed `// tops:complexity` annotations.
pub(crate) fn analyze_crate(dir: &Path, cfg: &TopsConfig) -> Result<CrateReport, String> {
    let files = hot_paths::walk_production(dir, cfg)?;
    let mut loaded = Vec::with_capacity(files.len());
    for file in files {
        let text = fs::read_to_string(&file.abs)
            .map_err(|err| format!("{}:1: cannot read source: {err}", file.display))?;
        loaded.push((file.display, file.module, text));
    }
    analyze_sources(&loaded)
}

/// Analyze in-memory `(display_path, module_path, source)` tuples.
///
/// # Errors
/// Returns `file:line: ...` on parse errors or malformed annotations.
pub(crate) fn analyze_sources(
    sources: &[(String, Vec<String>, String)],
) -> Result<CrateReport, String> {
    let mut raws = Vec::new();
    for (file, module, text) in sources {
        raws.extend(scan::scan_file(file, module, text)?);
    }
    let mutual = mutual_recursion_set(&raws);
    let mut functions: Vec<FunctionReport> =
        raws.into_iter().map(|raw| finalize(raw, &mutual)).collect();
    functions.sort_by(|a, b| {
        a.file
            .cmp(&b.file)
            .then_with(|| a.start_line.cmp(&b.start_line))
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(CrateReport { functions })
}

fn build_call_edges(raws: &[RawFn]) -> BTreeMap<(Vec<String>, String), BTreeSet<String>> {
    let mut by_mod: BTreeMap<Vec<String>, BTreeSet<String>> = BTreeMap::new();
    for raw in raws {
        by_mod
            .entry(raw.module.clone())
            .or_default()
            .insert(raw.name.clone());
    }
    raws.iter()
        .map(|raw| {
            let targets = by_mod
                .get(&raw.module)
                .map(|names| {
                    raw.calls
                        .iter()
                        .filter(|c| names.contains(*c))
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            ((raw.module.clone(), raw.name.clone()), targets)
        })
        .collect()
}

fn mutual_recursion_set(raws: &[RawFn]) -> BTreeSet<(Vec<String>, String)> {
    let edges = build_call_edges(raws);
    edges
        .iter()
        .filter(|((module, name), targets)| {
            targets
                .iter()
                .any(|next| next != name && reaches(&edges, module, next, name))
        })
        .map(|(key, _)| key.clone())
        .collect()
}

fn reaches(
    edges: &BTreeMap<(Vec<String>, String), BTreeSet<String>>,
    module: &[String],
    start: &str,
    goal: &str,
) -> bool {
    let mut stack = vec![start.to_string()];
    let mut seen = BTreeSet::new();
    while let Some(curr) = stack.pop() {
        if curr == goal {
            return true;
        }
        if !seen.insert(curr.clone()) {
            continue;
        }
        if let Some(nexts) = edges.get(&(module.to_vec(), curr)) {
            stack.extend(nexts.iter().cloned());
        }
    }
    false
}

fn finalize(mut raw: RawFn, mutual: &BTreeSet<(Vec<String>, String)>) -> FunctionReport {
    apply_recursion(&mut raw, mutual);
    check_annotation(&mut raw);
    raw.findings.sort_by(|a, b| {
        a.line
            .cmp(&b.line)
            .then_with(|| a.kind.cmp(&b.kind))
            .then_with(|| a.confidence.cmp(&b.confidence))
    });
    FunctionReport {
        file: raw.file,
        module: raw.module,
        name: raw.name,
        start_line: raw.start_line,
        time: raw.time,
        space: raw.space,
        findings: raw.findings,
        unknown_reasons: raw.unknown_reasons.into_iter().collect(),
    }
}

fn apply_recursion(raw: &mut RawFn, mutual: &BTreeSet<(Vec<String>, String)>) {
    if raw.self_calls >= 2 {
        raw.time = raw.time.max_known(Order::Exponential);
        raw.findings.push(Finding {
            kind: "exponential-recursion".to_string(),
            confidence: Confidence::Structural,
            line: raw.start_line,
            order: Order::Exponential,
            message: format!("{} self-calls in `{}`", raw.self_calls, raw.name),
            hint: "convert recursion to iteration or memoize".to_string(),
        });
    } else if raw.self_calls == 1 {
        raw.time = raw.time.max_known(Order::Linear);
        raw.findings.push(Finding {
            kind: "recursion".to_string(),
            confidence: Confidence::Structural,
            line: raw.start_line,
            order: Order::Linear,
            message: format!("direct recursion in `{}`", raw.name),
            hint: "convert recursion to iteration or confirm bounded depth".to_string(),
        });
    }
    if mutual.contains(&(raw.module.clone(), raw.name.clone())) {
        raw.time = raw.time.max_known(Order::Linear);
        raw.findings.push(Finding {
            kind: "mutual-recursion".to_string(),
            confidence: Confidence::Structural,
            line: raw.start_line,
            order: Order::Linear,
            message: format!("same-module mutual recursion involving `{}`", raw.name),
            hint: "convert mutual recursion to an explicit stack or state loop".to_string(),
        });
    }
}

fn check_annotation(raw: &mut RawFn) {
    let Some(ann) = raw.annotation else {
        return;
    };
    if let Some(claimed) = ann.time {
        if raw.time.exceeds_claim(claimed) {
            raw.findings.push(Finding {
                kind: "complexity-underclaim".to_string(),
                confidence: Confidence::Structural,
                line: ann.line,
                order: raw.time,
                message: format!(
                    "claimed time={} but detected structural {}",
                    claimed.as_str(),
                    raw.time.as_str()
                ),
                hint: "update annotation to match detected bound or reduce complexity; use rust-tops.yaml exemptions for accepted debt".to_string(),
            });
        }
    }
    if let Some(claimed) = ann.space {
        if raw.space.exceeds_claim(claimed) {
            raw.findings.push(Finding {
                kind: "complexity-underclaim".to_string(),
                confidence: Confidence::Structural,
                line: ann.line,
                order: raw.space,
                message: format!(
                    "claimed space={} but detected structural {}",
                    claimed.as_str(),
                    raw.space.as_str()
                ),
                hint: "update annotation to match detected space bound or reuse allocations"
                    .to_string(),
            });
        }
    }
}
