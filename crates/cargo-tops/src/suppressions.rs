//! Suppression census for the lint ratchet (`suppressions` in Baseline v2).
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::Command;

use crate::lint_ratchet::CountLedger;

/// Strip comments and string literals, then count suppressions in tracked `.rs`
/// files and `.cargo-crap.toml` excludes.
pub(crate) fn census(dir: &Path, _scope: &crate::scope::Scope) -> Result<CountLedger, String> {
    let mut map: BTreeMap<String, u64> = BTreeMap::new();
    for rel in tracked_rs_files(dir)? {
        let path = dir.join(&rel);
        let raw = fs::read_to_string(&path).map_err(|err| format!("{rel}: {err}"))?;
        let stripped = strip_comments_and_strings(&raw);
        count_attributes(&rel, &stripped, &mut map);
    }
    count_crap_excludes(dir, &mut map)?;
    Ok(CountLedger { map })
}

fn tracked_rs_files(dir: &Path) -> Result<Vec<String>, String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["ls-files", "*.rs"])
        .output()
        .map_err(|err| format!("git ls-files: {err}"))?;
    if !out.status.success() {
        return Err("git ls-files failed".to_string());
    }
    let text = String::from_utf8_lossy(&out.stdout);
    Ok(text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .filter(|line| !line.starts_with("target/") && !line.contains("/vendor/"))
        .map(str::to_string)
        .collect())
}

fn more_source_bytes(i: usize, len: usize) -> bool {
    i < len
}

fn block_comment_closes(i: usize, bytes: &[u8]) -> bool {
    bytes.get(i) == Some(&b'*') && bytes.get(i + 1) == Some(&b'/')
}

fn block_comment_continues(i: usize, len: usize, bytes: &[u8]) -> bool {
    i + 1 < len && !block_comment_closes(i, bytes)
}

/// Remove comments and string/char/raw-string literals from Rust source.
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

fn skip_block_comment(bytes: &[u8], mut i: usize) -> usize {
    while block_comment_continues(i, bytes.len(), bytes) {
        i += 1;
    }
    (i + 2).min(bytes.len())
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

fn scan_literal(bytes: &[u8], i: usize) -> Option<usize> {
    let b = *bytes.get(i)?;
    if b == b'"' || b == b'\'' {
        return Some(skip_quoted(bytes, i + 1, b));
    }
    if b == b'r' && bytes.get(i + 1) == Some(&b'#') {
        return Some(skip_raw_string(bytes, i));
    }
    None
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

fn skip_raw_string(bytes: &[u8], start: usize) -> usize {
    let mut i = start + 1;
    let mut hashes = 0usize;
    while bytes.get(i) == Some(&b'#') {
        hashes += 1;
        i += 1;
    }
    if bytes.get(i) != Some(&b'"') {
        return start + 1;
    }
    i += 1;
    let end = format!("\"{}", "#".repeat(hashes));
    let end_bytes = end.as_bytes();
    while let Some(slice) = bytes.get(i..) {
        if slice.starts_with(end_bytes) {
            return i + end_bytes.len();
        }
        i += 1;
    }
    bytes.len()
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

fn record_cfg_attr_suppressions(rel: &str, trimmed: &str, map: &mut BTreeMap<String, u64>) -> bool {
    let Some(rest) = trimmed.strip_prefix("cfg_attr(") else {
        return false;
    };
    let inner = rest.trim_end_matches(')');
    let Some((_pred, attrs)) = inner.split_once(',') else {
        return true;
    };
    let attrs = attrs.trim();
    if let Some(nested) = attrs.strip_prefix("allow(") {
        for lint in lint_names_in(nested.trim_end_matches(')')) {
            let key = format!("{rel}::allow({lint})");
            *map.entry(key).or_insert(0) += 1;
        }
    } else if let Some(nested) = attrs.strip_prefix("expect(") {
        for lint in lint_names_in(nested.trim_end_matches(')')) {
            let key = format!("{rel}::expect({lint})");
            *map.entry(key).or_insert(0) += 1;
        }
    }
    true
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

fn lint_name(part: &str) -> Option<String> {
    let part = part.trim();
    if is_sentinel(part) || part.contains('(') {
        return None;
    }
    let name = part.split('=').next().unwrap_or(part).trim();
    (!name.is_empty()).then(|| name.to_string())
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

    use super::{census, strip_comments_and_strings, tracked_rs_files};

    fn git_fixture(name: &str, files: &[(&str, &str)]) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("tops-supp-{name}-{}", std::process::id()));
        fs::remove_dir_all(&root).ok();
        fs::create_dir_all(&root).expect("mkdir");
        Command::new("git")
            .args(["init", "-q"])
            .arg(&root)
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
                .arg(&root)
                .args(["add", rel])
                .status()
                .expect("git add");
        }
        Command::new("git")
            .args(["-C"])
            .arg(&root)
            .args(["commit", "-qm", "init", "--"])
            .status()
            .expect("git commit");
        root
    }

    #[test]
    fn tracked_rs_files_lists_git_tracked_rs_paths() {
        let root = git_fixture(
            "tracked",
            &[
                ("src/a.rs", "#[allow(clippy::todo)] fn a() {}\n"),
                ("src/vendor/b.rs", "fn b() {}\n"),
                ("readme.md", "n/a\n"),
            ],
        );
        let paths = tracked_rs_files(&root).expect("tracked");
        assert!(paths.iter().any(|p| p == "src/a.rs"), "{paths:?}");
        assert!(!paths.iter().any(|p| p.contains("vendor/")), "{paths:?}");
        assert!(!paths.iter().any(|p| p.ends_with(".md")), "{paths:?}");
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn census_counts_allows_and_crap_excludes() {
        let root = git_fixture(
            "census",
            &[
                (
                    "src/lib.rs",
                    "#[allow(clippy::unwrap_used)]\n#[expect(clippy::todo)] fn f() {}\n",
                ),
                (".cargo-crap.toml", "exclude = [\"skip-me\"]\n"),
            ],
        );
        let scope = Scope::new(&root, &root, &[]);
        let ledger = census(&root, &scope).expect("census");
        assert_eq!(
            ledger
                .map
                .get("src/lib.rs::allow(clippy::unwrap_used)")
                .copied(),
            Some(1),
            "{:?}",
            ledger.map
        );
        assert_eq!(
            ledger.map.get("src/lib.rs::expect(clippy::todo)").copied(),
            Some(1),
            "{:?}",
            ledger.map
        );
        assert_eq!(
            ledger.map.get(".cargo-crap.toml::exclude").copied(),
            Some(1),
            "{:?}",
            ledger.map
        );
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn strip_handles_empty_and_eof_line_comments() {
        assert_eq!(strip_comments_and_strings(""), "");
        assert_eq!(strip_comments_and_strings("x"), "x");
        assert_eq!(strip_comments_and_strings("code // tail"), "code  ");
        assert_eq!(strip_comments_and_strings("code //"), "code  ");
        assert_eq!(strip_comments_and_strings("// only\nnext"), " \nnext");
        assert_eq!(
            strip_comments_and_strings("fn div() { let _ = a / 2; }"),
            "fn div() { let _ = a / 2; }"
        );
    }

    #[test]
    fn block_comment_continues_edges_only() {
        let star_not_slash = b"/* * */";
        assert!(!super::block_comment_closes(3, star_not_slash));
        assert!(super::block_comment_continues(
            3,
            star_not_slash.len(),
            star_not_slash
        ));
        let closed = b"/*a*/";
        assert!(super::block_comment_closes(3, closed));
        assert!(!super::block_comment_continues(3, closed.len(), closed));
        assert!(!super::block_comment_continues(4, closed.len(), closed));
        assert!(!super::block_comment_continues(
            closed.len(),
            closed.len(),
            closed
        ));
    }

    #[test]
    fn strip_walks_every_byte_without_running_past_the_end() {
        let bytes = b"a/*b*/c";
        assert!(!super::more_source_bytes(3, 3));
        assert!(super::more_source_bytes(2, 3));
        assert!(super::more_source_bytes(0, 1));
        assert!(!super::more_source_bytes(0, 0));
        assert!(super::block_comment_continues(3, bytes.len(), bytes));
        assert!(!super::block_comment_continues(4, bytes.len(), bytes));
        assert!(!super::block_comment_continues(6, bytes.len(), bytes));
        assert_eq!(strip_comments_and_strings("ab"), "ab");
        assert_eq!(strip_comments_and_strings(&"x".repeat(8)), "x".repeat(8));
        assert_eq!(strip_comments_and_strings("/"), "/");
        assert_eq!(strip_comments_and_strings("//\n//\n"), " \n \n");
        assert_eq!(strip_comments_and_strings("x/*y*/"), "x ");
        assert_eq!(strip_comments_and_strings("x/* * */y"), "x y");
    }

    #[test]
    fn block_comment_loop_stops_on_star_slash_at_length_boundaries() {
        assert_eq!(strip_comments_and_strings("/*x*/"), " ");
        assert_eq!(strip_comments_and_strings("a/*b*/c"), "a c");
        assert_eq!(strip_comments_and_strings("/* unclosed"), " ");
        assert_eq!(strip_comments_and_strings("/*/"), " ");
        assert_eq!(strip_comments_and_strings("/*"), " ");
        assert_eq!(strip_comments_and_strings("x/* still not closed"), "x ");
        assert_eq!(
            strip_comments_and_strings("keep/* one */#[allow(lint)]"),
            "keep #[allow(lint)]"
        );
    }

    #[test]
    fn line_comment_advances_exactly_past_slashes_before_newline() {
        assert_eq!(strip_comments_and_strings("//x"), " ");
        assert_eq!(strip_comments_and_strings("x//"), "x ");
        assert_eq!(strip_comments_and_strings("a//b"), "a ");
        assert_eq!(strip_comments_and_strings("a//b\nc"), "a \nc");
        assert_eq!(strip_comments_and_strings("pre//\npost"), "pre \npost");
        assert_eq!(
            strip_comments_and_strings("// #[allow(fake)]\n#[allow(real)]"),
            " \n#[allow(real)]"
        );
    }

    #[test]
    fn slash_star_after_code_is_not_a_line_comment() {
        assert_eq!(strip_comments_and_strings("a/* not line"), "a ");
        assert_eq!(
            strip_comments_and_strings("let z = x / * y;"),
            "let z = x / * y;"
        );
    }

    #[test]
    fn slashes_inside_strings_do_not_start_comments() {
        let src = r#"fn f() { let _ = "has // and /* no comment"; } #[allow(dead_code)] fn g() {}"#;
        let stripped = strip_comments_and_strings(src);
        assert!(!stripped.contains("not comment"));
        assert!(stripped.contains("dead_code"));
    }

    #[test]
    fn block_comments_are_removed_but_attributes_remain() {
        let src = "fn h() { /* #[allow(clippy::todo)] */ } #[allow(clippy::panic)] fn i() {}";
        let stripped = strip_comments_and_strings(src);
        assert!(!stripped.contains("clippy::todo"));
        assert!(stripped.contains("clippy::panic"));
    }

    #[test]
    fn line_comments_skip_to_newline() {
        let src = "// #[allow(clippy::todo)]\n#[allow(clippy::unwrap_used)] fn j() {}";
        let stripped = strip_comments_and_strings(src);
        assert!(!stripped.contains("clippy::todo"));
        assert!(stripped.contains("clippy::unwrap_used"));
    }

    #[test]
    fn comments_and_strings_are_stripped_before_counting() {
        let src = r#"
// #[allow(dead_code)]
fn f() {
    let _ = "/* #[expect(clippy::todo)] */";
}
#[allow(clippy::unwrap_used)]
fn g() {}
"#;
        let stripped = strip_comments_and_strings(src);
        assert!(!stripped.contains("dead_code"));
        assert!(stripped.contains("unwrap_used"));
    }

    #[test]
    fn raw_strings_are_stripped() {
        let src = r##"fn h() { let _ = r#"#[allow(clippy::todo)]"#; } #[expect(clippy::panic)] fn i() {}"##;
        let stripped = strip_comments_and_strings(src);
        assert!(!stripped.contains("clippy::todo"));
        assert!(stripped.contains("clippy::panic"));
    }

    #[test]
    fn quoted_and_char_literals_start_after_the_opening_quote() {
        assert_eq!(
            strip_comments_and_strings(r#"let s = "inside";"#),
            r#"let s =  ;"#
        );
        assert_eq!(strip_comments_and_strings("let c = '\\n';"), "let c =  ;");
        assert_eq!(
            strip_comments_and_strings(r#"x "a\"b" #[allow(z)]"#),
            r#"x   #[allow(z)]"#
        );
    }

    #[test]
    fn block_comment_closes_quickly() {
        let start = std::time::Instant::now();
        assert_eq!(strip_comments_and_strings("/* */"), " ");
        assert!(start.elapsed().as_secs() < 2);
        assert_eq!(strip_comments_and_strings("ab/*c*/d"), "ab d");
    }

    #[test]
    fn skip_quoted_returns_past_the_closing_delimiter() {
        let bytes = br#"x "a" y"#;
        assert_eq!(super::skip_quoted(bytes, 3, b'"'), 5);
        assert_eq!(super::skip_quoted(b"\"", 1, b'"'), 1);
        assert_eq!(super::skip_quoted(b"ab", 2, b'"'), 2);
    }

    #[test]
    fn skip_raw_string_returns_past_the_closing_hashes() {
        let bytes: &[u8] = b"r##\"x\"##";
        assert!(super::skip_raw_string(bytes, 0) > 5);
        assert_eq!(super::skip_raw_string(b"r", 0), 1);
    }

    #[test]
    fn raw_string_prefix_needs_hash_after_r() {
        let plain = strip_comments_and_strings("let _ = rb; #[allow(z)]");
        assert!(plain.contains("allow(z)"));
        let raw = strip_comments_and_strings(r##"let _ = r#"#[allow(z)]"#;"##);
        assert!(!raw.contains("allow(z)"));
    }

    #[test]
    fn strip_advances_one_byte_per_literal_codepoint() {
        assert_eq!(strip_comments_and_strings("a#"), "a#");
        assert_eq!(strip_comments_and_strings("ax"), "ax");
    }

    #[test]
    fn block_comment_opener_advances_past_star_slash_markers() {
        assert_eq!(strip_comments_and_strings("/*"), " ");
        assert_eq!(strip_comments_and_strings("/*x"), " ");
        assert_eq!(strip_comments_and_strings("/**/"), " ");
        assert_eq!(strip_comments_and_strings("a/**/b"), "a b");
        assert_eq!(strip_comments_and_strings("x/*"), "x ");
    }

    #[test]
    fn raw_prefix_requires_hash_immediately_after_r() {
        assert_eq!(strip_comments_and_strings("r"), "r");
        assert_eq!(strip_comments_and_strings("r#"), " #");
        assert_eq!(strip_comments_and_strings("ar#\"nope\"#"), "a ");
        assert!(!strip_comments_and_strings("r#\"ok\"#").contains("ok"));
    }

    #[test]
    fn skip_quoted_stops_at_eof_or_on_delimiter_boundary() {
        assert_eq!(super::skip_quoted(b"", 0, b'"'), 0);
        assert_eq!(super::skip_quoted(b"\"\"", 1, b'"'), 2);
        assert_eq!(super::skip_quoted(b"ab\"", 1, b'"'), 3);
        assert_eq!(super::skip_quoted(b"''", 1, b'\''), 2);
        assert_eq!(
            strip_comments_and_strings(r#"let s = "a\"b";"#),
            r#"let s =  ;"#
        );
    }

    #[test]
    fn skip_raw_string_counts_hash_delimiters() {
        assert_eq!(super::skip_raw_string(b"r", 0), 1);
        let empty = b"r#\"\"#";
        assert_eq!(super::skip_raw_string(empty, 0), empty.len());
        let long = b"r####\"x\"####";
        assert_eq!(super::skip_raw_string(long, 0), long.len());
    }

    #[test]
    fn census_counts_nested_allow_names_in_comma_lists() {
        let root = git_fixture(
            "nested-allow",
            &[(
                "src/lib.rs",
                "#[allow(outer, allow(inner), plain)]\nfn f() {}\n",
            )],
        );
        let scope = Scope::new(&root, &root, &[]);
        let ledger = census(&root, &scope).expect("census");
        assert_eq!(ledger.map.get("src/lib.rs::allow(outer)").copied(), Some(1));
        assert_eq!(ledger.map.get("src/lib.rs::allow(inner)").copied(), Some(1));
        assert_eq!(ledger.map.get("src/lib.rs::allow(plain)").copied(), Some(1));
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn census_counts_many_inline_attributes_without_trailing_newline() {
        let attrs: String = (0..24).map(|n| format!("#[allow(lint_{n})] ")).collect();
        let root = git_fixture(
            "many-inline",
            &[("src/lib.rs", &format!("{attrs}fn tail() {{}}\n"))],
        );
        let scope = Scope::new(&root, &root, &[]);
        let ledger = census(&root, &scope).expect("census");
        for n in 0..24 {
            assert_eq!(
                ledger
                    .map
                    .get(&format!("src/lib.rs::allow(lint_{n})"))
                    .copied(),
                Some(1),
                "n={n} {:?}",
                ledger.map
            );
        }
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn census_counts_allow_after_brackets_on_the_same_line() {
        let root = git_fixture(
            "same-line-brackets",
            &[(
                "src/lib.rs",
                "#[doc = \"[see]\"] #[allow(unwrap_used)]\nfn f() {}\n",
            )],
        );
        let scope = Scope::new(&root, &root, &[]);
        let ledger = census(&root, &scope).expect("census");
        assert_eq!(
            ledger.map.get("src/lib.rs::allow(unwrap_used)").copied(),
            Some(1),
            "{:?}",
            ledger.map
        );
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn census_counts_comma_lists_cfg_attr_inner_and_mutants_skip() {
        let root = git_fixture(
            "lists",
            &[(
                "src/lib.rs",
                "#![allow(dead_code)]\n\
                 #[mutants::skip]\n\
                 #[cfg_attr(test, allow(one, two))]\n\
                 #[allow(three, expect, four)]\n\
                 fn f() {}\n",
            )],
        );
        let scope = Scope::new(&root, &root, &[]);
        let ledger = census(&root, &scope).expect("census");
        assert_eq!(
            ledger.map.get("src/lib.rs::mutants::skip").copied(),
            Some(1),
            "{:?}",
            ledger.map
        );
        assert_eq!(ledger.map.get("src/lib.rs::allow(one)").copied(), Some(1));
        assert_eq!(ledger.map.get("src/lib.rs::allow(two)").copied(), Some(1));
        assert_eq!(ledger.map.get("src/lib.rs::allow(three)").copied(), Some(1));
        assert_eq!(ledger.map.get("src/lib.rs::allow(four)").copied(), Some(1));
        assert_eq!(
            ledger.map.get("src/lib.rs::allow(dead_code)").copied(),
            Some(1),
            "{:?}",
            ledger.map
        );
        assert!(!ledger.map.contains_key("src/lib.rs::allow(expect)"));
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn census_counts_allow_after_brackets_inside_stripped_attr_literals() {
        let root = git_fixture(
            "doc-bracket",
            &[(
                "src/lib.rs",
                r#"#[doc(alias = "part]end")] #[allow(unwrap_used)] fn g() {}"#,
            )],
        );
        let scope = Scope::new(&root, &root, &[]);
        let ledger = census(&root, &scope).expect("census");
        assert_eq!(
            ledger.map.get("src/lib.rs::allow(unwrap_used)").copied(),
            Some(1),
            "{:?}",
            ledger.map
        );
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn find_attr_end_counts_nested_square_brackets() {
        let bytes = b"# [allow(nested[inner])]";
        let start = bytes.iter().position(|&b| b == b'[').unwrap();
        let end = super::find_attr_end(bytes, start);
        assert_eq!(end, bytes.len() - 1, "full attr bracket span");
        assert_eq!(super::find_attr_end(b"[[]]", 0), 3);
    }

    #[test]
    fn count_attributes_reaches_trailing_outer_attr() {
        let mut map = BTreeMap::new();
        let stripped = strip_comments_and_strings("leading #[allow(tail)]");
        super::count_attributes("src/lib.rs", &stripped, &mut map);
        assert_eq!(
            map.get("src/lib.rs::allow(tail)").copied(),
            Some(1),
            "{map:?}"
        );
    }

    #[test]
    fn lint_names_in_skips_sentinels_but_keeps_real_names() {
        let names = super::lint_names_in("foo, allow, bar, expect, cfg_attr(x), baz");
        assert_eq!(names, vec!["foo", "bar", "baz"]);
        assert!(!names.contains(&"allow".to_string()));
        assert!(!names.contains(&"expect".to_string()));
    }

    #[test]
    fn skip_raw_string_returns_eof_when_unclosed() {
        let open = b"r#\"not closed";
        assert_eq!(super::skip_raw_string(open, 0), open.len());
        assert_eq!(super::skip_raw_string(b"r#", 0), 1);
        assert!(super::skip_raw_string(b"r##\"x\"", 0) > 2);
    }

    #[test]
    fn census_counts_cfg_attr_expect_suppressions() {
        let root = git_fixture(
            "cfg-expect",
            &[(
                "src/lib.rs",
                "#[cfg_attr(any(), expect(panic, todo))]\nfn h() {}\n",
            )],
        );
        let scope = Scope::new(&root, &root, &[]);
        let ledger = census(&root, &scope).expect("census");
        assert_eq!(
            ledger.map.get("src/lib.rs::expect(panic)").copied(),
            Some(1)
        );
        assert_eq!(ledger.map.get("src/lib.rs::expect(todo)").copied(), Some(1));
        fs::remove_dir_all(root).ok();
    }
}
