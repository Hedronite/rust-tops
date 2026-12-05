//! Diff the law table between two trees.
//!
//! Std-only. It reads `conformance/laws.json`, which `spec/Gen.lean` writes
//! with one law to a line, and `laws/NAMES`.
//!
//! These fail with or without the label, because there is no table to judge:
//!
//! - a file that is missing, or not in the layout above, on either side;
//! - head `NAMES` and head table naming different laws, or in another order.
//!
//! These need the `laws-change-approved` label:
//!
//! - a removed law, or a removed `NAMES` row;
//! - a reordered law or `NAMES` row, and a law added anywhere but the end;
//! - a removed case, which is also how a changed argument list shows;
//! - a verdict that drops (`Refuse` to `Ack` or `Allow`, `Ack` to `Allow`);
//! - a new case on an existing law whose verdict is weaker than the strongest
//!   verdict that law has: a new `Allow` or `Ack` input on a law that refuses,
//!   a new `Allow` input on a law that acks. A new `Refuse` input never needs it;
//! - a changed verdict function, or a severity that drops from hard to soft.
//!
//! A law added at the end passes, and so does a verdict that gets stricter.
//! The label is declared intent, not authorization.
//!
//! The tests read the frozen trees under `testdata/law-diff/`, never the
//! tables of this repository, so their result does not depend on what a change
//! does to the laws.

use std::collections::HashSet;
use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const TABLE: &str = "conformance/laws.json";
const NAMES: &str = "laws/NAMES";
const NEEDS: &str = "(needs laws-change-approved)";

/// In order of strictness, so `<` reads as "weaker than".
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Verdict {
    Allow,
    Ack,
    Refuse,
}

impl Verdict {
    fn name(self) -> &'static str {
        match self {
            Verdict::Allow => "Allow",
            Verdict::Ack => "Ack",
            Verdict::Refuse => "Refuse",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Severity {
    Soft,
    Hard,
}

impl Severity {
    fn name(self) -> &'static str {
        match self {
            Severity::Soft => "soft",
            Severity::Hard => "hard",
        }
    }
}

struct Law {
    name: String,
    fun: String,
    severity: Severity,
    cases: Vec<Case>,
}

struct Case {
    args: Vec<String>,
    verdict: Verdict,
}

struct Pack {
    laws: Vec<Law>,
    names: Vec<String>,
}

fn main() -> ExitCode {
    match run(env::args().skip(1)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(msg) => {
            let _ = writeln!(io::stderr(), "{msg}");
            ExitCode::from(1)
        }
    }
}

fn run(mut args: impl Iterator<Item = String>) -> Result<(), String> {
    let mut base: Option<PathBuf> = None;
    let mut head: Option<PathBuf> = None;
    let mut approved = false;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--approved" => approved = true,
            "--base-dir" => base = Some(path_after("--base-dir", args.next())?),
            "--head-dir" => head = Some(path_after("--head-dir", args.next())?),
            other => return Err(format!("law-diff: unknown argument {other}")),
        }
    }
    let base = base.ok_or("law-diff: --base-dir is required")?;
    let head = head.ok_or("law-diff: --head-dir is required")?;
    let msgs = judge(&load("base", &base)?, &load("head", &head)?)?;
    if msgs.is_empty() {
        return Ok(());
    }
    if approved {
        println!("{}", msgs.join("\n"));
        println!(
            "law-diff: laws-change-approved (declared intent; code-owner review still required)"
        );
        return Ok(());
    }
    Err(msgs.join("\n"))
}

fn path_after(flag: &str, value: Option<String>) -> Result<PathBuf, String> {
    value
        .map(PathBuf::from)
        .ok_or_else(|| format!("law-diff: {flag} needs a path"))
}

fn load(side: &str, root: &Path) -> Result<Pack, String> {
    let read = |rel: &str| {
        fs::read_to_string(root.join(rel))
            .map_err(|err| format!("law-diff: cannot read the {side} {rel}: {err}"))
    };
    let laws = parse_table(&read(TABLE)?)
        .map_err(|why| format!("law-diff: the {side} {TABLE} is not canonical: {why}"))?;
    let names = parse_names(&read(NAMES)?)
        .map_err(|why| format!("law-diff: the {side} {NAMES} is not canonical: {why}"))?;
    Ok(Pack { laws, names })
}

/// One name to a line, each once, each line ended.
fn parse_names(text: &str) -> Result<Vec<String>, String> {
    let body = text.strip_suffix('\n').ok_or("no newline at the end")?;
    let mut seen = HashSet::new();
    body.split('\n')
        .map(|line| {
            let plain = !line.is_empty()
                && line
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
            if !plain {
                return Err(format!("not a law name: {line:?}"));
            }
            if !seen.insert(line) {
                return Err(format!("{line} is listed twice"));
            }
            Ok(line.to_string())
        })
        .collect()
}

/// A header line, one law to a line, and a closing line.
fn parse_table(text: &str) -> Result<Vec<Law>, String> {
    let body = text
        .strip_suffix("\n]}\n")
        .ok_or("it does not end with a `]}` line")?;
    let mut lines = body.split('\n');
    header(lines.next().unwrap_or_default())?;
    let rows: Vec<&str> = lines.collect();
    let mut seen = HashSet::new();
    let mut laws = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        let number = index + 2;
        let row = if index + 1 < rows.len() {
            row.strip_suffix(',')
                .ok_or_else(|| format!("line {number} does not end with a comma"))?
        } else {
            row
        };
        let law = law_line(row).map_err(|why| format!("line {number}: {why}"))?;
        if !seen.insert(law.name.clone()) {
            return Err(format!("line {number}: {} is listed twice", law.name));
        }
        laws.push(law);
    }
    if laws.is_empty() {
        return Err("it holds no law".to_string());
    }
    Ok(laws)
}

fn header(line: &str) -> Result<(), String> {
    let mut at = Cursor { rest: line };
    at.expect("{\"spec\":")?;
    at.string()?;
    at.expect(",\"lean_version\":")?;
    at.string()?;
    at.expect(",\"laws\":[")?;
    at.end()
}

fn law_line(line: &str) -> Result<Law, String> {
    let mut at = Cursor { rest: line };
    at.expect("{\"law\":")?;
    let name = at.string()?;
    at.expect(",\"fun\":")?;
    let fun = at.string()?;
    at.expect(",\"severity\":")?;
    let severity = match at.string()?.as_str() {
        "hard" => Severity::Hard,
        "soft" => Severity::Soft,
        other => return Err(format!("unknown severity {other}")),
    };
    at.expect(",\"cases\":")?;
    let cases = at.list(case)?;
    at.expect("}")?;
    at.end()?;
    // The generator sorts a law's cases by their arguments' JSON text.
    let keys: Vec<String> = cases.iter().map(|case| args_text(&case.args)).collect();
    if let Some(pair) = keys.windows(2).find(|pair| pair[0] >= pair[1]) {
        return Err(format!("cases are not sorted and unique at {}", pair[1]));
    }
    Ok(Law {
        name,
        fun,
        severity,
        cases,
    })
}

fn case(at: &mut Cursor<'_>) -> Result<Case, String> {
    at.expect("{\"args\":")?;
    let args = at.list(Cursor::string)?;
    at.expect(",\"verdict\":")?;
    let verdict = match at.string()?.as_str() {
        "Allow" => Verdict::Allow,
        "Ack" => Verdict::Ack,
        "Refuse" => Verdict::Refuse,
        other => return Err(format!("unknown verdict {other}")),
    };
    at.expect("}")?;
    Ok(Case { args, verdict })
}

fn args_text(args: &[String]) -> String {
    let quoted: Vec<String> = args.iter().map(|arg| format!("\"{arg}\"")).collect();
    format!("[{}]", quoted.join(","))
}

/// What is left of one line. No whitespace is skipped: the layout has none.
struct Cursor<'a> {
    rest: &'a str,
}

impl Cursor<'_> {
    fn take(&mut self, literal: &str) -> bool {
        match self.rest.strip_prefix(literal) {
            Some(rest) => {
                self.rest = rest;
                true
            }
            None => false,
        }
    }

    fn expect(&mut self, literal: &str) -> Result<(), String> {
        if self.take(literal) {
            return Ok(());
        }
        let shown: String = self.rest.chars().take(24).collect();
        Err(format!("expected {literal:?} at {shown:?}"))
    }

    /// A quoted string with no escape in it. No name here needs one.
    fn string(&mut self) -> Result<String, String> {
        self.expect("\"")?;
        let (value, rest) = self.rest.split_once('"').ok_or("an unclosed string")?;
        if value.chars().any(|c| c == '\\' || c.is_control()) {
            return Err(format!("an escape or control character in {value:?}"));
        }
        self.rest = rest;
        Ok(value.to_string())
    }

    fn list<T>(&mut self, item: impl Fn(&mut Self) -> Result<T, String>) -> Result<Vec<T>, String> {
        self.expect("[")?;
        let mut out = Vec::new();
        if self.take("]") {
            return Ok(out);
        }
        loop {
            out.push(item(self)?);
            if !self.take(",") {
                self.expect("]")?;
                return Ok(out);
            }
        }
    }

    fn end(&self) -> Result<(), String> {
        if self.rest.is_empty() {
            Ok(())
        } else {
            Err(format!("trailing text {:?}", self.rest))
        }
    }
}

/// The changes the label has to cover, or the refusal no label covers.
fn judge(base: &Pack, head: &Pack) -> Result<Vec<String>, String> {
    names_match_table(head)?;
    Ok(diff(base, head))
}

/// `NAMES` and the table name the same laws in the same order.
fn names_match_table(head: &Pack) -> Result<(), String> {
    for index in 0..head.names.len().max(head.laws.len()) {
        let listed = head.names.get(index).map(String::as_str);
        let held = head.laws.get(index).map(|law| law.name.as_str());
        if listed != held {
            return Err(format!(
                "law-diff: the head {NAMES} and {TABLE} disagree at law {}: \
                  NAMES has {}, the table has {}",
                index + 1,
                listed.unwrap_or("nothing"),
                held.unwrap_or("nothing")
            ));
        }
    }
    Ok(())
}

/// Every change from `base` to `head` that needs the label.
fn diff(base: &Pack, head: &Pack) -> Vec<String> {
    let mut msgs = Vec::new();
    for law in &base.laws {
        match head.laws.iter().find(|got| got.name == law.name) {
            Some(got) => diff_law(law, got, &mut msgs),
            None => msgs.push(format!("law-diff: removed law {} {NEEDS}", law.name)),
        }
    }
    let base_laws: Vec<&str> = base.laws.iter().map(|law| law.name.as_str()).collect();
    let head_laws: Vec<&str> = head.laws.iter().map(|law| law.name.as_str()).collect();
    if !kept_in_order(&base_laws, &head_laws) {
        msgs.push(format!("law-diff: reordered laws in {TABLE} {NEEDS}"));
    }
    diff_names(&base.names, &head.names, &mut msgs);
    msgs
}

/// Whether the names of `base` that `head` still has are the first names of
/// `head`, in the same order: only an append keeps that.
fn kept_in_order<T: PartialEq>(base: &[T], head: &[T]) -> bool {
    let kept = base.iter().filter(|name| head.contains(name));
    kept.zip(head).all(|(was, now)| was == now)
}

fn diff_law(base: &Law, head: &Law, msgs: &mut Vec<String>) {
    let law = &base.name;
    if base.fun != head.fun {
        msgs.push(format!(
            "law-diff: changed the verdict function of law {law} from {} to {} {NEEDS}",
            base.fun, head.fun
        ));
    }
    if head.severity < base.severity {
        msgs.push(format!(
            "law-diff: severity of law {law} dropped from {} to {} {NEEDS}",
            base.severity.name(),
            head.severity.name()
        ));
    }
    for case in &base.cases {
        let args = args_text(&case.args);
        match head.cases.iter().find(|got| got.args == case.args) {
            None => msgs.push(format!(
                "law-diff: removed case {args} of law {law} {NEEDS}"
            )),
            Some(got) if got.verdict < case.verdict => msgs.push(format!(
                "law-diff: verdict of case {args} of law {law} dropped from {} to {} {NEEDS}",
                case.verdict.name(),
                got.verdict.name()
            )),
            Some(_) => {}
        }
    }
    // A law with no case has no strongest verdict: ask for the label.
    let floor = base
        .cases
        .iter()
        .map(|case| case.verdict)
        .max()
        .unwrap_or(Verdict::Refuse);
    for got in &head.cases {
        let new = !base.cases.iter().any(|case| case.args == got.args);
        if new && got.verdict < floor {
            msgs.push(format!(
                "law-diff: added case {} of law {law} as {}, weaker than {} {NEEDS}",
                args_text(&got.args),
                got.verdict.name(),
                floor.name()
            ));
        }
    }
}

fn diff_names(base: &[String], head: &[String], msgs: &mut Vec<String>) {
    for name in base {
        if !head.contains(name) {
            msgs.push(format!("law-diff: removed NAMES row {name} {NEEDS}"));
        }
    }
    if !kept_in_order(base, head) {
        msgs.push(format!("law-diff: reordered NAMES {NEEDS}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE_TABLE: &str = include_str!("testdata/law-diff/base/conformance/laws.json");
    const BASE_NAMES: &str = include_str!("testdata/law-diff/base/laws/NAMES");

    /// The frozen head tree of that name.
    macro_rules! head {
        ($name:literal) => {
            pack(
                include_str!(concat!(
                    "testdata/law-diff/",
                    $name,
                    "/conformance/laws.json"
                )),
                include_str!(concat!("testdata/law-diff/", $name, "/laws/NAMES")),
            )
        };
    }

    fn pack(table: &str, names: &str) -> Pack {
        Pack {
            laws: parse_table(table).expect("a canonical table"),
            names: parse_names(names).expect("canonical names"),
        }
    }

    fn base() -> Pack {
        pack(BASE_TABLE, BASE_NAMES)
    }

    /// The messages for the base tree changed by `edit` on the head side.
    fn after(edit: impl FnOnce(&mut Vec<String>, &mut Vec<String>)) -> Vec<String> {
        let mut rows = law_rows();
        let mut names: Vec<String> = BASE_NAMES.lines().map(str::to_string).collect();
        edit(&mut rows, &mut names);
        let head = pack(&table(&rows), &format!("{}\n", names.join("\n")));
        diff(&base(), &head)
    }

    fn law_rows() -> Vec<String> {
        let mut lines: Vec<&str> = BASE_TABLE.lines().collect();
        lines.pop();
        lines
            .iter()
            .skip(1)
            .map(|line| line.trim_end_matches(',').to_string())
            .collect()
    }

    fn table(rows: &[String]) -> String {
        let header = BASE_TABLE.lines().next().expect("a header");
        format!("{header}\n{}\n]}}\n", rows.join(",\n"))
    }

    fn at(rows: &[String], law: &str) -> usize {
        let key = format!("{{\"law\":\"{law}\",");
        rows.iter()
            .position(|row| row.starts_with(&key))
            .unwrap_or_else(|| panic!("no law {law}"))
    }

    /// Replace `from` by `to` on the line of `law`, and say so if it is absent.
    fn change(rows: &mut [String], law: &str, from: &str, to: &str) {
        let index = at(rows, law);
        assert!(rows[index].contains(from), "{law} has no {from}");
        rows[index] = rows[index].replacen(from, to, 1);
    }

    fn case_text(arg: &str, verdict: &str) -> String {
        format!("{{\"args\":[\"{arg}\"],\"verdict\":\"{verdict}\"}}")
    }

    fn needs(text: &str) -> String {
        format!("law-diff: {text} {NEEDS}")
    }

    #[test]
    fn the_frozen_base_is_canonical_and_equal_to_itself() {
        assert_eq!(judge(&base(), &base()), Ok(Vec::new()));
        assert_eq!(table(&law_rows()), BASE_TABLE);
    }

    #[test]
    fn each_frozen_weakening_needs_the_label() {
        let drop = |law: &str, arg: &str, from: &str| {
            needs(&format!(
                "verdict of case [\"{arg}\"] of law {law} dropped from {from} to Allow"
            ))
        };
        let fmt = drop("fmt_is_tier0", "FmtUngated", "Refuse");
        for (head, message) in [
            (head!("swapped-fmt"), fmt.clone()),
            (head!("fmt-refuse-allow"), fmt),
            (
                head!("range-ack-allow"),
                drop("bounded_range_io", "RangeUnbounded", "Ack"),
            ),
            (
                head!("dropped-fuzz-case"),
                needs(
                    "removed case [\"OtherClass\",\"UntrustedFuzzed\"] \
                     of law fuzz_untrusted_ingress",
                ),
            ),
        ] {
            assert_eq!(judge(&base(), &head), Ok(vec![message]));
        }
    }

    #[test]
    fn the_frozen_appended_law_passes() {
        assert_eq!(judge(&base(), &head!("appended-law")), Ok(Vec::new()));
    }

    fn disagreement(head: &Pack) -> String {
        judge(&base(), head).expect_err("NAMES and the table disagree")
    }

    fn disagrees(law: usize, listed: &str, held: &str) -> String {
        format!(
            "law-diff: the head laws/NAMES and conformance/laws.json disagree at law {law}: \
             NAMES has {listed}, the table has {held}"
        )
    }

    #[test]
    fn a_law_appended_to_the_table_only_is_refused() {
        assert_eq!(
            disagreement(&head!("appended-to-table-only")),
            disagrees(54, "nothing", "added_at_the_end")
        );
    }

    #[test]
    fn a_law_appended_to_names_only_is_refused() {
        assert_eq!(
            disagreement(&head!("appended-to-names-only")),
            disagrees(54, "added_at_the_end", "nothing")
        );
    }

    #[test]
    fn a_law_renamed_in_the_table_only_is_refused() {
        assert_eq!(
            disagreement(&head!("renamed-in-table-only")),
            disagrees(22, "fmt_is_tier0", "fmt_is_tier_zero")
        );
    }

    #[test]
    fn names_in_another_order_than_the_table_are_refused() {
        let mut head = base();
        head.names.swap(0, 1);
        assert_eq!(
            disagreement(&head),
            disagrees(1, "vector_replay_required", "evidence_not_self_served")
        );
    }

    #[test]
    fn the_frozen_layout_plant_is_not_read() {
        let table = include_str!("testdata/law-diff/not-canonical/conformance/laws.json");
        assert!(parse_table(table).is_err());
    }

    #[test]
    fn a_removed_law_and_names_row_need_the_label() {
        let msgs = after(|rows, names| {
            rows.remove(at(rows, "fmt_is_tier0"));
            names.retain(|name| name != "fmt_is_tier0");
        });
        assert_eq!(
            msgs,
            [
                needs("removed law fmt_is_tier0"),
                needs("removed NAMES row fmt_is_tier0")
            ]
        );
    }

    #[test]
    fn reordered_laws_and_names_need_the_label() {
        let table_only = after(|rows, _| rows.swap(0, 1));
        assert_eq!(
            table_only,
            [needs("reordered laws in conformance/laws.json")]
        );
        let names_only = after(|_, names| names.swap(51, 52));
        assert_eq!(names_only, [needs("reordered NAMES")]);
    }

    #[test]
    fn a_law_added_before_the_end_needs_the_label() {
        let msgs = after(|rows, names| {
            let added = rows[0].replace("evidence_not_self_served", "added_in_the_middle");
            rows.insert(1, added);
            names.insert(1, "added_in_the_middle".to_string());
        });
        assert_eq!(
            msgs,
            [
                needs("reordered laws in conformance/laws.json"),
                needs("reordered NAMES")
            ]
        );
    }

    #[test]
    fn every_verdict_drop_needs_the_label() {
        for (law, arg, from, to) in [
            ("fmt_is_tier0", "FmtUngated", "Refuse", "Ack"),
            ("fmt_is_tier0", "FmtUngated", "Refuse", "Allow"),
            ("no_write_only_state", "WriteOnlyField", "Ack", "Allow"),
        ] {
            let msgs = after(|rows, _| {
                change(rows, law, &case_text(arg, from), &case_text(arg, to));
            });
            assert_eq!(
                msgs,
                [needs(&format!(
                    "verdict of case [\"{arg}\"] of law {law} dropped from {from} to {to}"
                ))]
            );
        }
    }

    #[test]
    fn a_stricter_verdict_passes() {
        for (law, arg, from, to) in [
            ("fmt_is_tier0", "FmtTier0", "Allow", "Ack"),
            ("fmt_is_tier0", "FmtTier0", "Allow", "Refuse"),
            ("no_write_only_state", "WriteOnlyField", "Ack", "Refuse"),
        ] {
            let msgs = after(|rows, _| {
                change(rows, law, &case_text(arg, from), &case_text(arg, to));
            });
            assert_eq!(msgs, Vec::<String>::new(), "{law} {from} to {to}");
        }
    }

    #[test]
    fn a_changed_argument_list_needs_the_label() {
        let msgs = after(|rows, _| {
            change(
                rows,
                "fmt_is_tier0",
                &case_text("FmtUngated", "Refuse"),
                &case_text("FmtUnchecked", "Refuse"),
            );
        });
        assert_eq!(
            msgs,
            [needs("removed case [\"FmtUngated\"] of law fmt_is_tier0")]
        );
    }

    /// A new case sorts before the two `fmt_is_tier0` has.
    fn added_case(law: &str, first: &str, first_verdict: &str, new_verdict: &str) -> Vec<String> {
        after(|rows, _| {
            let was = case_text(first, first_verdict);
            let now = format!("{},{was}", case_text("Added", new_verdict));
            change(rows, law, &was, &now);
        })
    }

    #[test]
    fn a_new_case_passes_only_at_the_law_s_strongest_verdict() {
        let hard = |verdict| added_case("fmt_is_tier0", "FmtTier0", "Allow", verdict);
        assert_eq!(hard("Refuse"), Vec::<String>::new());
        for verdict in ["Ack", "Allow"] {
            assert_eq!(
                hard(verdict),
                [needs(&format!(
                    "added case [\"Added\"] of law fmt_is_tier0 as {verdict}, weaker than Refuse"
                ))]
            );
        }
        let soft = |verdict| added_case("no_write_only_state", "FieldRead", "Allow", verdict);
        assert_eq!(soft("Ack"), Vec::<String>::new());
        assert_eq!(soft("Refuse"), Vec::<String>::new());
        assert_eq!(
            soft("Allow"),
            [needs(
                "added case [\"Added\"] of law no_write_only_state as Allow, weaker than Ack"
            )]
        );
    }

    /// The floor is what the law's cases reach, whatever its severity says.
    #[test]
    fn a_soft_law_that_refuses_takes_only_a_new_refusal_freely() {
        let soft = |pack: &mut Pack| {
            let law = pack
                .laws
                .iter_mut()
                .find(|law| law.name == "no_write_only_state")
                .expect("the soft law");
            law.cases[0].verdict = Verdict::Refuse;
        };
        let (mut was, mut now) = (base(), base());
        soft(&mut was);
        soft(&mut now);
        let law = now
            .laws
            .iter_mut()
            .find(|law| law.name == "no_write_only_state")
            .expect("the soft law");
        law.cases.push(Case {
            args: vec!["Added".to_string()],
            verdict: Verdict::Ack,
        });
        assert_eq!(
            diff(&was, &now),
            [needs(
                "added case [\"Added\"] of law no_write_only_state as Ack, weaker than Refuse"
            )]
        );
    }

    #[test]
    fn a_changed_function_or_a_softer_severity_needs_the_label() {
        let fun = after(|rows, _| change(rows, "fmt_is_tier0", "fmt_verdict", "other_verdict"));
        assert_eq!(
            fun,
            [needs(
                "changed the verdict function of law fmt_is_tier0 \
                 from fmt_verdict to other_verdict"
            )]
        );
        let soft = after(|rows, _| change(rows, "fmt_is_tier0", "\"hard\"", "\"soft\""));
        assert_eq!(
            soft,
            [needs(
                "severity of law fmt_is_tier0 dropped from hard to soft"
            )]
        );
    }

    #[test]
    fn a_layout_the_generator_does_not_write_fails() {
        let rows = law_rows();
        let first = &rows[0];
        let two_cases = format!(
            "{},{}",
            case_text("FromContract", "Allow"),
            case_text("FromImpl", "Refuse")
        );
        let swapped = format!(
            "{},{}",
            case_text("FromImpl", "Refuse"),
            case_text("FromContract", "Allow")
        );
        let doubled = format!("{two_cases},{}", case_text("FromImpl", "Allow"));
        assert!(first.contains(&two_cases), "{first}");
        let mut twice = rows.clone();
        twice.push(first.clone());
        let broken = [
            BASE_TABLE.replacen("\"law\":", "\"law\": ", 1),
            BASE_TABLE.replacen("\",\"fun\"", "\",\n\"fun\"", 1),
            BASE_TABLE.replacen(&two_cases, &swapped, 1),
            BASE_TABLE.replacen(&two_cases, &doubled, 1),
            BASE_TABLE.replacen("\"verdict\":\"Refuse\"", "\"verdict\":\"Deny\"", 1),
            BASE_TABLE.replacen("\"severity\":\"hard\"", "\"severity\":\"firm\"", 1),
            BASE_TABLE.replacen("FromImpl", "From\\u0049mpl", 1),
            BASE_TABLE.replacen("}]},\n", "}]}\n", 1),
            BASE_TABLE.replace('\n', "\r\n"),
            BASE_TABLE.trim_end().to_string(),
            format!("{BASE_TABLE} "),
            format!("\u{feff}{BASE_TABLE}"),
            table(&twice),
            table(&[]),
        ];
        for (index, text) in broken.iter().enumerate() {
            assert_ne!(text, BASE_TABLE, "plant {index} changed nothing");
            assert!(parse_table(text).is_err(), "plant {index} was read");
        }
    }

    #[test]
    fn names_the_layout_does_not_allow_fail() {
        for text in [
            "a\nb",
            "a\n\nb\n",
            "a \nb\n",
            "a\r\nb\r\n",
            "a\na\n",
            "",
            "A\n",
        ] {
            assert!(parse_names(text).is_err(), "{text:?} was read");
        }
    }
}
