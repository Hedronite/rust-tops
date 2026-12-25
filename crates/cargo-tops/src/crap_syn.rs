//! Native `syn` CRAP engine for Protocol 2.0 (`docs/CRAP-STUDY.md`).
//!
//! Counts cyclomatic complexity from production Rust ASTs, joins each
//! function span to LCOV line coverage through `Scope::production`, and writes
//! a canonical fixed-point `crap.json` report.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use syn::visit::{self, Visit};
use syn::{
    Arm, Attribute, BinOp, Block, ExprBinary, ExprClosure, ExprForLoop, ExprIf, ExprLoop, ExprTry,
    ExprWhile, ImplItemFn, ItemFn, ItemImpl, ItemMod, ItemTrait, Pat, Signature, TraitItemFn,
};

use crate::patch_coverage::parse_lcov;
use crate::scope::{self, Scope};

/// Protocol version stamped into the native CRAP report.
pub(crate) const CRAP_VERSION: &str = "2.0.0";
const GENERATOR: &str = concat!("cargo-tops ", env!("CARGO_PKG_VERSION"));
/// What judged the native CRAP report: the `report.json` row's version.
pub(crate) const JUDGE: &str = GENERATOR;
const TEMP_ATTEMPTS: u32 = 64;
type LcovMap = BTreeMap<String, BTreeMap<u64, bool>>;

/// One production function's native CRAP measurement.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct CrapEntry {
    /// Path relative to the gate directory, with `/` separators.
    pub(crate) file: String,
    /// Function name: free function, `Type::method`, or `Trait::method`.
    pub(crate) function: String,
    /// 1-based first line of the function signature.
    pub(crate) line: u64,
    /// Native `syn` cyclomatic complexity.
    pub(crate) cyclomatic: f64,
    /// Line coverage percent over the function span.
    pub(crate) coverage: f64,
    /// CRAP score: `CC^2 * (1 - cov/100)^3 + CC`.
    pub(crate) crap: f64,
    /// Decisions inside closures attributed to this function.
    pub(crate) closures: u32,
    /// `?` operators counted at weight `0.0`.
    pub(crate) tries: u32,
}

/// Analyze production Rust sources under `dir` against `lcov_path`.
///
/// # Errors
///
/// Returns an error when the LCOV file is unreadable, empty or malformed, or
/// when a production source file is unreadable, not UTF-8, or fails to parse.
pub(crate) fn analyze_project(
    dir: &Path,
    crate_name: &str,
    globs: &[String],
    lcov_path: &Path,
) -> Result<Vec<CrapEntry>, String> {
    let lcov = read_lcov(lcov_path)?;
    let root = scope::crate_root(dir, crate_name);
    let scope = Scope::new(dir, &root, globs);
    let coverage = scoped_lcov(&scope, &lcov);
    let files = walk_sources(&scope, dir)?;
    let mut entries = Vec::new();
    for file in &files {
        entries.extend(analyze_file(file, &coverage)?);
    }
    Ok(entries)
}

/// Render the canonical `crap.json` text sorted by file, function and line.
///
/// # Errors
///
/// Returns an error when the canonical report cannot be serialized to JSON.
pub(crate) fn render_json(entries: &[CrapEntry]) -> Result<String, String> {
    let mut rows: Vec<&CrapEntry> = entries.iter().collect();
    rows.sort_by(|left, right| {
        left.file
            .cmp(&right.file)
            .then_with(|| left.function.cmp(&right.function))
            .then_with(|| left.line.cmp(&right.line))
    });
    let envelope = Envelope {
        version: CRAP_VERSION,
        generator: GENERATOR,
        entries: rows,
    };
    let mut text = serde_json::to_string_pretty(&envelope).map_err(|err| err.to_string())?;
    text.push('\n');
    Ok(text)
}

/// Write canonical `crap.json` to `path` with an atomic symlink-safe replace.
///
/// # Errors
///
/// Returns an error when rendering fails, the target is not a regular file, or
/// the temp file cannot be created, written or renamed into place.
pub(crate) fn write_report(path: &Path, entries: &[CrapEntry]) -> Result<(), String> {
    let text = render_json(entries)?;
    check_target(path)?;
    let (temp, mut file) = create_temp(path)?;
    let written = file.write_all(text.as_bytes()).and_then(|()| file.flush());
    drop(file);
    let result = written
        .map_err(|err| format!("{}: {err}", temp.display()))
        .and_then(|()| fs::rename(&temp, path).map_err(|err| format!("{}: {err}", path.display())));
    remove_temp_on_err(&temp, result)
}

#[derive(Serialize)]
struct Envelope<'a> {
    version: &'static str,
    generator: &'static str,
    entries: Vec<&'a CrapEntry>,
}

fn read_lcov(path: &Path) -> Result<LcovMap, String> {
    let text = fs::read_to_string(path).map_err(|err| format!("lcov {}: {err}", path.display()))?;
    if text.trim().is_empty() {
        return Err(format!("lcov {} is empty", path.display()));
    }
    let parsed = parse_lcov(&text).map_err(|err| format!("lcov {}: {err}", path.display()))?;
    if parsed.is_empty() {
        return Err(format!("lcov {} has no SF records", path.display()));
    }
    Ok(parsed)
}

fn scoped_lcov(scope: &Scope, raw: &LcovMap) -> LcovMap {
    let mut out = LcovMap::new();
    for (file, lines) in raw {
        let Some(rel) = scope.production(file) else {
            continue;
        };
        let slot = out.entry(rel).or_default();
        for (line, covered) in lines {
            slot.entry(*line)
                .and_modify(|old| *old |= covered)
                .or_insert(*covered);
        }
    }
    out
}

struct SourceFile {
    crate_rel: String,
    display: String,
    path: PathBuf,
}

fn walk_sources(scope: &Scope, dir: &Path) -> Result<Vec<SourceFile>, String> {
    let base = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let mut paths = Vec::new();
    walk_dir(scope.root(), &mut paths)?;
    let mut files = Vec::new();
    for path in paths {
        let text = path.to_string_lossy().replace('\\', "/");
        let Some(crate_rel) = scope.production(&text) else {
            continue;
        };
        let abs = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        let display = abs
            .strip_prefix(&base)
            .map(|path| path.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|_| abs.to_string_lossy().replace('\\', "/"));
        files.push(SourceFile {
            crate_rel,
            display,
            path,
        });
    }
    files.sort_by(|left, right| left.crate_rel.cmp(&right.crate_rel));
    Ok(files)
}

fn walk_dir(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let mut children = Vec::new();
    for entry in fs::read_dir(dir).map_err(|err| format!("{}: {err}", dir.display()))? {
        children.push(
            entry
                .map_err(|err| format!("{}: {err}", dir.display()))?
                .path(),
        );
    }
    children.sort();
    for child in children {
        visit_path(&child, out)?;
    }
    Ok(())
}

fn visit_path(path: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let meta = fs::symlink_metadata(path).map_err(|err| format!("{}: {err}", path.display()))?;
    if meta.file_type().is_symlink() {
        return Ok(());
    }
    if meta.file_type().is_dir() {
        return visit_dir(path, out);
    }
    if meta.file_type().is_file() && path.extension().is_some_and(|ext| ext == "rs") {
        out.push(path.to_path_buf());
    }
    Ok(())
}

fn visit_dir(path: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let name = path.file_name().and_then(OsStr::to_str);
    if matches!(
        name,
        Some(".git" | "target" | "vendor" | "tests" | "benches" | "examples")
    ) {
        return Ok(());
    }
    walk_dir(path, out)
}

fn analyze_file(file: &SourceFile, coverage: &LcovMap) -> Result<Vec<CrapEntry>, String> {
    let source =
        fs::read_to_string(&file.path).map_err(|err| format!("{}: {err}", file.display))?;
    let functions = scan_functions(&file.display, &source)?;
    let lines = coverage.get(&file.crate_rel);
    Ok(functions
        .into_iter()
        .map(|raw| raw.entry(&file.display, lines))
        .collect())
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RawFunction {
    function: String,
    start_line: u64,
    end_line: u64,
    cyclomatic: u32,
    closures: u32,
    tries: u32,
}

impl RawFunction {
    fn entry(self, file: &str, lines: Option<&BTreeMap<u64, bool>>) -> CrapEntry {
        let cc = f64::from(self.cyclomatic);
        let coverage = coverage_pct(lines, self.start_line, self.end_line);
        CrapEntry {
            file: file.to_string(),
            function: self.function,
            line: self.start_line,
            cyclomatic: cc,
            coverage,
            crap: crap_score(cc, coverage),
            closures: self.closures,
            tries: self.tries,
        }
    }
}

fn coverage_pct(lines: Option<&BTreeMap<u64, bool>>, start: u64, end: u64) -> f64 {
    let Some(lines) = lines else {
        return 0.0;
    };
    let range = start..=end;
    let total = lines.range(range.clone()).count();
    if total == 0 {
        return 100.0;
    }
    let hit = lines.range(range).filter(|(_, covered)| **covered).count();
    hit as f64 * 100.0 / total as f64
}

fn crap_score(cyclomatic: f64, coverage: f64) -> f64 {
    let missed = 1.0 - coverage / 100.0;
    cyclomatic.powi(2) * missed.powi(3) + cyclomatic
}

fn scan_functions(label: &str, source: &str) -> Result<Vec<RawFunction>, String> {
    let syntax = syn::parse_file(source).map_err(|err| format!("{label}: {err}"))?;
    let mut visitor = FunctionVisitor {
        out: Vec::new(),
        impl_type: None,
    };
    visitor.visit_file(&syntax);
    Ok(visitor.out)
}

struct FunctionVisitor {
    out: Vec<RawFunction>,
    impl_type: Option<String>,
}

impl<'ast> Visit<'ast> for FunctionVisitor {
    fn visit_item_fn(&mut self, node: &'ast ItemFn) {
        self.record(&node.attrs, &node.sig, &node.block);
    }

    fn visit_impl_item_fn(&mut self, node: &'ast ImplItemFn) {
        self.record(&node.attrs, &node.sig, &node.block);
    }

    fn visit_trait_item_fn(&mut self, node: &'ast TraitItemFn) {
        if let Some(block) = &node.default {
            self.record(&node.attrs, &node.sig, block);
        }
    }

    fn visit_item_impl(&mut self, node: &'ast ItemImpl) {
        if is_cfg_test(&node.attrs) || is_cfg_kani(&node.attrs) {
            return;
        }
        let previous = self.impl_type.take();
        self.impl_type = match &*node.self_ty {
            syn::Type::Path(path) => path
                .path
                .segments
                .last()
                .map(|segment| segment.ident.to_string()),
            _ => None,
        };
        visit::visit_item_impl(self, node);
        self.impl_type = previous;
    }

    fn visit_item_trait(&mut self, node: &'ast ItemTrait) {
        if is_cfg_test(&node.attrs) || is_cfg_kani(&node.attrs) {
            return;
        }
        let previous = self.impl_type.take();
        self.impl_type = Some(node.ident.to_string());
        visit::visit_item_trait(self, node);
        self.impl_type = previous;
    }

    fn visit_item_mod(&mut self, node: &'ast ItemMod) {
        if !is_cfg_test(&node.attrs) && !is_cfg_kani(&node.attrs) {
            visit::visit_item_mod(self, node);
        }
    }
}

impl FunctionVisitor {
    fn record(&mut self, attrs: &[Attribute], sig: &Signature, block: &Block) {
        if skips_function(attrs) {
            return;
        }
        let function = match &self.impl_type {
            Some(ty) => format!("{ty}::{}", sig.ident),
            None => sig.ident.to_string(),
        };
        let mut counter = CcCounter::default();
        counter.visit_block(block);
        self.out.push(RawFunction {
            function,
            start_line: sig.fn_token.span.start().line as u64,
            end_line: block.brace_token.span.close().end().line as u64,
            cyclomatic: 1 + counter.decisions,
            closures: counter.closures,
            tries: counter.tries,
        });
    }
}

fn is_cfg_test(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| {
        attr.path().is_ident("cfg") && attr.parse_args::<syn::Ident>().is_ok_and(|id| id == "test")
    })
}

fn is_cfg_kani(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| {
        attr.path().is_ident("cfg") && attr.parse_args::<syn::Ident>().is_ok_and(|id| id == "kani")
    })
}

fn is_kani_proof_attr(attr: &Attribute) -> bool {
    attr.path()
        .segments
        .iter()
        .map(|segment| segment.ident.to_string())
        .collect::<Vec<_>>()
        .join("::")
        == "kani::proof"
}

pub(crate) fn skips_function(attrs: &[Attribute]) -> bool {
    is_cfg_test(attrs)
        || is_cfg_kani(attrs)
        || attrs
            .iter()
            .any(|attr| attr.path().is_ident("test") || is_kani_proof_attr(attr))
}

#[derive(Default)]
struct CcCounter {
    decisions: u32,
    closures: u32,
    tries: u32,
    depth: u32,
}

impl CcCounter {
    fn bump(&mut self) {
        self.decisions = self.decisions.saturating_add(1);
        if self.depth > 0 {
            self.closures = self.closures.saturating_add(1);
        }
    }
}

impl<'ast> Visit<'ast> for CcCounter {
    fn visit_expr_if(&mut self, node: &'ast ExprIf) {
        self.bump();
        visit::visit_expr_if(self, node);
    }

    fn visit_expr_for_loop(&mut self, node: &'ast ExprForLoop) {
        self.bump();
        visit::visit_expr_for_loop(self, node);
    }

    fn visit_expr_while(&mut self, node: &'ast ExprWhile) {
        self.bump();
        visit::visit_expr_while(self, node);
    }

    fn visit_expr_loop(&mut self, node: &'ast ExprLoop) {
        self.bump();
        visit::visit_expr_loop(self, node);
    }

    fn visit_arm(&mut self, node: &'ast Arm) {
        if !matches!(&node.pat, Pat::Wild(wild) if wild.attrs.is_empty()) {
            self.bump();
        }
        visit::visit_arm(self, node);
    }

    fn visit_expr_binary(&mut self, node: &'ast ExprBinary) {
        if matches!(node.op, BinOp::And(_) | BinOp::Or(_)) {
            self.bump();
        }
        visit::visit_expr_binary(self, node);
    }

    fn visit_expr_try(&mut self, node: &'ast ExprTry) {
        self.tries = self.tries.saturating_add(1);
        visit::visit_expr_try(self, node);
    }

    fn visit_expr_closure(&mut self, node: &'ast ExprClosure) {
        self.depth = self.depth.saturating_add(1);
        visit::visit_expr_closure(self, node);
        self.depth = self.depth.saturating_sub(1);
    }

    fn visit_item(&mut self, _node: &'ast syn::Item) {}
}

fn check_target(path: &Path) -> Result<(), String> {
    if let Ok(meta) = fs::symlink_metadata(path) {
        if !meta.file_type().is_file() {
            return Err(format!(
                "refusing to replace {}: not a regular file",
                path.display()
            ));
        }
    }
    Ok(())
}

fn create_temp(target: &Path) -> Result<(PathBuf, fs::File), String> {
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|err| format!("{}: {err}", parent.display()))?;
    for attempt in 0..TEMP_ATTEMPTS {
        let candidate = temp_path(target, attempt);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => return Ok((candidate, file)),
            Err(err) => {
                if err.kind() != io::ErrorKind::AlreadyExists {
                    return Err(format!("{}: {err}", candidate.display()));
                }
            }
        }
    }
    Err(format!("{}: no free temp name", target.display()))
}

fn temp_path(target: &Path, attempt: u32) -> PathBuf {
    let name = target
        .file_name()
        .and_then(OsStr::to_str)
        .unwrap_or("crap.json");
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    parent.join(format!(".{name}.tmp-{}-{attempt}", std::process::id()))
}

fn remove_temp_on_err(temp: &Path, result: Result<(), String>) -> Result<(), String> {
    if result.is_err() {
        drop(fs::remove_file(temp));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::{
        analyze_project, coverage_pct, crap_score, create_temp, read_lcov, remove_temp_on_err,
        render_json, scan_functions, temp_path, walk_sources, write_report, CrapEntry, RawFunction,
        TEMP_ATTEMPTS,
    };
    use crate::crap_ratchet::production_scores;
    use crate::scope::Scope;
    use crate::scratch::Scratch;
    use std::collections::BTreeMap;
    use std::fs;
    use std::path::{Path, PathBuf};

    fn fixture(label: &str, files: &[(&str, &str)], lcov: &str) -> (Scratch, PathBuf) {
        let dir = Scratch::temp(label).expect("scratch");
        fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        )
        .expect("manifest");
        for (rel, body) in files {
            let path = dir.join(rel);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).expect("parent");
            }
            fs::write(path, body).expect("write");
        }
        let lcov_path = dir.join("lcov.info");
        fs::write(&lcov_path, lcov).expect("lcov");
        (dir, lcov_path)
    }

    fn shape(row: &RawFunction) -> (u32, u32, u32) {
        (row.cyclomatic, row.closures, row.tries)
    }

    #[test]
    fn counts_every_normative_decision() {
        let src = "fn plain() {}\n\
fn branches(a: bool, b: bool) { if a {} else if b {} }\n\
fn loops(xs: &[u8]) { for _ in xs {} while false {} loop { break; } }\n\
fn ops(a: bool, b: bool, c: bool) { let _ = a && b || c; }\n\
fn arms(x: u8, a: bool) -> u8 { match x { 0 => 1, 1 => 2, _ if a => 3, _ => 4 } }\n\
fn closure(a: bool, b: bool) -> bool { let inner = |x: bool| { let nested = |y: bool| y && x; nested(a) || (b && a) }; inner(a) }\n\
fn after(a: bool) { if a {} }\n\
fn question() -> Result<(), ()> { let x: Result<(), ()> = Ok(()); x?; Ok(()) }\n";
        let rows = scan_functions("src/count.rs", src).expect("parse");
        let cases = [
            ("plain", (1, 0, 0)),
            ("branches", (3, 0, 0)),
            ("loops", (4, 0, 0)),
            ("ops", (3, 0, 0)),
            ("arms", (4, 0, 0)),
            ("closure", (4, 3, 0)),
            ("after", (2, 0, 0)),
            ("question", (1, 0, 1)),
        ];
        for (name, expected) in cases {
            let row = rows.iter().find(|row| row.function == name).expect(name);
            assert_eq!(shape(row), expected, "{name}");
        }
    }

    #[test]
    fn names_methods_trait_defaults_and_skips_tests_and_nesting() {
        let src = "#[test]\nfn tested() {}\n\
#[cfg(test)]\nfn cfg_fn() {}\n\
#[cfg(unix)]\nfn cfg_other() {}\n\
#[cfg(test)]\nmod tests { fn hidden() {} }\n\
mod inner { fn free() {} }\n\
struct S;\nimpl S { fn method(&self) {} }\n\
trait T { fn defaulted(&self) {} fn declared(&self); }\n\
fn outer() {\n    fn nested() {}\n}\n";
        let rows = scan_functions("src/names.rs", src).expect("parse");
        let mut names: Vec<&str> = rows.iter().map(|row| row.function.as_str()).collect();
        names.sort_unstable();
        assert_eq!(
            names,
            ["S::method", "T::defaulted", "cfg_other", "free", "outer"]
        );
        let outer = rows
            .iter()
            .find(|row| row.function == "outer")
            .expect("outer");
        assert_eq!((outer.start_line, outer.end_line), (13, 15));
    }

    #[test]
    fn cfg_kani_modules_items_and_proofs_are_not_scored() {
        let src = "#[cfg(kani)]\nmod kani_proofs {\n    #[kani::proof]\n    #[kani::unwind(12)]\n    fn proof() { if true {} }\n    fn helper() {}\n}\n#[kani::proof]\nfn top_proof() { while false {} }\n#[cfg(kani)]\nfn hidden() {}\n#[cfg(kani)]\nimpl S { fn hidden_method(&self) {} }\n#[cfg(kani)]\ntrait T { fn hidden_default(&self) {} }\nfn kept() {}\n";
        let rows = scan_functions("src/kani.rs", src).expect("parse");
        let names: Vec<&str> = rows.iter().map(|row| row.function.as_str()).collect();
        assert_eq!(names, ["kept"]);

        let (dir, lcov_path) = fixture(
            "crap-syn-kani",
            &[
                ("src/lib.rs", "fn kept() {}\n"),
                (
                    "src/kani_proofs.rs",
                    "#[kani::proof]\n#[kani::unwind(12)]\nfn proof() { if true {} }\n",
                ),
            ],
            "SF:src/lib.rs\nDA:1,1\nend_of_record\n",
        );
        let entries = analyze_project(&dir, "fixture", &[], &lcov_path).expect("analyze");
        let names: Vec<&str> = entries
            .iter()
            .map(|entry| entry.function.as_str())
            .collect();
        assert_eq!(names, ["kept"]);
    }

    #[test]
    fn lcov_join_filters_scope_and_computes_coverage() {
        let body = "fn covered(a: bool) -> bool {\n    if a { true } else { false }\n}\n\n\
fn half(a: bool) -> bool {\n    if a {\n        true\n    } else {\n        false\n    }\n}\n";
        let (dir, lcov_path) = fixture(
            "crap-syn-join",
            &[
                ("src/lib.rs", body),
                ("src/uncovered.rs", "fn absent() -> bool { true }\n"),
                ("src/generated/bad.rs", "fn broken( {"),
                ("tests/bad.rs", "fn broken( {"),
            ],
            "SF:src/lib.rs\nDA:1,1\nDA:2,1\nDA:3,1\nDA:6,1\nDA:10,0\nend_of_record\n\
SF:./src/lib.rs\nDA:6,0\nend_of_record\n",
        );
        let globs = vec!["src/generated/**".to_string()];
        let entries =
            analyze_project(&dir, "fixture", &globs, &lcov_path).expect("analyze fixture");
        assert_eq!(entries.len(), 3, "{entries:?}");
        let get = |name: &str| entries.iter().find(|e| e.function == name).expect(name);
        let covered = get("covered");
        assert_eq!((covered.file.as_str(), covered.line), ("src/lib.rs", 1));
        assert_eq!(
            (covered.cyclomatic, covered.coverage, covered.crap),
            (2.0, 100.0, 2.0)
        );
        let half = get("half");
        assert_eq!((half.line, half.cyclomatic), (5, 2.0));
        assert!((half.coverage - 50.0).abs() < 1e-9, "{}", half.coverage);
        assert!((half.crap - 2.5).abs() < 1e-9, "{}", half.crap);
        let absent = get("absent");
        assert_eq!((absent.coverage, absent.crap), (0.0, 2.0));
        let json = render_json(&entries).expect("render");
        let scope = Scope::new(&dir, &dir, &globs);
        let scores = production_scores(&json, &scope).expect("scores");
        assert_eq!(scores.len(), entries.len());
        for score in &scores {
            assert!(entries.iter().any(|e| e.file == score.file
                && e.function == score.function
                && (e.crap - score.crap).abs() < 1e-12));
        }
    }

    #[test]
    fn coverage_edges_and_formula_values() {
        let lines = BTreeMap::from([(1, false), (2, true), (3, false)]);
        assert_eq!(coverage_pct(None, 1, 3), 0.0);
        assert_eq!(coverage_pct(Some(&lines), 5, 7), 100.0);
        assert!((coverage_pct(Some(&lines), 1, 3) - 100.0 / 3.0).abs() < 1e-9);
        assert_eq!(crap_score(1.0, 100.0), 1.0);
        assert_eq!(crap_score(4.0, 50.0), 6.0);
        assert_eq!(crap_score(2.0, 0.0), 6.0);
    }

    #[test]
    fn bad_lcov_and_bad_sources_fail_closed() {
        let scratch = Scratch::temp("crap-syn-bad").expect("scratch");
        let missing = scratch.join("missing.info");
        let err = read_lcov(&missing).expect_err("missing");
        assert!(err.contains("missing.info"), "{err}");
        let empty = scratch.join("empty.info");
        fs::write(&empty, " \n").expect("empty");
        assert!(read_lcov(&empty).expect_err("empty").contains("is empty"));
        let bad = scratch.join("bad.info");
        fs::write(&bad, "SF:src/lib.rs\n").expect("bad");
        assert!(read_lcov(&bad)
            .expect_err("malformed")
            .contains("end_of_record"));
        let none = scratch.join("none.info");
        fs::write(&none, "TN:\n").expect("none");
        assert!(read_lcov(&none)
            .expect_err("no records")
            .contains("no SF records"));

        let (dir, lcov_path) = fixture(
            "crap-syn-bad-src",
            &[("src/good.rs", "pub fn ok() {}\n")],
            "SF:src/good.rs\nDA:1,1\nend_of_record\n",
        );
        fs::write(dir.join("src/broken.rs"), "fn broken( {").expect("broken");
        let err = analyze_project(&dir, "fixture", &[], &lcov_path).expect_err("parse");
        assert!(err.contains("src/broken.rs"), "{err}");
        fs::remove_file(dir.join("src/broken.rs")).expect("remove");
        fs::write(dir.join("src/broken.rs"), vec![0xffu8]).expect("utf8");
        let err = analyze_project(&dir, "fixture", &[], &lcov_path).expect_err("utf8");
        assert!(err.contains("src/broken.rs"), "{err}");
    }

    fn entry(file: &str, function: &str, line: u64, crap: f64) -> CrapEntry {
        CrapEntry {
            file: file.into(),
            function: function.into(),
            line,
            cyclomatic: 1.0,
            coverage: 100.0,
            crap,
            closures: 0,
            tries: 0,
        }
    }

    #[test]
    fn report_is_canonical_fixed_point_and_nonempty() {
        let scratch = Scratch::temp("crap-syn-write").expect("scratch");
        let path = scratch.join("nested/crap.json");
        let entries = vec![
            entry("b.rs", "z", 2, 2.0),
            entry("a.rs", "m", 1, 1.5),
            entry("a.rs", "a", 3, 1.0),
        ];
        write_report(&path, &entries).expect("write");
        let first = fs::read_to_string(&path).expect("read");
        assert!(first.ends_with('\n'));
        let value: serde_json::Value = serde_json::from_str(&first).expect("json");
        assert_eq!(
            value.get("version").and_then(serde_json::Value::as_str),
            Some("2.0.0")
        );
        assert!(value
            .get("generator")
            .and_then(serde_json::Value::as_str)
            .is_some_and(|text| text.starts_with("cargo-tops ")));
        let raw_entries = value.get("entries").cloned().expect("entries");
        let parsed: Vec<CrapEntry> = serde_json::from_value(raw_entries).expect("entries");
        let names: Vec<&str> = parsed.iter().map(|item| item.function.as_str()).collect();
        assert_eq!(names, ["a", "m", "z"]);
        assert_eq!(render_json(&parsed).expect("render"), first);
        write_report(&path, &parsed).expect("rewrite");
        assert_eq!(fs::read_to_string(&path).expect("read"), first);
        write_report(&path, &[]).expect("empty");
        let empty = fs::read_to_string(&path).expect("read");
        assert!(empty.contains("\"entries\": []"), "{empty}");
    }

    #[test]
    fn atomic_writer_replaces_and_retries_temp_names() {
        let scratch = Scratch::temp("crap-syn-atomic").expect("scratch");
        let dir = scratch.join("out");
        fs::create_dir_all(&dir).expect("dir");
        let target = dir.join("crap.json");
        assert!(temp_path(&target, 0).starts_with(&dir));
        fs::write(&target, "old").expect("old");
        write_report(&target, &[]).expect("replace");
        assert!(fs::read_to_string(&target).expect("read").starts_with('{'));

        let first = temp_path(&target, 0);
        fs::write(&first, "keep").expect("collision");
        write_report(&target, &[]).expect("retry");
        assert_eq!(fs::read_to_string(&first).expect("keep"), "keep");
        fs::remove_file(&first).expect("remove collision");
        for attempt in 0..TEMP_ATTEMPTS {
            fs::write(temp_path(&target, attempt), "held").expect("held");
        }
        let err = write_report(&target, &[]).expect_err("exhausted");
        assert!(err.contains("no free temp name"), "{err}");
        for attempt in 0..TEMP_ATTEMPTS {
            fs::remove_file(temp_path(&target, attempt)).expect("cleanup temp");
        }
    }

    #[cfg(unix)]
    #[test]
    fn create_temp_surfaces_open_errors_other_than_collisions() {
        use std::os::unix::fs::PermissionsExt;
        let scratch = Scratch::temp("crap-syn-perm").expect("scratch");
        let dir = scratch.join("readonly");
        fs::create_dir(&dir).expect("dir");
        let target = dir.join("crap.json");
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).expect("chmod");
        let err = write_report(&target, &[]).expect_err("permission");
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).expect("restore");
        assert!(!err.contains("no free temp name"), "{err}");
        assert!(err.contains("crap.json"), "{err}");
    }

    #[test]
    fn atomic_writer_refuses_non_regular_targets() {
        let scratch = Scratch::temp("crap-syn-targets").expect("scratch");
        let dir = scratch.join("out");
        fs::create_dir_all(&dir).expect("dir");
        let target = dir.join("crap.json");
        write_report(&target, &[]).expect("write");
        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let real = dir.join("real.json");
            fs::write(&real, "real").expect("real");
            let link = dir.join("link.json");
            symlink(&real, &link).expect("symlink");
            let err = write_report(&link, &[]).expect_err("symlink");
            assert!(err.contains("not a regular file"), "{err}");
            assert_eq!(fs::read_to_string(&real).expect("real"), "real");
        }
        let adir = dir.join("adir");
        fs::create_dir(&adir).expect("adir");
        let err = write_report(&adir, &[]).expect_err("dir");
        assert!(err.contains("not a regular file"), "{err}");
        let err = write_report(&target.join("child"), &[]).expect_err("notdir");
        assert!(!err.is_empty());

        let temp = dir.join("cleanme");
        fs::write(&temp, "gone").expect("temp");
        assert_eq!(
            remove_temp_on_err(&temp, Err("boom".into())).expect_err("err"),
            "boom"
        );
        assert!(!temp.exists());
        let (temp, file) = create_temp(&target).expect("create temp");
        drop(file);
        assert!(remove_temp_on_err(&temp, Ok(())).is_ok());
        assert!(temp.exists());
        fs::remove_file(temp).expect("cleanup");
    }

    #[test]
    fn kit_production_scan_has_only_run_project_over_six() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let globs = vec!["src/generated/**".to_string()];
        let scope = Scope::new(root, root, &globs);
        let files = walk_sources(&scope, root).expect("walk");
        assert!(files.len() >= 50, "{}", files.len());
        let mut lcov = String::new();
        for file in &files {
            let lines = fs::read_to_string(&file.path)
                .expect("source")
                .lines()
                .count();
            lcov.push_str(&format!("SF:{}\n", file.display));
            for line in 1..=lines {
                lcov.push_str(&format!("DA:{line},1\n"));
            }
            lcov.push_str("end_of_record\n");
        }
        let scratch = Scratch::temp("crap-syn-kit").expect("scratch");
        let lcov_path = scratch.join("lcov.info");
        fs::write(&lcov_path, lcov).expect("lcov");
        let entries = analyze_project(root, "cargo-tops", &globs, &lcov_path).expect("scan");
        let over: Vec<&CrapEntry> = entries.iter().filter(|item| item.crap > 6.0).collect();
        assert_eq!(over.len(), 1, "{over:?}");
        assert_eq!(
            over.first()
                .map(|item| (item.file.as_str(), item.function.as_str())),
            Some(("src/main.rs", "run_project"))
        );
    }
}
