//! Production decision functions aligned with `tops-core/spec/TopsCore.lean`
//! and replayed directly against `tops-core/conformance/core-algebra.json`.
use crate::config::{Enforce, TopsConfig};
use crate::expiry;
use crate::facts::Outcome;

/// Whether a layer missed a floor or survivor cap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FloorState {
    Met,
    Missed,
}

/// Gate status for phase-4 exit resolution.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GateState {
    Pass,
    Fail,
}

/// Advisory expiry status for phase-4 exit resolution.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AdvisoryState {
    Live,
    Expired,
}

const OUTCOME_RANKS: [(&str, u8); 6] = [
    ("pass", 0),
    ("vacuous", 1),
    ("not-evaluated", 2),
    ("tool-missing", 3),
    ("tool-mismatch", 4),
    ("fail", 5),
];

fn outcome_rank(name: &str) -> u8 {
    OUTCOME_RANKS
        .iter()
        .find_map(|(k, r)| (*k == name).then_some(*r))
        .unwrap_or(5)
}

/// Canonical string name for a production run outcome.
pub(crate) fn run_outcome_name(outcome: Outcome) -> &'static str {
    match outcome {
        Outcome::Passed => "pass",
        Outcome::Failed => "fail",
        Outcome::Vacuous => "vacuous",
        Outcome::ToolMissing => "tool-missing",
        Outcome::ToolMismatch => "tool-mismatch",
    }
}

/// Worse of two canonical outcomes (`fail > tool-mismatch > tool-missing > not-evaluated > vacuous > pass`).
pub(crate) fn worse<'a>(a: &'a str, b: &'a str) -> &'a str {
    if outcome_rank(a) >= outcome_rank(b) {
        a
    } else {
        b
    }
}

/// Layer verdict over canonical outcome names and floor state (`not-run` when empty).
pub(crate) fn layer_verdict<'a>(runs: &[&'a str], floor: FloorState) -> &'a str {
    if runs.is_empty() {
        return "not-run";
    }
    let worst = runs.iter().copied().fold("pass", worse);
    match (worst, floor) {
        ("pass", FloorState::Missed) => "fail",
        (other, _) => other,
    }
}

/// Strict `expires > today_utc` expiry check with real calendar validation.
pub(crate) fn live_expiry(expires: &str, today_utc: &str) -> bool {
    expiry::valid_expiry(expires) && expiry::valid_expiry(today_utc) && expires > today_utc
}

/// Laws-layer aggregator enforcing X3 required `not-evaluated` semantics.
pub(crate) fn laws_layer_x3(entries: &[(&str, bool)]) -> &'static str {
    let fails = entries.iter().any(|(v, req)| match *v {
        "refuse" | "ack-missing" => true,
        "not-evaluated" => *req,
        _ => false,
    });
    if fails {
        "fail"
    } else {
        "pass"
    }
}

/// Canonical `CI` truthiness: unset, `""`, `"0"`, and ASCII case-insensitive `"false"` are falsy.
pub(crate) fn ci_truthy(raw: Option<&str>) -> bool {
    let Some(s) = raw else {
        return false;
    };
    !s.is_empty() && s != "0" && !s.eq_ignore_ascii_case("false")
}

fn exit_rank(code: u8) -> u8 {
    match code {
        2 => 4,
        4 => 3,
        3 => 2,
        1 => 1,
        _ => 0,
    }
}

/// Non-numeric precedence lattice join (`2 > 4 > 3 > 1 > 0`).
pub(crate) fn join_exit(codes: &[u8]) -> u8 {
    codes
        .iter()
        .copied()
        .max_by_key(|code| exit_rank(*code))
        .unwrap_or(0)
}

/// Phase-4 exit code resolution (after config `2`, CI `4`, and env `3` checks).
pub(crate) fn resolve_phase4(gate: GateState, enforce: Enforce, advisory: AdvisoryState) -> u8 {
    if enforce == Enforce::Advisory {
        u8::from(advisory == AdvisoryState::Expired)
    } else {
        u8::from(gate == GateState::Fail)
    }
}

/// Whether `only` keeps every enabled layer at or below `max_tier` in scope.
pub(crate) fn scope_complete(cfg: &TopsConfig, max_tier: u8, only: &[String]) -> bool {
    only.is_empty()
        || cfg
            .layers
            .iter()
            .filter(|layer| layer.enabled && layer.tier.is_some_and(|t| t <= max_tier))
            .all(|layer| only.iter().any(|id| id == &layer.id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn corpus() -> Value {
        let raw = include_str!("../../../tops-core/conformance/core-algebra.json");
        serde_json::from_str(raw).expect("parse core-algebra.json")
    }

    fn rows<'a>(doc: &'a Value, key: &str) -> &'a [Value] {
        doc.get(key)
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .expect("array")
    }

    fn b(row: &Value, key: &str) -> bool {
        row.get(key).and_then(Value::as_bool).expect("bool")
    }

    fn s<'a>(row: &'a Value, key: &str) -> &'a str {
        row.get(key).and_then(Value::as_str).expect("str")
    }

    fn u(row: &Value, key: &str) -> u8 {
        u8::try_from(row.get(key).and_then(Value::as_u64).expect("u64")).expect("u8")
    }

    #[test]
    fn replays_lattice_expiry_and_laws() {
        let doc = corpus();
        for r in rows(&doc, "worse") {
            assert_eq!(worse(s(r, "a"), s(r, "b")), s(r, "expect"));
        }
        for r in rows(&doc, "layer_verdict") {
            let runs: Vec<&str> = rows(r, "runs")
                .iter()
                .map(|v| v.as_str().expect("str"))
                .collect();
            let floor = if b(r, "floor_missed") {
                FloorState::Missed
            } else {
                FloorState::Met
            };
            assert_eq!(layer_verdict(&runs, floor), s(r, "expect"));
        }
        for r in rows(&doc, "live") {
            assert_eq!(live_expiry(s(r, "expires"), s(r, "today")), b(r, "expect"));
        }
        for r in rows(&doc, "laws_layer_x3") {
            assert_eq!(
                laws_layer_x3(&[(s(r, "result"), b(r, "required"))]),
                s(r, "expect")
            );
        }
        for (o, expected) in [
            (Outcome::Passed, "pass"),
            (Outcome::Failed, "fail"),
            (Outcome::Vacuous, "vacuous"),
            (Outcome::ToolMissing, "tool-missing"),
            (Outcome::ToolMismatch, "tool-mismatch"),
        ] {
            assert_eq!(run_outcome_name(o), expected);
        }
    }

    #[test]
    fn replays_ci_join_and_resolve_exit_code() {
        let doc = corpus();
        for r in rows(&doc, "ci_truthy") {
            assert_eq!(
                ci_truthy(r.get("input").and_then(Value::as_str)),
                b(r, "expect")
            );
        }
        for r in rows(&doc, "join_exit") {
            assert_eq!(join_exit(&[u(r, "a"), u(r, "b")]), u(r, "expect"));
        }
        assert_eq!(join_exit(&[]), 0);
        for r in rows(&doc, "resolve_exit_code") {
            let enf = match s(r, "enforce") {
                "hard" => Enforce::Hard,
                "ratchet" => Enforce::Ratchet,
                _ => Enforce::Advisory,
            };
            let gate = if b(r, "gate_fail") {
                GateState::Fail
            } else {
                GateState::Pass
            };
            let adv = if b(r, "advisory_live") {
                AdvisoryState::Live
            } else {
                AdvisoryState::Expired
            };
            let got = if b(r, "config_err") {
                2
            } else if b(r, "ci_mode") && (b(r, "dry_run") || !b(r, "scope_complete")) {
                4
            } else if b(r, "env_err") {
                3
            } else {
                resolve_phase4(gate, enf, adv)
            };
            assert_eq!(got, u(r, "expect"));
        }
    }

    #[test]
    fn scope_complete_checks_enabled_layers_up_to_max_tier() {
        let yaml = r#"
protocol: { id: rust-tops, version: "2.2.0" }
enforce: hard
crate: { name: demo, class: library-core }
layers:
  - { id: static-lint, enabled: true, tier: 0 }
  - { id: unit, enabled: true, tier: 1 }
  - { id: fuzz, enabled: true, tier: 3 }
  - { id: miri, enabled: false, tier: 0 }
gates: { coverage: {}, crap: {}, mutation: { unexplained_survivors_max: 0 } }
density: {}
"#;
        let cfg: TopsConfig = serde_saphyr::from_str(yaml).expect("cfg");
        assert!(scope_complete(&cfg, 1, &[]));
        assert!(scope_complete(
            &cfg,
            1,
            &["static-lint".into(), "unit".into()]
        ));
        assert!(!scope_complete(&cfg, 1, &["static-lint".into()]));
        assert!(scope_complete(&cfg, 0, &["static-lint".into()]));
        assert!(!scope_complete(
            &cfg,
            3,
            &["static-lint".into(), "unit".into()]
        ));
    }
}
