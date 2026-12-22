//! Source-backed law readers (`Reader::Source`): H-04, H-08, H-11, H-12,
//! H-14, H-15, H-17, H-19, H-20 and H-48. Every reader checks the scanned
//! snapshot first: a parse failure or an empty crate scope is
//! `NotEvaluated`, never `Allow`.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::sync::LazyLock;

use regex::Regex;

use serde_json::Value;

use crate::source_facts::{
    CfgTargets, FieldFact, FuzzFacts, PublicApiItem, SourceFacts, SourceSnapshot,
    SOURCE_UNPARSEABLE,
};

use super::{fact, with_workflows, Choice, Ctx, Workflow, RUN_DEPENDENT};

fn with_source(ctx: &Ctx<'_>, body: impl FnOnce(&SourceFacts) -> Choice) -> Choice {
    match &ctx.source {
        SourceSnapshot::Ready(facts) => body(facts),
        SourceSnapshot::Empty => Choice::NotEvaluated {
            reason: ctx.source.not_evaluated_reason().unwrap_or_default(),
            code: RUN_DEPENDENT,
        },
        SourceSnapshot::Unparseable { .. } => Choice::NotEvaluated {
            reason: ctx.source.not_evaluated_reason().unwrap_or_default(),
            code: SOURCE_UNPARSEABLE,
        },
    }
}

/// H-04: tests that read static production `.rs` files and assert on text.
pub(crate) fn source_assert_verdict(ctx: &Ctx<'_>) -> Choice {
    with_source(ctx, |facts| {
        if facts.source_text_assertions.is_empty() {
            fact(true, Vec::new())
        } else {
            fact(false, facts.source_text_assertions.clone())
        }
    })
}

/// H-08: production hardening comments without an owner marker.
pub(crate) fn hardening_verdict(ctx: &Ctx<'_>) -> Choice {
    with_source(ctx, |facts| {
        let unowned: Vec<String> = facts
            .comments
            .iter()
            .filter(|comment| unowned_hardening(&comment.text))
            .map(|comment| comment.location.clone())
            .collect();
        if unowned.is_empty() {
            fact(true, Vec::new())
        } else {
            fact(false, unowned)
        }
    })
}

/// H-14: parser-codec public untrusted ingress needs a fuzz manifest and target.
pub(crate) fn fuzz_verdict(ctx: &Ctx<'_>) -> Choice {
    with_source(ctx, |facts| {
        let ingress: Vec<String> = facts
            .public_api_items
            .iter()
            .filter(|item| item.is_function && item.untrusted_ingress)
            .map(|item| item.location.clone())
            .collect();
        let class = if ctx.cfg.crate_.class == "parser-codec" {
            "ParserCodec"
        } else {
            "OtherClass"
        };
        let state = ingress_state(&ingress, &facts.fuzz);
        Choice::Args {
            args: vec![class, state],
            read: ingress,
        }
    })
}

/// H-15: a public codec pair needs a roundtrip property test.
pub(crate) fn roundtrip_verdict(ctx: &Ctx<'_>) -> Choice {
    with_source(ctx, |facts| {
        let codec = public_codec_items(facts);
        if codec.is_empty() {
            return fact(true, Vec::new());
        }
        if facts.property_tests.iter().any(|test| test.roundtrip) {
            let mut read = codec;
            read.extend(
                facts
                    .property_tests
                    .iter()
                    .filter(|test| test.roundtrip)
                    .map(|test| test.location.clone()),
            );
            return fact(true, read);
        }
        fact(false, codec)
    })
}

/// H-20: public API items should carry a rustdoc example or skip marker.
pub(crate) fn doc_verdict(ctx: &Ctx<'_>) -> Choice {
    with_source(ctx, |facts| {
        let missing: Vec<String> = facts
            .public_api_items
            .iter()
            .filter(|item| !item.has_doc_example)
            .map(|item| item.location.clone())
            .collect();
        if missing.is_empty() {
            let read = facts
                .public_api_items
                .iter()
                .map(|item| item.location.clone())
                .collect();
            fact(true, read)
        } else {
            fact(false, missing)
        }
    })
}

/// H-11: public contracts need rustdoc or a crate schema/docs file.
pub(crate) fn contract_verdict(ctx: &Ctx<'_>) -> Choice {
    with_source(ctx, |facts| {
        if facts.has_schema_or_docs {
            return fact(true, Vec::new());
        }
        let missing: Vec<String> = facts
            .public_types
            .iter()
            .filter(|item| !item.has_doc)
            .map(|item| item.location.clone())
            .collect();
        if missing.is_empty() {
            fact(true, Vec::new())
        } else {
            fact(false, missing)
        }
    })
}

/// H-12: private fields written but never read, without a consumer derive.
pub(crate) fn write_only_verdict(ctx: &Ctx<'_>) -> Choice {
    with_source(ctx, |facts| {
        let offenders = write_only_offenders(facts);
        if offenders.is_empty() {
            fact(true, Vec::new())
        } else {
            fact(false, offenders)
        }
    })
}

/// A private field the crate writes but never reads.
fn field_written_without_read(field: &FieldFact, facts: &SourceFacts) -> bool {
    field.private
        && facts.field_writes.contains(&field.name)
        && !facts.field_reads.contains(&field.name)
}

/// Locations of write-only fields, skipping consumer-derived structures.
fn write_only_offenders(facts: &SourceFacts) -> Vec<String> {
    let mut offenders = Vec::new();
    for structure in &facts.structs {
        if !structure.consumer_trait {
            offenders.extend(
                structure
                    .fields
                    .iter()
                    .filter(|field| field_written_without_read(field, facts))
                    .map(|field| field.location.clone()),
            );
        }
    }
    offenders
}

/// H-17: auth tag or MAC compared with ordinary equality.
pub(crate) fn tag_cmp_verdict(ctx: &Ctx<'_>) -> Choice {
    with_source(ctx, |facts| {
        if facts.tag_cmps.is_empty() {
            fact(true, Vec::new())
        } else {
            fact(false, facts.tag_cmps.clone())
        }
    })
}

const SENSITIVE_NAME_PATTERN: &str = r"(?i)^(?:.*_)?(?:secret|password|passphrase|private_key|confidential|api_key|credential|auth_key|signing_key)$";
static SENSITIVE_NAME_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(SENSITIVE_NAME_PATTERN).ok());

fn sensitive_name(name: &str) -> bool {
    pattern_matches(&SENSITIVE_NAME_RE, name)
}

fn confidential_locations(facts: &SourceFacts) -> Vec<String> {
    let mut found = Vec::new();
    for field in facts.structs.iter().flat_map(|structure| &structure.fields) {
        if sensitive_name(&field.name) {
            found.push(field.location.clone());
        }
    }
    for local in &facts.locals {
        if sensitive_name(&local.name) {
            found.push(local.location.clone());
        }
    }
    found
}

/// H-19: confidential-named buffers need Zeroize or Zeroizing protection.
pub(crate) fn zeroize_verdict(ctx: &Ctx<'_>) -> Choice {
    with_source(ctx, |facts| {
        let found = confidential_locations(facts);
        if found.is_empty() || facts.zeroize_present {
            fact(true, Vec::new())
        } else {
            fact(false, found)
        }
    })
}

#[derive(Default, Clone, Copy)]
struct Lanes {
    linux: bool,
    macos: bool,
    windows: bool,
}

fn collect_lanes(value: &Value, lanes: &mut Lanes) {
    match value {
        Value::String(text) => mark_lane(text, lanes),
        other => collect_lane_children(other, lanes),
    }
}

fn collect_lane_children(value: &Value, lanes: &mut Lanes) {
    match value {
        Value::Array(items) => {
            for item in items {
                collect_lanes(item, lanes);
            }
        }
        Value::Object(map) => {
            for item in map.values() {
                collect_lanes(item, lanes);
            }
        }
        _ => {}
    }
}

fn mark_lane(text: &str, lanes: &mut Lanes) {
    let lower = text.to_ascii_lowercase();
    if lower.contains("ubuntu") || lower.contains("linux") {
        lanes.linux = true;
    }
    if lower.contains("macos") {
        lanes.macos = true;
    }
    if lower.contains("windows") {
        lanes.windows = true;
    }
}

fn runner_lanes(workflows: &[Workflow]) -> Lanes {
    let mut lanes = Lanes::default();
    for workflow in workflows {
        for (_, job) in super::jobs(workflow) {
            if let Some(runs_on) = job.get("runs-on") {
                collect_lanes(runs_on, &mut lanes);
            }
            if let Some(strategy) = job.get("strategy") {
                collect_lanes(strategy, &mut lanes);
            }
        }
    }
    lanes
}

fn targets_covered(targets: CfgTargets, lanes: Lanes) -> bool {
    (!targets.linux || lanes.linux)
        && (!targets.macos || lanes.macos)
        && (!targets.windows || lanes.windows)
}

/// H-48: positive production cfg targets need matching CI runner lanes.
pub(crate) fn cfg_target_verdict(ctx: &Ctx<'_>) -> Choice {
    with_source(ctx, |facts| {
        if facts.cfg_targets.is_empty() {
            return fact(true, Vec::new());
        }
        with_workflows(ctx, |workflows, read| {
            fact(
                targets_covered(facts.cfg_targets, runner_lanes(workflows)),
                read,
            )
        })
    })
}

fn ingress_state(ingress: &[String], fuzz: &FuzzFacts) -> &'static str {
    if ingress.is_empty() {
        return "Trusted";
    }
    if fuzz.manifest && !fuzz.targets.is_empty() {
        "UntrustedFuzzed"
    } else {
        "UntrustedNoFuzz"
    }
}

fn function_base(name: &str) -> &str {
    match name.rsplit_once("::") {
        Some((_, base)) => base,
        None => name,
    }
}

fn is_codec_side(base: &str) -> bool {
    matches!(
        base,
        "encode"
            | "decode"
            | "serialize"
            | "deserialize"
            | "to_bytes"
            | "from_bytes"
            | "parse"
            | "format"
    )
}

const CODEC_PAIRS: [(&str, &str); 4] = [
    ("encode", "decode"),
    ("serialize", "deserialize"),
    ("to_bytes", "from_bytes"),
    ("parse", "format"),
];

fn has_codec_pair(items: &[&PublicApiItem]) -> bool {
    CODEC_PAIRS.iter().any(|(left, right)| {
        items.iter().any(|item| function_base(&item.name) == *left)
            && items.iter().any(|item| function_base(&item.name) == *right)
    })
}

fn public_codec_items(facts: &SourceFacts) -> Vec<String> {
    let functions: Vec<&PublicApiItem> = facts
        .public_api_items
        .iter()
        .filter(|item| item.is_function && is_codec_side(function_base(&item.name)))
        .collect();
    if !has_codec_pair(&functions) {
        return Vec::new();
    }
    functions.iter().map(|item| item.location.clone()).collect()
}

const MARKER_PATTERN: &str = r"\b(?:TODO|FIXME|HACK|XXX)\b";
const TOPIC_PATTERN: &str = r"(?i)\b(?:auth|authentication|authorization|attack|attacker|audit|bounds|bypass|crypto|decrypt|defense|encrypt|escape|evasion|exploit|guard|harden|hardening|injection|leak|malicious|memory|overflow|panic|permission|permissions|privilege|redact|sanitization|sanitize|secret|secrets|security|signature|timing|traversal|underflow|untrusted|validate)\b";
const AT_OWNER_PATTERN: &str = r"@[\w-]";
const ISSUE_PATTERN: &str = r"#\d";
const PAREN_OWNER_PATTERN: &str = r"\b(?:TODO|FIXME|HACK|XXX)\b\(([^)]*)\)";
const OWNER_TOKEN_PATTERN: &str = r"^[\w@-]+$";

static MARKER_RE: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(MARKER_PATTERN).ok());
static TOPIC_RE: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(TOPIC_PATTERN).ok());
static AT_OWNER_RE: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(AT_OWNER_PATTERN).ok());
static ISSUE_RE: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(ISSUE_PATTERN).ok());
static PAREN_OWNER_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(PAREN_OWNER_PATTERN).ok());
static OWNER_TOKEN_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(OWNER_TOKEN_PATTERN).ok());

fn pattern_matches(pattern: &LazyLock<Option<Regex>>, text: &str) -> bool {
    pattern.as_ref().is_some_and(|regex| regex.is_match(text))
}

fn owner_token(content: &str) -> bool {
    let trimmed = content.trim();
    !trimmed.is_empty()
        && pattern_matches(&OWNER_TOKEN_RE, trimmed)
        && !pattern_matches(&TOPIC_RE, trimmed)
}

fn has_paren_owner(text: &str) -> bool {
    PAREN_OWNER_RE.as_ref().is_some_and(|regex| {
        regex
            .captures_iter(text)
            .any(|capture| capture.get(1).is_some_and(|m| owner_token(m.as_str())))
    })
}

fn unowned_hardening(text: &str) -> bool {
    if !pattern_matches(&MARKER_RE, text) || !pattern_matches(&TOPIC_RE, text) {
        return false;
    }
    !(pattern_matches(&AT_OWNER_RE, text)
        || pattern_matches(&ISSUE_RE, text)
        || has_paren_owner(text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unowned_hardening_requires_marker_topic_and_no_owner() {
        for text in [
            "// TODO: validate untrusted input",
            "// FIXME: security check",
            "// HACK: overflow guard",
            "// XXX: sanitize secrets",
            "// TODO(validate): handle input",
            "// TODO security",
            "// security TODO",
            "// TODO #x: security",
            "// TODO(): security",
            "// TODO(unclosed: security",
            "// TODO(security): harden",
            "// TODO(not an owner): security",
            "// TODO : (alice): security",
        ] {
            assert!(unowned_hardening(text), "{text}");
        }
        for text in [
            "// TODO(@alice): validate input",
            "// TODO @a: security",
            "// TODO @-x: security",
            "// TODO @_x: security",
            "// TODO(owner): harden parser",
            "// TODO(alice): security check",
            "// TODO(alice-bob): security check",
            "// TODO(@alice): security check",
            "// FIXME #123: harden parser",
            "// TODO: refactor cleanup",
            "// FIXME(owner): security",
            "// HACK #7: overflow",
            "// XXX(@bob): sanitize",
            "// TODO_ security",
            "// TODOS: security",
            "// TODOS(alice): security",
            "// todo: security",
            "// author security note",
            "// plain comment",
        ] {
            assert!(!unowned_hardening(text), "{text}");
        }
    }

    #[test]
    fn codec_pair_requires_both_public_function_sides() {
        let item = |name: &str, is_function: bool| PublicApiItem {
            location: "src/lib.rs:1".to_string(),
            name: name.to_string(),
            is_function,
            untrusted_ingress: false,
            has_doc_example: true,
        };
        let facts = |items: Vec<PublicApiItem>| SourceFacts {
            public_api_items: items,
            ..SourceFacts::default()
        };
        assert!(
            public_codec_items(&facts(vec![item("encode", true), item("decode", true)])).len() == 2
        );
        assert!(
            public_codec_items(&facts(vec![
                item("Codec::serialize", true),
                item("Codec::deserialize", true)
            ]))
            .len()
                == 2
        );
        for (left, right) in CODEC_PAIRS {
            assert!(
                public_codec_items(&facts(vec![item(left, true), item(right, true)])).len() == 2
            );
            assert!(public_codec_items(&facts(vec![item(left, true)])).is_empty());
        }
        assert!(
            public_codec_items(&facts(vec![item("encode", false), item("decode", true)]))
                .is_empty()
        );
        assert!(
            public_codec_items(&facts(vec![item("Encode", true), item("decode", true)])).is_empty()
        );
    }

    #[test]
    fn fuzz_state_and_class_map_to_table_constructors() {
        let fuzz = |manifest, targets: &[&str]| FuzzFacts {
            manifest,
            targets: targets.iter().map(|s| (*s).to_string()).collect(),
        };
        let ingress = vec!["src/lib.rs:1".to_string()];
        assert_eq!(ingress_state(&[], &fuzz(true, &["f.rs:1"])), "Trusted");
        assert_eq!(ingress_state(&ingress, &fuzz(true, &[])), "UntrustedNoFuzz");
        assert_eq!(
            ingress_state(&ingress, &fuzz(false, &["f.rs:1"])),
            "UntrustedNoFuzz"
        );
        assert_eq!(
            ingress_state(&ingress, &fuzz(true, &["f.rs:1"])),
            "UntrustedFuzzed"
        );
    }

    #[test]
    fn tokens_and_function_base_are_read_strictly() {
        assert_eq!(function_base("encode"), "encode");
        assert_eq!(function_base("Codec::encode"), "encode");
        assert!(is_codec_side("to_bytes"));
        assert!(!is_codec_side("to_byte"));
    }

    fn test_cfg(class: &str) -> crate::config::TopsConfig {
        let mut cfg: crate::config::TopsConfig =
            serde_saphyr::from_str(include_str!("../../templates/rust-tops.example.yaml"))
                .expect("template parses");
        cfg.crate_.class = class.to_string();
        cfg
    }

    fn test_ctx_with<'a>(
        cfg: &'a crate::config::TopsConfig,
        source: SourceSnapshot,
        workflows: crate::facts::Workflows,
    ) -> Ctx<'a> {
        Ctx {
            dir: std::path::Path::new("."),
            cfg,
            yaml: serde_json::Value::Null,
            max_tier: 1,
            runs: &[],
            artifacts: std::path::Path::new("."),
            started: std::time::SystemTime::UNIX_EPOCH,
            workflows,
            source,
        }
    }

    fn test_ctx<'a>(cfg: &'a crate::config::TopsConfig, source: SourceSnapshot) -> Ctx<'a> {
        test_ctx_with(cfg, source, crate::facts::Workflows::Absent)
    }

    fn fact_choice(choice: Choice) -> (bool, Vec<String>) {
        match choice {
            Choice::Fact { met, read } => (met, read),
            other => unreachable!("expected Fact, got {}", describe(&other)),
        }
    }

    fn args_choice(choice: Choice) -> (Vec<&'static str>, Vec<String>) {
        match choice {
            Choice::Args { args, read } => (args, read),
            other => unreachable!("expected Args, got {}", describe(&other)),
        }
    }

    fn describe(choice: &Choice) -> String {
        match choice {
            Choice::Fact { met, .. } => format!("Fact({met})"),
            Choice::Args { args, .. } => format!("Args({args:?})"),
            Choice::NotEvaluated { reason, code } => format!("NotEvaluated({reason}, {code})"),
        }
    }

    type Chooser = for<'a> fn(&Ctx<'a>) -> Choice;

    #[test]
    fn every_source_reader_guards_empty_and_unparseable_first() {
        let cfg = test_cfg("library-core");
        let choosers: [(&str, Chooser); 10] = [
            ("h04", source_assert_verdict),
            ("h08", hardening_verdict),
            ("h11", contract_verdict),
            ("h12", write_only_verdict),
            ("h14", fuzz_verdict),
            ("h15", roundtrip_verdict),
            ("h17", tag_cmp_verdict),
            ("h19", zeroize_verdict),
            ("h20", doc_verdict),
            ("h48", cfg_target_verdict),
        ];
        for (source, want_code, needle) in [
            (SourceSnapshot::Empty, RUN_DEPENDENT, "no Rust source"),
            (
                SourceSnapshot::Unparseable {
                    rel: "src/lib.rs".to_string(),
                    line: 4,
                    message: "bad".to_string(),
                },
                SOURCE_UNPARSEABLE,
                "source_unparseable",
            ),
        ] {
            let ctx = test_ctx(&cfg, source);
            for (name, choose) in choosers {
                match choose(&ctx) {
                    Choice::NotEvaluated { reason, code } => {
                        assert_eq!(code, want_code, "{name}");
                        assert!(reason.contains(needle), "{name}: {reason}");
                    }
                    other => unreachable!("{name}: {}", describe(&other)),
                }
            }
        }
    }

    #[test]
    fn source_assert_and_hardening_choices_report_sites() {
        let cfg = test_cfg("library-core");
        let empty = SourceFacts::default();
        let ctx = test_ctx(&cfg, SourceSnapshot::Ready(empty));
        assert_eq!(fact_choice(source_assert_verdict(&ctx)), (true, Vec::new()));
        assert_eq!(fact_choice(hardening_verdict(&ctx)), (true, Vec::new()));
        let facts = SourceFacts {
            source_text_assertions: vec!["tests/a.rs:3".to_string()],
            comments: vec![
                crate::source_facts::CommentFact {
                    location: "src/lib.rs:1".to_string(),
                    text: "// TODO(@a): validate".to_string(),
                },
                crate::source_facts::CommentFact {
                    location: "src/lib.rs:2".to_string(),
                    text: "// TODO: validate".to_string(),
                },
            ],
            ..SourceFacts::default()
        };
        let ctx = test_ctx(&cfg, SourceSnapshot::Ready(facts));
        assert_eq!(
            fact_choice(source_assert_verdict(&ctx)),
            (false, vec!["tests/a.rs:3".to_string()])
        );
        assert_eq!(
            fact_choice(hardening_verdict(&ctx)),
            (false, vec!["src/lib.rs:2".to_string()])
        );
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "one table covers parser and other-class ingress and fuzz states"
    )]
    fn fuzz_choice_maps_other_class_and_parser_states() {
        let item = |is_function: bool, ingress: bool| PublicApiItem {
            location: "src/lib.rs:1".to_string(),
            name: "parse".to_string(),
            is_function,
            untrusted_ingress: ingress,
            has_doc_example: true,
        };
        let cases = [
            (
                "parser-codec",
                vec![item(true, true)],
                false,
                vec![],
                "ParserCodec",
                "UntrustedNoFuzz",
            ),
            (
                "parser-codec",
                vec![item(true, true)],
                true,
                vec!["fuzz/a.rs:1"],
                "ParserCodec",
                "UntrustedFuzzed",
            ),
            (
                "parser-codec",
                vec![item(true, true)],
                true,
                vec![],
                "ParserCodec",
                "UntrustedNoFuzz",
            ),
            (
                "parser-codec",
                vec![item(true, false)],
                true,
                vec!["fuzz/a.rs:1"],
                "ParserCodec",
                "Trusted",
            ),
            (
                "parser-codec",
                vec![item(false, true)],
                false,
                vec![],
                "ParserCodec",
                "Trusted",
            ),
            (
                "binary-cli",
                vec![item(true, true)],
                false,
                vec![],
                "OtherClass",
                "UntrustedNoFuzz",
            ),
        ];
        for (class, items, manifest, targets, want_class, want_state) in cases {
            let cfg = test_cfg(class);
            let facts = SourceFacts {
                public_api_items: items,
                fuzz: FuzzFacts {
                    manifest,
                    targets: targets.iter().map(|s| (*s).to_string()).collect(),
                },
                ..SourceFacts::default()
            };
            let ctx = test_ctx(&cfg, SourceSnapshot::Ready(facts));
            let (args, read) = args_choice(fuzz_verdict(&ctx));
            assert_eq!(args, vec![want_class, want_state], "{class}");
            if want_state == "Trusted" {
                assert!(read.is_empty(), "{class}");
            } else {
                assert_eq!(read, vec!["src/lib.rs:1".to_string()], "{class}");
            }
        }
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "one table covers codec pairs with and without roundtrip property tests"
    )]
    fn roundtrip_choice_needs_pair_and_roundtrip_property() {
        let cfg = test_cfg("library-core");
        let item = |name: &str| PublicApiItem {
            location: format!("src/lib.rs:{name}"),
            name: name.to_string(),
            is_function: true,
            untrusted_ingress: false,
            has_doc_example: true,
        };
        let cases = [
            (vec![item("encode"), item("decode")], vec![], false, 2),
            (
                vec![item("encode"), item("decode")],
                vec![("tests/p.rs:1", false)],
                false,
                2,
            ),
            (
                vec![item("encode"), item("decode")],
                vec![("tests/p.rs:1", true)],
                true,
                3,
            ),
            (vec![item("encode")], vec![], true, 0),
            (
                vec![item("parse"), item("format")],
                vec![("tests/p.rs:2", true)],
                true,
                3,
            ),
        ];
        for (items, props, want_met, want_read) in cases {
            let facts = SourceFacts {
                public_api_items: items,
                property_tests: props
                    .iter()
                    .map(|(loc, roundtrip)| crate::source_facts::PropertyTestFact {
                        location: (*loc).to_string(),
                        roundtrip: *roundtrip,
                    })
                    .collect(),
                ..SourceFacts::default()
            };
            let ctx = test_ctx(&cfg, SourceSnapshot::Ready(facts));
            let (met, read) = fact_choice(roundtrip_verdict(&ctx));
            assert_eq!(met, want_met, "{read:?}");
            assert_eq!(read.len(), want_read, "{read:?}");
        }
    }

    #[test]
    fn doc_choice_acks_only_missing_examples() {
        let cfg = test_cfg("library-core");
        let item = |loc: &str, has_doc_example: bool| PublicApiItem {
            location: loc.to_string(),
            name: "f".to_string(),
            is_function: true,
            untrusted_ingress: false,
            has_doc_example,
        };
        let empty = SourceFacts::default();
        let ctx = test_ctx(&cfg, SourceSnapshot::Ready(empty));
        assert_eq!(fact_choice(doc_verdict(&ctx)), (true, Vec::new()));
        let all_doc = SourceFacts {
            public_api_items: vec![item("src/lib.rs:1", true), item("src/lib.rs:2", true)],
            ..SourceFacts::default()
        };
        let ctx = test_ctx(&cfg, SourceSnapshot::Ready(all_doc));
        assert_eq!(
            fact_choice(doc_verdict(&ctx)),
            (
                true,
                vec!["src/lib.rs:1".to_string(), "src/lib.rs:2".to_string()]
            )
        );
        let missing = SourceFacts {
            public_api_items: vec![item("src/lib.rs:1", true), item("src/lib.rs:2", false)],
            ..SourceFacts::default()
        };
        let ctx = test_ctx(&cfg, SourceSnapshot::Ready(missing));
        assert_eq!(
            fact_choice(doc_verdict(&ctx)),
            (false, vec!["src/lib.rs:2".to_string()])
        );
    }

    use crate::facts::{Workflow, Workflows};
    use crate::source_facts::{FieldFact, LocalFact, PublicTypeFact, StructFact};

    #[derive(Clone, Copy)]
    enum Doc {
        No,
        Yes,
    }

    fn public_type(name: &str, has_doc: Doc) -> PublicTypeFact {
        PublicTypeFact {
            location: format!("src/lib.rs:{name}"),
            name: name.to_string(),
            has_doc: matches!(has_doc, Doc::Yes),
        }
    }

    #[test]
    fn contract_choice_prefers_schema_docs_and_flags_undocumented_types() {
        let cfg = test_cfg("library-core");
        let types = || {
            vec![
                public_type("Frame", Doc::No),
                public_type("Codec", Doc::Yes),
            ]
        };
        let ctx = test_ctx(
            &cfg,
            SourceSnapshot::Ready(SourceFacts {
                public_types: types(),
                ..SourceFacts::default()
            }),
        );
        assert_eq!(
            fact_choice(contract_verdict(&ctx)),
            (false, vec!["src/lib.rs:Frame".to_string()])
        );
        let ctx = test_ctx(
            &cfg,
            SourceSnapshot::Ready(SourceFacts {
                public_types: vec![public_type("Frame", Doc::Yes)],
                ..SourceFacts::default()
            }),
        );
        assert_eq!(fact_choice(contract_verdict(&ctx)), (true, Vec::new()));
        let ctx = test_ctx(
            &cfg,
            SourceSnapshot::Ready(SourceFacts {
                public_types: types(),
                has_schema_or_docs: true,
                ..SourceFacts::default()
            }),
        );
        assert_eq!(fact_choice(contract_verdict(&ctx)), (true, Vec::new()));
    }

    #[test]
    fn write_only_choice_ignores_read_fields_public_fields_and_consumer_derives() {
        let cfg = test_cfg("library-core");
        let field = |name: &str, private: bool| FieldFact {
            location: "src/lib.rs:10".to_string(),
            name: name.to_string(),
            private,
        };
        let structure = |consumer_trait: bool, fields: Vec<FieldFact>| StructFact {
            consumer_trait,
            fields,
        };
        let facts = |structs: Vec<StructFact>| SourceFacts {
            structs,
            field_writes: vec!["id".into(), "label".into(), "logged".into(), "value".into()],
            field_reads: vec!["id".into()],
            ..SourceFacts::default()
        };
        let clean = facts(vec![
            structure(
                false,
                vec![
                    field("id", true),
                    field("label", false),
                    field("untouched", true),
                ],
            ),
            structure(true, vec![field("logged", true)]),
        ]);
        let ctx = test_ctx(&cfg, SourceSnapshot::Ready(clean));
        assert_eq!(fact_choice(write_only_verdict(&ctx)), (true, Vec::new()));
        let dirty = facts(vec![structure(
            false,
            vec![field("value", true), field("id", true)],
        )]);
        let ctx = test_ctx(&cfg, SourceSnapshot::Ready(dirty));
        assert_eq!(
            fact_choice(write_only_verdict(&ctx)),
            (false, vec!["src/lib.rs:10".to_string()])
        );
    }

    #[test]
    fn tag_cmp_choice_reports_sites() {
        let cfg = test_cfg("library-core");
        let clean = SourceFacts::default();
        let ctx = test_ctx(&cfg, SourceSnapshot::Ready(clean));
        assert_eq!(fact_choice(tag_cmp_verdict(&ctx)), (true, Vec::new()));
        let dirty = SourceFacts {
            tag_cmps: vec!["src/lib.rs:7".to_string()],
            ..SourceFacts::default()
        };
        let ctx = test_ctx(&cfg, SourceSnapshot::Ready(dirty));
        assert_eq!(
            fact_choice(tag_cmp_verdict(&ctx)),
            (false, vec!["src/lib.rs:7".to_string()])
        );
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "one table covers sensitive names and zeroize states"
    )]
    fn zeroize_choice_matches_confidential_names_and_ignores_token() {
        for name in [
            "secret",
            "client_secret",
            "password",
            "db_password",
            "passphrase",
            "private_key",
            "confidential",
            "api_key",
            "credential",
            "auth_key",
            "signing_key",
            "Secret",
        ] {
            assert!(sensitive_name(name), "{name}");
        }
        for name in ["token", "TokenStream", "username", "secretary", "key"] {
            assert!(!sensitive_name(name), "{name}");
        }
        let cfg = test_cfg("library-core");
        let facts = || SourceFacts {
            structs: vec![StructFact {
                consumer_trait: false,
                fields: vec![FieldFact {
                    location: "src/lib.rs:2".into(),
                    name: "password".into(),
                    private: false,
                }],
            }],
            locals: vec![LocalFact {
                location: "src/lib.rs:5".into(),
                name: "api_key".into(),
            }],
            ..SourceFacts::default()
        };
        let ctx = test_ctx(&cfg, SourceSnapshot::Ready(facts()));
        assert_eq!(
            fact_choice(zeroize_verdict(&ctx)),
            (
                false,
                vec!["src/lib.rs:2".to_string(), "src/lib.rs:5".to_string()]
            )
        );
        let ctx = test_ctx(
            &cfg,
            SourceSnapshot::Ready(SourceFacts {
                zeroize_present: true,
                ..facts()
            }),
        );
        assert_eq!(fact_choice(zeroize_verdict(&ctx)), (true, Vec::new()));
        let token_only = SourceFacts {
            locals: vec![LocalFact {
                location: "src/lib.rs:5".into(),
                name: "token".into(),
            }],
            ..SourceFacts::default()
        };
        let ctx = test_ctx(&cfg, SourceSnapshot::Ready(token_only));
        assert_eq!(fact_choice(zeroize_verdict(&ctx)), (true, Vec::new()));
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "one table covers Q10 workflow states and runner lane matching"
    )]
    fn cfg_target_choice_honors_q10_and_runner_lanes() {
        let cfg = test_cfg("library-core");
        let no_targets = SourceFacts::default();
        let ctx = test_ctx(&cfg, SourceSnapshot::Ready(no_targets));
        assert_eq!(fact_choice(cfg_target_verdict(&ctx)), (true, Vec::new()));
        let targets = || SourceFacts {
            cfg_targets: CfgTargets {
                linux: true,
                macos: true,
                windows: false,
            },
            ..SourceFacts::default()
        };
        for workflows in [Workflows::Absent, Workflows::Broken("ci.yml: bad".into())] {
            let ctx = test_ctx_with(&cfg, SourceSnapshot::Ready(targets()), workflows);
            match cfg_target_verdict(&ctx) {
                Choice::NotEvaluated { code, reason } => {
                    assert_eq!(code, RUN_DEPENDENT);
                    assert!(!reason.is_empty());
                }
                other => unreachable!("{}", describe(&other)),
            }
        }
        let mac_only = workflow(
            "name: ci\non: pull_request\njobs:\n  mac:\n    runs-on: macos-15\n    steps: []\n",
        );
        let ctx = test_ctx_with(
            &cfg,
            SourceSnapshot::Ready(targets()),
            Workflows::Parsed(vec![mac_only]),
        );
        assert_eq!(
            fact_choice(cfg_target_verdict(&ctx)),
            (false, vec!["ci.yml".to_string()])
        );
        let both = workflow(
            "name: ci\non: pull_request\njobs:\n  linux:\n    runs-on: [self-hosted, ubuntu-24.04]\n    steps: []\n  mac:\n    runs-on: macos-15\n    steps: []\n",
        );
        let ctx = test_ctx_with(
            &cfg,
            SourceSnapshot::Ready(targets()),
            Workflows::Parsed(vec![both]),
        );
        assert_eq!(
            fact_choice(cfg_target_verdict(&ctx)),
            (true, vec!["ci.yml".to_string()])
        );
    }

    fn workflow(yaml: &str) -> Workflow {
        Workflow {
            rel: "ci.yml".into(),
            doc: crate::facts::parse_yaml(yaml).expect("workflow yaml"),
        }
    }

    #[test]
    fn runner_lanes_read_strings_arrays_objects_matrix_and_ignore_numbers() {
        let matrix = workflow(
            "jobs:\n  build:\n    runs-on: ${{ matrix.os }}\n    strategy:\n      matrix:\n        include:\n          - os: ubuntu-24.04\n          - os: windows-2022\n    steps: []\n",
        );
        let lanes = runner_lanes(&[matrix]);
        assert!(lanes.linux);
        assert!(lanes.windows);
        assert!(!lanes.macos);
        let mut empty = Lanes::default();
        collect_lanes(&serde_json::json!(7), &mut empty);
        assert!(!empty.linux && !empty.macos && !empty.windows);
        mark_lane("Linux", &mut empty);
        mark_lane("macOS-15", &mut empty);
        mark_lane("Windows-2022", &mut empty);
        assert!(empty.linux && empty.macos && empty.windows);
        let targets = CfgTargets {
            linux: false,
            macos: false,
            windows: false,
        };
        assert!(targets_covered(targets, Lanes::default()));
    }
}
