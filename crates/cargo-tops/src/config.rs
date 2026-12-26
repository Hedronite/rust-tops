#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
use serde::{Deserialize, Serialize};

use crate::expiry;

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Enforce {
    Hard,
    Ratchet,
    Advisory,
}

impl Enforce {
    /// Canonical YAML/JSON name of this mode.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Hard => "hard",
            Self::Ratchet => "ratchet",
            Self::Advisory => "advisory",
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct Advisory {
    pub expires: String,
    pub reason: String,
}

#[derive(Debug, Deserialize, Serialize, PartialEq)]
pub(crate) struct TopsConfig {
    pub protocol: Protocol,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enforce: Option<Enforce>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub advisory: Option<Advisory>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline: Option<String>,
    #[serde(rename = "crate")]
    pub crate_: Crate,
    pub layers: Vec<Layer>,
    pub gates: Gates,
    pub density: serde_json::Value,
    pub performance: Option<serde_json::Value>,
    pub agent: Option<serde_json::Value>,
    pub exemptions: Option<serde_json::Value>,
}

impl TopsConfig {
    /// Validates `advisory` when `enforce: advisory` is active (§2.3).
    pub(crate) fn check_advisory(&self) -> Result<(), String> {
        if self.enforce != Some(Enforce::Advisory) {
            return Ok(());
        }
        let Some(adv) = &self.advisory else {
            return Err("enforce: advisory requires an advisory block".to_string());
        };
        if !expiry::valid_expiry(&adv.expires) {
            return Err(format!(
                "advisory.expires {:?} is not a real YYYY-MM-DD calendar day",
                adv.expires
            ));
        }
        if adv.reason.split_whitespace().count() < 3 {
            return Err("advisory.reason must have at least three words".to_string());
        }
        Ok(())
    }

    /// Warning / failure line when `enforce: advisory` has reached `expires` UTC.
    pub(crate) fn expired_advisory(&self, today: &str) -> Option<String> {
        if self.enforce != Some(Enforce::Advisory) {
            return None;
        }
        let adv = self.advisory.as_ref()?;
        (adv.expires.as_str() <= today).then(|| {
            format!(
                "advisory: the advisory expired on {} (reason: {}); \
                 renew it or move to enforce: ratchet (PROTOCOL.md §2.3)",
                adv.expires, adv.reason
            )
        })
    }

    /// Whether a live (valid and unexpired) `enforce: advisory` waives exit codes.
    pub(crate) fn live_advisory(&self, today: &str) -> bool {
        self.enforce == Some(Enforce::Advisory)
            && self.advisory.as_ref().is_some_and(|adv| {
                expiry::valid_expiry(&adv.expires) && adv.expires.as_str() > today
            })
    }

    /// Warnings emitted by `check` for non-fatal config anomalies (expired
    /// advisory or unused `advisory`).
    pub(crate) fn check_warnings(&self, today: &str) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(problem) = self.expired_advisory(today) {
            out.push(problem);
        }
        if self.enforce != Some(Enforce::Advisory) && self.advisory.is_some() {
            out.push("advisory is ignored when enforce is not advisory (PROTOCOL.md §2.3)".into());
        }
        out
    }
}

#[derive(Debug, Deserialize, Serialize, PartialEq)]
pub(crate) struct Protocol {
    pub id: String,
    pub version: String,
}

#[derive(Debug, Deserialize, Serialize, PartialEq)]
pub(crate) struct Crate {
    pub name: String,
    pub class: String,
    /// Production functions on the hot paths, resolved by `hot_paths::verify`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hot_paths: Vec<String>,
}

#[derive(Debug, Deserialize, Serialize, PartialEq)]
pub(crate) struct Layer {
    pub id: String,
    pub enabled: bool,
    pub tier: Option<u8>,
}

#[derive(Debug, Deserialize, Serialize, PartialEq)]
pub(crate) struct Gates {
    pub coverage: CoverageGate,
    pub crap: CrapGate,
    pub mutation: MutationGate,
    /// The ref the mutation diff starts from, when `--base` is not given.
    /// Absent means the remote's default branch (`origin/HEAD`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_ref: Option<String>,
    /// The `property` gate. Only `test_filter` is read here; the rest of the
    /// object stays as written.
    #[serde(default, skip_serializing)]
    pub property: Option<serde_json::Value>,
    /// The `acceptance` gate, as [`Gates::property`].
    #[serde(default, skip_serializing)]
    pub acceptance: Option<serde_json::Value>,
    /// The `snapshot` gate, as [`Gates::property`].
    #[serde(default, skip_serializing)]
    pub snapshot: Option<serde_json::Value>,
    /// The `compile_fail` gate, as [`Gates::property`]. The YAML key uses an
    /// underscore; the layer id stays `compile-fail`.
    #[serde(default, skip_serializing)]
    pub compile_fail: Option<serde_json::Value>,
    /// The `fuzz` gate. Only `engine` and `pr_smoke_seconds` are read here.
    #[serde(default, skip_serializing)]
    pub fuzz: Option<serde_json::Value>,
    /// The `formal` gate. Only `unwind_bound_default` is read here.
    #[serde(default, skip_serializing)]
    pub formal: Option<serde_json::Value>,
    /// Optional `complexity` gate policy (Protocol 2.2.0).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub complexity: Option<ComplexityGate>,
}

/// The `gates` YAML key of `layer`; `compile-fail` is written `compile_fail`.
pub(crate) fn gate_key(layer: &str) -> &str {
    if layer == "compile-fail" {
        "compile_fail"
    } else {
        layer
    }
}

impl Gates {
    /// The fuzzing engine (`gates.fuzz.engine`): `libfuzzer` when absent.
    pub(crate) fn fuzz_engine(&self) -> &str {
        self.fuzz
            .as_ref()
            .and_then(|gate| gate.get("engine"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("libfuzzer")
    }

    /// The fuzz smoke budget in seconds (`gates.fuzz.pr_smoke_seconds`).
    pub(crate) fn fuzz_pr_smoke_seconds(&self) -> u64 {
        self.fuzz
            .as_ref()
            .and_then(|gate| gate.get("pr_smoke_seconds"))
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(DEFAULT_FUZZ_PR_SMOKE_SECONDS)
    }

    /// The Kani unwind bound (`gates.formal.unwind_bound_default`).
    pub(crate) fn formal_unwind_bound(&self) -> u64 {
        self.formal
            .as_ref()
            .and_then(|gate| gate.get("unwind_bound_default"))
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(DEFAULT_FORMAL_UNWIND_BOUND)
    }

    /// The `test_filter` of `layer` (`property`, `acceptance`, `snapshot` or
    /// `compile-fail`): the name prefix a test must start a `::` segment with
    /// to count (PROTOCOL.md §6, §6.5.1, §6.6, §6.7, §9). It defaults to the
    /// layer's id, or `compile_fail` for the `compile-fail` layer.
    pub(crate) fn test_filter(&self, layer: &str) -> String {
        let gate = match layer {
            "property" => &self.property,
            "acceptance" => &self.acceptance,
            "snapshot" => &self.snapshot,
            "compile-fail" => &self.compile_fail,
            _ => &None,
        };
        gate.as_ref()
            .and_then(|gate| gate.get("test_filter"))
            .and_then(serde_json::Value::as_str)
            .filter(|filter| !filter.is_empty())
            .unwrap_or(gate_key(layer))
            .to_string()
    }
}

#[derive(Debug, Deserialize, Serialize, PartialEq)]
pub(crate) struct CoverageGate {
    pub line_min_pct: Option<f64>,
    pub region_min_pct: Option<f64>,
    pub per_file_line_min_pct: Option<f64>,
    pub exclude_globs: Option<Vec<String>>,
    /// Optional floor on changed executable lines from the merge-base diff.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub patch_line_min_pct: Option<f64>,
}

#[derive(Debug, Deserialize, Serialize, PartialEq)]
pub(crate) struct CrapGate {
    /// Absent on a `workspace-root`, whose packages keep their own floors.
    pub threshold: Option<f64>,
}

impl CrapGate {
    /// Active CRAP score cap (`gates.crap.threshold`).
    pub(crate) fn cap(&self) -> Option<f64> {
        self.threshold
    }
}

/// Optional `gates.complexity` settings (Protocol 2.2.0).
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct ComplexityGate {
    /// `"advisory"` (default) or `"enforce"`.
    #[serde(default = "default_complexity_mode")]
    pub mode: String,
    /// Maximum structural bound allowed on `crate.hot_paths` functions.
    #[serde(default = "default_hot_path_max")]
    pub hot_path_max: String,
    /// Maximum structural bound allowed on diff-touched production functions.
    #[serde(default = "default_diff_max")]
    pub diff_max: String,
    /// Whether `complexity-underclaim` findings fail even in advisory mode.
    #[serde(default = "default_fail_on_underclaim")]
    pub fail_on_underclaim: bool,
}

impl Default for ComplexityGate {
    fn default() -> Self {
        Self {
            mode: default_complexity_mode(),
            hot_path_max: default_hot_path_max(),
            diff_max: default_diff_max(),
            fail_on_underclaim: default_fail_on_underclaim(),
        }
    }
}

fn default_complexity_mode() -> String {
    "advisory".to_string()
}

fn default_hot_path_max() -> String {
    "O(n log n)".to_string()
}

fn default_diff_max() -> String {
    "O(n^2)".to_string()
}

const fn default_fail_on_underclaim() -> bool {
    true
}

/// The default per-PR mutation wall-time budget, in seconds (PROTOCOL.md §8.7).
pub(crate) const DEFAULT_PR_BUDGET_SECONDS: u64 = 600;
/// The default fuzz smoke budget in seconds (`gates.fuzz.pr_smoke_seconds`).
pub(crate) const DEFAULT_FUZZ_PR_SMOKE_SECONDS: u64 = 30;
/// The default Kani unwind bound (`gates.formal.unwind_bound_default`).
pub(crate) const DEFAULT_FORMAL_UNWIND_BOUND: u64 = 8;

#[derive(Debug, Deserialize, Serialize, PartialEq)]
pub(crate) struct MutationGate {
    pub unexplained_survivors_max: i64,
    /// Optional per-PR mutation wall-time budget. Absent means
    /// [`DEFAULT_PR_BUDGET_SECONDS`]. Only advisory: an overrun never fails
    /// the gate (PROTOCOL.md §8.7).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_budget_seconds: Option<u64>,
}

impl MutationGate {
    /// `pr_budget_seconds`, or 600 when the instance omits it.
    pub(crate) fn pr_budget_seconds(&self) -> u64 {
        self.pr_budget_seconds.unwrap_or(DEFAULT_PR_BUDGET_SECONDS)
    }
}

#[cfg(test)]
pub(crate) fn empty_gates(coverage: CoverageGate, crap: CrapGate) -> Gates {
    Gates {
        coverage,
        crap,
        mutation: MutationGate {
            unexplained_survivors_max: 0,
            pr_budget_seconds: None,
        },
        base_ref: None,
        property: None,
        acceptance: None,
        snapshot: None,
        compile_fail: None,
        fuzz: None,
        formal: None,
        complexity: None,
    }
}

#[cfg(test)]
mod tests {
    use super::{Advisory, Enforce, Gates, TopsConfig};
    use serde_json::json;

    fn gates(extra: &serde_json::Value) -> Gates {
        let mut doc =
            json!({"coverage": {}, "crap": {}, "mutation": {"unexplained_survivors_max": 0}});
        if let (Some(base), Some(more)) = (doc.as_object_mut(), extra.as_object()) {
            base.extend(more.clone());
        }
        serde_json::from_value(doc).expect("gates")
    }

    fn base_cfg() -> TopsConfig {
        TopsConfig {
            protocol: super::Protocol {
                id: "rust-tops".into(),
                version: "2.0.0".into(),
            },
            enforce: None,
            advisory: None,
            baseline: None,
            crate_: super::Crate {
                name: "demo".into(),
                class: "library-core".into(),
                hot_paths: Vec::new(),
            },
            layers: Vec::new(),
            gates: gates(&json!({})),
            density: json!({}),
            performance: None,
            agent: None,
            exemptions: None,
        }
    }

    #[test]
    fn mutation_pr_budget_defaults_to_600_and_honors_a_custom_value() {
        let omitted = gates(&json!({}));
        assert_eq!(omitted.mutation.pr_budget_seconds, None);
        assert_eq!(omitted.mutation.pr_budget_seconds(), 600);
        let text = serde_json::to_string(&omitted.mutation).expect("json");
        assert!(!text.contains("pr_budget_seconds"), "{text}");
        let custom = gates(&json!({
            "mutation": {"unexplained_survivors_max": 0, "pr_budget_seconds": 900}
        }));
        assert_eq!(custom.mutation.pr_budget_seconds, Some(900));
        assert_eq!(custom.mutation.pr_budget_seconds(), 900);
    }

    #[test]
    fn a_test_filter_defaults_to_the_layer_id() {
        let none = gates(&json!({}));
        assert_eq!(none.test_filter("property"), "property");
        assert_eq!(none.test_filter("acceptance"), "acceptance");
        assert_eq!(none.test_filter("snapshot"), "snapshot");
        assert_eq!(none.test_filter("compile-fail"), "compile_fail");
        assert_eq!(none.test_filter("unit"), "unit");
        let set = gates(&json!({
            "property": {"test_filter": "prop_"},
            "acceptance": {"test_filter": "acc_"},
            "snapshot": {"test_filter": "snap_"},
            "compile_fail": {"test_filter": "cf_"}
        }));
        assert_eq!(set.test_filter("property"), "prop_");
        assert_eq!(set.test_filter("acceptance"), "acc_");
        assert_eq!(set.test_filter("snapshot"), "snap_");
        assert_eq!(set.test_filter("compile-fail"), "cf_");
        let empty = gates(&json!({"property": {"test_filter": ""}}));
        assert_eq!(empty.test_filter("property"), "property");
        let absent = gates(&json!({"property": {"framework": "proptest"}}));
        assert_eq!(absent.test_filter("property"), "property");
    }

    #[test]
    fn fuzz_and_formal_gates_default_and_read_their_keys() {
        let none = gates(&json!({}));
        assert_eq!(none.fuzz_engine(), "libfuzzer");
        assert_eq!(none.fuzz_pr_smoke_seconds(), 30);
        assert_eq!(none.formal_unwind_bound(), 8);
        let set = gates(&json!({
            "fuzz": {"engine": "afl", "pr_smoke_seconds": 0},
            "formal": {"unwind_bound_default": 12}
        }));
        assert_eq!(set.fuzz_engine(), "afl");
        assert_eq!(set.fuzz_pr_smoke_seconds(), 0);
        assert_eq!(set.formal_unwind_bound(), 12);
        let empty = gates(&json!({"fuzz": {}, "formal": {}}));
        assert_eq!(empty.fuzz_engine(), "libfuzzer");
        assert_eq!(empty.fuzz_pr_smoke_seconds(), 30);
        assert_eq!(empty.formal_unwind_bound(), 8);
    }

    #[test]
    fn gate_key_names_the_yaml_key_for_a_layer() {
        assert_eq!(super::gate_key("compile-fail"), "compile_fail");
        assert_eq!(super::gate_key("snapshot"), "snapshot");
        assert_eq!(super::gate_key("property"), "property");
    }

    #[test]
    fn advisory_validation_checks_presence_calendar_date_and_word_count() {
        let mut cfg = base_cfg();
        assert!(cfg.check_advisory().is_ok());

        cfg.enforce = Some(Enforce::Advisory);
        assert!(cfg
            .check_advisory()
            .is_err_and(|e| e.contains("requires an advisory block")));

        cfg.advisory = Some(Advisory {
            expires: "2026-02-30".into(),
            reason: "adopting on legacy crate".into(),
        });
        assert!(cfg
            .check_advisory()
            .is_err_and(|e| e.contains("calendar day")));

        cfg.advisory = Some(Advisory {
            expires: "2027-01-01".into(),
            reason: "too short".into(),
        });
        assert!(cfg
            .check_advisory()
            .is_err_and(|e| e.contains("three words")));

        cfg.advisory = Some(Advisory {
            expires: "2027-01-01".into(),
            reason: "adopting on legacy".into(),
        });
        assert!(cfg.check_advisory().is_ok());
        assert!(cfg.live_advisory("2026-12-31"));
        assert!(!cfg.live_advisory("2027-01-01"));
        assert!(cfg.expired_advisory("2026-12-31").is_none());
        assert!(cfg.expired_advisory("2027-01-01").is_some());
    }

    #[test]
    fn enforce_as_str_and_check_warnings_report_ignored_fields() {
        assert_eq!(Enforce::Hard.as_str(), "hard");
        assert_eq!(Enforce::Ratchet.as_str(), "ratchet");
        assert_eq!(Enforce::Advisory.as_str(), "advisory");

        let mut cfg = base_cfg();
        cfg.enforce = Some(Enforce::Ratchet);
        cfg.advisory = Some(Advisory {
            expires: "2026-01-01".into(),
            reason: "legacy onboarding window".into(),
        });
        let warnings = cfg.check_warnings("2026-11-25");
        assert_eq!(warnings.len(), 1, "{warnings:?}");

        let mut adv_cfg = base_cfg();
        adv_cfg.enforce = Some(Enforce::Advisory);
        adv_cfg.advisory = Some(Advisory {
            expires: "2099-01-01".into(),
            reason: "legacy onboarding window".into(),
        });
        assert!(adv_cfg.check_warnings("2026-11-25").is_empty());
    }

    #[test]
    fn complexity_gate_defaults_match_protocol_2_2() {
        let gate: super::ComplexityGate =
            serde_json::from_str("{}").expect("empty complexity gate");
        assert_eq!(gate, super::ComplexityGate::default());
        assert_eq!(gate.mode, "advisory");
        assert_eq!(gate.hot_path_max, "O(n log n)");
        assert_eq!(gate.diff_max, "O(n^2)");
        assert!(gate.fail_on_underclaim);
    }
}
