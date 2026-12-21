//! Source-backed law readers (`Reader::Source`): H-04, H-08, H-14, H-15,
//! H-20. Every reader checks the scanned snapshot first: a parse failure or
//! an empty crate scope is `NotEvaluated`, never `Allow`.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use crate::source_facts::{FuzzFacts, PublicApiItem, SourceFacts, SourceSnapshot};

use super::{fact, Choice, Ctx, RUN_DEPENDENT};

fn with_source(ctx: &Ctx<'_>, body: impl FnOnce(&SourceFacts) -> Choice) -> Choice {
    match &ctx.source {
        SourceSnapshot::Ready(facts) => body(facts),
        snapshot => Choice::NotEvaluated {
            reason: snapshot.not_evaluated_reason().unwrap_or_default(),
            code: RUN_DEPENDENT,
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
        let ingress = ingress_locations(facts);
        let class = class_arg(&ctx.cfg.crate_.class);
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
        if has_roundtrip_property(facts) {
            let mut read = codec;
            read.extend(roundtrip_locations(facts));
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

fn class_arg(class: &str) -> &'static str {
    if class == "parser-codec" {
        "ParserCodec"
    } else {
        "OtherClass"
    }
}

fn ingress_locations(facts: &SourceFacts) -> Vec<String> {
    facts
        .public_api_items
        .iter()
        .filter(|item| item.is_function && item.untrusted_ingress)
        .map(|item| item.location.clone())
        .collect()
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

fn has_side(items: &[&PublicApiItem], side: &str) -> bool {
    items.iter().any(|item| function_base(&item.name) == side)
}

const CODEC_PAIRS: [(&str, &str); 4] = [
    ("encode", "decode"),
    ("serialize", "deserialize"),
    ("to_bytes", "from_bytes"),
    ("parse", "format"),
];

fn has_codec_pair(items: &[&PublicApiItem]) -> bool {
    CODEC_PAIRS
        .iter()
        .any(|(left, right)| has_side(items, left) && has_side(items, right))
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

fn has_roundtrip_property(facts: &SourceFacts) -> bool {
    facts.property_tests.iter().any(|test| test.roundtrip)
}

fn roundtrip_locations(facts: &SourceFacts) -> Vec<String> {
    facts
        .property_tests
        .iter()
        .filter(|test| test.roundtrip)
        .map(|test| test.location.clone())
        .collect()
}

const MARKERS: [&str; 4] = ["TODO", "FIXME", "HACK", "XXX"];

const HARDENING_TOPICS: [&str; 39] = [
    "auth",
    "authentication",
    "authorization",
    "attack",
    "attacker",
    "audit",
    "bounds",
    "bypass",
    "crypto",
    "decrypt",
    "defense",
    "encrypt",
    "escape",
    "evasion",
    "exploit",
    "guard",
    "harden",
    "hardening",
    "injection",
    "leak",
    "malicious",
    "memory",
    "overflow",
    "panic",
    "permission",
    "permissions",
    "privilege",
    "redact",
    "sanitization",
    "sanitize",
    "secret",
    "secrets",
    "security",
    "signature",
    "timing",
    "traversal",
    "underflow",
    "untrusted",
    "validate",
];

fn is_word_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

fn word_in(text: &str, word: &str) -> bool {
    text.match_indices(word)
        .any(|(at, _)| word_at(text, at, word.len()))
}

fn word_at(text: &str, at: usize, len: usize) -> bool {
    let before = text[..at]
        .chars()
        .next_back()
        .is_none_or(|ch| !is_word_char(ch));
    let after = text[at + len..]
        .chars()
        .next()
        .is_none_or(|ch| !is_word_char(ch));
    before && after
}

fn has_marker(text: &str) -> bool {
    MARKERS.iter().any(|marker| word_in(text, marker))
}

fn hardening_topic(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    HARDENING_TOPICS.iter().any(|topic| word_in(&lower, topic))
}

fn has_at_owner(text: &str) -> bool {
    text.match_indices('@').any(|(at, _)| {
        text[at + 1..]
            .chars()
            .next()
            .is_some_and(|ch| is_word_char(ch) || ch == '-')
    })
}

fn has_issue_ref(text: &str) -> bool {
    text.match_indices('#').any(|(at, _)| {
        text[at + 1..]
            .chars()
            .next()
            .is_some_and(|ch| ch.is_ascii_digit())
    })
}

fn owner_token(content: &str) -> bool {
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return false;
    }
    let owners = trimmed
        .chars()
        .all(|ch| is_word_char(ch) || ch == '-' || ch == '@');
    owners && !hardening_topic(trimmed)
}

fn marker_paren_owner(text: &str, marker_at: usize, marker_len: usize) -> bool {
    let rest = &text[marker_at + marker_len..];
    let Some(inner) = rest.strip_prefix('(') else {
        return false;
    };
    let Some((content, _)) = inner.split_once(')') else {
        return false;
    };
    owner_token(content)
}

fn has_paren_owner(text: &str) -> bool {
    MARKERS.iter().any(|marker| {
        text.match_indices(marker).any(|(at, _)| {
            word_at(text, at, marker.len()) && marker_paren_owner(text, at, marker.len())
        })
    })
}

fn unowned_hardening(text: &str) -> bool {
    if !has_marker(text) || !hardening_topic(text) {
        return false;
    }
    !(has_at_owner(text) || has_issue_ref(text) || has_paren_owner(text))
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
        ] {
            assert!(unowned_hardening(text), "{text}");
        }
        for text in [
            "// TODO(@alice): validate input",
            "// TODO(owner): harden parser",
            "// TODO(alice): security check",
            "// FIXME #123: harden parser",
            "// TODO: refactor cleanup",
            "// plain comment",
            "// TODOS: security",
            "// todo: security",
            "// author security note",
            "// TODO_ security",
            "// FIXME(owner): security",
            "// HACK #7: overflow",
            "// XXX(@bob): sanitize",
        ] {
            assert!(!unowned_hardening(text), "{text}");
        }
    }

    #[test]
    fn owner_markers_cover_at_issue_and_paren_forms() {
        assert!(has_at_owner("TODO @a: security"));
        assert!(has_at_owner("TODO @-x: security"));
        assert!(has_at_owner("TODO @_x: security"));
        assert!(!has_at_owner("TODO @ : security"));
        assert!(has_issue_ref("TODO #42: security"));
        assert!(!has_issue_ref("TODO #x: security"));
        assert!(has_paren_owner("TODO(alice-bob): security"));
        assert!(has_paren_owner("TODO(@alice): security"));
        assert!(!has_paren_owner("TODO(): security"));
        assert!(!has_paren_owner("TODO(unclosed: security"));
        assert!(!has_paren_owner("TODO(security): harden"));
        assert!(!has_paren_owner("TODO(not an owner): security"));
        assert!(has_paren_owner("TODO(alice): security"));
        assert!(!has_paren_owner("TODO : (alice): security"));
        assert!(!has_paren_owner("TODOS(alice): security"));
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
        assert_eq!(class_arg("parser-codec"), "ParserCodec");
        assert_eq!(class_arg("binary-cli"), "OtherClass");
    }

    #[test]
    fn tokens_and_function_base_are_read_strictly() {
        assert_eq!(function_base("encode"), "encode");
        assert_eq!(function_base("Codec::encode"), "encode");
        assert!(is_codec_side("to_bytes"));
        assert!(!is_codec_side("to_byte"));
        let facts = SourceFacts {
            property_tests: vec![
                crate::source_facts::PropertyTestFact {
                    location: "tests/p.rs:1".to_string(),
                    roundtrip: false,
                },
                crate::source_facts::PropertyTestFact {
                    location: "tests/p.rs:2".to_string(),
                    roundtrip: true,
                },
            ],
            ..SourceFacts::default()
        };
        assert!(has_roundtrip_property(&facts));
        assert_eq!(roundtrip_locations(&facts), vec!["tests/p.rs:2"]);
    }

    fn test_cfg(class: &str) -> crate::config::TopsConfig {
        let mut cfg: crate::config::TopsConfig =
            serde_saphyr::from_str(include_str!("../../templates/rust-tops.example.yaml"))
                .expect("template parses");
        cfg.crate_.class = class.to_string();
        cfg
    }

    fn test_ctx<'a>(cfg: &'a crate::config::TopsConfig, source: SourceSnapshot) -> Ctx<'a> {
        Ctx {
            dir: std::path::Path::new("."),
            cfg,
            yaml: serde_json::Value::Null,
            max_tier: 1,
            runs: &[],
            artifacts: std::path::Path::new("."),
            started: std::time::SystemTime::UNIX_EPOCH,
            workflows: crate::facts::Workflows::Absent,
            source,
        }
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
        let choosers: [(&str, Chooser); 5] = [
            ("h04", source_assert_verdict),
            ("h08", hardening_verdict),
            ("h14", fuzz_verdict),
            ("h15", roundtrip_verdict),
            ("h20", doc_verdict),
        ];
        for source in [
            SourceSnapshot::Empty,
            SourceSnapshot::Unparseable {
                rel: "src/lib.rs".to_string(),
                line: 4,
                message: "bad".to_string(),
            },
        ] {
            let ctx = test_ctx(&cfg, source);
            for (name, choose) in choosers {
                match choose(&ctx) {
                    Choice::NotEvaluated { reason, code } => {
                        assert_eq!(code, RUN_DEPENDENT, "{name}");
                        assert!(
                            reason.contains("no Rust source")
                                || reason.contains("source_unparseable"),
                            "{name}: {reason}"
                        );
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
}
