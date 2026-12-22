//! Patch coverage on changed executable lines (PROTOCOL.md §7.6).
//!
//! The changed lines come from a committed `HEAD` diff against the merge base
//! written by the coverage plan; the executable lines come from the LCOV map
//! of the same coverage run. Both paths pass through [`Scope::production`],
//! so tests, benches, examples and `exclude_globs` are out of scope.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use serde::Serialize;

use crate::crap_ratchet::EPSILON;
use crate::exemptions::Exemption;
use crate::scope::Scope;
use crate::steps::{Base, LCOV, PATCH_DIFF};

pub(crate) type DiffLines = BTreeMap<String, BTreeSet<u64>>;
pub(crate) type LcovLines = BTreeMap<String, BTreeMap<u64, bool>>;

/// Structured `layers[coverage].judged.patch` summary.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub(crate) struct PatchNumbers {
    pub(crate) floor: f64,
    pub(crate) changed_lines: usize,
    pub(crate) covered_lines: usize,
    pub(crate) pct: Option<f64>,
    pub(crate) missed: Vec<String>,
    pub(crate) base: Option<String>,
    pub(crate) base_source: Option<String>,
    pub(crate) status: &'static str,
}

/// The problems and structured summary of one patch-coverage judgment.
#[derive(Default)]
pub(crate) struct PatchJudgement {
    pub(crate) problems: Vec<String>,
    pub(crate) numbers: PatchNumbers,
}

#[derive(Default)]
struct BaseFields {
    base: Option<String>,
    base_source: Option<String>,
}

fn base_fields(base: &Base) -> BaseFields {
    match base {
        Base::Found { source, name } | Base::Unresolved { source, name } => BaseFields {
            base: Some(name.clone()),
            base_source: Some(source.report_name().to_string()),
        },
        Base::Missing { .. } => BaseFields::default(),
    }
}

fn base_problem(base: &Base) -> Result<(), String> {
    match base {
        Base::Found { .. } => Ok(()),
        Base::Unresolved { source, name } => Err(format!(
            "coverage: patch base {} names `{name}`, which is not a commit; pass `--base <ref>` \
             or set `gates.base_ref` (sources: --base, gates.base_ref, origin/HEAD)",
            source.label()
        )),
        Base::Missing { tried, ci } => {
            let hint = if *ci {
                "under CI that is never a clean diff; check out with `fetch-depth: 0` and pass \
                 `--base <ref>`, or set `gates.base_ref`"
            } else {
                "pass `--base <ref>` or set `gates.base_ref`"
            };
            Err(format!(
                "coverage: no patch base ({}); {hint}",
                tried.join("; ")
            ))
        }
    }
}

/// Read the patch artifacts and judge them; any missing or unreadable
/// artifact is a coverage problem, never a silent pass.
pub(crate) fn judge_report(
    report: &Path,
    scope: &Scope,
    floor: f64,
    exempt: &[Exemption],
    base: &Base,
) -> PatchJudgement {
    let not_evaluated = || {
        let BaseFields { base, base_source } = base_fields(base);
        PatchNumbers {
            floor,
            changed_lines: 0,
            covered_lines: 0,
            pct: None,
            missed: Vec::new(),
            base,
            base_source,
            status: "not-evaluated",
        }
    };
    if let Err(problem) = base_problem(base) {
        return PatchJudgement {
            problems: vec![problem],
            numbers: not_evaluated(),
        };
    }
    let read = |name: &str| {
        let path = report.join(name);
        fs::read_to_string(&path).map_err(|err| format!("coverage: {}: {err}", path.display()))
    };
    read(PATCH_DIFF)
        .and_then(|diff| read(LCOV).map(|lcov| (diff, lcov)))
        .and_then(|(diff, lcov)| {
            judge(&diff, &lcov, scope, floor, exempt, base)
                .map_err(|err| format!("coverage: patch coverage: {err}"))
        })
        .unwrap_or_else(|problem| PatchJudgement {
            problems: vec![problem],
            numbers: not_evaluated(),
        })
}

/// Parse the unified diff of the patch run and intersect with LCOV.
pub(crate) fn judge(
    diff: &str,
    lcov: &str,
    scope: &Scope,
    floor: f64,
    exempt: &[Exemption],
    base: &Base,
) -> Result<PatchJudgement, String> {
    let changed = scoped_diff(parse_diff(diff)?, scope);
    let files = scoped_lcov(parse_lcov(lcov)?, scope);
    let outcomes: Vec<PathOutcome> = changed
        .iter()
        .filter(|(rel, _)| !exempt.iter().any(|record| record.covers(rel, None)))
        .map(|(rel, lines)| judge_path(rel, lines, files.get(rel), floor))
        .collect();
    let changed_lines = outcomes.iter().map(|o| o.changed).sum();
    let covered_lines = outcomes.iter().map(|o| o.covered).sum();
    let mut missed: Vec<String> = outcomes.iter().flat_map(|o| o.missed.clone()).collect();
    missed.sort();
    let problems = outcomes.into_iter().filter_map(|o| o.problem).collect();
    let pct = percent(covered_lines, changed_lines);
    let status = if pct.is_none() { "empty" } else { "judged" };
    let BaseFields { base, base_source } = base_fields(base);
    Ok(PatchJudgement {
        problems,
        numbers: PatchNumbers {
            floor,
            changed_lines,
            covered_lines,
            pct,
            missed,
            base,
            base_source,
            status,
        },
    })
}

struct PathOutcome {
    changed: usize,
    covered: usize,
    missed: Vec<String>,
    problem: Option<String>,
}

fn judge_path(
    rel: &str,
    lines: &BTreeSet<u64>,
    file: Option<&BTreeMap<u64, bool>>,
    floor: f64,
) -> PathOutcome {
    let Some(file) = file else {
        return PathOutcome {
            changed: lines.len(),
            covered: 0,
            missed: lines.iter().map(|line| format!("{rel}:{line}")).collect(),
            problem: Some(format!(
                "coverage: {rel} changed lines are not in lcov.info"
            )),
        };
    };
    let changed: Vec<u64> = lines
        .iter()
        .copied()
        .filter(|line| file.contains_key(line))
        .collect();
    let covered = changed
        .iter()
        .filter(|line| matches!(file.get(line), Some(true)))
        .count();
    let missed: Vec<String> = changed
        .iter()
        .filter(|line| matches!(file.get(line), Some(false)))
        .map(|line| format!("{rel}:{line}"))
        .collect();
    PathOutcome {
        changed: changed.len(),
        covered,
        problem: file_problem(rel, changed.len(), covered, &missed, floor).err(),
        missed,
    }
}

fn percent(covered: usize, total: usize) -> Option<f64> {
    (total != 0).then(|| covered as f64 * 100.0 / total as f64)
}

fn file_problem(
    rel: &str,
    total: usize,
    covered: usize,
    missed: &[String],
    floor: f64,
) -> Result<(), String> {
    let Some(pct) = percent(covered, total) else {
        return Ok(());
    };
    if pct + EPSILON >= floor {
        return Ok(());
    }
    Err(format!(
        "coverage: {rel} patch coverage {pct:.2}% ({covered} of {total} changed lines) is below \
         gates.coverage.patch_line_min_pct {floor}; missed {}",
        missed.join(", ")
    ))
}

fn scoped_diff(raw: DiffLines, scope: &Scope) -> DiffLines {
    let mut out = DiffLines::new();
    for (path, lines) in raw {
        if let Some(rel) = scope.production(&path).filter(|rel| rel.ends_with(".rs")) {
            out.entry(rel).or_default().extend(lines);
        }
    }
    out
}

fn scoped_lcov(raw: LcovLines, scope: &Scope) -> LcovLines {
    let mut out = LcovLines::new();
    for (path, lines) in raw {
        if let Some(rel) = scope.production(&path) {
            let target = out.entry(rel).or_default();
            for (line, covered) in lines {
                target
                    .entry(line)
                    .and_modify(|old| *old |= covered)
                    .or_insert(covered);
            }
        }
    }
    out
}

#[derive(Default)]
struct DiffState {
    out: DiffLines,
    current: Option<String>,
    hunk: bool,
    next: u64,
}

/// Parse a `git diff --find-renames --unified=0` into new-file changed lines.
pub(crate) fn parse_diff(text: &str) -> Result<DiffLines, String> {
    let mut state = DiffState::default();
    for (at, raw) in (1..).zip(text.lines()) {
        let line = raw.trim_end_matches('\r');
        diff_line(&mut state, line).map_err(|err| format!("diff line {at}: {err}"))?;
    }
    state.out.retain(|_, lines| !lines.is_empty());
    Ok(state.out)
}

fn diff_line(state: &mut DiffState, line: &str) -> Result<(), String> {
    if line.starts_with("diff --git ") {
        state.hunk = false;
        state.current = None;
        return Ok(());
    }
    if line.starts_with("@@ ") {
        state.next = hunk_start(line)?;
        state.hunk = true;
        return Ok(());
    }
    if state.hunk {
        return hunk_line(state, line);
    }
    if let Some(raw) = line.strip_prefix("+++ ") {
        state.current = parse_diff_path(raw)?;
    }
    Ok(())
}

fn hunk_line(state: &mut DiffState, line: &str) -> Result<(), String> {
    if line.starts_with('+') {
        if let Some(path) = &state.current {
            state
                .out
                .entry(path.clone())
                .or_default()
                .insert(state.next);
        }
    }
    let advance = line.starts_with('+') || line.starts_with(' ');
    if advance {
        state.next = state.next.wrapping_add(1);
    }
    Ok(())
}

fn hunk_start(line: &str) -> Result<u64, String> {
    let new = line
        .split_whitespace()
        .nth(2)
        .and_then(|token| token.strip_prefix('+'))
        .ok_or_else(|| format!("malformed hunk header: {line}"))?;
    new.split(',')
        .next()
        .unwrap_or(new)
        .parse::<u64>()
        .map_err(|err| format!("malformed hunk header {line}: {err}"))
}

fn parse_diff_path(raw: &str) -> Result<Option<String>, String> {
    let text = if raw.starts_with('"') {
        unquote_c(raw)?
    } else {
        raw.to_string()
    };
    if text == "/dev/null" {
        return Ok(None);
    }
    let path = text
        .strip_prefix("b/")
        .or_else(|| text.strip_prefix("a/"))
        .unwrap_or(&text);
    if path.is_empty() {
        return Err("empty path in +++ header".to_string());
    }
    Ok(Some(path.to_string()))
}

const ESCAPES: [(char, char); 9] = [
    ('a', '\x07'),
    ('b', '\x08'),
    ('t', '\t'),
    ('n', '\n'),
    ('v', '\x0b'),
    ('f', '\x0c'),
    ('r', '\r'),
    ('"', '"'),
    ('\\', '\\'),
];

fn unquote_c(text: &str) -> Result<String, String> {
    let body = text
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
        .ok_or_else(|| format!("malformed quoted path: {text}"))?;
    let mut out = String::new();
    let mut chars = body.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        let Some(esc) = chars.next() else {
            return Err("dangling backslash in C-quoted path".to_string());
        };
        if let Some((_, simple)) = ESCAPES.iter().find(|(key, _)| *key == esc) {
            out.push(*simple);
            continue;
        }
        let Some(first) = esc.to_digit(8) else {
            return Err(format!("unknown escape \\{esc} in C-quoted path"));
        };
        let extra: String = chars
            .by_ref()
            .take_while(|c| c.is_digit(8))
            .take(2)
            .collect();
        let value = extra.chars().fold(first, |value, digit| {
            value
                .wrapping_mul(8)
                .wrapping_add(digit.to_digit(8).unwrap_or(0))
        });
        out.push(char::from_u32(value).unwrap_or('\u{fffd}'));
    }
    Ok(out)
}

#[derive(Default)]
struct LcovState {
    files: LcovLines,
    current: Option<(String, BTreeMap<u64, bool>)>,
}

/// Parse LCOV `SF:` / `DA:` records; malformed input is an error.
pub(crate) fn parse_lcov(text: &str) -> Result<LcovLines, String> {
    let mut state = LcovState::default();
    for (at, raw) in (1..).zip(text.lines()) {
        let line = raw.trim_end_matches('\r');
        lcov_line(&mut state, line, at)?;
    }
    if let Some((path, _)) = state.current.take() {
        return Err(format!("lcov: {path} has no end_of_record"));
    }
    Ok(state.files)
}

fn lcov_line(state: &mut LcovState, line: &str, at: usize) -> Result<(), String> {
    if let Some(path) = line.strip_prefix("SF:") {
        if state.current.is_some() {
            return Err(format!("lcov line {at}: SF before end_of_record"));
        }
        if path.is_empty() {
            return Err(format!("lcov line {at}: empty SF path"));
        }
        state.current = Some((path.to_string(), BTreeMap::new()));
        return Ok(());
    }
    if line == "end_of_record" {
        return end_record(state, at);
    }
    if let Some(rest) = line.strip_prefix("DA:") {
        return da_line(state, rest, at);
    }
    Ok(())
}

fn end_record(state: &mut LcovState, at: usize) -> Result<(), String> {
    let Some((path, lines)) = state.current.take() else {
        return Err(format!("lcov line {at}: end_of_record without SF"));
    };
    let target = state.files.entry(path).or_default();
    for (line, covered) in lines {
        target
            .entry(line)
            .and_modify(|old| *old |= covered)
            .or_insert(covered);
    }
    Ok(())
}

fn da_line(state: &mut LcovState, rest: &str, at: usize) -> Result<(), String> {
    let Some((_, lines)) = state.current.as_mut() else {
        return Err(format!("lcov line {at}: DA before SF"));
    };
    let DaLine { number, covered } =
        parse_da(rest).map_err(|err| format!("lcov line {at}: {err}"))?;
    lines
        .entry(number)
        .and_modify(|old| *old |= covered)
        .or_insert(covered);
    Ok(())
}

#[derive(Default)]
struct DaLine {
    number: u64,
    covered: bool,
}

fn parse_da(rest: &str) -> Result<DaLine, String> {
    let mut fields = rest.split(',');
    let number = fields
        .next()
        .and_then(|field| field.parse().ok())
        .ok_or_else(|| format!("DA has no line number: {rest}"))?;
    let hits = fields
        .next()
        .and_then(|field| field.parse::<u64>().ok())
        .ok_or_else(|| format!("DA has no hit count: {rest}"))?;
    if fields.nth(1).is_some() {
        return Err(format!("DA needs line,hits[,checksum]: {rest}"));
    }
    Ok(DaLine {
        number,
        covered: hits != 0,
    })
}

#[cfg(test)]
mod tests {
    use super::{
        judge, judge_report, parse_diff, parse_lcov, Base, Exemption, PatchJudgement, Path, Scope,
    };
    use crate::scratch::Scratch;
    use crate::steps::BaseSource;
    use serde_json::json;
    use std::fs;

    fn scope() -> Scope {
        Scope::new(Path::new("/work"), Path::new("/work"), &[])
    }

    fn base() -> Base {
        Base::Found {
            source: BaseSource::Flag,
            name: "main".to_string(),
        }
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "one diff fixture covers each header shape"
    )]
    fn diff_parser_reads_hunks_renames_quotes_and_skips_deleted_files() {
        let diff = concat!(
            "diff --git a/src/lib.rs b/src/lib.rs\n",
            "--- a/src/lib.rs\n+++ b/src/lib.rs\n",
            "@@ -1 +1 @@\n-old\n+new\n",
            "@@ -4,0 +5,2 @@\n+a\n+b\n",
            "diff --git a/src/new.rs b/src/new.rs\n",
            "new file mode 100644\n--- /dev/null\n+++ b/src/new.rs\n",
            "@@ -0,0 +1 @@\n+one\n",
            "diff --git a/src/spaced\\ name.rs b/src/spaced\\ name.rs\n",
            "--- a/src/spaced name.rs\n+++ b/src/spaced name.rs\n",
            "@@ -1 +1 @@\n+x\n",
            "diff --git \"a/src/q\\\"uote.rs\" \"b/src/q\\\"uote.rs\"\n",
            "--- \"a/src/q\\\"uote.rs\"\n+++ \"b/src/q\\\"uote.rs\"\n",
            "@@ -1 +1 @@\n+x\n",
            "diff --git a/src/old.rs b/src/renamed.rs\n",
            "similarity index 90%\nrename from src/old.rs\nrename to src/renamed.rs\n",
            "--- a/src/old.rs\n+++ b/src/renamed.rs\n@@ -1 +1 @@\n+edit\n",
            "diff --git a/src/deleted.rs b/src/deleted.rs\n",
            "--- a/src/deleted.rs\n+++ /dev/null\n@@ -1 +0,0 @@\n-gone\n",
            "diff --git a/src/binary.bin b/src/binary.bin\n",
            "Binary files a/src/binary.bin and b/src/binary.bin differ\n",
            "diff --git a/src/mode.rs b/src/mode.rs\nold mode 100644\nnew mode 100755\n",
        );
        let parsed = parse_diff(diff).expect("diff parses");
        assert_eq!(
            parsed.get("src/lib.rs"),
            Some(&[1, 5, 6].into_iter().collect())
        );
        assert_eq!(parsed.get("src/new.rs"), Some(&[1].into_iter().collect()));
        assert_eq!(
            parsed.get("src/spaced name.rs"),
            Some(&[1].into_iter().collect())
        );
        assert_eq!(
            parsed.get("src/q\"uote.rs"),
            Some(&[1].into_iter().collect())
        );
        assert_eq!(
            parsed.get("src/renamed.rs"),
            Some(&[1].into_iter().collect())
        );
        assert!(!parsed.contains_key("src/old.rs"));
        assert!(!parsed.contains_key("src/deleted.rs"));
        assert!(!parsed.contains_key("src/binary.bin"));
    }

    #[test]
    fn diff_parser_decodes_octal_and_ignores_context_newline_and_malformed_hunks() {
        let quoted = "+++ \"b/src/a\\141 b.rs\"\n@@ -1 +1 @@\n+x\n";
        let parsed = parse_diff(quoted).expect("quoted");
        assert_eq!(parsed.get("src/aa b.rs"), Some(&[1].into_iter().collect()));
        let context = "+++ b/src/lib.rs\n@@ -1,2 +2,2 @@\n same\n+add";
        let parsed = parse_diff(context).expect("context");
        assert_eq!(parsed.get("src/lib.rs"), Some(&[3].into_iter().collect()));
        let no_newline = "+++ b/src/lib.rs\n@@ -1 +1 @@\n+one\n\\ No newline at end of file\n";
        let parsed = parse_diff(no_newline).expect("newline");
        assert_eq!(parsed.get("src/lib.rs"), Some(&[1].into_iter().collect()));
        assert!(parse_diff("+++ b/src/lib.rs\n@@ bad @@\n").is_err());
        assert!(parse_diff("+++ \"b/src/unterminated\n").is_err());
        assert!(parse_diff("+++ \"b/src/dangling\\\"\n").is_err());
        assert!(parse_diff("+++ \"b/src/\\q\"\n").is_err());
        let a_path = parse_diff("+++ a/src/a.rs\n@@ -1 +1 @@\n+x\n").expect("a path");
        assert_eq!(a_path.get("src/a.rs"), Some(&[1].into_iter().collect()));
        assert!(parse_diff("+++ \n").is_err());
    }

    #[test]
    fn lcov_parser_merges_duplicate_records_and_normalizes_ignored_metadata() {
        let lcov = "TN:\nSF:src/lib.rs\nFN:1,one\nFNDA:1,one\nBRDA:1,0,0,1\n\
            DA:1,0\nDA:1,1,checksum\nDA:2,0\nLF:2\nLH:1\nend_of_record\n\
            SF:src/lib.rs\nDA:2,3\nDA:3,0\nend_of_record\n\
            SF:src/other.rs\nDA:7,0\nend_of_record\n";
        let parsed = parse_lcov(lcov).expect("lcov");
        let lib = parsed.get("src/lib.rs").expect("lib record");
        assert_eq!(lib.get(&1), Some(&true));
        assert_eq!(lib.get(&2), Some(&true));
        assert_eq!(lib.get(&3), Some(&false));
        assert_eq!(
            parsed.get("src/other.rs").and_then(|f| f.get(&7)),
            Some(&false)
        );
    }

    #[test]
    fn judge_merges_duplicate_lcov_paths_after_scope_normalization() {
        let diff = "+++ b/src/lib.rs\n@@ -1 +1 @@\n+x\n";
        let lcov = "SF:src/lib.rs\nDA:1,1\nend_of_record\n\
            SF:./src/lib.rs\nDA:1,0\nend_of_record\n";
        let PatchJudgement { problems, numbers } =
            judge(diff, lcov, &scope(), 100.0, &[], &base()).expect("judge");
        assert!(
            problems.is_empty(),
            "covered line from first SF must survive second SF: {problems:?}"
        );
        assert_eq!(numbers.covered_lines, 1);
        assert_eq!(numbers.changed_lines, 1);
    }

    #[test]
    fn lcov_parser_fails_closed_on_malformed_records() {
        for bad in [
            "DA:1,1\nend_of_record\n",
            "SF:src/lib.rs\nDA:1,1\n",
            "SF:src/lib.rs\nend_of_record\nend_of_record\n",
            "SF:\nDA:1,1\nend_of_record\n",
            "SF:src/lib.rs\nSF:src/b.rs\nend_of_record\n",
            "SF:src/lib.rs\nDA:abc\nend_of_record\n",
            "SF:src/lib.rs\nDA:1\nend_of_record\n",
            "SF:src/lib.rs\nDA:1,2,3,4\nend_of_record\n",
            "SF:src/lib.rs\nDA:1,2,3,4,5\nend_of_record\n",
        ] {
            assert!(parse_lcov(bad).is_err(), "should reject {bad:?}");
        }
    }

    #[test]
    fn judge_fails_changed_lines_under_floor_and_names_them_sorted() {
        let diff = "+++ b/src/lib.rs\n@@ -1 +1,3 @@\n+a\n+b\n+c\n";
        let lcov = "SF:src/lib.rs\nDA:1,1\nDA:2,0\nDA:3,0\nend_of_record\n";
        let PatchJudgement { problems, numbers } =
            judge(diff, lcov, &scope(), 90.0, &[], &base()).expect("judge");
        assert_eq!(numbers.changed_lines, 3);
        assert_eq!(numbers.covered_lines, 1);
        assert_eq!(numbers.missed, ["src/lib.rs:2", "src/lib.rs:3"]);
        assert_eq!(numbers.pct, Some(100.0 / 3.0));
        assert_eq!(
            problems,
            vec![
                "coverage: src/lib.rs patch coverage 33.33% (1 of 3 changed lines) is below gates.coverage.patch_line_min_pct 90; missed src/lib.rs:2, src/lib.rs:3".to_string()
            ]
        );
        assert_eq!(numbers.status, "judged");
    }

    #[test]
    fn judge_meets_floor_at_boundary_and_handles_empty_and_non_executable_lines() {
        let diff = "+++ b/src/lib.rs\n@@ -1 +1,2 @@\n+a\n+b\n";
        let lcov = "SF:src/lib.rs\nDA:1,1\nDA:2,1\nend_of_record\n";
        let PatchJudgement { problems, numbers } =
            judge(diff, lcov, &scope(), 100.0, &[], &base()).expect("judge");
        assert!(problems.is_empty());
        assert_eq!(numbers.pct, Some(100.0));
        let PatchJudgement { problems, numbers } = judge(
            "+++ b/src/lib.rs\n@@ -1,0 +2 @@\n+// c\n",
            "SF:src/lib.rs\nDA:1,1\nend_of_record\n",
            &scope(),
            90.0,
            &[],
            &base(),
        )
        .expect("comment");
        assert!(problems.is_empty());
        assert_eq!(numbers.changed_lines, 0);
        assert_eq!(numbers.pct, None);
        assert_eq!(numbers.status, "empty");
        let PatchJudgement { problems, numbers } =
            judge("", "", &scope(), 90.0, &[], &base()).expect("empty");
        assert!(problems.is_empty());
        assert_eq!(numbers.status, "empty");
    }

    #[test]
    fn judge_skips_tests_globs_and_live_exemptions() {
        let diff = concat!(
            "diff --git a/tests/helper.rs b/tests/helper.rs\n",
            "+++ b/tests/helper.rs\n@@ -1 +1 @@\n+x\n",
            "diff --git a/src/generated/out.rs b/src/generated/out.rs\n",
            "+++ b/src/generated/out.rs\n@@ -1 +1 @@\n+x\n",
            "diff --git a/src/lib.rs b/src/lib.rs\n",
            "+++ b/src/lib.rs\n@@ -1 +1 @@\n+x\n",
        );
        let lcov = "SF:src/lib.rs\nDA:1,0\nend_of_record\n";
        let scoped = Scope::new(
            Path::new("/work"),
            Path::new("/work"),
            &["src/generated/**".to_string()],
        );
        let exempt = [Exemption {
            path: "src/lib.rs".to_string(),
            symbol: None,
            expires: "2099-01-01".to_string(),
        }];
        let PatchJudgement { problems, numbers } =
            judge(diff, lcov, &scoped, 90.0, &exempt, &base()).expect("exempt");
        assert!(problems.is_empty());
        assert_eq!(numbers.status, "empty");
        let PatchJudgement { problems, numbers } =
            judge(diff, lcov, &scoped, 90.0, &[], &base()).expect("judge");
        assert_eq!(numbers.changed_lines, 1);
        assert_eq!(numbers.missed, ["src/lib.rs:1"]);
        assert_eq!(problems.len(), 1);
    }

    #[test]
    fn judge_fails_closed_when_changed_file_is_absent_from_lcov() {
        let diff = "+++ b/src/new.rs\n@@ -1 +1,2 @@\n+a\n+b\n";
        let PatchJudgement { problems, numbers } = judge(
            diff,
            "SF:src/lib.rs\nDA:1,1\nend_of_record\n",
            &scope(),
            90.0,
            &[],
            &base(),
        )
        .expect("judge");
        assert!(
            problems
                .first()
                .expect("problem")
                .contains("src/new.rs changed lines are not in lcov.info"),
            "{:?}",
            problems
        );
        assert_eq!(numbers.missed, ["src/new.rs:1", "src/new.rs:2"]);
        assert_eq!(numbers.covered_lines, 0);
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "one fixture covers each artifact and base fault"
    )]
    fn report_reads_artifacts_and_reports_missing_base_and_missing_files() {
        let scratch = Scratch::temp("patch-report").expect("scratch");
        let scope = scope();
        let found = base();
        let PatchJudgement { problems, numbers } =
            judge_report(&scratch, &scope, 90.0, &[], &found);
        assert!(
            problems.first().expect("problem").contains("patch.diff"),
            "{:?}",
            problems
        );
        assert_eq!(numbers.status, "not-evaluated");
        let missing = Base::Missing {
            tried: vec!["--base: not given".to_string()],
            ci: true,
        };
        let PatchJudgement { problems, numbers } =
            judge_report(&scratch, &scope, 90.0, &[], &missing);
        assert!(
            problems.first().expect("problem").contains("--base")
                && problems
                    .first()
                    .expect("problem")
                    .contains("fetch-depth: 0"),
            "{:?}",
            problems
        );
        assert_eq!(numbers.status, "not-evaluated");
        assert_eq!(numbers.base, None);
        let not_ci = Base::Missing {
            tried: vec!["--base: not given".to_string()],
            ci: false,
        };
        let PatchJudgement { problems, .. } = judge_report(&scratch, &scope, 90.0, &[], &not_ci);
        assert!(
            problems
                .first()
                .expect("problem")
                .contains("pass `--base <ref>` or set `gates.base_ref`"),
            "{:?}",
            problems
        );
        let unresolved = Base::Unresolved {
            source: BaseSource::Flag,
            name: "nope".to_string(),
        };
        let PatchJudgement { problems, numbers } =
            judge_report(&scratch, &scope, 90.0, &[], &unresolved);
        assert!(
            problems.first().expect("problem").contains("nope")
                && problems.first().expect("problem").contains("--base"),
            "{:?}",
            problems
        );
        assert_eq!(numbers.status, "not-evaluated");
        fs::write(
            scratch.join("patch.diff"),
            "+++ b/src/lib.rs\n@@ -1 +1 @@\n+x\n",
        )
        .expect("diff");
        let PatchJudgement { problems, numbers } =
            judge_report(&scratch, &scope, 90.0, &[], &found);
        assert!(
            problems.first().expect("problem").contains("lcov.info"),
            "{:?}",
            problems
        );
        assert_eq!(numbers.status, "not-evaluated");
        fs::write(
            scratch.join("lcov.info"),
            "SF:src/lib.rs\nDA:1,1\nend_of_record\n",
        )
        .expect("lcov");
        let PatchJudgement { problems, numbers } =
            judge_report(&scratch, &scope, 90.0, &[], &found);
        assert!(problems.is_empty(), "{:?}", problems);
        assert_eq!(numbers.status, "judged");
        assert_eq!(
            json!(numbers),
            json!({"floor":90.0,"changed_lines":1,"covered_lines":1,"pct":100.0,"missed":[],"base":"main","base_source":"flag","status":"judged"})
        );
        fs::write(scratch.join("patch.diff"), "+++ b/src/lib.rs\n@@ bad @@\n").expect("bad diff");
        let PatchJudgement { problems, numbers } =
            judge_report(&scratch, &scope, 90.0, &[], &found);
        assert!(
            problems
                .first()
                .expect("problem")
                .contains("patch coverage:"),
            "{:?}",
            problems
        );
        assert_eq!(numbers.status, "not-evaluated");
    }
    #[test]
    fn gate_report_schema_accepts_a_patch_object() {
        let schema: serde_json::Value =
            serde_json::from_str(include_str!("../../../schema/gate-report.schema.json"))
                .expect("schema");
        let report = json!({
            "protocol_version": "1.10.0",
            "crate": "fixture",
            "max_tier": 1,
            "dry_run": false,
            "kind": "fail",
            "exit_code": 1,
            "ok": false,
            "problems": ["coverage: src/lib.rs patch coverage 0.00% (0 of 1 changed lines) is below gates.coverage.patch_line_min_pct 90; missed src/lib.rs:1"],
            "layers": [{
                "id": "coverage", "tier": 0, "verdict": "fail", "argv": [],
                "tool_version": "cargo-llvm-cov 0.9.1", "seconds": 0.0,
                "judged": {
                    "patch": {
                        "floor": 90.0, "changed_lines": 1, "covered_lines": 0, "pct": 0.0,
                        "missed": ["src/lib.rs:1"], "base": "origin/HEAD",
                        "base_source": "origin/HEAD", "status": "judged"
                    }
                }
            }],
            "laws": []
        });
        let errors = crate::schema::validate(&schema, &report);
        assert!(errors.is_empty(), "{errors:?}");
        let mut bad = report;
        if let Some(status) = bad.pointer_mut("/layers/0/judged/patch/status") {
            *status = json!("broken");
        }
        assert!(!crate::schema::validate(&schema, &bad).is_empty());
    }
}
