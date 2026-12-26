//! Resolve `crate.hot_paths` entries to production Rust functions.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::anyhow;
use syn::{Attribute, ImplItem, Item, ItemImpl, ItemMod, ItemTrait, Signature, TraitItem};

use crate::config::TopsConfig;
use crate::scope::{self, Scope};

/// A parsed hot-path query: optional file prefix, symbol segments and
/// whether the symbol carried the crate-root `crate::` prefix.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Query {
    file: Option<String>,
    symbol: Vec<String>,
    crate_prefix: bool,
}

/// One function found in a production `.rs` file.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Symbol {
    file: String,
    module: Vec<String>,
    owner: Option<String>,
    name: String,
}

impl Symbol {
    /// A stable, sorted candidate label: `file::module::Owner::name`.
    fn label(&self) -> Label {
        let mut parts = vec![self.file.clone()];
        parts.extend(self.module.iter().cloned());
        if let Some(owner) = &self.owner {
            parts.push(owner.clone());
        }
        parts.push(self.name.clone());
        Label(parts.join("::"))
    }
}

struct Label(String);
struct DisplayPath(String);
struct Segments<'a>(Vec<&'a str>);
struct Parts(Vec<String>);
struct Normalized(String);
struct Symbols(Vec<String>);
struct Modules(Vec<String>);
struct Owner(Option<String>);
struct FilePrefix(Option<String>);
struct FileDisplay(String);
struct Resolved(String);

pub(crate) struct SourceFile {
    pub(crate) abs: PathBuf,
    pub(crate) display: String,
    pub(crate) module: Vec<String>,
}

#[derive(Default)]
struct Index {
    files: Vec<(PathBuf, String)>,
    functions: Vec<Symbol>,
    excluded: Vec<(Symbol, &'static str)>,
    items: Vec<(Symbol, &'static str)>,
}

/// Verify every `crate.hot_paths` entry resolves to exactly one production
/// function. An empty list passes without walking the crate.
///
/// # Errors
///
/// Returns an error naming `rust-tops.yaml: crate.hot_paths[i]` for a
/// malformed, duplicate, ambiguous or missing entry, and `path:line: error`
/// when a production `.rs` file is unreadable, not UTF-8 or does not parse.
pub(crate) fn verify(dir: &Path, cfg: &TopsConfig) -> anyhow::Result<()> {
    resolve_labels(dir, cfg).map(|_| ())
}

/// Resolve every `crate.hot_paths` entry to its canonical `file::...::fn` label.
pub(crate) fn resolve_labels(dir: &Path, cfg: &TopsConfig) -> anyhow::Result<BTreeSet<String>> {
    let paths = &cfg.crate_.hot_paths;
    if paths.is_empty() {
        return Ok(BTreeSet::new());
    }
    let mut queries = Vec::with_capacity(paths.len());
    let mut seen = BTreeSet::new();
    for (index, raw) in paths.iter().enumerate() {
        let query = parse_entry(raw).map_err(|why| entry_error(index, raw, &why))?;
        if !seen.insert(query.clone()) {
            return Err(entry_error(index, raw, "duplicate entry"));
        }
        queries.push(query);
    }
    let index =
        load_index(dir, cfg).map_err(|why| anyhow!("rust-tops.yaml: crate.hot_paths: {why}"))?;
    let mut resolved = BTreeSet::new();
    for (position, (raw, query)) in paths.iter().zip(&queries).enumerate() {
        let label = resolve(&index, dir, query).map_err(|why| entry_error(position, raw, &why))?;
        if !resolved.insert(label.0) {
            return Err(entry_error(
                position,
                raw,
                "duplicate entry resolves the same function",
            ));
        }
    }
    Ok(resolved)
}

fn entry_error(index: usize, raw: &str, why: &str) -> anyhow::Error {
    anyhow!("rust-tops.yaml: crate.hot_paths[{index}] `{raw}`: {why}")
}

fn reject_chars(raw: &str) -> Result<(), String> {
    if raw.is_empty() {
        return Err("empty entry".to_string());
    }
    if raw.starts_with('/') {
        return Err("absolute path is not allowed".to_string());
    }
    reject_symbol_chars(raw)
}

fn reject_symbol_chars(raw: &str) -> Result<(), String> {
    if raw.chars().any(char::is_whitespace) {
        return Err("whitespace is not allowed".to_string());
    }
    if raw.contains('*') {
        return Err("wildcard `*` is not allowed".to_string());
    }
    if raw.contains(&['<', '>'][..]) {
        return Err("generics `<...>` are not allowed".to_string());
    }
    Ok(())
}

fn normalize_file(raw: &str) -> Result<Normalized, String> {
    Ok(Normalized(normalized_parts(raw)?.0.join("/")))
}

fn normalized_parts(raw: &str) -> Result<Parts, String> {
    let mut parts = Vec::new();
    for part in raw.split('/') {
        match part {
            "" | "." => {}
            ".." => return Err("`..` path escape is not allowed".to_string()),
            other => parts.push(other.to_string()),
        }
    }
    Ok(Parts(parts))
}

fn parse_entry(raw: &str) -> Result<Query, String> {
    reject_chars(raw)?;
    let mut parts = segments(raw)?.0;
    let file = file_part(&mut parts)?.0;
    let crate_prefix = parts.first().is_some_and(|part| part.eq(&"crate"));
    if crate_prefix {
        parts.remove(0);
    }
    let symbol = symbol_parts(&parts, file.as_deref())?.0;
    Ok(Query {
        file,
        crate_prefix,
        symbol,
    })
}

fn segments(raw: &str) -> Result<Segments<'_>, String> {
    let parts: Vec<&str> = raw.split("::").collect();
    if parts.iter().any(|part| part.is_empty()) {
        return Err("empty segment".to_string());
    }
    if parts.iter().any(|part| matches!(*part, "self" | "super")) {
        return Err("`self`/`super` path segment is not allowed".to_string());
    }
    Ok(Segments(parts))
}

fn file_part(parts: &mut Vec<&str>) -> Result<FilePrefix, String> {
    if parts.first().is_some_and(|part| part.ends_with(".rs")) {
        if parts.get(1).is_none() {
            return Err("file-qualified entry needs a symbol after `::`".to_string());
        }
        let path = parts.remove(0);
        return Ok(FilePrefix(Some(normalize_file(path)?.0)));
    }
    Ok(FilePrefix(None))
}

fn symbol_parts(parts: &[&str], file: Option<&str>) -> Result<Symbols, String> {
    if parts.is_empty() {
        return Err("empty symbol".to_string());
    }
    if file.is_none() && parts.iter().any(|part| part.contains('/')) {
        return Err("file paths must end in `.rs`".to_string());
    }
    Ok(Symbols(
        parts.iter().map(|part| (*part).to_string()).collect(),
    ))
}

pub(crate) fn walk_production(dir: &Path, cfg: &TopsConfig) -> Result<Vec<SourceFile>, String> {
    let root = scope::crate_root(dir, &cfg.crate_.name);
    let globs = cfg.gates.coverage.exclude_globs.clone().unwrap_or_default();
    let scope = Scope::new(dir, &root, &globs);
    let base = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let mut paths = Vec::new();
    walk_dir(scope.root(), &mut paths)?;
    let mut files = Vec::new();
    for path in paths {
        let text = path.to_string_lossy().replace('\\', "/");
        let Some(rel) = scope.production(&text) else {
            continue;
        };
        let abs = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        files.push(SourceFile {
            display: display_path(&abs, &base).0,
            module: module_of(&rel).0,
            abs,
        });
    }
    files.sort_by(|left, right| left.display.cmp(&right.display));
    Ok(files)
}

fn display_path(abs: &Path, base: &Path) -> DisplayPath {
    DisplayPath(
        abs.strip_prefix(base)
            .unwrap_or(abs)
            .to_string_lossy()
            .replace('\\', "/"),
    )
}

fn module_of(rel: &str) -> Modules {
    let path = rel.strip_prefix("src/").unwrap_or(rel);
    let stem = path.strip_suffix(".rs").unwrap_or(path);
    let mut parts: Vec<String> = stem.split('/').map(str::to_string).collect();
    if matches!(
        parts.last().map(String::as_str),
        Some("lib" | "main" | "mod")
    ) {
        parts.pop();
    }
    Modules(parts)
}

fn walk_dir(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let mut children = Vec::new();
    for entry in fs::read_dir(dir).map_err(|err| format!("{}:1: error: {err}", dir.display()))? {
        children.push(
            entry
                .map_err(|err| format!("{}:1: error: {err}", dir.display()))?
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
    let meta =
        fs::symlink_metadata(path).map_err(|err| format!("{}:1: error: {err}", path.display()))?;
    if meta.file_type().is_symlink() {
        return Ok(());
    }
    if meta.file_type().is_dir() {
        return visit_dir(path, out);
    }
    if meta.file_type().is_file() && path.extension().is_some_and(|ext| ext.eq("rs")) {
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

fn load_index(dir: &Path, cfg: &TopsConfig) -> Result<Index, String> {
    let files = walk_production(dir, cfg)?;
    let mut index = Index::default();
    for source in files {
        let text = fs::read_to_string(&source.abs)
            .map_err(|err| format!("{}:1: error: {err}", source.display))?;
        let syntax = syn::parse_file(&text).map_err(|err| {
            format!(
                "{}:{}: error: {err}",
                source.display,
                err.span().start().line
            )
        })?;
        {
            let mut scanner = Scanner {
                file: &source.display,
                out: &mut index,
                module: source.module,
                excluded: None,
                owner: None,
            };
            scanner.items(&syntax.items);
        }
        index.files.push((source.abs, source.display));
    }
    Ok(index)
}

struct Scanner<'a> {
    file: &'a str,
    out: &'a mut Index,
    module: Vec<String>,
    excluded: Option<&'static str>,
    owner: Option<String>,
}

impl Scanner<'_> {
    fn items(&mut self, items: &[Item]) {
        for item in items {
            self.item(item);
        }
    }

    fn item(&mut self, item: &Item) {
        match item {
            Item::Fn(item) => self.fn_item(&item.attrs, &item.sig),
            Item::Mod(item) => self.mod_item(item),
            Item::Impl(item) => self.impl_item(item),
            Item::Trait(item) => self.trait_item(item),
            _ => self.data(item),
        }
    }

    fn data(&mut self, item: &Item) {
        match item {
            Item::Struct(item) => self.other(&item.attrs, &item.ident, "struct"),
            Item::Enum(item) => self.other(&item.attrs, &item.ident, "enum"),
            Item::Const(item) => self.other(&item.attrs, &item.ident, "const"),
            _ => self.other_data(item),
        }
    }

    fn other_data(&mut self, item: &Item) {
        match item {
            Item::Static(item) => self.other(&item.attrs, &item.ident, "static"),
            Item::Type(item) => self.other(&item.attrs, &item.ident, "type"),
            Item::Union(item) => self.other(&item.attrs, &item.ident, "union"),
            _ => {}
        }
    }

    fn symbol(&self, ident: &syn::Ident) -> Symbol {
        Symbol {
            file: self.file.to_string(),
            module: self.module.clone(),
            owner: self.owner.clone(),
            name: ident.to_string(),
        }
    }

    fn fn_item(&mut self, attrs: &[Attribute], sig: &Signature) {
        let symbol = self.symbol(&sig.ident);
        let kind = self.excluded.or_else(|| excluded_kind(attrs));
        if let Some(kind) = kind {
            self.out.excluded.push((symbol, kind));
        } else {
            self.out.functions.push(symbol);
        }
    }

    fn other(&mut self, attrs: &[Attribute], ident: &syn::Ident, kind: &'static str) {
        if self.excluded.or_else(|| excluded_kind(attrs)).is_some() {
            return;
        }
        self.out.items.push((self.symbol(ident), kind));
    }

    fn mod_item(&mut self, item: &ItemMod) {
        let Some((_, items)) = &item.content else {
            return;
        };
        let saved = self.excluded;
        self.excluded = self.excluded.or_else(|| excluded_kind(&item.attrs));
        let depth = self.module.len();
        self.module.push(item.ident.to_string());
        self.items(items);
        self.module.truncate(depth);
        self.excluded = saved;
    }

    fn impl_item(&mut self, item: &ItemImpl) {
        let saved = self.excluded;
        self.excluded = self.excluded.or_else(|| excluded_kind(&item.attrs));
        let saved_owner = self.owner.take();
        self.owner = impl_type_name(&item.self_ty).0;
        for child in &item.items {
            if let ImplItem::Fn(item) = child {
                self.fn_item(&item.attrs, &item.sig);
            }
        }
        self.owner = saved_owner;
        self.excluded = saved;
    }

    fn trait_item(&mut self, item: &ItemTrait) {
        self.other(&item.attrs, &item.ident, "trait");
        let saved = self.excluded;
        self.excluded = self.excluded.or_else(|| excluded_kind(&item.attrs));
        let saved_owner = self.owner.take();
        self.owner = Some(item.ident.to_string());
        for child in &item.items {
            if let TraitItem::Fn(item) = child {
                if item.default.is_some() {
                    self.fn_item(&item.attrs, &item.sig);
                }
            }
        }
        self.owner = saved_owner;
        self.excluded = saved;
    }
}

fn excluded_kind(attrs: &[Attribute]) -> Option<&'static str> {
    if is_cfg(attrs, "test") || attrs.iter().any(|attr| attr.path().is_ident("test")) {
        return Some("test-only (behind #[cfg(test)] or #[test])");
    }
    if is_cfg(attrs, "kani") || attrs.iter().any(is_kani_proof) {
        return Some("kani-only (behind #[cfg(kani)] or #[kani::proof])");
    }
    None
}

pub(crate) fn is_cfg(attrs: &[Attribute], name: &str) -> bool {
    attrs.iter().any(|attr| {
        attr.path().is_ident("cfg")
            && attr
                .parse_args::<syn::Ident>()
                .is_ok_and(|id| name.eq(id.to_string().as_str()))
    })
}

pub(crate) fn is_kani_proof(attr: &Attribute) -> bool {
    let path = attr
        .path()
        .segments
        .iter()
        .map(|segment| segment.ident.to_string())
        .collect::<Vec<_>>()
        .join("::");
    "kani::proof".eq(path.as_str())
}

fn impl_type_name(ty: &syn::Type) -> Owner {
    let syn::Type::Path(path) = ty else {
        return Owner(None);
    };
    Owner(
        path.path
            .segments
            .last()
            .map(|segment| segment.ident.to_string()),
    )
}

fn resolve(index: &Index, dir: &Path, query: &Query) -> Result<Resolved, String> {
    let file = match &query.file {
        Some(rel) => Some(check_file(index, dir, rel)?.0),
        None => None,
    };
    let matches: Vec<&Symbol> = index
        .functions
        .iter()
        .filter(|symbol| matches_symbol(symbol, query, file.as_deref()))
        .collect();
    if matches.get(1).is_some() {
        let names: BTreeSet<String> = matches
            .iter()
            .map(|symbol| format!("`{}`", symbol.label().0))
            .collect();
        return Err(format!(
            "ambiguous symbol; candidates: {}",
            names.into_iter().collect::<Vec<_>>().join(", ")
        ));
    }
    if let Some(symbol) = matches.first() {
        return Ok(Resolved(symbol.label().0));
    }
    Err(missing(index, query, file.as_deref()))
}

fn check_file(index: &Index, dir: &Path, rel: &str) -> Result<FileDisplay, String> {
    let path = dir.join(rel);
    let meta =
        fs::symlink_metadata(&path).map_err(|err| format!("file `{rel}` not found: {err}"))?;
    if meta.file_type().is_symlink() {
        return Err(format!("file `{rel}` is a symlink, not a production file"));
    }
    if !meta.file_type().is_file() {
        return Err(format!("`{rel}` is not a regular file"));
    }
    let abs = fs::canonicalize(&path).map_err(|err| format!("file `{rel}`: {err}"))?;
    index
        .files
        .iter()
        .find(|(file, _)| file.eq(&abs))
        .map(|(_, display)| FileDisplay(display.clone()))
        .ok_or_else(|| {
            format!("`{rel}` is not a production file (excluded, outside the crate, or not `.rs`)")
        })
}

fn missing(index: &Index, query: &Query, file: Option<&str>) -> String {
    let excluded: BTreeSet<String> = index
        .excluded
        .iter()
        .filter(|(symbol, _)| matches_symbol(symbol, query, file))
        .map(|(symbol, kind)| format!("`{}` is {kind}", symbol.label().0))
        .collect();
    if !excluded.is_empty() {
        return format!(
            "no production function: {}",
            excluded.into_iter().collect::<Vec<_>>().join("; ")
        );
    }
    let items: BTreeSet<String> = index
        .items
        .iter()
        .filter(|(symbol, _)| matches_symbol(symbol, query, file))
        .map(|(symbol, kind)| format!("`{}` is a {kind}", symbol.label().0))
        .collect();
    if !items.is_empty() {
        return format!(
            "not a function: {}",
            items.into_iter().collect::<Vec<_>>().join(", ")
        );
    }
    format!(
        "unknown function `{}` (no production symbol matches)",
        query.symbol.join("::")
    )
}

fn matches_symbol(symbol: &Symbol, query: &Query, file: Option<&str>) -> bool {
    let Some((last, rest)) = query.symbol.split_last() else {
        return false;
    };
    if !symbol.name.eq(last) {
        return false;
    }
    match file {
        Some(file) => symbol.file.eq(file) && file_rest_matches(symbol, rest),
        None => crate_rest_matches(symbol, rest, query),
    }
}

fn module_matches(module: &[String], wanted: &[String], query: &Query) -> bool {
    if query.crate_prefix || !wanted.is_empty() {
        return module.eq(wanted);
    }
    true
}

fn crate_rest_matches(symbol: &Symbol, rest: &[String], query: &Query) -> bool {
    let Some(owner) = symbol.owner.as_deref() else {
        return module_matches(&symbol.module, rest, query);
    };
    rest.split_last().is_some_and(|(wanted, module)| {
        owner.eq(wanted.as_str()) && module_matches(&symbol.module, module, query)
    })
}

fn file_rest_matches(symbol: &Symbol, rest: &[String]) -> bool {
    let Some(owner) = symbol.owner.as_deref() else {
        return symbol.module.ends_with(rest);
    };
    rest.split_last().is_some_and(|(wanted, module)| {
        owner.eq(wanted.as_str()) && symbol.module.ends_with(module)
    })
}
