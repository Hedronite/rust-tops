//! Native `syn` static asymptotic complexity analyzer (`complexity-v1`).
//!
//! Slice 1 provides the [`annotation::Order`] lattice, the strict
//! `// tops:complexity` pre-function annotation parser, and the production
//! `cargo tops complexity` CLI entry point over `Scope::production`.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

pub(crate) mod annotation;
#[cfg(test)]
mod tests;

use std::fs;
use std::path::Path;
use std::process::ExitCode;

use anyhow::{anyhow, Result};
use serde::Serialize;
use syn::visit::{self, Visit};
use syn::{Attribute, ImplItemFn, ItemFn, ItemImpl, ItemMod, Signature, TraitItemFn};

use crate::cli::ComplexityArgs;
use crate::config::TopsConfig;
use crate::crap_syn::skips_function;
use crate::hot_paths::{self, is_cfg, is_kani_proof};

/// One scanned production function with its optional verified annotation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct FunctionEntry {
    pub(crate) file: String,
    pub(crate) name: String,
    pub(crate) line: usize,
    pub(crate) claimed_time: Option<&'static str>,
    pub(crate) claimed_space: Option<&'static str>,
}

/// Run the standalone `cargo tops complexity` command (annotation scan slice).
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

/// Walk `Scope::production` `.rs` files and validate every `// tops:complexity`
/// annotation on production functions (skipping `#[cfg(test)]`/`#[cfg(kani)]`).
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

/// Parse one production Rust source file and collect its function entries.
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
    fn record(&mut self, attrs: &[Attribute], sig: &Signature) {
        if self.error.is_some() || skips_function(attrs) {
            return;
        }
        let line = sig.fn_token.span.start().line;
        match annotation::parse_preceding(self.file, self.lines, line) {
            Ok(ann) => self.out.push(FunctionEntry {
                file: self.file.to_string(),
                name: sig.ident.to_string(),
                line,
                claimed_time: ann.and_then(|a| a.time.map(annotation::Order::as_str)),
                claimed_space: ann.and_then(|a| a.space.map(annotation::Order::as_str)),
            }),
            Err(err) => self.error = Some(err),
        }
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
        if is_cfg(&node.attrs, "kani") || node.attrs.iter().any(is_kani_proof) {
            return;
        }
        self.record(&node.attrs, &node.sig);
    }

    fn visit_impl_item_fn(&mut self, node: &'ast ImplItemFn) {
        self.record(&node.attrs, &node.sig);
    }

    fn visit_trait_item_fn(&mut self, node: &'ast TraitItemFn) {
        if node.default.is_some() {
            self.record(&node.attrs, &node.sig);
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
    let annotations = entries
        .iter()
        .filter(|e| e.claimed_time.is_some() || e.claimed_space.is_some())
        .count();
    format!(
        "complexity: {} function(s), {annotations} annotation(s)\n",
        entries.len()
    )
}
