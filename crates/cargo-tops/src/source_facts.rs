//! Read-only Rust source facts for the `laws` layer.
//!
//! One walk of the crate's source tree parses each relevant `.rs` file once
//! with `syn`, classifies it as production, test, or fuzz, and records the
//! facts the source-backed laws need. Any parse failure in scope makes the
//! whole snapshot unparseable, never a pass. Paths in the snapshot are
//! repo-relative `path:line` strings; no host path is recorded.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{
    BinOp, Expr, ExprCall, ExprClosure, ExprIf, ExprMethodCall, Ident, ImplItemFn, Item, ItemFn,
    ItemImpl, ItemMod, ItemTrait, Macro, Pat, TraitItemFn,
};

use crate::config::TopsConfig;
use crate::scope::{self, Scope};

/// `cases.json` reason code for a source file that did not parse.
pub(crate) const SOURCE_UNPARSEABLE: &str = "source_unparseable";

/// The result of scanning one crate's source tree once.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum SourceSnapshot {
    /// No production Rust source exists in scope.
    Empty,
    /// A scanned file could not be read or parsed; source laws must refuse
    /// to pass rather than treat the missing facts as `Allow`.
    Unparseable {
        rel: String,
        line: usize,
        message: String,
    },
    Ready(SourceFacts),
}

impl SourceSnapshot {
    /// Why source-backed laws cannot be judged for this snapshot, or `None`
    /// when the snapshot is ready.
    pub(crate) fn not_evaluated_reason(&self) -> Option<String> {
        match self {
            Self::Empty => Some("no Rust source in crate scope".to_string()),
            Self::Unparseable { rel, line, message } => {
                Some(format!("{SOURCE_UNPARSEABLE}: {rel}:{line}: {message}"))
            }
            Self::Ready(_) => None,
        }
    }
}

/// Production closure decisions attributed to the enclosing function.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ClosureFact {
    /// `path:line` of the enclosing function.
    pub(crate) location: String,
    /// Enclosing function name (`name` or `Type::name`).
    pub(crate) function: String,
    /// Decisions in all closures of this function, nested ones counted once.
    pub(crate) decisions: u32,
}

/// One `unwrap_or`, `unwrap_or_default`, or `unwrap_or_else` call.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct UnwrapSite {
    /// `path:line` of the method call.
    pub(crate) location: String,
    pub(crate) method: String,
    /// True for a syntactic parse/IO/`Result` receiver, false otherwise.
    pub(crate) result_like: bool,
}

/// Production-only `Box::leak` call.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct BoxLeakSite {
    pub(crate) location: String,
}

/// Fuzz source class facts.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct FuzzFacts {
    /// Whether `fuzz/Cargo.toml` is a regular file (not a symlink).
    pub(crate) manifest: bool,
    /// `path:line` of every `fuzz_target!` macro call in `fuzz/**`.
    pub(crate) targets: Vec<String>,
}

/// The parsed source facts for one crate.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct SourceFacts {
    pub(crate) closures: Vec<ClosureFact>,
    pub(crate) unwrap_sites: Vec<UnwrapSite>,
    pub(crate) box_leak_sites: Vec<BoxLeakSite>,
    pub(crate) fuzz: FuzzFacts,
}

impl SourceFacts {
    fn sort(&mut self) {
        self.closures.sort_by(|left, right| {
            (
                left.location.as_str(),
                left.function.as_str(),
                left.decisions,
            )
                .cmp(&(
                    right.location.as_str(),
                    right.function.as_str(),
                    right.decisions,
                ))
        });
        self.unwrap_sites.sort_by(|left, right| {
            (
                left.location.as_str(),
                left.method.as_str(),
                left.result_like,
            )
                .cmp(&(
                    right.location.as_str(),
                    right.method.as_str(),
                    right.result_like,
                ))
        });
        self.box_leak_sites
            .sort_by(|left, right| left.location.cmp(&right.location));
        self.fuzz.targets.sort();
        let _ = self.fuzz.manifest;
    }
}

#[derive(Clone, Copy)]
enum SourceClass {
    Production,
    Test,
    Fuzz,
}

struct WalkFailure {
    rel: String,
    message: String,
}

impl WalkFailure {
    fn into_snapshot(self) -> SourceSnapshot {
        SourceSnapshot::Unparseable {
            rel: self.rel,
            line: 0,
            message: self.message,
        }
    }
}

/// Walk, parse, and collect source facts once for the crate in `dir`.
pub(crate) fn scan(dir: &Path, cfg: &TopsConfig, _yaml: &Value) -> SourceSnapshot {
    let scope = scope_for(dir, cfg);
    let root = scope.root().to_path_buf();
    let entries = match walk_rs_files(&root) {
        Ok(entries) => entries,
        Err(failure) => return failure.into_snapshot(),
    };
    let prefix = dir_prefix(dir, &root);
    scan_entries(&scope, &root, &prefix, entries)
}

fn scope_for(dir: &Path, cfg: &TopsConfig) -> Scope {
    let root = scope::crate_root(dir, &cfg.crate_.name);
    let globs = cfg.gates.coverage.exclude_globs.clone().unwrap_or_default();
    Scope::new(dir, &root, &globs)
}

fn scan_entries(scope: &Scope, root: &Path, prefix: &str, entries: Vec<String>) -> SourceSnapshot {
    let mut facts = SourceFacts::default();
    let mut production = 0usize;
    for rel_root in entries {
        let rel = repo_rel(prefix, &rel_root);
        let Some(class) = classify_file(scope, &rel_root, &rel) else {
            continue;
        };
        let syntax = match parse_file(&root.join(&rel_root), &rel) {
            Ok(syntax) => syntax,
            Err(snapshot) => return snapshot,
        };
        collect_file(&syntax, class, &rel, &mut facts, &mut production);
    }
    if production == 0 {
        return SourceSnapshot::Empty;
    }
    facts.fuzz.manifest = has_fuzz_manifest(root);
    facts.sort();
    SourceSnapshot::Ready(facts)
}

fn collect_file(
    syntax: &syn::File,
    class: SourceClass,
    rel: &str,
    facts: &mut SourceFacts,
    production: &mut usize,
) {
    match class {
        SourceClass::Production => {
            *production += 1;
            visit_production(syntax, rel, facts);
        }
        SourceClass::Test => {}
        SourceClass::Fuzz => visit_fuzz(syntax, rel, facts),
    }
}

fn classify_file(scope: &Scope, rel_root: &str, rel: &str) -> Option<SourceClass> {
    if rel_root.starts_with("tests/") {
        return Some(SourceClass::Test);
    }
    if rel_root.starts_with("fuzz/") {
        return Some(SourceClass::Fuzz);
    }
    scope.production(rel).map(|_| SourceClass::Production)
}

fn parse_file(path: &Path, rel: &str) -> Result<syn::File, SourceSnapshot> {
    let source = match fs::read_to_string(path) {
        Ok(source) => source,
        Err(error) => {
            return Err(SourceSnapshot::Unparseable {
                rel: rel.to_string(),
                line: 0,
                message: error.to_string(),
            });
        }
    };
    match syn::parse_file(&source) {
        Ok(syntax) => Ok(syntax),
        Err(error) => Err(SourceSnapshot::Unparseable {
            rel: rel.to_string(),
            line: error.span().start().line,
            message: error.to_string(),
        }),
    }
}

fn walk_rs_files(root: &Path) -> Result<Vec<String>, WalkFailure> {
    let mut paths = Vec::new();
    walk_dir(root, Path::new(""), &mut paths)?;
    Ok(paths.iter().map(|path| path_text(path)).collect())
}

fn walk_dir(dir: &Path, rel: &Path, paths: &mut Vec<PathBuf>) -> Result<(), WalkFailure> {
    let entries = fs::read_dir(dir).map_err(|error| WalkFailure {
        rel: rel_display(rel),
        message: error.to_string(),
    })?;
    let mut children: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    children.sort();
    for path in children {
        visit_entry(&path, rel, paths)?;
    }
    Ok(())
}

fn visit_entry(path: &Path, rel: &Path, paths: &mut Vec<PathBuf>) -> Result<(), WalkFailure> {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return Ok(());
    };
    let Some(name) = path.file_name() else {
        return Ok(());
    };
    let child = rel.join(name);
    if meta.file_type().is_symlink() {
        return Ok(());
    }
    if meta.file_type().is_dir() {
        return visit_dir(path, &child, name, paths);
    }
    if is_rust_file(path, &meta) {
        paths.push(child);
    }
    Ok(())
}

fn visit_dir(
    path: &Path,
    child: &Path,
    name: &OsStr,
    paths: &mut Vec<PathBuf>,
) -> Result<(), WalkFailure> {
    if skip_dir(child, name) {
        return Ok(());
    }
    walk_dir(path, child, paths)
}

fn skip_dir(rel: &Path, name: &OsStr) -> bool {
    matches!(name.to_str(), Some(".git" | "target" | "vendor"))
        || rel == Path::new("tests/fixtures")
        || rel == Path::new("tests/golden")
}

fn is_rust_file(path: &Path, meta: &fs::Metadata) -> bool {
    meta.file_type().is_file() && path.extension().is_some_and(|ext| ext == "rs")
}

fn path_text(path: &Path) -> String {
    path.to_string_lossy()
        .replace(std::path::MAIN_SEPARATOR, "/")
}

fn rel_display(rel: &Path) -> String {
    if rel.as_os_str().is_empty() {
        ".".to_string()
    } else {
        path_text(rel)
    }
}

fn dir_prefix(dir: &Path, root: &Path) -> String {
    let base = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    root.strip_prefix(&base).map(path_text).unwrap_or_default()
}

fn repo_rel(prefix: &str, rel_root: &str) -> String {
    if prefix.is_empty() {
        rel_root.to_string()
    } else {
        format!("{prefix}/{rel_root}")
    }
}

fn location(file: &str, line: usize) -> String {
    format!("{file}:{line}")
}

fn has_fuzz_manifest(root: &Path) -> bool {
    fs::symlink_metadata(root.join("fuzz/Cargo.toml")).is_ok_and(|meta| meta.file_type().is_file())
}

fn visit_production(syntax: &syn::File, file: &str, facts: &mut SourceFacts) {
    let mut visitor = ProductionVisitor {
        file,
        facts,
        impl_type: None,
        function: None,
        in_closure: false,
    };
    visitor.visit_file(syntax);
}

fn visit_fuzz(syntax: &syn::File, file: &str, facts: &mut SourceFacts) {
    let mut visitor = FuzzVisitor {
        file,
        targets: &mut facts.fuzz.targets,
    };
    visitor.visit_file(syntax);
}

struct FnFrame {
    name: String,
    location: String,
    closure_decisions: u32,
}

struct ProductionVisitor<'a> {
    file: &'a str,
    facts: &'a mut SourceFacts,
    impl_type: Option<String>,
    function: Option<FnFrame>,
    in_closure: bool,
}

impl ProductionVisitor<'_> {
    fn note_decision(&mut self) {
        if self.in_closure {
            if let Some(frame) = self.function.as_mut() {
                frame.closure_decisions += 1;
            }
        }
    }

    fn enter_fn(&mut self, name: String, line: usize, block: &syn::Block) {
        self.function = Some(FnFrame {
            name,
            location: location(self.file, line),
            closure_decisions: 0,
        });
        self.in_closure = false;
        self.visit_block(block);
        if let Some(frame) = self.function.take() {
            if frame.closure_decisions > 0 {
                self.facts.closures.push(ClosureFact {
                    location: frame.location,
                    function: frame.name,
                    decisions: frame.closure_decisions,
                });
            }
        }
    }

    fn record_unwrap(&mut self, node: &ExprMethodCall) {
        let method = node.method.to_string();
        if !is_unwrap_or(&method) {
            return;
        }
        self.facts.unwrap_sites.push(UnwrapSite {
            location: location(self.file, node.method.span().start().line),
            method,
            result_like: receiver_is_result(&node.receiver),
        });
    }

    fn record_call(&mut self, node: &ExprCall) {
        if call_is_box_leak(&node.func) {
            self.facts.box_leak_sites.push(BoxLeakSite {
                location: location(self.file, node.func.span().start().line),
            });
        }
    }
}

impl<'ast> Visit<'ast> for ProductionVisitor<'_> {
    fn visit_item(&mut self, node: &'ast Item) {
        if self.function.is_none() {
            visit::visit_item(self, node);
        }
    }

    fn visit_item_mod(&mut self, node: &'ast ItemMod) {
        if !is_cfg_test(&node.attrs) {
            visit::visit_item_mod(self, node);
        }
    }

    fn visit_item_fn(&mut self, node: &'ast ItemFn) {
        if is_test_fn(&node.attrs) {
            return;
        }
        let line = node.sig.ident.span().start().line;
        self.enter_fn(node.sig.ident.to_string(), line, &node.block);
    }

    fn visit_item_impl(&mut self, node: &'ast ItemImpl) {
        if is_cfg_test(&node.attrs) {
            return;
        }
        self.impl_type = impl_type_name(&node.self_ty);
        visit::visit_item_impl(self, node);
        self.impl_type = None;
    }

    fn visit_impl_item_fn(&mut self, node: &'ast ImplItemFn) {
        if is_test_fn(&node.attrs) {
            return;
        }
        let name = scoped_name(&self.impl_type, &node.sig.ident);
        let line = node.sig.ident.span().start().line;
        self.enter_fn(name, line, &node.block);
    }

    fn visit_item_trait(&mut self, node: &'ast ItemTrait) {
        if is_cfg_test(&node.attrs) {
            return;
        }
        self.impl_type = Some(node.ident.to_string());
        visit::visit_item_trait(self, node);
        self.impl_type = None;
    }

    fn visit_trait_item_fn(&mut self, node: &'ast TraitItemFn) {
        if is_test_fn(&node.attrs) {
            return;
        }
        let Some(block) = &node.default else {
            return;
        };
        let name = scoped_name(&self.impl_type, &node.sig.ident);
        let line = node.sig.ident.span().start().line;
        self.enter_fn(name, line, block);
    }

    fn visit_expr_closure(&mut self, node: &'ast ExprClosure) {
        let previous = self.in_closure;
        self.in_closure = true;
        visit::visit_expr_closure(self, node);
        self.in_closure = previous;
    }

    fn visit_expr_if(&mut self, node: &'ast ExprIf) {
        self.note_decision();
        visit::visit_expr_if(self, node);
    }

    fn visit_expr_for_loop(&mut self, node: &'ast syn::ExprForLoop) {
        self.note_decision();
        visit::visit_expr_for_loop(self, node);
    }

    fn visit_expr_while(&mut self, node: &'ast syn::ExprWhile) {
        self.note_decision();
        visit::visit_expr_while(self, node);
    }

    fn visit_expr_loop(&mut self, node: &'ast syn::ExprLoop) {
        self.note_decision();
        visit::visit_expr_loop(self, node);
    }

    fn visit_expr_binary(&mut self, node: &'ast syn::ExprBinary) {
        if matches!(node.op, BinOp::And(_) | BinOp::Or(_)) {
            self.note_decision();
        }
        visit::visit_expr_binary(self, node);
    }

    fn visit_arm(&mut self, node: &'ast syn::Arm) {
        if !matches!(node.pat, Pat::Wild(_)) {
            self.note_decision();
        }
        visit::visit_arm(self, node);
    }

    fn visit_expr_method_call(&mut self, node: &'ast ExprMethodCall) {
        self.record_unwrap(node);
        visit::visit_expr_method_call(self, node);
    }

    fn visit_expr_call(&mut self, node: &'ast ExprCall) {
        self.record_call(node);
        visit::visit_expr_call(self, node);
    }
}

impl<'ast> Visit<'ast> for FuzzVisitor<'_> {
    fn visit_macro(&mut self, node: &'ast Macro) {
        let Some(last) = node.path.segments.last() else {
            return;
        };
        if last.ident == "fuzz_target" {
            let line = last.ident.span().start().line;
            self.targets.push(location(self.file, line));
        }
    }
}

struct FuzzVisitor<'a> {
    file: &'a str,
    targets: &'a mut Vec<String>,
}

fn is_cfg_test(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|attr| {
        attr.path().is_ident("cfg") && attr.parse_args::<Ident>().is_ok_and(|arg| arg == "test")
    })
}

fn is_test_fn(attrs: &[syn::Attribute]) -> bool {
    is_cfg_test(attrs) || attrs.iter().any(|attr| attr.path().is_ident("test"))
}

fn impl_type_name(ty: &syn::Type) -> Option<String> {
    let syn::Type::Path(path) = ty else {
        return None;
    };
    path.path
        .segments
        .last()
        .map(|segment| segment.ident.to_string())
}

fn scoped_name(impl_type: &Option<String>, ident: &Ident) -> String {
    match impl_type {
        Some(owner) => format!("{owner}::{ident}"),
        None => ident.to_string(),
    }
}

fn is_unwrap_or(name: &str) -> bool {
    matches!(name, "unwrap_or" | "unwrap_or_default" | "unwrap_or_else")
}

fn call_is_box_leak(func: &Expr) -> bool {
    let Expr::Path(path) = func else {
        return false;
    };
    let mut segments = path.path.segments.iter().rev();
    let Some(method) = segments.next() else {
        return false;
    };
    let Some(owner) = segments.next() else {
        return false;
    };
    method.ident == "leak" && owner.ident == "Box"
}

fn receiver_is_result(expr: &Expr) -> bool {
    match expr {
        Expr::MethodCall(call) => is_result_name(&call.method.to_string()),
        Expr::Call(call) => call_is_result(&call.func),
        Expr::Paren(paren) => receiver_is_result(&paren.expr),
        _ => false,
    }
}

fn call_is_result(func: &Expr) -> bool {
    if let Expr::Path(path) = func {
        path_is_result(&path.path)
    } else {
        false
    }
}

fn path_is_result(path: &syn::Path) -> bool {
    let has_result = path
        .segments
        .iter()
        .any(|segment| segment.ident == "Result");
    let last = path
        .segments
        .last()
        .map(|segment| segment.ident.to_string())
        .unwrap_or_default();
    has_result || matches!(last.as_str(), "Ok" | "Err") || is_result_name(&last)
}

fn is_result_name(name: &str) -> bool {
    matches!(
        name,
        "parse"
            | "read"
            | "read_to_string"
            | "read_to_end"
            | "read_exact"
            | "read_dir"
            | "read_line"
            | "write"
            | "write_all"
            | "from_str"
            | "from_slice"
            | "from_reader"
            | "from_value"
            | "from_utf8"
            | "open"
            | "metadata"
            | "canonicalize"
            | "try_into"
            | "try_from"
            | "var"
            | "var_os"
            | "output"
            | "status"
            | "create"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scratch::Scratch;
    use serde_json::Value;

    fn cfg() -> TopsConfig {
        serde_saphyr::from_str(include_str!("../templates/rust-tops.example.yaml"))
            .expect("template parses")
    }

    fn write(root: &Path, rel: &str, text: &str) {
        let path = root.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("parent dir");
        }
        fs::write(path, text).expect("fixture write");
    }

    fn ready(snapshot: SourceSnapshot) -> SourceFacts {
        match snapshot {
            SourceSnapshot::Ready(facts) => facts,
            other => unreachable!("expected Ready, got {other:?}"),
        }
    }

    fn line_of(source: &str, needle: &str) -> usize {
        source
            .lines()
            .position(|line| line.contains(needle))
            .unwrap_or_else(|| unreachable!("no line containing {needle:?}"))
            + 1
    }

    fn loc(rel: &str, source: &str, needle: &str) -> String {
        format!("{rel}:{}", line_of(source, needle))
    }

    #[test]
    fn snapshot_reasons_cover_empty_unparseable_and_ready() {
        assert_eq!(
            SourceSnapshot::Empty.not_evaluated_reason(),
            Some("no Rust source in crate scope".to_string())
        );
        let bad = SourceSnapshot::Unparseable {
            rel: "src/a.rs".to_string(),
            line: 7,
            message: "bad".to_string(),
        };
        assert_eq!(
            bad.not_evaluated_reason(),
            Some("source_unparseable: src/a.rs:7: bad".to_string())
        );
        assert_eq!(
            SourceSnapshot::Ready(SourceFacts::default()).not_evaluated_reason(),
            None
        );
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "one fixture asserts deterministic order of every source fact collection"
    )]
    fn facts_sort_orders_all_collections_and_keeps_manifest() {
        let mut facts = SourceFacts {
            closures: vec![
                ClosureFact {
                    location: "b.rs:2".to_string(),
                    function: "z".to_string(),
                    decisions: 1,
                },
                ClosureFact {
                    location: "a.rs:1".to_string(),
                    function: "b".to_string(),
                    decisions: 2,
                },
                ClosureFact {
                    location: "a.rs:1".to_string(),
                    function: "a".to_string(),
                    decisions: 9,
                },
                ClosureFact {
                    location: "a.rs:1".to_string(),
                    function: "a".to_string(),
                    decisions: 1,
                },
            ],
            unwrap_sites: vec![
                UnwrapSite {
                    location: "b.rs:2".to_string(),
                    method: "unwrap_or".to_string(),
                    result_like: false,
                },
                UnwrapSite {
                    location: "a.rs:1".to_string(),
                    method: "unwrap_or_else".to_string(),
                    result_like: false,
                },
                UnwrapSite {
                    location: "a.rs:1".to_string(),
                    method: "unwrap_or_default".to_string(),
                    result_like: true,
                },
                UnwrapSite {
                    location: "a.rs:1".to_string(),
                    method: "unwrap_or_default".to_string(),
                    result_like: false,
                },
            ],
            box_leak_sites: vec![
                BoxLeakSite {
                    location: "b.rs:2".to_string(),
                },
                BoxLeakSite {
                    location: "a.rs:1".to_string(),
                },
            ],
            fuzz: FuzzFacts {
                manifest: true,
                targets: vec!["fuzz/z.rs:2".to_string(), "fuzz/a.rs:1".to_string()],
            },
        };
        facts.sort();
        let closure_keys: Vec<(&str, &str, u32)> = facts
            .closures
            .iter()
            .map(|c| (c.location.as_str(), c.function.as_str(), c.decisions))
            .collect();
        assert_eq!(
            closure_keys,
            vec![
                ("a.rs:1", "a", 1),
                ("a.rs:1", "a", 9),
                ("a.rs:1", "b", 2),
                ("b.rs:2", "z", 1)
            ]
        );
        let unwrap_keys: Vec<(&str, &str, bool)> = facts
            .unwrap_sites
            .iter()
            .map(|u| (u.location.as_str(), u.method.as_str(), u.result_like))
            .collect();
        assert_eq!(
            unwrap_keys,
            vec![
                ("a.rs:1", "unwrap_or_default", false),
                ("a.rs:1", "unwrap_or_default", true),
                ("a.rs:1", "unwrap_or_else", false),
                ("b.rs:2", "unwrap_or", false)
            ]
        );
        assert_eq!(
            facts
                .box_leak_sites
                .iter()
                .map(|site| site.location.as_str())
                .collect::<Vec<_>>(),
            vec!["a.rs:1", "b.rs:2"]
        );
        assert_eq!(facts.fuzz.targets, vec!["fuzz/a.rs:1", "fuzz/z.rs:2"]);
        assert!(facts.fuzz.manifest);
    }

    #[test]
    fn scope_honors_exclude_globs_and_empty_without_globs_is_not_empty() {
        let scratch = Scratch::new("sf-scope");
        write(
            &scratch,
            "src/generated/gen.rs",
            "fn g() { let _ = Box::leak(Box::new(1u8)); }\n",
        );
        let mut config = cfg();
        assert_eq!(scan(&scratch, &config, &Value::Null), SourceSnapshot::Empty);
        config.gates.coverage.exclude_globs = None;
        let facts = ready(scan(&scratch, &config, &Value::Null));
        assert_eq!(
            facts.box_leak_sites,
            vec![BoxLeakSite {
                location: "src/generated/gen.rs:1".to_string()
            }]
        );
    }

    #[test]
    fn walk_skips_forbidden_dirs_and_non_rust_files() {
        let scratch = Scratch::new("sf-skip");
        write(&scratch, "src/lib.rs", "fn ok() {}\n");
        for dir in [
            ".git",
            "target",
            "vendor",
            "tests/fixtures",
            "tests/golden",
            "examples",
            "benches",
            "src/generated",
        ] {
            write(&scratch, &format!("{dir}/bad.rs"), "fn broken( {\n");
        }
        write(
            &scratch,
            "tests/real.rs",
            "fn helper() { let _ = Box::leak(Box::new(1u8)); let c = || { if true {} }; c(); }\n",
        );
        write(&scratch, "src/note.txt", "not rust\n");
        let facts = ready(scan(&scratch, &cfg(), &Value::Null));
        assert!(facts.closures.is_empty());
        assert!(facts.unwrap_sites.is_empty());
        assert!(facts.box_leak_sites.is_empty());
        assert!(!facts.fuzz.manifest);
        assert!(facts.fuzz.targets.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn walk_skips_symlinks_and_non_regular_files() {
        use std::os::unix::fs::symlink;
        use std::os::unix::net::UnixListener;

        let scratch = Scratch::new("sf-link");
        let outside = Scratch::new("sf-outside");
        write(&scratch, "src/lib.rs", "fn ok() {}\n");
        write(
            &outside,
            "leak.rs",
            "fn hidden() { let _ = Box::leak(Box::new(1u8)); }\n",
        );
        symlink(outside.join("leak.rs"), scratch.join("src/link.rs")).expect("file symlink");
        symlink(&outside, scratch.join("src/linkdir")).expect("dir symlink");
        let socket = PathBuf::from(format!("/tmp/rt-sf-{}-fake.rs", std::process::id()));
        if socket.exists() {
            fs::remove_file(&socket).expect("remove stale socket fixture");
        }
        let listener = UnixListener::bind(&socket).expect("socket fixture");
        let facts = ready(scan(&scratch, &cfg(), &Value::Null));
        assert!(facts.box_leak_sites.is_empty());
        assert!(facts.closures.is_empty());
        drop(listener);
        fs::remove_file(&socket).expect("remove socket");
    }

    #[test]
    fn missing_root_and_unreadable_nested_dir_are_unparseable() {
        let scratch = Scratch::new("sf-errors");
        let missing = scratch.join("missing");
        let snapshot = scan(&missing, &cfg(), &Value::Null);
        match snapshot {
            SourceSnapshot::Unparseable { rel, line, message } => {
                assert_eq!(rel, ".");
                assert_eq!(line, 0);
                assert!(!message.is_empty());
            }
            other => unreachable!("expected Unparseable, got {other:?}"),
        }
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_nested_dir_names_the_relative_path() {
        use std::os::unix::fs::PermissionsExt;

        let scratch = Scratch::new("sf-readonly");
        let locked = scratch.join("src/locked");
        fs::create_dir_all(&locked).expect("dirs");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).expect("lock");
        let snapshot = scan(&scratch, &cfg(), &Value::Null);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).expect("unlock");
        match snapshot {
            SourceSnapshot::Unparseable { rel, line, message } => {
                assert_eq!(rel, "src/locked");
                assert_eq!(line, 0);
                assert!(!message.is_empty());
            }
            other => unreachable!("expected Unparseable, got {other:?}"),
        }
    }

    #[test]
    fn parse_and_read_failures_are_unparseable() {
        let scratch = Scratch::new("sf-parse");
        write(&scratch, "src/bad.rs", "fn broken( {\n");
        match scan(&scratch, &cfg(), &Value::Null) {
            SourceSnapshot::Unparseable { rel, line, message } => {
                assert_eq!(rel, "src/bad.rs");
                assert_eq!(line, 1);
                assert!(!message.is_empty());
            }
            other => unreachable!("expected Unparseable, got {other:?}"),
        }

        let scratch = Scratch::new("sf-utf8");
        write(&scratch, "src/good.rs", "fn ok() {}\n");
        fs::create_dir_all(scratch.join("src")).expect("src");
        fs::write(scratch.join("src/bad.rs"), [0xffu8, 0xff]).expect("bytes");
        match scan(&scratch, &cfg(), &Value::Null) {
            SourceSnapshot::Unparseable { rel, line, message } => {
                assert_eq!(rel, "src/bad.rs");
                assert_eq!(line, 0);
                assert!(message.contains("UTF-8"), "{message}");
            }
            other => unreachable!("expected Unparseable, got {other:?}"),
        }
    }

    #[test]
    fn test_and_fuzz_parse_failures_fail_closed() {
        let scratch = Scratch::new("sf-testbad");
        write(&scratch, "src/lib.rs", "fn ok() {}\n");
        write(&scratch, "tests/bad.rs", "fn broken( {\n");
        match scan(&scratch, &cfg(), &Value::Null) {
            SourceSnapshot::Unparseable { rel, line, .. } => {
                assert_eq!(rel, "tests/bad.rs");
                assert_eq!(line, 1);
            }
            other => unreachable!("expected Unparseable, got {other:?}"),
        }

        let scratch = Scratch::new("sf-fuzzbad");
        write(&scratch, "src/lib.rs", "fn ok() {}\n");
        write(&scratch, "fuzz/fuzz_targets/bad.rs", "fn broken( {\n");
        match scan(&scratch, &cfg(), &Value::Null) {
            SourceSnapshot::Unparseable { rel, line, .. } => {
                assert_eq!(rel, "fuzz/fuzz_targets/bad.rs");
                assert_eq!(line, 1);
            }
            other => unreachable!("expected Unparseable, got {other:?}"),
        }
    }

    #[test]
    fn empty_and_test_only_trees_are_empty() {
        let scratch = Scratch::new("sf-empty");
        assert_eq!(scan(&scratch, &cfg(), &Value::Null), SourceSnapshot::Empty);
        let scratch = Scratch::new("sf-testonly");
        write(&scratch, "tests/only.rs", "fn test_only() {}\n");
        assert_eq!(scan(&scratch, &cfg(), &Value::Null), SourceSnapshot::Empty);
    }

    const CLOSURE_SRC: &str = r#"fn outer() {
    let f = || {
        if true { }
        let g = || -> i32 {
            match 1 {
                0 => 0,
                1 => 1,
                _ => 2,
            }
        };
        g()
    };
    if false { }
    let h = || { if true { } };
    f();
    h();
    if false { }
}
fn loops() {
    let c = || {
        for _ in 0..1 {}
        while false {}
        loop { break; }
        let _ = true && false;
        let _ = true || false;
        let _ = 1 + 2;
    };
    c();
}
fn with_nested() {
    fn inner() {
        let c = || { if true { } };
    }
}
#[test]
fn test_closure() { let c = || { if true { } }; }
#[cfg(test)]
fn cfg_test_fn() { let c = || { if true { } }; }
#[cfg(test)]
mod tests { fn f() { let c = || { if true { } }; } }
#[cfg(feature = "x")]
fn feature_fn() { let c = || { if true { } }; }
impl Thing {
    fn run(&self) { let c = || { if true { } }; }
    #[test]
    fn ignored(&self) { let c = || { if true { } }; }
    #[cfg(test)]
    fn ignored_cfg(&self) { let c = || { if true { } }; }
}
trait Worker {
    fn work(&self);
    fn defaulted(&self) { let c = || { if true { } }; }
}
impl Worker for (u8, u8) {
    fn work(&self) { let c = || { if true { } }; }
}
#[cfg(test)]
impl Other {
    fn hidden(&self) { let c = || { if true { } }; }
}
#[cfg(test)]
trait Hidden {
    fn hidden(&self) { let c = || { if true { } }; }
}
mod helper {
    fn in_module() { let c = || { if true { } }; }
}
"#;

    #[test]
    fn production_closures_attribute_nested_decisions_and_skip_tests() {
        let scratch = Scratch::new("sf-closures");
        write(&scratch, "src/lib.rs", CLOSURE_SRC);
        let facts = ready(scan(&scratch, &cfg(), &Value::Null));
        let got: Vec<(&str, &str, u32)> = facts
            .closures
            .iter()
            .map(|c| (c.location.as_str(), c.function.as_str(), c.decisions))
            .collect();
        let outer = loc("src/lib.rs", CLOSURE_SRC, "fn outer() {");
        let loops = loc("src/lib.rs", CLOSURE_SRC, "fn loops() {");
        let feature = loc("src/lib.rs", CLOSURE_SRC, "fn feature_fn() {");
        let run = loc("src/lib.rs", CLOSURE_SRC, "fn run(&self)");
        let defaulted = loc("src/lib.rs", CLOSURE_SRC, "fn defaulted(&self)");
        let work = loc("src/lib.rs", CLOSURE_SRC, "fn work(&self) { let c");
        let in_module = loc("src/lib.rs", CLOSURE_SRC, "fn in_module()");
        assert_eq!(
            got,
            vec![
                (outer.as_str(), "outer", 4),
                (loops.as_str(), "loops", 5),
                (feature.as_str(), "feature_fn", 1),
                (run.as_str(), "Thing::run", 1),
                (defaulted.as_str(), "Worker::defaulted", 1),
                (work.as_str(), "work", 1),
                (in_module.as_str(), "in_module", 1),
            ]
        );
        assert!(!facts.closures.iter().any(|c| c.function == "with_nested"));
        assert!(!facts.closures.iter().any(|c| c.function == "inner"));
    }

    #[test]
    fn test_impl_type_name_and_scoped_name() {
        let path: syn::Type = syn::parse_str("path::Thing").expect("type");
        assert_eq!(impl_type_name(&path), Some("Thing".to_string()));
        let tuple: syn::Type = syn::parse_str("(u8, u8)").expect("type");
        assert_eq!(impl_type_name(&tuple), None);
        let ident = syn::parse_str::<Ident>("run").expect("ident");
        assert_eq!(
            scoped_name(&Some("Thing".to_string()), &ident),
            "Thing::run"
        );
        assert_eq!(scoped_name(&None, &ident), "run");
        assert!(is_unwrap_or("unwrap_or"));
        assert!(is_unwrap_or("unwrap_or_default"));
        assert!(is_unwrap_or("unwrap_or_else"));
        assert!(!is_unwrap_or("unwrap"));
    }

    #[test]
    fn path_and_receiver_provenance_helpers_cover_result_and_option() {
        for name in [
            "parse",
            "read",
            "read_to_string",
            "read_to_end",
            "read_exact",
            "read_dir",
            "read_line",
            "write",
            "write_all",
            "from_str",
            "from_slice",
            "from_reader",
            "from_value",
            "from_utf8",
            "open",
            "metadata",
            "canonicalize",
            "try_into",
            "try_from",
            "var",
            "var_os",
            "output",
            "status",
            "create",
        ] {
            assert!(is_result_name(name), "{name}");
        }
        for name in ["get", "first", "find", "strip_prefix", "unwrap", "leak"] {
            assert!(!is_result_name(name), "{name}");
        }
        let ok: syn::Path = syn::parse_str("Ok::<u8, ()>").expect("path");
        assert!(path_is_result(&ok));
        let err: syn::Path = syn::parse_str("std::result::Result::Err").expect("path");
        assert!(path_is_result(&err));
        let parse: syn::Path = syn::parse_str("fs::read_to_string").expect("path");
        assert!(path_is_result(&parse));
        let option: syn::Path = syn::parse_str("Option::Some").expect("path");
        assert!(!path_is_result(&option));
    }

    #[test]
    fn receiver_provenance_matches_method_call_and_call_forms() {
        let parse: Expr = syn::parse_str("x.parse::<u8>()").expect("expr");
        assert!(receiver_is_result(&parse));
        let paren: Expr = syn::parse_str("(std::fs::read_to_string(\"x\"))").expect("expr");
        assert!(receiver_is_result(&paren));
        let get: Expr = syn::parse_str("x.get(0)").expect("expr");
        assert!(!receiver_is_result(&get));
        let path: Expr = syn::parse_str("x").expect("expr");
        assert!(!receiver_is_result(&path));
        let call: Expr = syn::parse_str("std::env::var(\"X\")").expect("expr");
        assert!(receiver_is_result(&call));
        let false_call: Expr = syn::parse_str("unknown()").expect("expr");
        assert!(!receiver_is_result(&false_call));
        let closure_call: Expr = syn::parse_str("(|| 1)()").expect("expr");
        assert!(!receiver_is_result(&closure_call));
    }

    #[test]
    fn box_leak_helper_matches_only_box_path() {
        for (source, expected) in [
            ("Box::leak(x)", true),
            ("std::boxed::Box::leak(x)", true),
            ("leak(x)", false),
            ("Thing::leak(x)", false),
            ("Box::other(x)", false),
            ("f(x)", false),
            ("(|| 1)()", false),
        ] {
            let expr: Expr = syn::parse_str(source).expect("expr");
            let Expr::Call(call) = expr else {
                unreachable!("expected call: {source}");
            };
            assert_eq!(call_is_box_leak(&call.func), expected, "{source}");
        }
    }

    const UNWRAP_SRC: &str = r#"fn opts(o: Option<u8>) {
    let _ = o.unwrap_or(0);
    let _ = o.unwrap_or_default();
    let _ = o.unwrap_or_else(|| 0);
    let _ = o.get(0).unwrap_or(&0);
    let _ = [1u8].first().unwrap_or(&0);
    let _ = [1u8].iter().find(|x| **x == 1).unwrap_or(&0);
    let _ = "abc".strip_prefix("a").unwrap_or("z");
    let _ = Option::<u8>::None.unwrap_or(0);
}
fn results(o: Option<u8>) {
    let _ = "1".parse::<u8>().unwrap_or(0);
    let _ = "1".parse::<u8>().unwrap_or_default();
    let _ = "1".parse::<u8>().unwrap_or_else(|_| 0);
    let _ = std::fs::read_to_string("x").unwrap_or_default();
    let _ = std::fs::File::open("x").unwrap_or(unreachable!());
    let _ = serde_json::from_str::<u8>("1").unwrap_or(0);
    let _ = std::env::var("X").unwrap_or_default();
    let _ = Result::<u8, ()>::Ok(1).unwrap_or(0);
    let _ = Ok::<u8, ()>(1).unwrap_or(0);
    let _ = Err::<u8, ()>(()).unwrap_or(0);
    let _ = (std::fs::read_to_string("x")).unwrap_or_default();
    let _ = (|| 1)().unwrap_or(0);
    let _ = unknown().unwrap_or(0);
    let _ = o.unwrap();
}
#[cfg(test)]
fn test_unwrap() { let _ = "1".parse::<u8>().unwrap_or(0); }
"#;

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "one table asserts provenance and location of every unwrap_or* fixture"
    )]
    fn unwrap_or_sites_record_provenance_for_all_three_methods() {
        let scratch = Scratch::new("sf-unwrap");
        write(&scratch, "src/lib.rs", UNWRAP_SRC);
        write(
            &scratch,
            "tests/ignored.rs",
            "fn t() { let _ = \"1\".parse::<u8>().unwrap_or(0); }\n",
        );
        let facts = ready(scan(&scratch, &cfg(), &Value::Null));
        let got: Vec<(&str, &str, bool)> = facts
            .unwrap_sites
            .iter()
            .map(|u| (u.location.as_str(), u.method.as_str(), u.result_like))
            .collect();
        let cases = [
            ("o.unwrap_or(0)", "unwrap_or", false),
            ("o.unwrap_or_default()", "unwrap_or_default", false),
            ("o.unwrap_or_else(|| 0)", "unwrap_or_else", false),
            ("o.get(0).unwrap_or(&0)", "unwrap_or", false),
            ("[1u8].first().unwrap_or(&0)", "unwrap_or", false),
            (
                "[1u8].iter().find(|x| **x == 1).unwrap_or(&0)",
                "unwrap_or",
                false,
            ),
            ("strip_prefix(\"a\").unwrap_or(\"z\")", "unwrap_or", false),
            ("Option::<u8>::None.unwrap_or(0)", "unwrap_or", false),
            ("\"1\".parse::<u8>().unwrap_or(0)", "unwrap_or", true),
            (
                "\"1\".parse::<u8>().unwrap_or_default()",
                "unwrap_or_default",
                true,
            ),
            (
                "\"1\".parse::<u8>().unwrap_or_else(|_| 0)",
                "unwrap_or_else",
                true,
            ),
            (
                "std::fs::read_to_string(\"x\").unwrap_or_default()",
                "unwrap_or_default",
                true,
            ),
            (
                "std::fs::File::open(\"x\").unwrap_or(unreachable!())",
                "unwrap_or",
                true,
            ),
            (
                "serde_json::from_str::<u8>(\"1\").unwrap_or(0)",
                "unwrap_or",
                true,
            ),
            (
                "std::env::var(\"X\").unwrap_or_default()",
                "unwrap_or_default",
                true,
            ),
            ("Result::<u8, ()>::Ok(1).unwrap_or(0)", "unwrap_or", true),
            ("Ok::<u8, ()>(1).unwrap_or(0)", "unwrap_or", true),
            ("Err::<u8, ()>(()).unwrap_or(0)", "unwrap_or", true),
            (
                "(std::fs::read_to_string(\"x\")).unwrap_or_default()",
                "unwrap_or_default",
                true,
            ),
            ("(|| 1)().unwrap_or(0)", "unwrap_or", false),
            ("unknown().unwrap_or(0)", "unwrap_or", false),
        ];
        let mut expected: Vec<(String, &str, bool)> = cases
            .iter()
            .map(|(needle, method, result_like)| {
                (loc("src/lib.rs", UNWRAP_SRC, needle), *method, *result_like)
            })
            .collect();
        expected.sort();
        assert_eq!(got.len(), expected.len());
        for ((got_loc, method, flag), (want_loc, want_method, want_flag)) in
            got.iter().zip(&expected)
        {
            assert_eq!(*got_loc, want_loc.as_str());
            assert_eq!(*method, *want_method);
            assert_eq!(*flag, *want_flag);
        }
    }

    const LEAK_SRC: &str = r#"fn leaks() {
    let _ = Box::leak(Box::new(1u8));
    let _ = std::boxed::Box::leak(Box::new(2u8));
    let _ = leak(3);
    let _ = Thing::leak();
    let _ = Box::other();
}
#[cfg(test)]
fn test_leak() { let _ = Box::leak(Box::new(1u8)); }
#[test]
fn unit_test() { let _ = Box::leak(Box::new(1u8)); }
"#;

    #[test]
    fn box_leak_sites_are_production_only() {
        let scratch = Scratch::new("sf-leak");
        write(&scratch, "src/lib.rs", LEAK_SRC);
        write(
            &scratch,
            "tests/ignored.rs",
            "fn t() { let _ = Box::leak(Box::new(1)); }\n",
        );
        let facts = ready(scan(&scratch, &cfg(), &Value::Null));
        let got: Vec<&str> = facts
            .box_leak_sites
            .iter()
            .map(|site| site.location.as_str())
            .collect();
        assert_eq!(
            got,
            vec![
                loc("src/lib.rs", LEAK_SRC, "Box::new(1u8)"),
                loc("src/lib.rs", LEAK_SRC, "Box::new(2u8)"),
            ]
        );
    }

    #[test]
    fn kit_self_scan_has_no_parse_failure_and_no_production_box_leak() {
        let cfg: TopsConfig =
            serde_saphyr::from_str(include_str!("../../../rust-tops.yaml")).expect("kit config");
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let snapshot = scan(dir, &cfg, &Value::Null);
        let SourceSnapshot::Ready(facts) = snapshot else {
            unreachable!("kit source did not scan: {snapshot:?}");
        };
        assert!(
            facts.box_leak_sites.is_empty(),
            "kit production Box::leak sites: {:?}",
            facts.box_leak_sites
        );
        assert!(
            !facts.unwrap_sites.is_empty(),
            "kit has production unwrap_or sites"
        );
        assert!(
            !facts.closures.is_empty(),
            "kit has production closure facts"
        );
    }

    const FUZZ_TWO: &str =
        "fn ignored() {}\nprintln!(\"x\");\nfuzz_target!(|data: &[u8]| { let _ = data; });\n";

    #[test]
    fn fuzz_scans_targets_and_manifest_presence() {
        let scratch = Scratch::new("sf-fuzz");
        write(&scratch, "src/lib.rs", "fn ok() {}\n");
        write(
            &scratch,
            "fuzz/fuzz_targets/one.rs",
            "fuzz_target!(|data: &[u8]| { let _ = data; });\n",
        );
        write(&scratch, "fuzz/fuzz_targets/two.rs", FUZZ_TWO);
        let facts = ready(scan(&scratch, &cfg(), &Value::Null));
        assert!(!facts.fuzz.manifest);
        assert_eq!(
            facts.fuzz.targets,
            vec![
                "fuzz/fuzz_targets/one.rs:1".to_string(),
                format!(
                    "fuzz/fuzz_targets/two.rs:{}",
                    line_of(FUZZ_TWO, "fuzz_target!")
                ),
            ]
        );
        write(&scratch, "fuzz/Cargo.toml", "[package]\nname = \"fuzz\"\n");
        let facts = ready(scan(&scratch, &cfg(), &Value::Null));
        assert!(facts.fuzz.manifest);
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_fuzz_manifest_is_not_a_manifest() {
        use std::os::unix::fs::symlink;

        let scratch = Scratch::new("sf-fuzzlink");
        let outside = Scratch::new("sf-fuzzout");
        write(&scratch, "src/lib.rs", "fn ok() {}\n");
        write(&outside, "Cargo.toml", "[package]\n");
        fs::create_dir_all(scratch.join("fuzz")).expect("fuzz dir");
        symlink(outside.join("Cargo.toml"), scratch.join("fuzz/Cargo.toml"))
            .expect("manifest link");
        let facts = ready(scan(&scratch, &cfg(), &Value::Null));
        assert!(!facts.fuzz.manifest);
    }

    #[test]
    fn dir_prefix_and_repo_rel_helpers_cover_both_shapes() {
        let scratch = Scratch::new("sf-prefix");
        let root = scratch.join("crates/demo");
        fs::create_dir_all(&root).expect("root");
        assert_eq!(dir_prefix(&scratch, &root), "crates/demo");
        assert_eq!(dir_prefix(&scratch, Path::new("/elsewhere/demo")), "");
        let missing = scratch.join("missing");
        assert_eq!(dir_prefix(&missing, &missing.join("sub")), "sub");
        assert_eq!(repo_rel("", "src/lib.rs"), "src/lib.rs");
        assert_eq!(
            repo_rel("crates/demo", "src/lib.rs"),
            "crates/demo/src/lib.rs"
        );
    }
}
