//! Native `syn` static asymptotic complexity analyzer (`complexity-v1`).
//!
//! Slice 2 adds the AST loop/sort/shift/allocation/heuristic/unknown scanner
//! alongside the [`annotation::Order`] lattice, `// tops:complexity` parser,
//! and standalone `cargo tops complexity` CLI over `Scope::production`.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

pub(crate) mod annotation;
mod scan;
#[cfg(test)]
mod tests;

use std::fs;
use std::path::Path;
use std::process::ExitCode;

use anyhow::{anyhow, Result};
use serde::Serialize;
use syn::visit::{self, Visit};
use syn::{Attribute, Block, ImplItemFn, ItemFn, ItemImpl, ItemMod, Signature, TraitItemFn};

use crate::cli::ComplexityArgs;
use crate::config::TopsConfig;
use crate::crap_syn::skips_function;
use crate::hot_paths::{self, is_cfg};

/// Confidence tier of a complexity finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Confidence {
    /// High-confidence AST structure (`nested-loop`, `sort-in-loop`,
    /// `shift-in-loop`, `alloc-in-loop`).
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

/// Run the standalone `cargo tops complexity` command.
///
/// # Errors
/// Returns an error on invalid config, unreadable/unparseable source, or a
/// malformed `// tops:complexity` annotation.
pub(crate) fn command(args: &ComplexityArgs) -> Result<ExitCode> {
    let cfg = crate::load_config(&args.path)?;
    let entries = scan_crate(&args.path, &cfg).map_err(|err| anyhow!(err))?;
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
pub(crate) fn scan_crate(dir: &Path, cfg: &TopsConfig) -> Result<Vec<FunctionEntry>, String> {
    let files = hot_paths::walk_production(dir, cfg)?;
    let mut entries = Vec::new();
    for file in files {
        let text = fs::read_to_string(&file.abs)
            .map_err(|err| format!("{}:1: cannot read source: {err}", file.display))?;
        entries.extend(scan_source(&file.display, &text)?);
    }
    entries.sort_by(|a, b| {
        a.file
            .cmp(&b.file)
            .then_with(|| a.line.cmp(&b.line))
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(entries)
}

/// Parse one production Rust source file and collect its analyzed entries.
///
/// # Errors
/// Returns `file:line: ...` on parse errors or malformed annotations.
pub(crate) fn scan_source(file: &str, source: &str) -> Result<Vec<FunctionEntry>, String> {
    let syntax = syn::parse_file(source).map_err(|err| {
        let line = err.span().start().line;
        format!("{file}:{line}: parse error: {err}")
    })?;
    let lines: Vec<&str> = source.lines().collect();
    let mut visitor = AnnotationVisitor {
        file,
        lines: &lines,
        out: Vec::new(),
        error: None,
    };
    visitor.visit_file(&syntax);
    if let Some(err) = visitor.error {
        return Err(err);
    }
    Ok(visitor.out)
}

struct AnnotationVisitor<'a> {
    file: &'a str,
    lines: &'a [&'a str],
    out: Vec<FunctionEntry>,
    error: Option<String>,
}

impl AnnotationVisitor<'_> {
    fn record(&mut self, attrs: &[Attribute], sig: &Signature, block: &Block) {
        if self.error.is_some() || skips_function(attrs) {
            return;
        }
        let line = sig.fn_token.span.start().line;
        match annotation::parse_preceding(self.file, self.lines, line) {
            Ok(ann) => {
                let scanned = scan::scan_fn(sig, block);
                self.out.push(FunctionEntry {
                    file: self.file.to_string(),
                    name: sig.ident.to_string(),
                    line,
                    time: scanned.time.as_str(),
                    space: scanned.space.as_str(),
                    claimed_time: ann.and_then(|a| a.time.map(annotation::Order::as_str)),
                    claimed_space: ann.and_then(|a| a.space.map(annotation::Order::as_str)),
                    findings: scanned.findings.into_iter().map(to_json_finding).collect(),
                    unknown_reasons: scanned.unknown_reasons.into_iter().collect(),
                });
            }
            Err(err) => self.error = Some(err),
        }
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
        visit::visit_item_mod(self, node);
    }

    fn visit_item_impl(&mut self, node: &'ast ItemImpl) {
        if is_cfg(&node.attrs, "test") || is_cfg(&node.attrs, "kani") {
            return;
        }
        visit::visit_item_impl(self, node);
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
