//! Native `syn` static asymptotic complexity analyzer (`complexity-v1`).
//!
//! Combines the [`annotation::Order`] lattice and strict `// tops:complexity`
//! parser with loop/sort/shift/allocation/heuristic/unknown scanning, direct
//! and same-module mutual recursion detection, anti-rubber-stamp under-claim
//! checking, and optional `--base` diff scoping over `Scope::production`.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

pub(crate) mod annotation;
mod scan;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::process::{Command, ExitCode};

use anyhow::{anyhow, Result};
use serde::Serialize;
use syn::visit::{self, Visit};
use syn::{Attribute, Block, ImplItemFn, ItemFn, ItemImpl, ItemMod, Signature, TraitItemFn};

use crate::cli::ComplexityArgs;
use crate::config::TopsConfig;
use crate::crap_syn::skips_function;
use crate::exemptions;
use crate::hot_paths::{self, is_cfg};
use crate::patch_coverage::{parse_diff, DiffLines};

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
    pub(crate) order: annotation::Order,
    pub(crate) message: String,
    pub(crate) hint: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct JsonFinding {
    kind: String,
    confidence: &'static str,
    line: usize,
    order: &'static str,
    message: String,
    hint: String,
}

/// One scanned production function with its static bounds, findings, and
/// optional `// tops:complexity` claim.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct FunctionEntry {
    pub(crate) file: String,
    pub(crate) name: String,
    pub(crate) line: usize,
    pub(crate) time: &'static str,
    pub(crate) space: &'static str,
    pub(crate) claimed_time: Option<&'static str>,
    pub(crate) claimed_space: Option<&'static str>,
    findings: Vec<JsonFinding>,
    pub(crate) unknown_reasons: Vec<String>,
}

struct ScannedFn {
    file: String,
    name: String,
    module: String,
    call_key: String,
    line: usize,
    end_line: usize,
    ann_line: usize,
    time: annotation::Order,
    space: annotation::Order,
    claimed_time: Option<annotation::Order>,
    claimed_space: Option<annotation::Order>,
    self_calls: usize,
    calls: BTreeSet<String>,
    findings: Vec<Finding>,
    unknown_reasons: BTreeSet<String>,
}

/// Run the standalone `cargo tops complexity` command.
///
/// # Errors
/// Returns an error on invalid config, unreadable/unparseable source, a
/// malformed `// tops:complexity` annotation, or a failed git diff.
pub(crate) fn command(args: &ComplexityArgs) -> Result<ExitCode> {
    let cfg = crate::load_config(&args.path)?;
    let mut items = scan_crate_raw(&args.path, &cfg).map_err(|err| anyhow!(err))?;
    if let Some(base) = &args.base {
        let diff = git_diff_lines(&args.path, base).map_err(|err| anyhow!(err))?;
        items.retain(|item| fn_touched(item, &diff));
    }
    let entries = finalize_entries(items);
    let output = if args.json {
        render_json(&entries).map_err(|err| anyhow!(err))?
    } else {
        render_text(&entries)
    };
    print!("{output}");
    Ok(ExitCode::SUCCESS)
}

/// Walk `Scope::production` `.rs` files, analyze every production function,
/// and validate `// tops:complexity` annotations.
///
/// # Errors
/// Returns `path:line: ...` on unreadable, non-UTF-8, unparseable source, or
/// malformed annotations.
#[cfg(test)]
pub(crate) fn scan_crate(dir: &Path, cfg: &TopsConfig) -> Result<Vec<FunctionEntry>, String> {
    Ok(finalize_entries(scan_crate_raw(dir, cfg)?))
}

fn scan_crate_raw(dir: &Path, cfg: &TopsConfig) -> Result<Vec<ScannedFn>, String> {
    let files = hot_paths::walk_production(dir, cfg)?;
    let mut items = Vec::new();
    for file in files {
        let text = fs::read_to_string(&file.abs)
            .map_err(|err| format!("{}:1: cannot read source: {err}", file.display))?;
        let mut parsed = scan_raw(&file.display, &text)?;
        apply_recursion(&mut parsed);
        for item in &mut parsed {
            check_underclaims(item);
        }
        items.extend(parsed);
    }
    items.sort_by(|a, b| {
        a.file
            .cmp(&b.file)
            .then_with(|| a.line.cmp(&b.line))
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(items)
}

/// Parse one production Rust source file and collect its analyzed entries.
///
/// # Errors
/// Returns `file:line: ...` on parse errors or malformed annotations.
#[cfg(test)]
pub(crate) fn scan_source(file: &str, source: &str) -> Result<Vec<FunctionEntry>, String> {
    let mut items = scan_raw(file, source)?;
    apply_recursion(&mut items);
    for item in &mut items {
        check_underclaims(item);
    }
    Ok(finalize_entries(items))
}

fn scan_raw(file: &str, source: &str) -> Result<Vec<ScannedFn>, String> {
    let syntax = syn::parse_file(source).map_err(|err| {
        let line = err.span().start().line;
        format!("{file}:{line}: parse error: {err}")
    })?;
    let lines: Vec<&str> = source.lines().collect();
    let mut visitor = AnnotationVisitor {
        file,
        lines: &lines,
        module: Vec::new(),
        owner: None,
        out: Vec::new(),
        error: None,
    };
    visitor.visit_file(&syntax);
    if let Some(err) = visitor.error {
        return Err(err);
    }
    Ok(visitor.out)
}

fn finalize_entries(items: Vec<ScannedFn>) -> Vec<FunctionEntry> {
    items
        .into_iter()
        .map(|mut item| {
            item.findings.sort_by(|a, b| {
                a.line
                    .cmp(&b.line)
                    .then_with(|| a.kind.cmp(&b.kind))
                    .then_with(|| a.confidence.cmp(&b.confidence))
            });
            FunctionEntry {
                file: item.file,
                name: item.name,
                line: item.line,
                time: item.time.as_str(),
                space: item.space.as_str(),
                claimed_time: item.claimed_time.map(annotation::Order::as_str),
                claimed_space: item.claimed_space.map(annotation::Order::as_str),
                findings: item.findings.into_iter().map(to_json_finding).collect(),
                unknown_reasons: item.unknown_reasons.into_iter().collect(),
            }
        })
        .collect()
}

fn apply_recursion(items: &mut [ScannedFn]) {
    let edges = build_edges(items);
    let mutual: Vec<bool> = (0..items.len())
        .map(|idx| has_mutual_cycle(&edges, idx))
        .collect();
    for (item, is_mutual) in items.iter_mut().zip(mutual) {
        apply_direct(item);
        if is_mutual {
            apply_mutual(item);
        }
    }
}

fn build_edges(items: &[ScannedFn]) -> Vec<BTreeSet<usize>> {
    let index: BTreeMap<(&str, &str), usize> = items
        .iter()
        .enumerate()
        .map(|(idx, item)| ((item.module.as_str(), item.call_key.as_str()), idx))
        .collect();
    items
        .iter()
        .map(|item| {
            item.calls
                .iter()
                .filter_map(|callee| index.get(&(item.module.as_str(), callee.as_str())).copied())
                .collect()
        })
        .collect()
}

fn has_mutual_cycle(edges: &[BTreeSet<usize>], start: usize) -> bool {
    edges.get(start).is_some_and(|nexts| {
        nexts
            .iter()
            .copied()
            .any(|next| next != start && reaches(edges, next, start))
    })
}

fn reaches(edges: &[BTreeSet<usize>], start: usize, target: usize) -> bool {
    let mut seen = BTreeSet::new();
    let mut stack = vec![start];
    while let Some(node) = stack.pop() {
        if node == target {
            return true;
        }
        if seen.insert(node) {
            if let Some(nexts) = edges.get(node) {
                stack.extend(nexts.iter().copied());
            }
        }
    }
    false
}

fn apply_direct(item: &mut ScannedFn) {
    use annotation::Order;
    if item.self_calls >= 2 {
        item.time = item.time.max_known(Order::Exponential);
        item.findings.push(Finding {
            kind: "exponential-recursion".to_string(),
            confidence: Confidence::Structural,
            line: item.line,
            order: Order::Exponential,
            message: format!("{} makes {} direct self-calls", item.name, item.self_calls),
            hint: "memoize subproblems or convert to iterative dynamic programming".to_string(),
        });
    } else if item.self_calls == 1 {
        item.time = item.time.max_known(Order::Linear);
        item.findings.push(Finding {
            kind: "recursion".to_string(),
            confidence: Confidence::Structural,
            line: item.line,
            order: Order::Linear,
            message: format!("{} calls itself directly", item.name),
            hint: "convert tail recursion to a loop or bound recursion depth explicitly"
                .to_string(),
        });
    }
}

fn apply_mutual(item: &mut ScannedFn) {
    use annotation::Order;
    item.time = item.time.max_known(Order::Linear);
    item.findings.push(Finding {
        kind: "mutual-recursion".to_string(),
        confidence: Confidence::Structural,
        line: item.line,
        order: Order::Linear,
        message: format!("{} participates in same-module mutual recursion", item.name),
        hint: "break the cycle with an explicit worklist or state machine".to_string(),
    });
}

fn check_underclaims(item: &mut ScannedFn) {
    check_axis(item, "time", item.time, item.claimed_time);
    check_axis(item, "space", item.space, item.claimed_space);
}

fn check_axis(
    item: &mut ScannedFn,
    axis: &str,
    detected: annotation::Order,
    claimed: Option<annotation::Order>,
) {
    if let Some(claim) = claimed.filter(|c| detected.exceeds_claim(*c)) {
        item.findings.push(Finding {
            kind: "complexity-underclaim".to_string(),
            confidence: Confidence::Structural,
            line: item.ann_line,
            order: detected,
            message: format!(
                "claimed {axis} {} is below detected structural {}",
                claim.as_str(),
                detected.as_str()
            ),
            hint:
                "update // tops:complexity to match the structural bound or simplify the function"
                    .to_string(),
        });
    }
}

fn git_diff_lines(dir: &Path, base: &str) -> Result<DiffLines, String> {
    if base.trim().is_empty() || base.starts_with('-') {
        return Err(format!("invalid --base ref `{base}`"));
    }
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "core.quotePath=false",
            "diff",
            "--relative",
            "--find-renames",
            "--unified=0",
            "--no-color",
            "--no-ext-diff",
            base,
            "--",
        ])
        .output()
        .map_err(|err| format!("cannot run git diff against `{base}`: {err}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(format!(
            "git diff against `{base}` failed: {}",
            stderr.trim()
        ));
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    parse_diff(&stdout)
}

fn fn_touched(item: &ScannedFn, diff: &DiffLines) -> bool {
    let start = item.ann_line.min(item.line) as u64;
    let end = item.end_line.max(item.line) as u64;
    diff.get(&item.file)
        .is_some_and(|lines| lines.range(start..=end).next().is_some())
}

struct AnnotationVisitor<'a> {
    file: &'a str,
    lines: &'a [&'a str],
    module: Vec<String>,
    owner: Option<String>,
    out: Vec<ScannedFn>,
    error: Option<String>,
}

impl AnnotationVisitor<'_> {
    fn record(&mut self, attrs: &[Attribute], sig: &Signature, block: &Block) {
        if self.error.is_some() || skips_function(attrs) {
            return;
        }
        let line = sig.fn_token.span.start().line;
        match annotation::parse_preceding(self.file, self.lines, line) {
            Ok(ann) => self.out.push(self.build_entry(sig, block, line, ann)),
            Err(err) => self.error = Some(err),
        }
    }

    fn build_entry(
        &self,
        sig: &Signature,
        block: &Block,
        line: usize,
        ann: Option<annotation::Annotation>,
    ) -> ScannedFn {
        let end_line = block.brace_token.span.close().end().line.max(line);
        let name = sig.ident.to_string();
        let call_key = self
            .owner
            .as_deref()
            .map_or_else(|| name.clone(), |owner| format!("{owner}::{name}"));
        let scanned = scan::scan_fn(sig, block, &call_key, self.owner.as_deref());
        ScannedFn {
            file: self.file.to_string(),
            name,
            module: self.module.join("::"),
            call_key,
            line,
            end_line,
            ann_line: ann.map_or(line, |a| a.line),
            time: scanned.time,
            space: scanned.space,
            claimed_time: ann.and_then(|a| a.time),
            claimed_space: ann.and_then(|a| a.space),
            self_calls: scanned.self_calls,
            calls: scanned.calls,
            findings: scanned.findings,
            unknown_reasons: scanned.unknown_reasons,
        }
    }
}

fn impl_type_name(ty: &syn::Type) -> Option<String> {
    match ty {
        syn::Type::Path(p) => p.path.segments.last().map(|s| s.ident.to_string()),
        _ => None,
    }
}

fn to_json_finding(f: Finding) -> JsonFinding {
    JsonFinding {
        kind: f.kind,
        confidence: f.confidence.as_str(),
        line: f.line,
        order: f.order.as_str(),
        message: f.message,
        hint: f.hint,
    }
}

impl<'ast> Visit<'ast> for AnnotationVisitor<'_> {
    fn visit_item_mod(&mut self, node: &'ast ItemMod) {
        if is_cfg(&node.attrs, "test") || is_cfg(&node.attrs, "kani") {
            return;
        }
        self.module.push(node.ident.to_string());
        visit::visit_item_mod(self, node);
        self.module.pop();
    }

    fn visit_item_impl(&mut self, node: &'ast ItemImpl) {
        if is_cfg(&node.attrs, "test") || is_cfg(&node.attrs, "kani") {
            return;
        }
        let prev = std::mem::replace(&mut self.owner, impl_type_name(&node.self_ty));
        visit::visit_item_impl(self, node);
        self.owner = prev;
    }

    fn visit_item_fn(&mut self, node: &'ast ItemFn) {
        self.record(&node.attrs, &node.sig, &node.block);
    }

    fn visit_impl_item_fn(&mut self, node: &'ast ImplItemFn) {
        self.record(&node.attrs, &node.sig, &node.block);
    }

    fn visit_trait_item_fn(&mut self, node: &'ast TraitItemFn) {
        if let Some(default) = &node.default {
            self.record(&node.attrs, &node.sig, default);
        }
    }
}

#[derive(Serialize)]
struct JsonOutput<'a> {
    functions: &'a [FunctionEntry],
    annotations: usize,
}

fn render_json(entries: &[FunctionEntry]) -> Result<String, String> {
    let annotations = entries
        .iter()
        .filter(|e| e.claimed_time.is_some() || e.claimed_space.is_some())
        .count();
    let mut text = serde_json::to_string_pretty(&JsonOutput {
        functions: entries,
        annotations,
    })
    .map_err(|err| err.to_string())?;
    text.push('\n');
    Ok(text)
}

/// Result of judging the tier-0 `complexity` layer in-process.
pub(crate) struct GateOutcome {
    pub(crate) json: serde_json::Value,
    pub(crate) problems: Vec<String>,
    pub(crate) failed: bool,
    pub(crate) seconds: f64,
}

#[derive(Default)]
struct GateCounts {
    underclaims: usize,
    over_floor: usize,
    exempted: usize,
}

struct GatePolicy<'a> {
    cfg: &'a crate::config::ComplexityGate,
    hot_max: annotation::Order,
    diff_max: annotation::Order,
    hot: BTreeSet<String>,
    diff: Option<DiffLines>,
    live: Vec<exemptions::Exemption>,
}

/// Evaluate the tier-0 `complexity` layer against `gates.complexity`,
/// `crate.hot_paths`, optional `base` diff, and live dated exemptions.
pub(crate) fn judge_gate(dir: &Path, cfg: &TopsConfig, base: Option<&str>) -> GateOutcome {
    let clock = std::time::Instant::now();
    let policy_cfg = cfg.gates.complexity.clone().unwrap_or_default();
    match run_gate_inner(dir, cfg, &policy_cfg, base) {
        Ok((items, counts, problems)) => GateOutcome {
            json: gate_json(&items, &policy_cfg, &counts),
            failed: !problems.is_empty(),
            problems,
            seconds: clock.elapsed().as_secs_f64(),
        },
        Err(err) => GateOutcome {
            json: gate_json(&[], &policy_cfg, &GateCounts::default()),
            problems: vec![format!("complexity: {err}")],
            failed: true,
            seconds: clock.elapsed().as_secs_f64(),
        },
    }
}

fn run_gate_inner(
    dir: &Path,
    cfg: &TopsConfig,
    policy_cfg: &crate::config::ComplexityGate,
    base: Option<&str>,
) -> Result<(Vec<ScannedFn>, GateCounts, Vec<String>), String> {
    let items = scan_crate_raw(dir, cfg)?;
    let hot = hot_paths::resolve_labels(dir, cfg).map_err(|err| err.to_string())?;
    let diff = base.map(|r| git_diff_lines(dir, r)).transpose()?;
    let today = exemptions::today();
    let live = exemptions::for_layer(cfg.exemptions.as_ref(), "complexity")
        .into_iter()
        .filter(|record| record.live(&today))
        .collect();
    let policy = GatePolicy {
        cfg: policy_cfg,
        hot_max: annotation::Order::parse(&policy_cfg.hot_path_max)
            .unwrap_or(annotation::Order::Linearithmic),
        diff_max: annotation::Order::parse(&policy_cfg.diff_max)
            .unwrap_or(annotation::Order::Quadratic),
        hot,
        diff,
        live,
    };
    let mut counts = GateCounts::default();
    let mut problems = Vec::new();
    for item in &items {
        eval_item(item, &policy, &mut counts, &mut problems);
    }
    Ok((items, counts, problems))
}

fn eval_item(
    item: &ScannedFn,
    policy: &GatePolicy<'_>,
    counts: &mut GateCounts,
    problems: &mut Vec<String>,
) {
    for f in item
        .findings
        .iter()
        .filter(|f| f.kind == "complexity-underclaim")
    {
        counts.underclaims = counts.underclaims.saturating_add(1);
        if policy.cfg.fail_on_underclaim {
            problems.push(format!(
                "complexity: {}:{} {} [complexity-underclaim] {}",
                item.file, f.line, item.name, f.message
            ));
        }
    }
    let label = symbol_label(item);
    if policy.hot.contains(&label) {
        check_floor(item, "hot_path", policy.hot_max, policy, counts, problems);
    }
    if policy.diff.as_ref().is_some_and(|d| fn_touched(item, d)) {
        check_floor(item, "diff", policy.diff_max, policy, counts, problems);
    }
}

fn check_floor(
    item: &ScannedFn,
    scope: &str,
    cap: annotation::Order,
    policy: &GatePolicy<'_>,
    counts: &mut GateCounts,
    problems: &mut Vec<String>,
) {
    if !item.time.exceeds_claim(cap) {
        return;
    }
    if policy
        .live
        .iter()
        .any(|ex| ex.covers(&item.file, Some(&item.name)))
    {
        counts.exempted = counts.exempted.saturating_add(1);
        return;
    }
    counts.over_floor = counts.over_floor.saturating_add(1);
    if policy.cfg.mode == "enforce" {
        problems.push(format!(
            "complexity: {}:{} {} {scope} bound {} exceeds {scope}_max {}",
            item.file,
            item.line,
            item.name,
            item.time.as_str(),
            cap.as_str()
        ));
    }
}

fn symbol_label(item: &ScannedFn) -> String {
    if item.module.is_empty() {
        format!("{}::{}", item.file, item.call_key)
    } else {
        format!("{}::{}::{}", item.file, item.module, item.call_key)
    }
}

fn gate_json(
    items: &[ScannedFn],
    policy: &crate::config::ComplexityGate,
    counts: &GateCounts,
) -> serde_json::Value {
    let annotations = items
        .iter()
        .filter(|e| e.claimed_time.is_some() || e.claimed_space.is_some())
        .count();
    let findings: Vec<serde_json::Value> = items
        .iter()
        .flat_map(|item| {
            item.findings.iter().map(|f| {
                serde_json::json!({
                    "file": item.file,
                    "name": item.name,
                    "line": f.line,
                    "kind": f.kind,
                    "confidence": f.confidence.as_str(),
                    "order": f.order.as_str(),
                    "message": f.message,
                    "hint": f.hint,
                })
            })
        })
        .collect();
    serde_json::json!({
        "mode": policy.mode,
        "hot_path_max": policy.hot_path_max,
        "diff_max": policy.diff_max,
        "fail_on_underclaim": policy.fail_on_underclaim,
        "functions": items.len(),
        "annotations": annotations,
        "underclaims": counts.underclaims,
        "over_floor": counts.over_floor,
        "exempted": counts.exempted,
        "findings": findings,
    })
}

fn render_text(entries: &[FunctionEntry]) -> String {
    let mut out = String::new();
    for entry in entries {
        for f in &entry.findings {
            out.push_str(&format!(
                "{}:{} {} [{} {} {}] {} (hint: {})\n",
                entry.file, f.line, entry.name, f.confidence, f.kind, f.order, f.message, f.hint
            ));
        }
    }
    let annotations = entries
        .iter()
        .filter(|e| e.claimed_time.is_some() || e.claimed_space.is_some())
        .count();
    out.push_str(&format!(
        "complexity: {} function(s), {annotations} annotation(s)\n",
        entries.len()
    ));
    out
}
