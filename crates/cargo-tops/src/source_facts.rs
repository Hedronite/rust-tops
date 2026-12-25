//! Read-only Rust source facts for the `laws` layer.
//!
//! One walk of the crate's source tree parses each relevant `.rs` file once
//! with `syn`, classifies it as production, test, or fuzz, and records the
//! facts the source-backed laws need. Any parse failure in scope makes the
//! whole snapshot unparseable, never a pass. Paths in the snapshot are
//! repo-relative `path:line` strings; no host path is recorded.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use proc_macro2::{TokenStream, TokenTree};
use serde_json::Value;
use syn::spanned::Spanned;
use syn::visit::{self, Visit};
use syn::{
    Attribute, BinOp, Expr, ExprCall, ExprClosure, ExprIf, ExprMethodCall, ExprPath, FnArg, Ident,
    ImplItemFn, Item, ItemEnum, ItemFn, ItemImpl, ItemMod, ItemStruct, ItemTrait, Lit, LitStr,
    Macro, Meta, Pat, Signature, TraitItemFn, Type, Visibility,
};

use crate::config::TopsConfig;
use crate::scope::{self, Scope};

/// `cases.json` reason code for a source file that did not parse.
pub(crate) const SOURCE_UNPARSEABLE: &str = "source_unparseable";

/// The result of scanning one crate's source tree once.
#[derive(Debug, PartialEq, Eq)]
#[expect(
    clippy::large_enum_variant,
    reason = "Ready carries the one scanned fact set; boxing adds indirection at every reader"
)]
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

/// One production source comment, with its repo-relative start line.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct CommentFact {
    pub(crate) location: String,
    pub(crate) text: String,
}

/// One crate-public API item and the facts H-14, H-15 and H-20 ask of it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct PublicApiItem {
    pub(crate) location: String,
    pub(crate) name: String,
    pub(crate) is_function: bool,
    pub(crate) untrusted_ingress: bool,
    pub(crate) has_doc_example: bool,
}

/// One crate-public type and whether it has rustdoc.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct PublicTypeFact {
    pub(crate) location: String,
    pub(crate) name: String,
    pub(crate) has_doc: bool,
}

/// One field in a production struct.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct FieldFact {
    pub(crate) location: String,
    pub(crate) name: String,
    pub(crate) private: bool,
}

/// One production struct and its fields.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct StructFact {
    pub(crate) consumer_trait: bool,
    pub(crate) fields: Vec<FieldFact>,
}

/// One production local binding.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct LocalFact {
    pub(crate) location: String,
    pub(crate) name: String,
}

/// Positive production `cfg` target predicates.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CfgTargets {
    pub(crate) linux: bool,
    pub(crate) macos: bool,
    pub(crate) windows: bool,
}

impl CfgTargets {
    pub(crate) fn is_empty(&self) -> bool {
        !(self.linux || self.macos || self.windows)
    }
}

/// One property test site, and whether it names a roundtrip.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct PropertyTestFact {
    pub(crate) location: String,
    pub(crate) roundtrip: bool,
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
    pub(crate) production_files: Vec<String>,
    pub(crate) comments: Vec<CommentFact>,
    pub(crate) public_api_items: Vec<PublicApiItem>,
    pub(crate) public_types: Vec<PublicTypeFact>,
    pub(crate) source_text_assertions: Vec<String>,
    pub(crate) property_tests: Vec<PropertyTestFact>,
    pub(crate) structs: Vec<StructFact>,
    pub(crate) locals: Vec<LocalFact>,
    pub(crate) field_reads: Vec<String>,
    pub(crate) field_writes: Vec<String>,
    pub(crate) tag_cmps: Vec<String>,
    pub(crate) cfg_targets: CfgTargets,
    pub(crate) zeroize_present: bool,
    pub(crate) has_schema_or_docs: bool,
    pub(crate) closures: Vec<ClosureFact>,
    pub(crate) unwrap_sites: Vec<UnwrapSite>,
    pub(crate) box_leak_sites: Vec<BoxLeakSite>,
    pub(crate) fuzz: FuzzFacts,
}

impl SourceFacts {
    fn sort(&mut self) {
        self.sort_analysis();
        self.sort_source();
    }

    fn sort_analysis(&mut self) {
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

    fn sort_public(&mut self) {
        self.public_api_items.sort_by(|left, right| {
            (
                left.location.as_str(),
                left.name.as_str(),
                left.is_function,
                left.untrusted_ingress,
                left.has_doc_example,
            )
                .cmp(&(
                    right.location.as_str(),
                    right.name.as_str(),
                    right.is_function,
                    right.untrusted_ingress,
                    right.has_doc_example,
                ))
        });
        self.public_types.sort_by(|left, right| {
            (left.location.as_str(), left.name.as_str(), left.has_doc).cmp(&(
                right.location.as_str(),
                right.name.as_str(),
                right.has_doc,
            ))
        });
    }

    fn sort_source(&mut self) {
        self.production_files.sort();
        self.comments.sort_by(|left, right| {
            (left.location.as_str(), left.text.as_str())
                .cmp(&(right.location.as_str(), right.text.as_str()))
        });
        self.sort_public();
        self.source_text_assertions.sort();
        self.property_tests.sort_by(|left, right| {
            (left.location.as_str(), left.roundtrip)
                .cmp(&(right.location.as_str(), right.roundtrip))
        });
        self.locals.sort_by(|left, right| {
            (left.location.as_str(), left.name.as_str())
                .cmp(&(right.location.as_str(), right.name.as_str()))
        });
        self.field_reads.sort();
        self.field_writes.sort();
        self.tag_cmps.sort();
        let _ = (
            self.cfg_targets,
            self.zeroize_present,
            self.has_schema_or_docs,
        );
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
    let production_files = production_paths(scope, prefix, &entries);
    let has_lib = has_lib_root(&entries);
    let mut facts = SourceFacts::default();
    let parsed = match parse_entries(scope, root, prefix, entries) {
        Ok(parsed) => parsed,
        Err(snapshot) => return *snapshot,
    };
    let public_types = public_type_names(&parsed);
    let mut production = 0usize;
    for file in &parsed {
        let mut scan = ScanCtx {
            rel: &file.rel,
            prefix,
            production_files: &production_files,
            has_lib,
            public_types: &public_types,
            facts: &mut facts,
            production: &mut production,
        };
        collect_file(&file.syntax, &file.source, file.class, &mut scan);
    }
    if production == 0 {
        return SourceSnapshot::Empty;
    }
    facts.production_files = production_files;
    facts.fuzz.manifest = has_fuzz_manifest(root);
    facts.has_schema_or_docs = has_contract_docs(root);
    facts.sort();
    SourceSnapshot::Ready(facts)
}

struct ParsedFile {
    rel: String,
    class: SourceClass,
    syntax: syn::File,
    source: String,
}

fn parse_entries(
    scope: &Scope,
    root: &Path,
    prefix: &str,
    entries: Vec<String>,
) -> Result<Vec<ParsedFile>, Box<SourceSnapshot>> {
    let mut parsed = Vec::new();
    for rel_root in entries {
        let rel = repo_rel(prefix, &rel_root);
        let Some(class) = classify_file(scope, &rel_root, &rel) else {
            continue;
        };
        let (syntax, source) = parse_file(&root.join(&rel_root), &rel)?;
        parsed.push(ParsedFile {
            rel,
            class,
            syntax,
            source,
        });
    }
    Ok(parsed)
}

fn public_type_names(parsed: &[ParsedFile]) -> HashSet<String> {
    let mut names = HashSet::new();
    for file in parsed {
        if matches!(file.class, SourceClass::Production) {
            let mut visitor = PublicTypeVisitor { names: &mut names };
            visitor.visit_file(&file.syntax);
        }
    }
    names
}

struct PublicTypeVisitor<'a> {
    names: &'a mut HashSet<String>,
}

impl PublicTypeVisitor<'_> {
    fn note(&mut self, vis: &Visibility, ident: &Ident, attrs: &[Attribute]) {
        if is_public(vis) && !is_cfg_hidden(attrs) {
            self.names.insert(ident.to_string());
        }
    }
}

impl<'ast> Visit<'ast> for PublicTypeVisitor<'_> {
    fn visit_item_mod(&mut self, node: &'ast ItemMod) {
        if !is_cfg_hidden(&node.attrs) {
            visit::visit_item_mod(self, node);
        }
    }

    fn visit_item_struct(&mut self, node: &'ast ItemStruct) {
        self.note(&node.vis, &node.ident, &node.attrs);
        visit::visit_item_struct(self, node);
    }

    fn visit_item_enum(&mut self, node: &'ast ItemEnum) {
        self.note(&node.vis, &node.ident, &node.attrs);
        visit::visit_item_enum(self, node);
    }

    fn visit_item_trait(&mut self, node: &'ast ItemTrait) {
        self.note(&node.vis, &node.ident, &node.attrs);
        visit::visit_item_trait(self, node);
    }
}

struct ScanCtx<'a> {
    rel: &'a str,
    prefix: &'a str,
    production_files: &'a [String],
    has_lib: bool,
    public_types: &'a HashSet<String>,
    facts: &'a mut SourceFacts,
    production: &'a mut usize,
}

fn production_paths(scope: &Scope, prefix: &str, entries: &[String]) -> Vec<String> {
    let mut out: Vec<String> = entries
        .iter()
        .filter_map(|rel_root| {
            let rel = repo_rel(prefix, rel_root);
            matches!(
                classify_file(scope, rel_root, &rel),
                Some(SourceClass::Production)
            )
            .then_some(rel)
        })
        .collect();
    out.sort();
    out
}

fn has_lib_root(entries: &[String]) -> bool {
    entries.iter().any(|rel| rel == "src/lib.rs")
}

fn collect_file(syntax: &syn::File, source: &str, class: SourceClass, scan: &mut ScanCtx<'_>) {
    match class {
        SourceClass::Production => {
            *scan.production += 1;
            visit_production(syntax, scan);
            if crate::suppressions::strip_comments_and_strings(source)
                .to_ascii_lowercase()
                .contains("zeroiz")
            {
                scan.facts.zeroize_present = true;
            }
            collect_comments(source, scan.rel, &mut scan.facts.comments);
            visit_tests(
                syntax,
                scan.rel,
                TestKind::Production,
                scan.prefix,
                scan.production_files,
                scan.facts,
            );
        }
        SourceClass::Test => visit_tests(
            syntax,
            scan.rel,
            TestKind::TestFile,
            scan.prefix,
            scan.production_files,
            scan.facts,
        ),
        SourceClass::Fuzz => visit_fuzz(syntax, scan.rel, scan.facts),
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

fn parse_file(path: &Path, rel: &str) -> Result<(syn::File, String), Box<SourceSnapshot>> {
    let source = match fs::read_to_string(path) {
        Ok(source) => source,
        Err(error) => {
            return Err(Box::new(SourceSnapshot::Unparseable {
                rel: rel.to_string(),
                line: 0,
                message: error.to_string(),
            }));
        }
    };
    match syn::parse_file(&source) {
        Ok(syntax) => Ok((syntax, source)),
        Err(error) => Err(Box::new(SourceSnapshot::Unparseable {
            rel: rel.to_string(),
            line: error.span().start().line,
            message: error.to_string(),
        })),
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

fn has_contract_docs(root: &Path) -> bool {
    root.join("schema").exists() || root.join("docs").exists()
}

fn visit_production(syntax: &syn::File, scan: &mut ScanCtx<'_>) {
    let file = scan.rel;
    let has_lib = scan.has_lib;
    let public_types = scan.public_types;
    let mut visitor = ProductionVisitor {
        file,
        has_lib,
        public_types,
        facts: &mut *scan.facts,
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
    has_lib: bool,
    public_types: &'a HashSet<String>,
    facts: &'a mut SourceFacts,
    impl_type: Option<String>,
    function: Option<FnFrame>,
    in_closure: bool,
}

impl ProductionVisitor<'_> {
    fn note_cfg_attrs(&mut self, attrs: &[Attribute]) {
        for attr in attrs {
            note_cfg_attr(attr, &mut self.facts.cfg_targets);
        }
    }

    fn record_struct(&mut self, node: &ItemStruct) {
        let consumer_trait = attrs_derive_consumer(&node.attrs);
        let fields: Vec<FieldFact> = node
            .fields
            .iter()
            .filter_map(|field| {
                let ident = field.ident.as_ref()?;
                Some(FieldFact {
                    location: location(self.file, ident.span().start().line),
                    name: ident.to_string(),
                    private: !is_public(&field.vis),
                })
            })
            .collect();
        self.facts.structs.push(StructFact {
            consumer_trait,
            fields,
        });
    }

    fn record_tag_cmp(&mut self, node: &syn::ExprBinary) {
        if self.in_constant_time_fn() || !binary_has_tag_operand(node) {
            return;
        }
        self.facts
            .tag_cmps
            .push(location(self.file, node.span().start().line));
    }

    fn in_constant_time_fn(&self) -> bool {
        self.function.as_ref().is_some_and(|frame| {
            frame
                .name
                .rsplit("::")
                .next()
                .is_some_and(|name| matches!(name, "ct_eq" | "constant_time_eq"))
        })
    }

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

    fn note_public_type(&mut self, vis: &Visibility, ident: &Ident, attrs: &[Attribute]) {
        if self.has_lib && is_public(vis) && !is_cfg_hidden(attrs) {
            record_public_type(
                &mut self.facts.public_api_items,
                &mut self.facts.public_types,
                self.file,
                ident.span().start().line,
                ident.to_string(),
                attrs,
            );
        }
    }

    fn note_impl_fn(&mut self, node: &ImplItemFn) {
        let owner = self.impl_type.as_deref();
        if self.has_lib && owner_is_public(owner, self.public_types) {
            record_public_fn(
                &mut self.facts.public_api_items,
                self.file,
                owner,
                &node.sig,
                Some(&node.vis),
                &node.attrs,
            );
        }
    }
}

fn record_public_type(
    out: &mut Vec<PublicApiItem>,
    types: &mut Vec<PublicTypeFact>,
    file: &str,
    line: usize,
    name: String,
    attrs: &[Attribute],
) {
    let location = location(file, line);
    types.push(PublicTypeFact {
        location: location.clone(),
        name: name.clone(),
        has_doc: attrs_have_doc(attrs),
    });
    out.push(PublicApiItem {
        location,
        name,
        is_function: false,
        untrusted_ingress: false,
        has_doc_example: attrs_have_example(attrs),
    });
}

fn record_public_fn(
    out: &mut Vec<PublicApiItem>,
    file: &str,
    owner: Option<&str>,
    sig: &Signature,
    vis: Option<&Visibility>,
    attrs: &[Attribute],
) {
    if vis.is_some_and(|vis| !is_public(vis)) {
        return;
    }
    let name = match owner {
        Some(owner) => format!("{owner}::{}", sig.ident),
        None => sig.ident.to_string(),
    };
    let ingress = ingress_kind(sig);
    let line = sig.ident.span().start().line;
    out.push(PublicApiItem {
        location: location(file, line),
        name,
        is_function: true,
        untrusted_ingress: matches!(ingress, IngressKind::Untrusted),
        has_doc_example: attrs_have_example(attrs),
    });
}

impl<'ast> Visit<'ast> for ProductionVisitor<'_> {
    fn visit_item(&mut self, node: &'ast Item) {
        if self.function.is_none() {
            visit::visit_item(self, node);
        }
    }

    fn visit_item_const(&mut self, node: &'ast syn::ItemConst) {
        if !is_cfg_hidden(&node.attrs) {
            visit::visit_item_const(self, node);
        }
    }

    fn visit_item_static(&mut self, node: &'ast syn::ItemStatic) {
        if !is_cfg_hidden(&node.attrs) {
            visit::visit_item_static(self, node);
        }
    }

    fn visit_item_mod(&mut self, node: &'ast ItemMod) {
        if !is_cfg_hidden(&node.attrs) {
            visit::visit_item_mod(self, node);
        }
    }

    fn visit_attribute(&mut self, node: &'ast Attribute) {
        note_cfg_attr(node, &mut self.facts.cfg_targets);
    }

    fn visit_item_struct(&mut self, node: &'ast ItemStruct) {
        if is_cfg_hidden(&node.attrs) {
            return;
        }
        self.note_public_type(&node.vis, &node.ident, &node.attrs);
        self.record_struct(node);
        visit::visit_item_struct(self, node);
    }

    fn visit_item_enum(&mut self, node: &'ast ItemEnum) {
        if is_cfg_hidden(&node.attrs) {
            return;
        }
        self.note_public_type(&node.vis, &node.ident, &node.attrs);
        visit::visit_item_enum(self, node);
    }

    fn visit_item_fn(&mut self, node: &'ast ItemFn) {
        if is_hidden_fn(&node.attrs) {
            return;
        }
        self.note_cfg_attrs(&node.attrs);
        if self.has_lib {
            record_public_fn(
                &mut self.facts.public_api_items,
                self.file,
                None,
                &node.sig,
                Some(&node.vis),
                &node.attrs,
            );
        }
        let line = node.sig.ident.span().start().line;
        self.enter_fn(node.sig.ident.to_string(), line, &node.block);
    }

    fn visit_item_impl(&mut self, node: &'ast ItemImpl) {
        if is_cfg_hidden(&node.attrs) {
            return;
        }
        self.impl_type = impl_type_name(&node.self_ty);
        visit::visit_item_impl(self, node);
        self.impl_type = None;
    }

    fn visit_impl_item_fn(&mut self, node: &'ast ImplItemFn) {
        if is_hidden_fn(&node.attrs) {
            return;
        }
        self.note_cfg_attrs(&node.attrs);
        self.note_impl_fn(node);
        let name = scoped_name(&self.impl_type, &node.sig.ident);
        let line = node.sig.ident.span().start().line;
        self.enter_fn(name, line, &node.block);
    }

    fn visit_item_trait(&mut self, node: &'ast ItemTrait) {
        if is_cfg_hidden(&node.attrs) {
            return;
        }
        self.note_public_type(&node.vis, &node.ident, &node.attrs);
        self.impl_type = Some(node.ident.to_string());
        visit::visit_item_trait(self, node);
        self.impl_type = None;
    }

    fn visit_trait_item_fn(&mut self, node: &'ast TraitItemFn) {
        if is_hidden_fn(&node.attrs) {
            return;
        }
        self.note_cfg_attrs(&node.attrs);
        let owner = self.impl_type.as_deref();
        if self.has_lib && owner_is_public(owner, self.public_types) {
            record_public_fn(
                &mut self.facts.public_api_items,
                self.file,
                owner,
                &node.sig,
                None,
                &node.attrs,
            );
        }
        let Some(block) = &node.default else {
            return;
        };
        let name = scoped_name(&self.impl_type, &node.sig.ident);
        let line = node.sig.ident.span().start().line;
        self.enter_fn(name, line, block);
    }

    fn visit_local(&mut self, node: &'ast syn::Local) {
        if let Pat::Ident(pat) = &node.pat {
            self.facts.locals.push(LocalFact {
                location: location(self.file, pat.ident.span().start().line),
                name: pat.ident.to_string(),
            });
        }
        visit::visit_local(self, node);
    }

    fn visit_expr_struct(&mut self, node: &'ast syn::ExprStruct) {
        for field in &node.fields {
            if let syn::Member::Named(ident) = &field.member {
                self.facts.field_writes.push(ident.to_string());
            }
            self.visit_expr(&field.expr);
        }
        if let Some(rest) = &node.rest {
            self.visit_expr(rest);
        }
    }

    fn visit_expr_assign(&mut self, node: &'ast syn::ExprAssign) {
        if let Expr::Field(field) = node.left.as_ref() {
            if let syn::Member::Named(ident) = &field.member {
                self.facts.field_writes.push(ident.to_string());
            }
            self.visit_expr(&field.base);
        } else {
            self.visit_expr(&node.left);
        }
        self.visit_expr(&node.right);
    }

    fn visit_expr_field(&mut self, node: &'ast syn::ExprField) {
        if let syn::Member::Named(ident) = &node.member {
            self.facts.field_reads.push(ident.to_string());
        }
        visit::visit_expr_field(self, node);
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
        if matches!(node.op, BinOp::Eq(_) | BinOp::Ne(_)) {
            self.record_tag_cmp(node);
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

const CONSUMER_DERIVES: [&str; 9] = [
    "Debug",
    "Serialize",
    "Clone",
    "PartialEq",
    "Eq",
    "Hash",
    "PartialOrd",
    "Ord",
    "Copy",
];

fn attrs_derive_consumer(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| {
        attr.path().is_ident("derive")
            && match &attr.meta {
                Meta::List(list) => list
                    .tokens
                    .to_string()
                    .split(|ch: char| !ch.is_ascii_alphanumeric())
                    .any(|part| CONSUMER_DERIVES.contains(&part)),
                _ => false,
            }
    })
}

fn note_cfg_attr(attr: &Attribute, targets: &mut CfgTargets) {
    if !attr.path().is_ident("cfg") {
        return;
    }
    let Meta::List(list) = &attr.meta else {
        return;
    };
    let Ok(metas) =
        list.parse_args_with(syn::punctuated::Punctuated::<Meta, syn::Token![,]>::parse_terminated)
    else {
        return;
    };
    for meta in &metas {
        collect_cfg_meta(meta, targets);
    }
}

fn collect_cfg_meta(meta: &Meta, targets: &mut CfgTargets) {
    match meta {
        Meta::Path(path) => mark_cfg_path(path, targets),
        Meta::NameValue(value) => mark_cfg_name_value(value, targets),
        Meta::List(list) => collect_cfg_list(list, targets),
    }
}

fn mark_cfg_path(path: &syn::Path, targets: &mut CfgTargets) {
    if !path.is_ident("unix") && !path.is_ident("windows") {
        return;
    }
    if path.is_ident("unix") {
        targets.linux = true;
        targets.macos = true;
    } else {
        targets.windows = true;
    }
}

fn mark_cfg_name_value(value: &syn::MetaNameValue, targets: &mut CfgTargets) {
    let Expr::Lit(lit) = &value.value else {
        return;
    };
    let Lit::Str(text) = &lit.lit else {
        return;
    };
    let actual = text.value();
    match value.path.get_ident().map(Ident::to_string).as_deref() {
        Some("target_os") => mark_os(&actual, targets),
        Some("target_family") => mark_family(&actual, targets),
        _ => {}
    }
}

fn mark_os(os: &str, targets: &mut CfgTargets) {
    match os {
        "linux" => targets.linux = true,
        "macos" => targets.macos = true,
        "windows" => targets.windows = true,
        _ => {}
    }
}

fn mark_family(family: &str, targets: &mut CfgTargets) {
    match family {
        "unix" => {
            targets.linux = true;
            targets.macos = true;
        }
        "windows" => targets.windows = true,
        _ => {}
    }
}

fn collect_cfg_list(list: &syn::MetaList, targets: &mut CfgTargets) {
    if list.path.is_ident("not") {
        return;
    }
    let Ok(metas) =
        list.parse_args_with(syn::punctuated::Punctuated::<Meta, syn::Token![,]>::parse_terminated)
    else {
        return;
    };
    for meta in &metas {
        collect_cfg_meta(meta, targets);
    }
}

const TAG_NAMES: [&str; 9] = [
    "tag",
    "mac",
    "hmac",
    "digest",
    "checksum",
    "signature",
    "sig",
    "auth_tag",
    "verify_tag",
];
const TAG_SUFFIXES: [&str; 7] = [
    "_tag",
    "_mac",
    "_hmac",
    "_digest",
    "_checksum",
    "_signature",
    "_sig",
];

fn tag_like(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    TAG_NAMES.contains(&lower.as_str()) || TAG_SUFFIXES.iter().any(|suffix| lower.ends_with(suffix))
}

fn binary_has_tag_operand(node: &syn::ExprBinary) -> bool {
    expr_tag_like(&node.left) || expr_tag_like(&node.right)
}

fn expr_tag_like(expr: &Expr) -> bool {
    match expr {
        Expr::Path(path) => path
            .path
            .segments
            .last()
            .is_some_and(|segment| tag_like(&segment.ident.to_string())),
        Expr::Field(field) => member_tag_like(&field.member),
        Expr::Call(call) => expr_tag_like(&call.func),
        Expr::MethodCall(call) => tag_like(&call.method.to_string()),
        other => wrapper_tag_like(other),
    }
}

fn wrapper_tag_like(expr: &Expr) -> bool {
    match expr {
        Expr::Reference(inner) => expr_tag_like(&inner.expr),
        Expr::Paren(inner) => expr_tag_like(&inner.expr),
        Expr::Unary(inner) => expr_tag_like(&inner.expr),
        _ => false,
    }
}

fn member_tag_like(member: &syn::Member) -> bool {
    match member {
        syn::Member::Named(ident) => tag_like(&ident.to_string()),
        syn::Member::Unnamed(_) => false,
    }
}

const NO_EXAMPLE_MARKERS: [&str; 6] = [
    "no_run",
    "no-run",
    "no example",
    "no-example",
    "skip example",
    "skip-example",
];

fn is_public(vis: &Visibility) -> bool {
    matches!(vis, Visibility::Public(_))
}

fn owner_is_public(owner: Option<&str>, public_types: &HashSet<String>) -> bool {
    owner.is_some_and(|owner| public_types.contains(owner))
}

fn attrs_have_doc(attrs: &[Attribute]) -> bool {
    attrs
        .iter()
        .filter_map(attr_str_value)
        .any(|text| !text.trim().is_empty())
}

fn attrs_have_example(attrs: &[Attribute]) -> bool {
    attrs
        .iter()
        .filter_map(attr_str_value)
        .any(|text| has_example_marker(&text))
}

fn attr_str_value(attr: &Attribute) -> Option<String> {
    if !attr.path().is_ident("doc") {
        return None;
    }
    let Meta::NameValue(meta) = &attr.meta else {
        return None;
    };
    let Expr::Lit(lit) = &meta.value else {
        return None;
    };
    lit_str(&lit.lit)
}

fn has_example_marker(text: &str) -> bool {
    if text.contains("```") {
        return true;
    }
    let lower = text.to_ascii_lowercase();
    NO_EXAMPLE_MARKERS
        .iter()
        .any(|marker| lower.contains(marker))
}

fn signature_has_ingress(sig: &Signature) -> bool {
    let mut scan = IngressType { found: false };
    for input in &sig.inputs {
        if let FnArg::Typed(typed) = input {
            scan.visit_type(&typed.ty);
        }
    }
    scan.visit_generics(&sig.generics);
    scan.found
}

struct IngressType {
    found: bool,
}

impl<'ast> Visit<'ast> for IngressType {
    fn visit_type_slice(&mut self, node: &'ast syn::TypeSlice) {
        if type_is_u8(&node.elem) {
            self.found = true;
        } else {
            visit::visit_type_slice(self, node);
        }
    }

    fn visit_path(&mut self, node: &'ast syn::Path) {
        if path_is_ingress(node) {
            self.found = true;
        } else {
            visit::visit_path(self, node);
        }
    }
}

fn type_is_u8(ty: &Type) -> bool {
    let Type::Path(path) = ty else {
        return false;
    };
    last_ident_is(&path.path, "u8")
}

fn path_is_ingress(path: &syn::Path) -> bool {
    path.segments.last().is_some_and(|segment| {
        matches!(
            segment.ident.to_string().as_str(),
            "str" | "Read" | "BufRead"
        )
    })
}

fn last_ident_is(path: &syn::Path, name: &str) -> bool {
    path.segments
        .last()
        .is_some_and(|segment| segment.ident == name)
}

#[derive(Clone, Copy)]
enum PathBase {
    FileRelative,
    CrateRoot,
}

#[derive(Clone, Copy)]
enum TestKind {
    Production,
    TestFile,
}

#[derive(Clone, Copy)]
enum IngressKind {
    Trusted,
    Untrusted,
}

fn ingress_kind(sig: &Signature) -> IngressKind {
    if signature_has_ingress(sig) {
        IngressKind::Untrusted
    } else {
        IngressKind::Trusted
    }
}

fn file_dir(file: &str) -> &str {
    file.rsplit_once('/').map_or("", |(dir, _)| dir)
}

fn push_part<'a>(parts: &mut Vec<&'a str>, part: &'a str) -> Option<()> {
    match part {
        "" | "." => Some(()),
        ".." => parts.pop().map(|_| ()),
        other => {
            parts.push(other);
            Some(())
        }
    }
}

fn normalize_rel(path: &str) -> Option<String> {
    let mut parts = Vec::new();
    for part in path.split('/') {
        push_part(&mut parts, part)?;
    }
    (!parts.is_empty()).then(|| parts.join("/"))
}

fn join_prefix(prefix: &str, raw: &str) -> String {
    if prefix.is_empty() {
        raw.to_string()
    } else {
        format!("{prefix}/{raw}")
    }
}

fn target_rel(file: &str, prefix: &str, raw: &str, base: PathBase) -> Option<String> {
    if raw.starts_with('/') {
        return None;
    }
    let joined = match base {
        PathBase::FileRelative => format!("{}/{}", file_dir(file), raw),
        PathBase::CrateRoot => join_prefix(prefix, raw),
    };
    normalize_rel(&joined)
}

fn lit_str(lit: &Lit) -> Option<String> {
    match lit {
        Lit::Str(text) => Some(text.value()),
        _ => None,
    }
}

fn static_path(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Lit(lit) => lit_str(&lit.lit),
        Expr::Reference(reference) => static_path(&reference.expr),
        Expr::Paren(paren) => static_path(&paren.expr),
        other => static_path_call_or_macro(other),
    }
}

fn static_path_call_or_macro(expr: &Expr) -> Option<String> {
    match expr {
        Expr::Call(call) => {
            if !call_is_path_ctor(&call.func) {
                return None;
            }
            static_path(call.args.first()?)
        }
        Expr::Macro(mac) => concat_macro_path(&mac.mac),
        _ => None,
    }
}

fn call_is_path_ctor(func: &Expr) -> bool {
    let Expr::Path(path) = func else {
        return false;
    };
    path_ctor_names(&path.path)
}

fn path_ctor_names(path: &syn::Path) -> bool {
    let mut rev = path.segments.iter().rev();
    let Some(method) = rev.next().map(|segment| segment.ident.to_string()) else {
        return false;
    };
    let Some(owner) = rev.next().map(|segment| segment.ident.to_string()) else {
        return false;
    };
    matches!(
        (method.as_str(), owner.as_str()),
        ("new", "Path") | ("from", "PathBuf")
    )
}

fn macro_named(mac: &Macro, name: &str) -> bool {
    last_ident_is(&mac.path, name)
}

fn token_lit_str(lit: &proc_macro2::Literal) -> Option<String> {
    let stream = TokenStream::from(TokenTree::Literal(lit.clone()));
    syn::parse2::<LitStr>(stream).ok().map(|text| text.value())
}

fn group_is_manifest(group: &proc_macro2::Group) -> bool {
    syn::parse2::<LitStr>(group.stream()).is_ok_and(|text| text.value() == "CARGO_MANIFEST_DIR")
}

fn env_manifest_piece(tokens: &mut impl Iterator<Item = TokenTree>) -> bool {
    let Some(TokenTree::Punct(bang)) = tokens.next() else {
        return false;
    };
    if bang.as_char() != '!' {
        return false;
    }
    let Some(TokenTree::Group(group)) = tokens.next() else {
        return false;
    };
    group_is_manifest(&group)
}

fn concat_macro_path(mac: &Macro) -> Option<String> {
    if !macro_named(mac, "concat") {
        return None;
    }
    let mut out = String::new();
    let mut tokens = mac.tokens.clone().into_iter();
    while let Some(tree) = tokens.next() {
        concat_tree(tree, &mut tokens, &mut out)?;
    }
    if out.is_empty() {
        return None;
    }
    Some(out.trim_start_matches('/').to_string())
}

fn concat_tree(
    tree: TokenTree,
    tokens: &mut impl Iterator<Item = TokenTree>,
    out: &mut String,
) -> Option<()> {
    match tree {
        TokenTree::Literal(lit) => out.push_str(&token_lit_str(&lit)?),
        TokenTree::Punct(punct) if punct.as_char() == ',' => {}
        TokenTree::Ident(ident) if ident == "env" => concat_env_into(tokens)?,
        _ => return None,
    }
    Some(())
}

fn concat_env_into(tokens: &mut impl Iterator<Item = TokenTree>) -> Option<()> {
    env_manifest_piece(tokens).then_some(())
}

fn visit_tests(
    syntax: &syn::File,
    rel: &str,
    kind: TestKind,
    prefix: &str,
    production_files: &[String],
    facts: &mut SourceFacts,
) {
    let mut visitor = TestVisitor {
        file: rel,
        prefix,
        in_test: matches!(kind, TestKind::TestFile),
        production_files,
        facts,
    };
    visitor.visit_file(syntax);
}

struct TestVisitor<'a> {
    file: &'a str,
    prefix: &'a str,
    in_test: bool,
    production_files: &'a [String],
    facts: &'a mut SourceFacts,
}

impl TestVisitor<'_> {
    fn scan_fn(&mut self, node: &ItemFn) {
        let mut scan = FnTestScan::new(self.file, self.prefix, self.production_files);
        scan.note_word(&node.sig.ident.to_string());
        scan.visit_block(&node.block);
        if scan.assertions > 0 {
            self.facts
                .source_text_assertions
                .extend(scan.reads.iter().cloned());
        }
        if has_property_attr(&node.attrs) || scan.proptest_path {
            let at = location(self.file, node.sig.ident.span().start().line);
            let roundtrip = words_roundtrip(&scan.words);
            self.facts.property_tests.push(PropertyTestFact {
                location: at,
                roundtrip,
            });
        }
    }
}

impl<'ast> Visit<'ast> for TestVisitor<'_> {
    fn visit_item(&mut self, node: &'ast Item) {
        if self.in_test || is_entry_test_item(node) {
            visit::visit_item(self, node);
        }
    }

    fn visit_item_mod(&mut self, node: &'ast ItemMod) {
        if is_cfg_kani(&node.attrs) {
            return;
        }
        if self.in_test {
            visit::visit_item_mod(self, node);
            return;
        }
        self.in_test = true;
        visit::visit_item_mod(self, node);
        self.in_test = false;
    }

    fn visit_item_fn(&mut self, node: &'ast ItemFn) {
        if is_cfg_kani(&node.attrs) || is_kani_proof(&node.attrs) {
            return;
        }
        if self.in_test || is_test_fn(&node.attrs) {
            self.scan_fn(node);
        }
    }

    fn visit_macro(&mut self, node: &'ast Macro) {
        let Some(last) = node.path.segments.last() else {
            return;
        };
        if !is_property_name(&last.ident.to_string()) {
            return;
        }
        let mut words = String::new();
        append_token_words(node.tokens.clone(), &mut words);
        let roundtrip = words_roundtrip(&words);
        let at = location(self.file, last.ident.span().start().line);
        self.facts.property_tests.push(PropertyTestFact {
            location: at,
            roundtrip,
        });
    }
}

fn is_entry_test_item(node: &Item) -> bool {
    match node {
        Item::Mod(item) => is_cfg_test(&item.attrs),
        Item::Fn(item) => is_test_fn(&item.attrs),
        _ => false,
    }
}

fn has_property_attr(attrs: &[Attribute]) -> bool {
    attr_named(attrs, "quickcheck") || attr_named(attrs, "proptest")
}

fn attr_named(attrs: &[Attribute], name: &str) -> bool {
    attrs.iter().any(|attr| last_ident_is(attr.path(), name))
}

fn is_property_name(name: &str) -> bool {
    matches!(name, "proptest" | "quickcheck")
}

fn append_token_words(tokens: TokenStream, words: &mut String) {
    for tree in tokens {
        match tree {
            TokenTree::Ident(ident) => push_word(words, &ident.to_string()),
            TokenTree::Group(group) => append_token_words(group.stream(), words),
            _ => {}
        }
    }
}

fn push_word(words: &mut String, word: &str) {
    words.push_str(&word.to_ascii_lowercase());
    words.push(' ');
}

fn words_roundtrip(words: &str) -> bool {
    words.contains("roundtrip") || words.contains("round_trip") || codec_roundtrip(words)
}

fn words_have_pair(words: &str, left: &str, right: &str) -> bool {
    words.contains(left) && words.contains(right)
}

fn codec_roundtrip(words: &str) -> bool {
    words_have_pair(words, "encode", "decode")
        || words_have_pair(words, "serialize", "deserialize")
        || words_have_pair(words, "to_bytes", "from_bytes")
        || words_have_pair(words, "parse", "format")
}

struct FnTestScan<'a> {
    file: &'a str,
    prefix: &'a str,
    production_files: &'a [String],
    static_vars: HashMap<String, String>,
    reads: Vec<String>,
    assertions: u32,
    proptest_path: bool,
    words: String,
}

impl<'a> FnTestScan<'a> {
    fn new(file: &'a str, prefix: &'a str, production_files: &'a [String]) -> Self {
        Self {
            file,
            prefix,
            production_files,
            static_vars: HashMap::new(),
            reads: Vec::new(),
            assertions: 0,
            proptest_path: false,
            words: String::new(),
        }
    }

    fn note_word(&mut self, word: &str) {
        push_word(&mut self.words, word);
    }

    fn record_read(&mut self, line: usize, raw: &str, base: PathBase) {
        let Some(rel) = target_rel(self.file, self.prefix, raw, base) else {
            return;
        };
        if self.production_files.iter().any(|file| file == &rel) {
            self.reads.push(location(self.file, line));
        }
    }

    fn note_local(&mut self, node: &syn::Local) {
        let (Pat::Ident(pat), Some(init)) = (&node.pat, &node.init) else {
            return;
        };
        if let Some(path) = static_path(&init.expr) {
            self.static_vars.insert(pat.ident.to_string(), path);
        }
    }

    fn read_arg(&self, arg: &Expr) -> Option<String> {
        if let Expr::Path(path) = arg {
            if let Some(ident) = path.path.get_ident() {
                return self.static_vars.get(&ident.to_string()).cloned();
            }
        }
        static_path(arg)
    }

    fn note_call(&mut self, node: &ExprCall) {
        if !call_is_fs_read(&node.func) {
            return;
        }
        let Some(arg) = node.args.first() else {
            return;
        };
        let Some(raw) = self.read_arg(arg) else {
            return;
        };
        self.record_read(node.span().start().line, &raw, PathBase::CrateRoot);
    }

    fn note_include(&mut self, line: usize, tokens: &TokenStream) {
        let Ok(text) = syn::parse2::<LitStr>(tokens.clone()) else {
            return;
        };
        self.record_read(line, &text.value(), PathBase::FileRelative);
    }

    fn note_property_macro(&mut self, node: &Macro) {
        self.proptest_path = true;
        append_token_words(node.tokens.clone(), &mut self.words);
    }

    fn observe_macro(&mut self, name: &str, line: usize, node: &Macro) {
        if name == "include_str" {
            self.note_include(line, &node.tokens);
            return;
        }
        if is_assert_macro(name) {
            self.assertions += 1;
            self.visit_macro_args(node.tokens.clone());
            return;
        }
        if is_property_name(name) {
            self.note_property_macro(node);
        }
    }

    fn visit_macro_args(&mut self, tokens: TokenStream) {
        let parser = syn::punctuated::Punctuated::<Expr, syn::Token![,]>::parse_terminated;
        let Ok(exprs) = syn::parse::Parser::parse2(parser, tokens) else {
            return;
        };
        for expr in &exprs {
            self.visit_expr(expr);
        }
    }

    fn note_macro(&mut self, node: &Macro) {
        let Some(last) = node.path.segments.last() else {
            return;
        };
        let name = last.ident.to_string();
        let line = node.span().start().line;
        self.observe_macro(&name, line, node);
    }
}

impl<'ast> Visit<'ast> for FnTestScan<'_> {
    fn visit_local(&mut self, node: &'ast syn::Local) {
        self.note_local(node);
        visit::visit_local(self, node);
    }

    fn visit_expr_call(&mut self, node: &'ast ExprCall) {
        self.note_call(node);
        visit::visit_expr_call(self, node);
    }

    fn visit_expr_path(&mut self, node: &'ast ExprPath) {
        if node
            .path
            .segments
            .first()
            .is_some_and(|segment| segment.ident == "proptest")
        {
            self.proptest_path = true;
        }
        visit::visit_expr_path(self, node);
    }

    fn visit_macro(&mut self, node: &'ast Macro) {
        self.note_macro(node);
    }

    fn visit_ident(&mut self, node: &'ast Ident) {
        self.note_word(&node.to_string());
        visit::visit_ident(self, node);
    }
}

fn call_is_fs_read(func: &Expr) -> bool {
    let Expr::Path(path) = func else {
        return false;
    };
    path.path.segments.last().is_some_and(|segment| {
        matches!(
            segment.ident.to_string().as_str(),
            "read_to_string" | "read" | "read_to_end" | "read_exact"
        )
    })
}

fn is_assert_macro(name: &str) -> bool {
    matches!(
        name,
        "assert"
            | "assert_eq"
            | "assert_ne"
            | "debug_assert"
            | "debug_assert_eq"
            | "debug_assert_ne"
            | "assert_matches"
            | "prop_assert"
            | "prop_assert_eq"
            | "prop_assert_ne"
    )
}

fn newlines_between(bytes: &[u8], start: usize, end: usize) -> usize {
    bytes.get(start..end).map_or(0, |slice| {
        slice.iter().filter(|byte| **byte == b'\n').count()
    })
}

fn comment_text(source: &str, start: usize, end: usize) -> String {
    source
        .get(start..end)
        .unwrap_or_default()
        .trim()
        .to_string()
}

fn collect_comments(source: &str, file: &str, out: &mut Vec<CommentFact>) {
    let bytes = source.as_bytes();
    for (start, end) in crate::suppressions::comment_spans(source) {
        let line = newlines_between(bytes, 0, start) + 1;
        out.push(CommentFact {
            location: location(file, line),
            text: comment_text(source, start, end),
        });
    }
}

fn is_cfg_test(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|attr| {
        attr.path().is_ident("cfg") && attr.parse_args::<Ident>().is_ok_and(|arg| arg == "test")
    })
}

fn is_cfg_kani(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|attr| {
        attr.path().is_ident("cfg") && attr.parse_args::<Ident>().is_ok_and(|arg| arg == "kani")
    })
}

fn is_kani_proof(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|attr| {
        attr.path()
            .segments
            .iter()
            .map(|segment| segment.ident.to_string())
            .collect::<Vec<_>>()
            .join("::")
            == "kani::proof"
    })
}

fn is_cfg_hidden(attrs: &[syn::Attribute]) -> bool {
    is_cfg_test(attrs) || is_cfg_kani(attrs)
}

fn is_test_fn(attrs: &[syn::Attribute]) -> bool {
    is_cfg_test(attrs) || attrs.iter().any(|attr| attr.path().is_ident("test"))
}

fn is_hidden_fn(attrs: &[syn::Attribute]) -> bool {
    is_cfg_hidden(attrs)
        || attrs.iter().any(|attr| attr.path().is_ident("test"))
        || is_kani_proof(attrs)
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

    fn line_after(source: &str, marker: &str, needle: &str) -> usize {
        let start = line_of(source, marker);
        let offset = source
            .lines()
            .skip(start - 1)
            .position(|line| line.contains(needle))
            .unwrap_or_else(|| unreachable!("no line after {marker:?} with {needle:?}"));
        start + offset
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
            ..SourceFacts::default()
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

    const KANI_SRC: &str = r#"
#[cfg(kani)]
mod kani_proofs {
    #[kani::proof]
    #[kani::unwind(12)]
    pub fn proof() {
        let c = || { if true { } };
        let _ = c();
        assert!("a" == "a");
        let _ = value.unwrap_or_default();
    }
    fn helper() {}
    #[cfg(unix)]
    fn hidden_target() {}
}
#[kani::proof]
fn top_proof() {
    let c = || { if true { } };
    let _ = c();
    assert!("x" == "x");
}
#[cfg(kani)]
pub struct KaniType;
#[cfg(kani)]
impl KaniType {
    pub fn kani_method(&self) {
        let c = || { if true { } };
        let _ = c();
    }
}
#[cfg(kani)]
const KANI_CONST: usize = 1;
const REAL_CONST: usize = 1;
#[cfg(kani)]
static KANI_STATIC: usize = 1;
static REAL_STATIC: usize = 1;
pub fn real() {
    if true { }
}
"#;

    #[test]
    fn cfg_kani_items_and_proofs_do_not_inflate_production_facts() {
        let scratch = Scratch::new("sf-kani");
        write(&scratch, "src/lib.rs", KANI_SRC);
        write(
            &scratch,
            "src/kani_proofs.rs",
            "#[kani::proof]\n#[kani::unwind(12)]\nfn proof() {\n    let c = || { if true { } };\n    let _ = c();\n    assert!(\"a\" == \"a\");\n    let _ = value.unwrap_or_default();\n}\n",
        );
        let facts = ready(scan(&scratch, &cfg(), &Value::Null));
        let api: Vec<&str> = facts
            .public_api_items
            .iter()
            .map(|item| item.name.as_str())
            .collect();
        assert_eq!(api, ["real"], "{api:?}");
        assert!(facts.closures.is_empty(), "{:?}", facts.closures);
        assert!(facts.unwrap_sites.is_empty(), "{:?}", facts.unwrap_sites);
        assert!(
            facts.source_text_assertions.is_empty(),
            "{:?}",
            facts.source_text_assertions
        );
        assert!(facts.public_types.is_empty(), "{:?}", facts.public_types);
        assert!(facts.structs.is_empty(), "{:?}", facts.structs);
        assert!(facts.cfg_targets.is_empty(), "{:?}", facts.cfg_targets);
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

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "one sort fixture covers every new source collection and tie breaker"
    )]
    fn source_facts_sort_orders_new_collections_and_ties() {
        let mut facts = SourceFacts {
            production_files: vec!["b.rs".into(), "a.rs".into()],
            comments: vec![
                CommentFact {
                    location: "b.rs:1".into(),
                    text: "b".into(),
                },
                CommentFact {
                    location: "a.rs:2".into(),
                    text: "z".into(),
                },
                CommentFact {
                    location: "a.rs:2".into(),
                    text: "a".into(),
                },
                CommentFact {
                    location: "a.rs:1".into(),
                    text: "z".into(),
                },
            ],
            public_api_items: vec![
                PublicApiItem {
                    location: "b.rs:1".into(),
                    name: "z".into(),
                    is_function: true,
                    untrusted_ingress: true,
                    has_doc_example: true,
                },
                PublicApiItem {
                    location: "a.rs:1".into(),
                    name: "b".into(),
                    is_function: true,
                    untrusted_ingress: false,
                    has_doc_example: false,
                },
                PublicApiItem {
                    location: "a.rs:1".into(),
                    name: "a".into(),
                    is_function: true,
                    untrusted_ingress: true,
                    has_doc_example: false,
                },
                PublicApiItem {
                    location: "a.rs:1".into(),
                    name: "a".into(),
                    is_function: true,
                    untrusted_ingress: false,
                    has_doc_example: true,
                },
                PublicApiItem {
                    location: "a.rs:1".into(),
                    name: "a".into(),
                    is_function: false,
                    untrusted_ingress: false,
                    has_doc_example: false,
                },
                PublicApiItem {
                    location: "a.rs:1".into(),
                    name: "a".into(),
                    is_function: true,
                    untrusted_ingress: false,
                    has_doc_example: false,
                },
            ],
            source_text_assertions: vec!["b.rs:1".into(), "a.rs:1".into()],
            property_tests: vec![
                PropertyTestFact {
                    location: "b.rs:1".into(),
                    roundtrip: false,
                },
                PropertyTestFact {
                    location: "a.rs:1".into(),
                    roundtrip: true,
                },
                PropertyTestFact {
                    location: "a.rs:1".into(),
                    roundtrip: false,
                },
            ],
            public_types: vec![
                PublicTypeFact {
                    location: "b.rs:1".into(),
                    name: "z".into(),
                    has_doc: true,
                },
                PublicTypeFact {
                    location: "a.rs:1".into(),
                    name: "a".into(),
                    has_doc: false,
                },
            ],
            locals: vec![
                LocalFact {
                    location: "b.rs:2".into(),
                    name: "b".into(),
                },
                LocalFact {
                    location: "a.rs:1".into(),
                    name: "a".into(),
                },
            ],
            field_reads: vec!["b".into(), "a".into()],
            field_writes: vec!["z".into(), "a".into()],
            tag_cmps: vec!["b.rs:2".into(), "a.rs:1".into()],
            ..SourceFacts::default()
        };
        facts.sort();
        assert_eq!(facts.production_files, vec!["a.rs", "b.rs"]);
        let comments: Vec<(&str, &str)> = facts
            .comments
            .iter()
            .map(|c| (c.location.as_str(), c.text.as_str()))
            .collect();
        assert_eq!(
            comments,
            vec![
                ("a.rs:1", "z"),
                ("a.rs:2", "a"),
                ("a.rs:2", "z"),
                ("b.rs:1", "b")
            ]
        );
        let api: Vec<(&str, &str, bool, bool, bool)> = facts
            .public_api_items
            .iter()
            .map(|i| {
                (
                    i.location.as_str(),
                    i.name.as_str(),
                    i.is_function,
                    i.untrusted_ingress,
                    i.has_doc_example,
                )
            })
            .collect();
        assert_eq!(
            api,
            vec![
                ("a.rs:1", "a", false, false, false),
                ("a.rs:1", "a", true, false, false),
                ("a.rs:1", "a", true, false, true),
                ("a.rs:1", "a", true, true, false),
                ("a.rs:1", "b", true, false, false),
                ("b.rs:1", "z", true, true, true),
            ]
        );
        assert_eq!(facts.source_text_assertions, vec!["a.rs:1", "b.rs:1"]);
        let props: Vec<(&str, bool)> = facts
            .property_tests
            .iter()
            .map(|p| (p.location.as_str(), p.roundtrip))
            .collect();
        assert_eq!(
            props,
            vec![("a.rs:1", false), ("a.rs:1", true), ("b.rs:1", false)]
        );
    }

    const API_SRC: &str = r#"
/// Public thing.
///
/// ```
/// let _ = Thing;
/// ```
pub struct Thing;
pub struct Bare;
/// Public kind.
pub enum Kind { A }
/// Public trait.
pub trait Codec {
    /// Example
    /// ```
    /// codec.encode("");
    /// ```
    fn encode(&self, input: &str);
    fn default_method(&self) {}
}
trait PrivateTrait {
    fn hidden_method(&self);
}
struct Private;
#[cfg(test)]
pub struct Hidden;
mod nested {
    /// Nested docs.
    pub struct Nested;
}
#[cfg(test)]
mod hidden_mod {
    pub struct Ghost;
    pub fn helper(input: &str) {}
}
impl Ghost {
    pub fn encode(&self) {}
}
impl Kind {
    pub fn from_str(&self, text: &str) -> bool { text.is_empty() }
}
impl Thing {
    /// Run it: no_run
    pub fn encode(&self, data: &[u8]) -> u8 { data.len() as u8 }
    /// Plain docs without example.
    pub fn decode(&self, n: u8) -> u8 { n }
    pub fn receiver(&self, n: u8) {}
    pub fn just_receiver(&self) {}
    fn hidden(&self) {}
}
impl Private {
    pub fn encode(&self) {}
}
impl Nested {
    pub fn from_bytes(&self, data: &[u8]) {}
}
#[cfg(test)]
pub fn test_only() {}
#[cfg(test)]
pub trait TestTrait {
    fn default_fn(&self) { let c = || { if true {} }; c(); }
}
#[cfg(test)]
impl Thing {
    pub fn encode_test(&self) {}
}
/// plain docs
pub fn free(input: &str) {}
/// skip-example
pub fn skip_marker() {}
#[doc = "no example marker"]
pub fn attr_marker() {}
#[doc(hidden)]
pub fn hidden_doc() {}
#[doc = 1]
pub fn nonlit_doc() {}
#[doc = concat!("x")]
pub fn nonlit_macro_doc() {}
#[inline]
pub fn inline_fn() {}
pub fn ref_string(text: &String) {}
pub fn vec_bytes(data: Vec<u8>) {}
pub fn nested_slice(data: &[&[u8]]) {}
pub fn generic_read<R: Read>(reader: R) {}
pub fn where_bufread<R>(reader: R) where R: BufRead {}
pub fn impl_read(reader: impl Read) {}
pub fn dyn_read(reader: &dyn BufRead) {}
pub fn array_bytes(data: [u8; 4]) {}
pub fn other_slice(data: &[u16]) {}
pub fn other_name(reader: &MyRead) {}
proptest! {
    fn prod_roundtrip() { roundtrip(); }
}
"#;

    fn api_item<'a>(facts: &'a SourceFacts, name: &str) -> &'a PublicApiItem {
        facts
            .public_api_items
            .iter()
            .find(|item| item.name == name)
            .unwrap_or_else(|| {
                unreachable!("missing public item {name}: {:?}", facts.public_api_items)
            })
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "one API fixture covers public types, methods, docs and ingress shapes"
    )]
    fn public_api_items_cover_docs_ingress_and_public_owners() {
        let scratch = Scratch::new("sf-api");
        write(&scratch, "src/lib.rs", API_SRC);
        write(&scratch, "tests/probe.rs", "fn noop() {}\n");
        let facts = ready(scan(&scratch, &cfg(), &Value::Null));
        let names: Vec<&str> = facts
            .public_api_items
            .iter()
            .map(|item| item.name.as_str())
            .collect();
        for want in [
            "Thing",
            "Bare",
            "Kind",
            "Codec",
            "Codec::encode",
            "Codec::default_method",
            "Kind::from_str",
            "Nested",
            "Thing::encode",
            "Thing::decode",
            "Thing::receiver",
            "Thing::just_receiver",
            "Nested::from_bytes",
            "free",
            "skip_marker",
            "attr_marker",
            "hidden_doc",
            "nonlit_doc",
            "nonlit_macro_doc",
            "inline_fn",
            "ref_string",
            "vec_bytes",
            "nested_slice",
            "generic_read",
            "where_bufread",
            "impl_read",
            "dyn_read",
            "array_bytes",
            "other_slice",
            "other_name",
        ] {
            assert!(names.contains(&want), "missing {want}: {names:?}");
        }
        for absent in [
            "Hidden",
            "Ghost",
            "Ghost::encode",
            "helper",
            "Private",
            "Private::encode",
            "PrivateTrait",
            "PrivateTrait::hidden_method",
            "Thing::hidden",
            "Thing::encode_test",
            "test_only",
            "TestTrait",
        ] {
            assert!(!names.contains(&absent), "unexpected {absent}: {names:?}");
        }
        assert!(!api_item(&facts, "Thing").is_function);
        assert!(!api_item(&facts, "Thing").untrusted_ingress);
        assert!(api_item(&facts, "Thing").has_doc_example);
        assert!(api_item(&facts, "Kind::from_str").untrusted_ingress);
        let public_types: Vec<(&str, bool)> = facts
            .public_types
            .iter()
            .map(|item| (item.name.as_str(), item.has_doc))
            .collect();
        assert!(public_types.contains(&("Thing", true)));
        assert!(public_types.contains(&("Bare", false)));
        assert!(public_types.contains(&("Nested", true)));
        assert!(!public_types.iter().any(|(name, _)| *name == "free"));
        assert!(!api_item(&facts, "Kind").has_doc_example);
        assert!(api_item(&facts, "Codec::encode").has_doc_example);
        assert!(api_item(&facts, "Codec::encode").untrusted_ingress);
        assert!(!api_item(&facts, "Codec::default_method").untrusted_ingress);
        assert!(api_item(&facts, "Thing::encode").has_doc_example);
        assert!(api_item(&facts, "Thing::encode").untrusted_ingress);
        assert!(!api_item(&facts, "Thing::decode").has_doc_example);
        assert!(!api_item(&facts, "Thing::decode").untrusted_ingress);
        assert!(!api_item(&facts, "Thing::receiver").untrusted_ingress);
        assert!(!api_item(&facts, "Thing::just_receiver").untrusted_ingress);
        assert!(api_item(&facts, "Nested::from_bytes").untrusted_ingress);
        assert!(!api_item(&facts, "free").has_doc_example);
        assert!(api_item(&facts, "free").untrusted_ingress);
        assert!(api_item(&facts, "skip_marker").has_doc_example);
        assert!(api_item(&facts, "attr_marker").has_doc_example);
        assert!(!api_item(&facts, "hidden_doc").has_doc_example);
        assert!(!api_item(&facts, "nonlit_doc").has_doc_example);
        assert!(!api_item(&facts, "nonlit_macro_doc").has_doc_example);
        assert!(!api_item(&facts, "inline_fn").has_doc_example);
        assert!(!api_item(&facts, "ref_string").untrusted_ingress);
        assert!(!api_item(&facts, "vec_bytes").untrusted_ingress);
        assert!(api_item(&facts, "nested_slice").untrusted_ingress);
        assert!(api_item(&facts, "generic_read").untrusted_ingress);
        assert!(api_item(&facts, "where_bufread").untrusted_ingress);
        assert!(api_item(&facts, "impl_read").untrusted_ingress);
        assert!(api_item(&facts, "dyn_read").untrusted_ingress);
        assert!(!api_item(&facts, "array_bytes").untrusted_ingress);
        assert!(!api_item(&facts, "other_slice").untrusted_ingress);
        assert!(!api_item(&facts, "other_name").untrusted_ingress);
        assert!(facts.closures.is_empty(), "{:?}", facts.closures);
        assert!(
            facts.property_tests.is_empty(),
            "{:?}",
            facts.property_tests
        );
    }

    #[test]
    fn binary_crates_collect_no_public_api_items() {
        let scratch = Scratch::new("sf-bin");
        write(
            &scratch,
            "src/main.rs",
            "pub fn one(input: &str) -> usize { input.len() }\npub struct Bin;\nimpl Bin { pub fn run(&self, input: &str) -> usize { input.len() } }\npub trait BinTrait { fn go(&self, input: &str); }\n",
        );
        let facts = ready(scan(&scratch, &cfg(), &Value::Null));
        assert!(facts.public_api_items.is_empty());
        assert_eq!(facts.production_files, vec!["src/main.rs"]);
    }

    #[test]
    fn doc_markers_cover_fences_skip_forms_and_plain_docs() {
        for marker in [
            "no_run",
            "no-run",
            "no example",
            "no-example",
            "skip example",
            "skip-example",
        ] {
            assert!(has_example_marker(marker), "{marker}");
        }
        assert!(has_example_marker("Example:\n```rust\nx\n```"));
        assert!(!has_example_marker("plain documentation"));
    }

    const PROP_SRC: &str = r#"use proptest::prelude::*;
macro_rules! noop { () => {}; }
proptest! {
    fn roundtrip_prop(x in 0u8..2) {
        encode(x);
        let nested = { decode(x) };
        let _ = nested;
    }
    fn other_prop(x in 0u8..2) { assert!(x < 3); }
}
quickcheck! {
    fn quick_rt(x: u8) -> bool { round_trip(x) }
}
proptest! { fn plain_prop(x in 0u8..2) { assert!(x < 2); } }
#[quickcheck]
fn attr_rt(x: u8) -> bool { serialize(&x); deserialize(&x); true }
#[proptest]
fn attr_prop(x: u8) {}
#[test]
fn path_prop() {
    let _ = proptest::test_runner::TestRunner::new(Default::default());
}
#[test]
fn nested_proptest_macro() {
    proptest! {
        fn inner_rt(x: u8) { to_bytes(&x); from_bytes(&[x]); }
    }
}
#[test]
fn plain_test() { assert_eq!(1, 1); }
#[test]
fn ordinary_path() { let _ = std::mem::drop(1); }
"#;

    #[test]
    fn roundtrip_properties_scan_macros_attrs_and_paths() {
        let scratch = Scratch::new("sf-prop");
        write(&scratch, "src/lib.rs", "pub fn ok() {}\n");
        write(&scratch, "tests/property.rs", PROP_SRC);
        let facts = ready(scan(&scratch, &cfg(), &Value::Null));
        let got: Vec<(String, bool)> = facts
            .property_tests
            .iter()
            .map(|test| (test.location.clone(), test.roundtrip))
            .collect();
        let mut want = vec![
            (loc("tests/property.rs", PROP_SRC, "proptest! {"), true),
            (loc("tests/property.rs", PROP_SRC, "quickcheck! {"), true),
            (loc("tests/property.rs", PROP_SRC, "fn plain_prop"), false),
            (loc("tests/property.rs", PROP_SRC, "fn attr_rt"), true),
            (loc("tests/property.rs", PROP_SRC, "fn attr_prop"), false),
            (loc("tests/property.rs", PROP_SRC, "fn path_prop"), false),
            (
                loc("tests/property.rs", PROP_SRC, "fn nested_proptest_macro"),
                true,
            ),
        ];
        want.sort();
        assert_eq!(got, want);
    }

    #[test]
    fn push_word_lowercases_and_separates_identifiers() {
        let mut words = String::new();
        push_word(&mut words, "AbC");
        push_word(&mut words, "dE");
        assert_eq!(words, "abc de ");
    }

    #[test]
    fn words_roundtrip_recognizes_every_codec_pair_and_rejects_partials() {
        for words in [
            "roundtrip",
            "round_trip",
            "encode decode",
            "serialize deserialize",
            "to_bytes from_bytes",
            "parse format",
        ] {
            assert!(words_roundtrip(words), "{words}");
        }
        for words in [
            "",
            "encode",
            "decode",
            "parse",
            "serialize only",
            "formatter",
        ] {
            assert!(!words_roundtrip(words), "{words}");
        }
    }

    const LIB_SRC: &str = r#"pub fn guarded() -> u8 {
    1
}
#[test]
fn root_source_grep() {
    let text = fs::read_to_string("src/lib.rs").unwrap();
    assert!(text.contains("guarded"));
}
#[cfg(test)]
mod tests {
    #[test]
    fn module_source_grep() {
        let text = std::fs::read_to_string("src/lib.rs").unwrap();
        assert_ne!(text, "");
    }
}
pub fn production_probe() -> bool {
    let text = fs::read_to_string("src/lib.rs").unwrap();
    assert!(text.contains("guarded"));
    true
}
"#;

    const SOURCE_GREP: &str = r#"use std::fs;
use std::path::{Path, PathBuf};
macro_rules! noop { () => {}; }
#[test]
fn literal_fs_read_asserts() {
    let text = fs::read_to_string("src/lib.rs").unwrap();
    assert!(text.contains("guarded"));
}
#[test]
fn include_str_asserts() {
    let text = include_str!("../src/lib.rs");
    assert_eq!(text.len(), 1);
}
#[test]
fn assert_include_str_asserts() {
    assert!(include_str!("../src/lib.rs").contains("guarded"));
}
#[test]
fn path_new_local_assert() {
    let path = Path::new("src/lib.rs");
    let text = std::fs::read_to_string(path).unwrap();
    assert_ne!(text, "");
}
#[test]
fn pathbuf_from_direct_assert() {
    let text = std::fs::read_to_string(PathBuf::from("src/lib.rs")).unwrap();
    assert!(text.contains("x"));
}
#[test]
fn concat_manifest_assert() {
    let text = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/src/lib.rs")).unwrap();
    assert!(!text.is_empty());
}
#[test]
fn concat_literals_assert() {
    let text = std::fs::read(concat!("src/", "lib.rs",)).unwrap();
    assert!(!text.is_empty());
}
#[test]
fn paren_reference_assert() {
    let text = fs::read_to_string(("src/lib.rs")).unwrap();
    assert!(text.contains("x"));
}
#[test]
fn reference_local_assert() {
    let path = &"src/lib.rs";
    let text = fs::read_to_string(path).unwrap();
    assert!(text.contains("x"));
}
#[test]
fn read_to_end_assert() {
    let mut buf = Vec::new();
    let _ = std::fs::read_to_end("src/lib.rs", &mut buf);
    assert!(buf.len() > 0);
}
#[test]
fn read_exact_assert() {
    let mut buf = vec![0u8; 4];
    let _ = fs::read_exact("src/lib.rs", &mut buf);
    assert!(buf.len() == 4);
}
#[test]
fn read_without_assert() {
    let _ = fs::read_to_string("src/lib.rs").unwrap();
}
#[test]
fn fixture_join_not_flagged() {
    let repo = Path::new(".");
    let text = fs::read_to_string(repo.join("src/lib.rs")).unwrap();
    assert!(text.contains("x"));
}
#[test]
fn non_production_read() {
    let text = fs::read_to_string("tests/other.rs").unwrap();
    assert!(text.contains("x"));
}
#[test]
fn invalid_paths_not_flagged() {
    let _ = fs::read_to_string("/src/lib.rs");
    let _ = fs::read_to_string("../../src/lib.rs");
    let _ = fs::read_to_string(make_path());
    let _ = fs::read_to_string(unbound);
    let _ = fs::read_to_string();
    let _ = include_str!(1);
    let _ = include_str!("../src/lib.rs", "extra");
    let _ = fs::read_to_string(Path::new());
    let _ = fs::read_to_string(Path::new(1));
    let _ = fs::read_to_string(Path::from("src/lib.rs"));
    let _ = fs::read_to_string(PathBuf::new("src/lib.rs"));
    let _ = fs::read_to_string(concat!());
    let _ = fs::read_to_string(concat!("src/lib.rs", thing));
    let _ = fs::read_to_string(concat!(env!("OTHER"), "src/lib.rs"));
    let _ = fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR")));
    let _ = fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR") !, "src/lib.rs"));
    let _ = fs::read_to_string(concat!(1));
    let _ = fs::read_to_string(concat!(("src/lib.rs")));
    let _ = fs::read_to_string(concat!(env "CARGO_MANIFEST_DIR", "src/lib.rs"));
    let _ = fs::read_to_string(concat!(env : ("CARGO_MANIFEST_DIR"), "src/lib.rs"));
    let _ = fs::read_to_string(concat!(env!(x), "src/lib.rs"));
    let _ = fs::read_to_string(concat!(thing ! ("CARGO_MANIFEST_DIR"), "src/lib.rs"));
    let _ = fs::read_to_string(foo::BAR);
    let chosen = vec!["src/lib.rs"];
    let _ = fs::read_to_string(chosen);
    let later: u8;
    assert!(true);
}
#[test]
fn other_calls_and_locals_not_flagged() {
    let value = 1;
    let (a, b) = (value, 2);
    let _ = (a, b, compute("src/lib.rs"));
    let _ = fs::read_to_string(String::from("src/lib.rs"));
    let text = if true { "src/lib.rs" } else { "x" };
    let _ = fs::read_to_string(text);
    assert!(true);
}
#[test]
fn bad_assert_tokens_not_flagged() {
    assert!(1 +);
    println!("x");
}
mod nested {
    #[test]
    fn nested_grep() {
        let text = fs::read_to_string("src/lib.rs").unwrap();
        assert!(text.contains("guarded"));
    }
}
"#;

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "one source-grep fixture covers every static read form and precision guard"
    )]
    fn source_text_assertions_flag_only_static_production_reads() {
        let scratch = Scratch::new("sf-grep");
        write(&scratch, "src/lib.rs", LIB_SRC);
        write(&scratch, "tests/other.rs", "fn helper() {}\n");
        write(&scratch, "tests/source_grep.rs", SOURCE_GREP);
        let facts = ready(scan(&scratch, &cfg(), &Value::Null));
        let mut got = facts.source_text_assertions;
        let call = |marker: &str, needle: &str| {
            format!(
                "tests/source_grep.rs:{}",
                line_after(SOURCE_GREP, marker, needle)
            )
        };
        let mut want = vec![
            loc("src/lib.rs", LIB_SRC, "fs::read_to_string(\"src/lib.rs\")"),
            loc(
                "src/lib.rs",
                LIB_SRC,
                "std::fs::read_to_string(\"src/lib.rs\")",
            ),
            call(
                "fn literal_fs_read_asserts",
                "fs::read_to_string(\"src/lib.rs\")",
            ),
            call("fn include_str_asserts", "include_str!(\"../src/lib.rs\")"),
            loc("tests/source_grep.rs", SOURCE_GREP, "assert!(include_str!"),
            call("fn path_new_local_assert", "std::fs::read_to_string(path)"),
            call(
                "fn pathbuf_from_direct_assert",
                "PathBuf::from(\"src/lib.rs\")",
            ),
            call("fn concat_manifest_assert", "concat!(env!"),
            call("fn concat_literals_assert", "concat!(\"src/\", \"lib.rs\""),
            call(
                "fn paren_reference_assert",
                "fs::read_to_string((\"src/lib.rs\"))",
            ),
            call("fn reference_local_assert", "fs::read_to_string(path)"),
            call("fn read_to_end_assert", "std::fs::read_to_end"),
            call("fn read_exact_assert", "fs::read_exact"),
            call("fn nested_grep", "fs::read_to_string(\"src/lib.rs\")"),
        ];
        want.sort();
        got.sort();
        assert_eq!(got, want);
    }

    const COMMENT_SRC: &str = r###"// line TODO: validate input
let s = "// not comment /* also */";
let e = "escaped \" // still string";
let raw = r#"// raw /* not comment */"#;
let braw = br##"// byte raw"##;
let c = '/';
let esc = '\'';
let esc2 = '\\';
let nl = '\n';
let life: &'a str = "x";
let multi = "first
second";
/* outer
   /* inner */
   still */
/// doc ///
fn f() {}
// tail comment"###;

    #[test]
    fn comment_scanner_skips_literals_nests_blocks_and_tracks_lines() {
        let mut out = Vec::new();
        collect_comments(COMMENT_SRC, "src/lib.rs", &mut out);
        let lines: Vec<&str> = out.iter().map(|c| c.location.as_str()).collect();
        assert_eq!(
            lines,
            vec![
                "src/lib.rs:1",
                "src/lib.rs:13",
                "src/lib.rs:16",
                "src/lib.rs:18"
            ]
        );
        let texts: Vec<&str> = out.iter().map(|comment| comment.text.as_str()).collect();
        assert!(texts.first().is_some_and(|text| text.contains("line TODO")));
        assert!(texts
            .get(1)
            .is_some_and(|text| text.starts_with("/* outer")));
        assert!(texts.get(1).is_some_and(|text| text.contains("inner")));
        assert!(texts.get(1).is_some_and(|text| text.contains("still")));
        assert!(texts.get(2).is_some_and(|text| text.contains("doc")));
        assert!(texts.get(3).is_some_and(|text| text.contains("tail")));
    }

    #[test]
    fn comment_text_and_newlines_handle_edges() {
        assert_eq!(newlines_between(b"a\nb", 0, 3), 1);
        assert_eq!(newlines_between(b"a", 0, 9), 0);
    }

    #[test]
    fn rel_path_helpers_cover_normalize_bases_and_edges() {
        assert_eq!(normalize_rel("a/./b"), Some("a/b".to_string()));
        assert_eq!(normalize_rel("a/../b"), Some("b".to_string()));
        assert_eq!(normalize_rel("a/../../b"), None);
        assert_eq!(normalize_rel(""), None);
        assert_eq!(file_dir("src/a.rs"), "src");
        assert_eq!(file_dir("lib.rs"), "");
        assert_eq!(join_prefix("", "src/a.rs"), "src/a.rs");
        assert_eq!(join_prefix("pkg", "src/a.rs"), "pkg/src/a.rs");
        assert_eq!(
            target_rel(
                "pkg/tests/a.rs",
                "pkg",
                "../src/lib.rs",
                PathBase::FileRelative
            ),
            Some("pkg/src/lib.rs".to_string())
        );
        assert_eq!(
            target_rel("tests/a.rs", "", "src/lib.rs", PathBase::CrateRoot),
            Some("src/lib.rs".to_string())
        );
        assert_eq!(
            target_rel("tests/a.rs", "", "/src/lib.rs", PathBase::CrateRoot),
            None
        );
        assert_eq!(
            target_rel("tests/a.rs", "", "../../lib.rs", PathBase::CrateRoot),
            None
        );
    }

    #[test]
    fn contract_docs_flag_reads_schema_or_docs_directories() {
        let scratch = Scratch::new("sf-docs");
        assert!(!has_contract_docs(&scratch));
        write(&scratch, "schema/frame.json", "{}\n");
        assert!(has_contract_docs(&scratch));
        let docs = Scratch::new("sf-docs2");
        write(&docs, "docs/api.md", "# API\n");
        assert!(has_contract_docs(&docs));
    }

    const STRUCT_SRC: &str = r#"
#[derive(Debug, Serialize, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Copy)]
pub struct Logged {
    logged: u8,
}
#[derive(Default)]
pub struct Frame {
    id: u8,
    pub label: String,
    token: String,
    unused: u8,
}
impl Frame {
    pub fn new() -> Self {
        Self { id: 1, label: String::new(), ..Default::default() }
    }
    pub fn read(&self) -> u8 {
        self.id
    }
    pub fn bump(&mut self) {
        self.id = 2;
    }
}
pub fn write_unused(frame: &mut Frame) {
    frame.unused = 3;
    let api_key = String::new();
    let token = String::new();
    let (a, b) = (api_key, token);
    let _ = (a, b);
}
#[cfg(test)]
mod tests {
    pub struct Hidden { hidden: u8 }
    fn hidden() { let mut h = Hidden { hidden: 1 }; h.hidden = 2; let _ = h.hidden; }
}
"#;

    #[test]
    fn struct_facts_track_private_fields_reads_writes_and_consumer_derives() {
        let scratch = Scratch::new("sf-struct");
        write(&scratch, "src/lib.rs", STRUCT_SRC);
        let facts = ready(scan(&scratch, &cfg(), &Value::Null));
        assert!(facts.public_types.iter().any(|t| t.name == "Frame"));
        assert!(!facts.public_types.iter().any(|t| t.name == "Hidden"));
        let logged = facts
            .structs
            .iter()
            .find(|s| s.fields.iter().any(|f| f.name == "logged"))
            .expect("logged struct");
        assert!(logged.consumer_trait);
        let frame = facts
            .structs
            .iter()
            .find(|s| s.fields.iter().any(|f| f.name == "unused"))
            .expect("frame struct");
        assert!(!frame.consumer_trait);
        assert!(frame.fields.iter().any(|f| f.name == "label" && !f.private));
        assert!(frame.fields.iter().any(|f| f.name == "id" && f.private));
        for name in ["id", "label", "unused"] {
            assert!(
                facts.field_writes.contains(&name.to_string()),
                "write {name}"
            );
        }
        assert!(!facts.field_writes.contains(&"token".to_string()));
        assert!(facts.field_reads.contains(&"id".to_string()));
        assert!(!facts
            .structs
            .iter()
            .any(|s| s.fields.iter().any(|f| f.name == "hidden")));
        assert!(facts.locals.iter().any(|l| l.name == "api_key"));
        assert!(facts.locals.iter().any(|l| l.name == "token"));
        assert!(!facts.zeroize_present);
    }

    #[test]
    fn zeroize_presence_ignores_comments_and_detects_type_or_method() {
        let scratch = Scratch::new("sf-zero");
        write(
            &scratch,
            "src/lib.rs",
            "// Zeroize in a comment\npub fn one() -> u8 { 1 }\n",
        );
        let facts = ready(scan(&scratch, &cfg(), &Value::Null));
        assert!(!facts.zeroize_present);
        write(
            &scratch,
            "src/lib.rs",
            "use zeroize::Zeroizing;\npub fn wipe() { let mut secret = String::new(); secret.zeroize(); }\n",
        );
        let facts = ready(scan(&scratch, &cfg(), &Value::Null));
        assert!(facts.zeroize_present);
        assert!(facts.locals.iter().any(|l| l.name == "secret"));
    }

    const TAG_SRC: &str = r#"
pub struct Packet { pub tag: u8, pub auth_tag: u8, pub mac: u8 }
impl Packet {
    fn tag(&self) -> u8 { self.tag }
    fn ct_eq(&self, other: u8) -> bool { self.tag == other }
}
fn verify_tag() -> u8 { 0 }
fn check(tag: u8, other: u8, expected_tag: u8, packet: &Packet) -> bool {
    let a = tag == other;
    let b = tag != other;
    let c = packet.auth_tag == other;
    let d = packet.mac != other;
    let e = packet.tag() == other;
    let f = verify_tag() == other;
    let g = expected_tag == other;
    let h = &tag == &other;
    let i = (tag) == other;
    let j = !tag == other;
    let k = other == other;
    let l = packet.other == other;
    a && b && c && d && e && f && g && h && i && j && k && l
}
fn ct_eq(tag: u8, other: u8) -> bool { tag == other }
fn constant_time_eq(tag: u8, other: u8) -> bool { tag != other }
fn plain(a: u8, b: u8) -> bool {
    let c = (&a) == (&b);
    let d = !a == b;
    a == b && a != b && c && d
}
#[cfg(test)]
mod tests {
    fn t(tag: u8) -> bool { tag == 1 }
}
"#;

    #[test]
    fn tag_comparison_sites_skip_plain_equality_tests_and_constant_time_helpers() {
        let scratch = Scratch::new("sf-tag");
        write(&scratch, "src/lib.rs", TAG_SRC);
        let facts = ready(scan(&scratch, &cfg(), &Value::Null));
        let lines: Vec<&str> = facts.tag_cmps.iter().map(String::as_str).collect();
        let at = |needle: &str| format!("src/lib.rs:{}", line_of(TAG_SRC, needle));
        for needle in [
            "let a = tag == other",
            "let b = tag != other",
            "let c = packet.auth_tag",
            "let d = packet.mac",
            "let e = packet.tag()",
            "let f = verify_tag()",
            "let g = expected_tag",
            "let h = &tag",
            "let i = (tag)",
            "let j = !tag",
        ] {
            assert!(
                lines.contains(&at(needle).as_str()),
                "missing {needle}: {lines:?}"
            );
        }
        assert_eq!(lines.len(), 10, "{lines:?}");
        assert!(!lines.contains(&at("let k = other").as_str()));
        assert!(!lines.contains(&at("let l = packet.other").as_str()));
        assert!(!lines.contains(&at("let c = (&a)").as_str()));
        assert!(!lines.contains(&at("let d = !a").as_str()));
        assert!(!lines.contains(&at("fn ct_eq(&self").as_str()));
        assert!(!lines.contains(&at("fn ct_eq(tag").as_str()));
        assert!(!lines.contains(&at("fn constant_time_eq").as_str()));
        assert!(!lines.contains(&at("fn t(tag").as_str()));
    }

    const CFG_SRC: &str = r#"
#[cfg(unix)]
pub fn unix_only() {}
#[cfg(windows)]
pub fn windows_only() {}
#[cfg(target_os = "macos")]
pub fn macos_only() {}
#[cfg(target_family = "unix")]
pub fn family_unix() {}
#[cfg(all(unix, not(windows)))]
pub fn all_unix() {}
#[cfg(any(target_os = "linux", feature = "extra"))]
pub fn any_linux() {}
#[cfg(not(unix))]
pub fn not_unix() {}
#[cfg(unix)]
impl Frame {
    #[cfg(target_os = "windows")]
    pub fn mode(&self) {}
}
"#;

    const CFG_EMPTY_SRC: &str = r#"
#[cfg(not(unix))]
pub fn not_unix() {}
#[cfg(test)]
mod tests {
    #[cfg(windows)]
    pub fn test_only() {}
}
pub fn plain() {}
"#;

    #[test]
    fn cfg_targets_collect_positive_predicates_and_skip_not_and_test() {
        let scratch = Scratch::new("sf-cfg");
        write(&scratch, "src/lib.rs", CFG_SRC);
        let facts = ready(scan(&scratch, &cfg(), &Value::Null));
        assert_eq!(
            facts.cfg_targets,
            CfgTargets {
                linux: true,
                macos: true,
                windows: true
            }
        );
        let empty = Scratch::new("sf-cfg-empty");
        write(&empty, "src/lib.rs", CFG_EMPTY_SRC);
        let facts = ready(scan(&empty, &cfg(), &Value::Null));
        assert!(facts.cfg_targets.is_empty());
    }

    #[test]
    fn cfg_targets_is_empty_tests_each_bit() {
        assert!(CfgTargets::default().is_empty());
        for targets in [
            CfgTargets {
                linux: true,
                macos: false,
                windows: false,
            },
            CfgTargets {
                linux: false,
                macos: true,
                windows: false,
            },
            CfgTargets {
                linux: false,
                macos: false,
                windows: true,
            },
        ] {
            assert!(!targets.is_empty(), "{targets:?}");
        }
    }

    fn cfg_of(attrs: &str, item: &str) -> CfgTargets {
        let source = format!("{attrs}\n{item}\n");
        let file = syn::parse_file(&source).expect("parse cfg fixture");
        let mut targets = CfgTargets::default();
        let first = file.items.first().expect("cfg item");
        for attr in first.attrs() {
            note_cfg_attr(attr, &mut targets);
        }
        targets
    }

    trait HasAttrs {
        fn attrs(&self) -> &[Attribute];
    }
    impl HasAttrs for Item {
        fn attrs(&self) -> &[Attribute] {
            match self {
                Item::Struct(item) => &item.attrs,
                Item::Fn(item) => &item.attrs,
                Item::Enum(item) => &item.attrs,
                Item::Trait(item) => &item.attrs,
                Item::Impl(item) => &item.attrs,
                _ => &[],
            }
        }
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "one table covers each cfg predicate shape and ignored form"
    )]
    fn cfg_meta_parses_each_positive_predicate_shape() {
        let f = "pub fn f() {}";
        assert_eq!(
            cfg_of("#[cfg(unix)]", f),
            CfgTargets {
                linux: true,
                macos: true,
                windows: false
            }
        );
        assert_eq!(
            cfg_of("#[cfg(windows)]", f),
            CfgTargets {
                linux: false,
                macos: false,
                windows: true
            }
        );
        assert_eq!(
            cfg_of("#[cfg(target_os = \"linux\")]", f),
            CfgTargets {
                linux: true,
                macos: false,
                windows: false
            }
        );
        assert_eq!(
            cfg_of("#[cfg(target_os = \"macos\")]", f),
            CfgTargets {
                linux: false,
                macos: true,
                windows: false
            }
        );
        assert_eq!(
            cfg_of("#[cfg(target_os = \"windows\")]", f),
            CfgTargets {
                linux: false,
                macos: false,
                windows: true
            }
        );
        assert_eq!(
            cfg_of("#[cfg(target_family = \"unix\")]", f),
            CfgTargets {
                linux: true,
                macos: true,
                windows: false
            }
        );
        assert_eq!(
            cfg_of("#[cfg(target_family = \"windows\")]", f),
            CfgTargets {
                linux: false,
                macos: false,
                windows: true
            }
        );
        assert_eq!(
            cfg_of(
                "#[cfg(any(target_os = \"linux\", target_os = \"windows\"))]",
                f
            ),
            CfgTargets {
                linux: true,
                macos: false,
                windows: true
            }
        );
        assert_eq!(
            cfg_of("#[cfg(all(unix, not(windows)))]", f),
            CfgTargets {
                linux: true,
                macos: true,
                windows: false
            }
        );
        assert!(cfg_of("#[cfg(not(unix))]", f).is_empty());
        assert!(cfg_of("#[cfg(feature = \"extra\")]", f).is_empty());
        assert!(cfg_of("#[cfg(test)]", f).is_empty());
        assert!(cfg_of("#[inline]", f).is_empty());
    }

    #[test]
    fn visit_attribute_collects_cfg_on_structs_and_ignores_test_structs() {
        let scratch = Scratch::new("sf-cfg-attr");
        write(
            &scratch,
            "src/lib.rs",
            "#[cfg(target_os = \"linux\")]\npub struct AttrOnly { field: u8 }\n#[cfg(test)]\npub struct Hidden { hidden: u8 }\n",
        );
        let facts = ready(scan(&scratch, &cfg(), &Value::Null));
        assert_eq!(
            facts.cfg_targets,
            CfgTargets {
                linux: true,
                macos: false,
                windows: false
            }
        );
        assert!(facts.public_types.iter().all(|t| t.name != "Hidden"));
        assert!(facts
            .structs
            .iter()
            .all(|s| s.fields.iter().all(|f| f.name != "hidden")));
    }

    #[test]
    fn tag_like_matches_names_suffixes_and_ignores_non_tags() {
        for name in [
            "tag",
            "TAG",
            "mac",
            "hmac",
            "digest",
            "checksum",
            "signature",
            "sig",
            "auth_tag",
            "verify_tag",
            "request_tag",
            "expected_mac",
            "body_digest",
            "file_checksum",
            "raw_signature",
            "message_sig",
        ] {
            assert!(tag_like(name), "{name}");
        }
        for name in ["tree_sha", "sha256", "tagline", "mac_os", "signal", "other"] {
            assert!(!tag_like(name), "{name}");
        }
    }
}
