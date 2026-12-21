//! Suppression census for the lint ratchet (`suppressions` in Baseline v2).
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::Command;

use crate::lint_ratchet::CountLedger;

/// Strip comments and string literals, then count suppressions in tracked `.rs`
/// files and `.cargo-crap.toml` excludes.
/// The census, and whether `dir` is a git work tree: outside one there are no
/// tracked files, so the ledger is empty and the caller says so.
pub(crate) fn census(
    dir: &Path,
    _scope: &crate::scope::Scope,
) -> Result<(CountLedger, bool), String> {
    let mut map: BTreeMap<String, u64> = BTreeMap::new();
    let tracked = tracked_rs_files(dir)?;
    if let Some(files) = &tracked {
        for rel in files {
            let path = dir.join(rel);
            let raw = fs::read_to_string(&path).map_err(|err| format!("{rel}: {err}"))?;
            let stripped = strip_comments_and_strings(&raw);
            count_attributes(rel, &stripped, &mut map);
        }
    }
    count_crap_excludes(dir, &mut map)?;
    Ok((CountLedger { map }, tracked.is_some()))
}

/// Tracked `.rs` files, or `None` when `dir` is not inside a git work tree.
fn tracked_rs_files(dir: &Path) -> Result<Option<Vec<String>>, String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["ls-files", "*.rs"])
        .output()
        .map_err(|err| format!("git ls-files: {err}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        if stderr.contains("not a git repository") {
            return Ok(None);
        }
        return Err("git ls-files failed".to_string());
    }
    let text = String::from_utf8_lossy(&out.stdout);
    Ok(Some(
        text.lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .filter(|line| {
                !line.starts_with("target/")
                    && !line.starts_with("vendor/")
                    && !line.contains("/vendor/")
            })
            .map(str::to_string)
            .collect(),
    ))
}

fn more_source_bytes(i: usize, len: usize) -> bool {
    i < len
}

/// Source byte spans of every comment (line or block), skipping literals.
pub(crate) fn comment_spans(src: &str) -> Vec<(usize, usize)> {
    let bytes = src.as_bytes();
    let mut spans = Vec::new();
    let mut skip_until = 0usize;
    for at in 0..bytes.len() {
        if at < skip_until {
            continue;
        }
        if let Some(end) = scan_comment(bytes, at) {
            spans.push((at, end));
            skip_until = end;
        } else if let Some(end) = scan_literal(bytes, at) {
            skip_until = end;
        }
    }
    spans
}

/// Remove comments and string/char/raw-string literals from Rust source.
pub(crate) fn strip_comments_and_strings(src: &str) -> String {
    let bytes = src.as_bytes();
    let mut out = String::with_capacity(src.len());
    let mut i = 0usize;
    while more_source_bytes(i, bytes.len()) {
        let Some(&b) = bytes.get(i) else {
            break;
        };
        if let Some(next) = scan_comment(bytes, i).or_else(|| scan_literal(bytes, i)) {
            i = next;
            out.push(' ');
            continue;
        }
        out.push(char::from(b));
        i += 1;
    }
    out
}

fn skip_line_comment(bytes: &[u8], mut i: usize) -> usize {
    while bytes.get(i).is_some_and(|ch| *ch != b'\n') {
        i += 1;
    }
    i
}

/// Rust block comments nest: `/* a /* b */ c */` is one comment. Returns the
/// index just past the closing `*/`, or the end of input when unclosed.
fn comment_open(bytes: &[u8], i: usize) -> bool {
    bytes.get(i) == Some(&b'/') && bytes.get(i + 1) == Some(&b'*')
}

fn comment_close(bytes: &[u8], i: usize) -> Option<usize> {
    (bytes.get(i) == Some(&b'*') && bytes.get(i + 1) == Some(&b'/')).then_some(i + 2)
}

fn skip_block_comment(bytes: &[u8], mut i: usize) -> usize {
    let mut depth = 1usize;
    while bytes.get(i).is_some() {
        if comment_open(bytes, i) {
            depth += 1;
            i += 2;
            continue;
        }
        if let Some(next) = comment_close(bytes, i) {
            depth -= 1;
            i = next;
            if depth == 0 {
                return i;
            }
            continue;
        }
        i += 1;
    }
    bytes.len()
}

fn scan_comment(bytes: &[u8], i: usize) -> Option<usize> {
    let opener = bytes.get(i) == Some(&b'/');
    let next = bytes.get(i + 1);
    if opener && next == Some(&b'/') {
        return Some(skip_line_comment(bytes, i + 2));
    }
    if opener && next == Some(&b'*') {
        return Some(skip_block_comment(bytes, i + 2));
    }
    None
}

/// A string, byte string, raw string, char literal or byte char that starts
/// at `i`, and the index just past it. A lifetime or label is not a literal.
fn scan_literal(bytes: &[u8], i: usize) -> Option<usize> {
    match *bytes.get(i)? {
        b'"' => Some(skip_quoted(bytes, i + 1, b'"')),
        b'\'' => char_literal_end(bytes, i),
        b'b' => scan_byte_literal(bytes, i),
        b'r' => raw_string_end(bytes, i),
        _ => None,
    }
}

fn scan_byte_literal(bytes: &[u8], b: usize) -> Option<usize> {
    match *bytes.get(b + 1)? {
        b'"' => Some(skip_quoted(bytes, b + 2, b'"')),
        b'\'' => char_literal_end(bytes, b + 1),
        b'r' => raw_string_end(bytes, b + 1),
        _ => None,
    }
}

/// A char literal is `'c'`, `'\n'`, `'\u{..}'` or a byte char. A lifetime
/// (`'a`, `'static`) or a label (`'outer:`) has no closing quote and stays
/// ordinary text.
fn char_literal_end(bytes: &[u8], quote: usize) -> Option<usize> {
    if bytes.get(quote + 1) == Some(&b'\\') {
        return escape_literal_end(bytes, quote + 2);
    }
    (bytes.get(quote + 2) == Some(&b'\'')).then_some(quote + 3)
}

fn escape_literal_end(bytes: &[u8], body: usize) -> Option<usize> {
    let after = if bytes.get(body) == Some(&b'u') && bytes.get(body + 1) == Some(&b'{') {
        unicode_escape_end(bytes, body + 2)?
    } else {
        body + 1
    };
    (bytes.get(after) == Some(&b'\'')).then_some(after + 1)
}

fn unicode_escape_end(bytes: &[u8], mut i: usize) -> Option<usize> {
    let limit = i.saturating_add(8);
    while i < limit {
        match *bytes.get(i)? {
            b'}' => return Some(i + 1),
            _ => i += 1,
        }
    }
    None
}

/// A raw string ends at `"` plus as many hashes as opened it; zero hashes is
/// `r"..."`. Returns `None` when `r` is not a raw-string opener.
fn raw_string_end(bytes: &[u8], r: usize) -> Option<usize> {
    let mut i = r + 1;
    let mut hashes = 0usize;
    while bytes.get(i) == Some(&b'#') {
        hashes += 1;
        i += 1;
    }
    if bytes.get(i) != Some(&b'"') {
        return None;
    }
    let end = format!("\"{}", "#".repeat(hashes));
    i += 1;
    while let Some(slice) = bytes.get(i..) {
        if slice.starts_with(end.as_bytes()) {
            return Some(i + end.len());
        }
        i += 1;
    }
    Some(bytes.len())
}

fn skip_quoted(bytes: &[u8], mut i: usize, end: u8) -> usize {
    while let Some(&b) = bytes.get(i) {
        if b == b'\\' {
            i += 2;
            continue;
        }
        if b == end {
            return i + 1;
        }
        i += 1;
    }
    i
}

fn count_attributes(rel: &str, stripped: &str, map: &mut BTreeMap<String, u64>) {
    let bytes = stripped.as_bytes();
    let mut i = 0usize;
    while let Some(&b) = bytes.get(i) {
        if b == b'#' {
            if let Some(next) = count_one_attribute(rel, bytes, i, map) {
                i = next;
                continue;
            }
        }
        i += 1;
    }
}

fn count_one_attribute(
    rel: &str,
    bytes: &[u8],
    i: usize,
    map: &mut BTreeMap<String, u64>,
) -> Option<usize> {
    let inner = bytes.get(i + 1) == Some(&b'!');
    let start = if inner { i + 2 } else { i + 1 };
    if bytes.get(start) != Some(&b'[') {
        return None;
    }
    let end = find_attr_end(bytes, start);
    let body = bytes.get(start + 1..end)?;
    let text = String::from_utf8_lossy(body);
    if inner {
        record_inner_attribute(rel, &text, map);
    } else {
        record_outer_attribute(rel, &text, map);
    }
    Some(end.saturating_add(1))
}

fn find_attr_end(bytes: &[u8], start: usize) -> usize {
    let mut depth = 0usize;
    let mut i = start;
    while let Some(&b) = bytes.get(i) {
        if let Some(end) = bracket_step(&mut depth, b, i) {
            return end;
        }
        i += 1;
    }
    bytes.len().saturating_sub(1)
}

fn bracket_step(depth: &mut usize, b: u8, i: usize) -> Option<usize> {
    match b {
        b'[' => *depth += 1,
        b']' => {
            *depth = depth.saturating_sub(1);
            if *depth == 0 {
                return Some(i);
            }
        }
        _ => {}
    }
    None
}

fn record_outer_attribute(rel: &str, body: &str, map: &mut BTreeMap<String, u64>) {
    let trimmed = body.trim();
    if record_skip_or_cfg(rel, trimmed, map) {
        return;
    }
    let kind = trimmed
        .strip_prefix("allow(")
        .map(|rest| ("allow", rest))
        .or_else(|| trimmed.strip_prefix("expect(").map(|rest| ("expect", rest)));
    if let Some((kind, rest)) = kind {
        bump_lints(rel, kind, rest, map);
    }
}

fn record_inner_attribute(rel: &str, body: &str, map: &mut BTreeMap<String, u64>) {
    let trimmed = body.trim();
    if record_skip_or_cfg(rel, trimmed, map) {
        return;
    }
    if let Some(rest) = trimmed.strip_prefix("allow(") {
        bump_lints(rel, "allow", rest, map);
    } else if let Some(rest) = trimmed.strip_prefix("expect(") {
        bump_lints(rel, "expect", rest, map);
    }
}

fn record_mutants_skip(rel: &str, trimmed: &str, map: &mut BTreeMap<String, u64>) -> bool {
    if !trimmed.contains("mutants::skip") {
        return false;
    }
    let key = format!("{rel}::mutants::skip");
    *map.entry(key).or_insert(0) += 1;
    true
}

/// `cfg_attr(pred, attribute, ...)`: the predicate may hold commas inside
/// `all(...)`, `any(...)` or `not(...)`, so the split is by balanced
/// parentheses, not the first comma. Every attribute after the predicate is
/// recorded, including a list of two.
fn record_cfg_attr_suppressions(rel: &str, trimmed: &str, map: &mut BTreeMap<String, u64>) -> bool {
    let Some(rest) = trimmed.strip_prefix("cfg_attr(") else {
        return false;
    };
    let inner = rest.trim_end_matches(')');
    for attr in split_top_level(inner).into_iter().skip(1) {
        record_outer_attribute(rel, attr.trim(), map);
    }
    true
}

/// Split `text` on commas that are not inside `()`, `[]` or `{}`.
fn split_top_level(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    for (i, ch) in text.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(&text[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&text[start..]);
    parts
}

fn record_skip_or_cfg(rel: &str, trimmed: &str, map: &mut BTreeMap<String, u64>) -> bool {
    record_mutants_skip(rel, trimmed, map) || record_cfg_attr_suppressions(rel, trimmed, map)
}

fn bump_lints(rel: &str, kind: &str, rest: &str, map: &mut BTreeMap<String, u64>) {
    for lint in lint_names_in(rest) {
        let key = format!("{rel}::{kind}({lint})");
        *map.entry(key).or_insert(0) += 1;
    }
}

fn unwrap_lint_group(attr: &str) -> &str {
    let attr = attr.trim();
    let inner = attr
        .strip_prefix("allow(")
        .or_else(|| attr.strip_prefix("expect("))
        .unwrap_or(attr);
    inner.trim_end_matches(')').trim_end_matches(']')
}

fn is_lint_group(part: &str) -> bool {
    part.starts_with("allow(") || part.starts_with("expect(")
}

fn is_sentinel(part: &str) -> bool {
    part.is_empty() || part == "allow" || part == "expect" || part.starts_with("cfg_attr")
}

/// A lint path, or `None` for an attribute argument (`reason = "..."`) or a
/// sentinel word.
fn lint_name(part: &str) -> Option<String> {
    let part = part.trim();
    if is_sentinel(part) || part.contains('(') || part.contains('=') {
        return None;
    }
    Some(part.to_string())
}

fn lint_names_in(attr: &str) -> Vec<String> {
    let mut names = Vec::new();
    for part in unwrap_lint_group(attr).split(',') {
        let part = part.trim();
        if is_lint_group(part) {
            names.extend(lint_names_in(part));
            continue;
        }
        names.extend(lint_name(part));
    }
    names
}

fn count_crap_excludes(dir: &Path, map: &mut BTreeMap<String, u64>) -> Result<(), String> {
    let path = dir.join(".cargo-crap.toml");
    let Ok(raw) = fs::read_to_string(&path) else {
        return Ok(());
    };
    let Ok(table) = raw.parse::<toml::Table>() else {
        return Ok(());
    };
    let Some(excludes) = table.get("exclude").and_then(toml::Value::as_array) else {
        return Ok(());
    };
    for value in excludes {
        if value.as_str().is_some() {
            let key = ".cargo-crap.toml::exclude".to_string();
            *map.entry(key).or_insert(0) += 1;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::fs;
    use std::process::Command;

    use crate::scope::Scope;

    use super::{census, more_source_bytes, strip_comments_and_strings, tracked_rs_files};

    fn git_fixture(name: &str, files: &[(&str, &str)]) -> crate::scratch::Scratch {
        let root = crate::scratch::Scratch::temp(&format!("tops-supp-{name}")).expect("scratch");
        fs::create_dir_all(&root).expect("mkdir");
        Command::new("git")
            .args(["init", "-q"])
            .arg(&*root)
            .status()
            .expect("git init");
        for (rel, body) in files {
            let path = root.join(rel);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).expect("parent");
            }
            fs::write(&path, body).expect("write");
            Command::new("git")
                .args(["-C"])
                .arg(&*root)
                .args(["add", rel])
                .status()
                .expect("git add");
        }
        Command::new("git")
            .args(["-C"])
            .arg(&*root)
            .args(["commit", "-qm", "init", "--"])
            .status()
            .expect("git commit");
        root
    }

    fn census_of(name: &str, files: &[(&str, &str)]) -> BTreeMap<String, u64> {
        let root = git_fixture(name, files);
        let scope = Scope::new(&root, &root, &[]);
        let (ledger, tracked) = census(&root, &scope).expect("census");
        fs::remove_dir_all(root).ok();
        assert!(tracked, "the fixture is a git work tree");
        ledger.map
    }

    #[test]
    fn census_counts_every_suppression_form() {
        let map = census_of(
            "forms",
            &[(
                "src/lib.rs",
                "#![allow(dead_code)]\n#[allow(clippy::panic, clippy::todo)]\n#[expect(clippy::unwrap_used)]\n#[mutants::skip]\n#[cfg_attr(test, allow(clippy::indexing_slicing))]\nfn f() {}\n",
            )],
        );
        for key in [
            "src/lib.rs::allow(dead_code)",
            "src/lib.rs::allow(clippy::panic)",
            "src/lib.rs::allow(clippy::todo)",
            "src/lib.rs::expect(clippy::unwrap_used)",
            "src/lib.rs::mutants::skip",
            "src/lib.rs::allow(clippy::indexing_slicing)",
        ] {
            assert_eq!(map.get(key).copied(), Some(1), "{key} in {map:?}");
        }
        assert_eq!(map.len(), 6, "{map:?}");
    }

    #[test]
    fn a_single_lifetime_does_not_hide_later_attributes() {
        let map = census_of(
            "lifetime-one",
            &[(
                "src/lib.rs",
                "pub fn f() -> &'static str { \"x\" }\n#[allow(clippy::unwrap_used)]\npub fn g() {}\n",
            )],
        );
        assert_eq!(
            map.get("src/lib.rs::allow(clippy::unwrap_used)").copied(),
            Some(1),
            "{map:?}"
        );
        assert_eq!(map.len(), 1, "{map:?}");
    }

    #[test]
    fn lifetimes_labels_and_literals_are_told_apart() {
        let src = concat!(
            "pub struct S<'a> { x: &'a str }\n",
            "pub fn f<'b>(x: &'b str) -> &'static str { 'outer: loop { break 'outer; } x }\n",
            "const A: char = '\\'';\n",
            "const B: char = '\\\\';\n",
            "const C: char = 'x';\n",
            "const D: char = '\\u{1F600}';\n",
            "const E: char = '\"';\n",
            "const F: u8 = b'x';\n",
            "const G: &str = \"#[allow(clippy::fake)]\";\n",
            "const H: &[u8] = b\"#[allow(clippy::fake)]\";\n",
            "const I: &str = r\"#[allow(clippy::fake)]\";\n",
            "const J: &str = r#\"#[allow(clippy::fake)]\"#;\n",
            "const K: &[u8] = br\"#[allow(clippy::fake)]\";\n",
            "const L: &[u8] = br#\"#[allow(clippy::fake)]\"#;\n",
            "#[allow(clippy::unwrap_used)]\n",
            "pub fn g() {}\n",
        );
        let map = census_of("literals", &[("src/lib.rs", src)]);
        assert_eq!(
            map.get("src/lib.rs::allow(clippy::unwrap_used)").copied(),
            Some(1),
            "{map:?}"
        );
        assert_eq!(map.len(), 1, "{map:?}");
    }

    #[test]
    fn a_nested_block_comment_hides_every_attribute_inside() {
        let map = census_of(
            "nested-comment",
            &[(
                "src/lib.rs",
                "/* outer /* inner */ #[allow(clippy::panic)] still a comment */\n#[allow(clippy::todo)]\nfn f() {}\n",
            )],
        );
        assert_eq!(
            map.get("src/lib.rs::allow(clippy::todo)").copied(),
            Some(1),
            "{map:?}"
        );
        assert!(!map.keys().any(|key| key.contains("panic")), "{map:?}");
    }

    #[test]
    fn cfg_attr_counts_through_a_nested_predicate() {
        let map = census_of(
            "cfg-pred",
            &[(
                "src/lib.rs",
                "#[cfg_attr(all(unix, test), expect(clippy::print_stdout))]\n\
                 #[cfg_attr(feature = \"a,b\", allow(clippy::panic))]\n\
                 #[cfg_attr(test, allow(clippy::unwrap_used), expect(clippy::todo))]\n\
                 #[cfg_attr(all(a, b), allow(x, y))]\n\
                 fn f() {}\n",
            )],
        );
        for key in [
            "src/lib.rs::expect(clippy::print_stdout)",
            "src/lib.rs::allow(clippy::panic)",
            "src/lib.rs::allow(clippy::unwrap_used)",
            "src/lib.rs::expect(clippy::todo)",
            "src/lib.rs::allow(x)",
            "src/lib.rs::allow(y)",
        ] {
            assert_eq!(map.get(key).copied(), Some(1), "{key} in {map:?}");
        }
        assert_eq!(map.len(), 6, "{map:?}");
    }

    #[test]
    fn bare_sentinel_words_are_not_lints() {
        let map = census_of(
            "sentinels",
            &[(
                "src/lib.rs",
                "#![allow(expect)]\n#[allow(allow, expect)]\nfn f() {}\n",
            )],
        );
        assert!(map.is_empty(), "{map:?}");
    }

    #[test]
    fn an_attribute_argument_is_not_a_lint() {
        let map = census_of(
            "reason",
            &[(
                "src/lib.rs",
                "#[allow(clippy::panic, reason = \"because the regex is a literal\")]\n#[expect(clippy::unwrap_used, reason = \"caller checked\")]\nfn f() {}\n",
            )],
        );
        assert_eq!(
            map.get("src/lib.rs::allow(clippy::panic)").copied(),
            Some(1),
            "{map:?}"
        );
        assert_eq!(
            map.get("src/lib.rs::expect(clippy::unwrap_used)").copied(),
            Some(1),
            "{map:?}"
        );
        assert!(!map.keys().any(|key| key.contains("reason")), "{map:?}");
        assert_eq!(map.len(), 2, "{map:?}");
    }

    #[test]
    fn a_plain_directory_has_no_tracked_files() {
        let root = crate::scratch::Scratch::temp("tops-supp-plain").expect("scratch");
        fs::remove_dir_all(&root).ok();
        fs::create_dir_all(root.join("src")).expect("src");
        fs::write(root.join("src/lib.rs"), "#[allow(clippy::todo)]\n").expect("lib");
        let scope = Scope::new(&root, &root, &[]);
        let (ledger, tracked) = census(&root, &scope).expect("census");
        fs::remove_dir_all(&root).ok();
        assert!(!tracked, "a plain directory is no work tree");
        assert!(ledger.is_empty(), "{:?}", ledger.map);
    }

    #[test]
    fn a_broken_index_is_an_error_not_an_empty_census() {
        let root = git_fixture("broken-index", &[("src/lib.rs", "pub fn ok() {}\n")]);
        fs::write(root.join(".git/index"), "not an index\n").expect("corrupt index");
        let scope = Scope::new(&root, &root, &[]);
        let err = census(&root, &scope).unwrap_err();
        fs::remove_dir_all(root).ok();
        assert!(err.contains("git ls-files failed"), "{err}");
    }

    #[test]
    fn a_nested_bracket_in_an_attribute_does_not_end_it_early() {
        let map = census_of(
            "nested-bracket",
            &[(
                "src/lib.rs",
                "#[my_macro(v[0], #[allow(clippy::fake)])]\n#[allow(clippy::todo)]\nfn f() {}\n",
            )],
        );
        assert_eq!(
            map.get("src/lib.rs::allow(clippy::todo)").copied(),
            Some(1),
            "{map:?}"
        );
        assert!(!map.keys().any(|key| key.contains("fake")), "{map:?}");
    }

    #[test]
    fn root_vendor_files_are_not_counted() {
        let map = census_of(
            "vendor",
            &[
                ("vendor/lib.rs", "#[allow(clippy::panic)]\n"),
                ("src/tests/vendor/a.rs", "#[allow(clippy::todo)]\n"),
                ("src/lib.rs", "pub fn ok() {}\n"),
            ],
        );
        assert!(map.is_empty(), "{map:?}");
    }

    #[test]
    fn tracked_rs_files_lists_git_tracked_rs_paths() {
        let root = git_fixture(
            "tracked",
            &[
                ("src/a.rs", "#[allow(clippy::todo)] fn a() {}\n"),
                ("readme.md", "n/a\n"),
            ],
        );
        let paths = tracked_rs_files(&root)
            .expect("tracked")
            .expect("a git work tree");
        assert!(paths.iter().any(|p| p == "src/a.rs"), "{paths:?}");
        assert!(!paths.iter().any(|p| p.ends_with(".md")), "{paths:?}");
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn census_counts_allows_and_crap_excludes() {
        let map = census_of(
            "census",
            &[
                (
                    "src/lib.rs",
                    "#[allow(clippy::unwrap_used)]\n#[expect(clippy::todo)] fn f() {}\n",
                ),
                (".cargo-crap.toml", "exclude = [\"skip-me\", \"and-me\"]\n"),
            ],
        );
        assert_eq!(
            map.get("src/lib.rs::allow(clippy::unwrap_used)").copied(),
            Some(1),
            "{map:?}"
        );
        assert_eq!(
            map.get("src/lib.rs::expect(clippy::todo)").copied(),
            Some(1),
            "{map:?}"
        );
        assert_eq!(
            map.get(".cargo-crap.toml::exclude").copied(),
            Some(2),
            "{map:?}"
        );
    }

    #[test]
    fn census_counts_nested_allow_groups_and_skips_sentinels() {
        let map = census_of(
            "nested-allow",
            &[(
                "src/lib.rs",
                "#[allow(outer, allow(inner), plain, expect)]\nfn f() {}\n",
            )],
        );
        for key in [
            "src/lib.rs::allow(outer)",
            "src/lib.rs::allow(inner)",
            "src/lib.rs::allow(plain)",
        ] {
            assert_eq!(map.get(key).copied(), Some(1), "{key} in {map:?}");
        }
        assert!(
            !map.keys().any(|key| key.contains("allow(expect)")),
            "{map:?}"
        );
    }

    #[test]
    fn strip_removes_line_and_nested_block_comments() {
        assert_eq!(strip_comments_and_strings("// only\nnext"), " \nnext");
        assert_eq!(strip_comments_and_strings("x // tail"), "x  ");
        assert_eq!(strip_comments_and_strings("a/*b*/c"), "a c");
        let nested = strip_comments_and_strings("x /* a /* b */ c */ y");
        assert!(
            !nested.contains('a') && !nested.contains('b') && !nested.contains('c'),
            "{nested}"
        );
        assert!(nested.starts_with('x') && nested.ends_with('y'), "{nested}");
        assert_eq!(
            strip_comments_and_strings("keep/* one */#[allow(lint)]"),
            "keep #[allow(lint)]"
        );
        assert_eq!(strip_comments_and_strings("/* unclosed"), " ");
        assert_eq!(strip_comments_and_strings("/* x // y */ z"), "  z");
        let doubled = strip_comments_and_strings("/* a ** b */ #[allow(z)]");
        assert!(doubled.contains("allow(z)"), "{doubled}");
    }

    #[test]
    fn strip_removes_strings_chars_and_raw_strings_but_keeps_attributes() {
        let src = r##"fn f() { let _ = "has // and /* no */"; } #[allow(dead_code)] fn g() {}"##;
        let stripped = strip_comments_and_strings(src);
        assert!(!stripped.contains("no */"), "{stripped}");
        assert!(stripped.contains("dead_code"), "{stripped}");
        assert_eq!(
            strip_comments_and_strings(r#"let s = r"a"; #[allow(z)]"#),
            r#"let s =  ; #[allow(z)]"#
        );
        assert_eq!(
            strip_comments_and_strings(r##"let s = r#"a"#; #[allow(z)]"##),
            r#"let s =  ; #[allow(z)]"#
        );
        assert_eq!(
            strip_comments_and_strings(r#"let s = "a\"b"; #[allow(z)]"#),
            r#"let s =  ; #[allow(z)]"#
        );
        assert_eq!(strip_comments_and_strings("let c = 'x';"), "let c =  ;");
        assert_eq!(
            strip_comments_and_strings("let c = '\\u{1F600}';"),
            "let c =  ;"
        );
        assert_eq!(
            strip_comments_and_strings("let c = '\\u';"),
            "let c =  ;",
            "the unicode branch needs the opening brace"
        );
        assert_eq!(
            strip_comments_and_strings("let c = '\\u{12345678}';"),
            "let c = '\\u{12345678}';",
            "an escape body past the unicode limit is not a literal"
        );
        assert_eq!(strip_comments_and_strings("let c = '\\n';"), "let c =  ;");
        assert_eq!(
            strip_comments_and_strings("let s: &'static str = \"a\";"),
            "let s: &'static str =  ;"
        );
    }

    #[test]
    fn the_scanner_does_not_mistake_code_for_a_comment_or_a_literal() {
        assert_eq!(
            strip_comments_and_strings("pre//\npost"),
            "pre \npost",
            "a line comment starts past its two slashes"
        );
        assert_eq!(
            strip_comments_and_strings("let x = a / b;"),
            "let x = a / b;",
            "a lone slash is division"
        );
        let star_pair = strip_comments_and_strings("a**b #[allow(z)]");
        assert!(star_pair.contains("allow(z)"), "{star_pair}");
        let star_slash = strip_comments_and_strings("a*/b #[allow(z)]");
        assert!(star_slash.contains("allow(z)"), "{star_slash}");
        let late = strip_comments_and_strings("xxxxx/*x*/ #[allow(z)]");
        assert!(late.contains("allow(z)"), "{late}");
        assert_eq!(
            strip_comments_and_strings(r#"let v = b"a";"#),
            "let v =  ;",
            "a byte string is one literal"
        );
        assert_eq!(
            strip_comments_and_strings("let v = b'x';"),
            "let v =  ;",
            "a byte char is one literal"
        );
        assert_eq!(
            strip_comments_and_strings(r##"let v = br"a";"##),
            "let v =  ;",
            "a raw byte string is one literal"
        );
        assert_eq!(
            strip_comments_and_strings(r##"let v = br#"a"#;"##),
            "let v =  ;",
            "a hashed raw byte string is one literal"
        );
    }

    #[test]
    fn length_helpers_agree_at_the_boundaries() {
        assert!(more_source_bytes(0, 1));
        assert!(!more_source_bytes(0, 0));
        assert!(!more_source_bytes(1, 1));
    }
}
