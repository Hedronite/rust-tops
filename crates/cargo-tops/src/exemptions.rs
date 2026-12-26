//! The §19 exemption records the coverage and crap judges honor.
//!
//! An exemption names one `layer`, a `path` glob (matched the way
//! [`crate::scope`] matches exclude globs), and for `crap` an optional
//! `symbol`. It counts until its `expires` date: on that day and after, it
//! exempts nothing and the judge reports it, because an expired exemption
//! fails CI (§19). A coverage exemption is per file; its `symbol`, if any,
//! is not read.
//!
//! In an instance that declares protocol 1.6.0 or later, a `property`,
//! `acceptance`, `snapshot` or `compile-fail` record is about a test that is
//! not there, so it names the whole crate: its `path` is `.` or `**` and it
//! has no `symbol`. See [`Excuse`] and [`presence_records`].
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::expiry;
use crate::scope::glob_matches;

/// One `exemptions` entry for the layer being judged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Exemption {
    pub path: String,
    pub symbol: Option<String>,
    pub expires: String,
}

impl Exemption {
    /// Whether the record exempts `function` (or the whole file, for `None`)
    /// in the file `rel`, relative to the crate root.
    pub(crate) fn covers(&self, rel: &str, function: Option<&str>) -> bool {
        glob_matches(&self.path, rel) && self.symbol_covers(function)
    }

    fn symbol_covers(&self, function: Option<&str>) -> bool {
        match (self.symbol.as_deref(), function) {
            (None, _) | (Some(_), None) => true,
            (Some(symbol), Some(name)) => name == symbol || name.ends_with(&format!("::{symbol}")),
        }
    }

    /// Whether the record still counts on `today` (`YYYY-MM-DD`). A date
    /// that is not a real day never counts.
    pub(crate) fn live(&self, today: &str) -> bool {
        expiry::valid_expiry(&self.expires) && self.expires.as_str() > today
    }

    /// The problem line for a record that no longer counts.
    pub(crate) fn expired_problem(&self, layer: &str) -> String {
        format!(
            "{layer}: the exemption for {}{} expired on {} (or its date is not a day); \
             renew it with a reason or remove it (PROTOCOL.md §19)",
            self.path,
            self.symbol
                .as_deref()
                .map(|symbol| format!(" ({symbol})"))
                .unwrap_or_default(),
            self.expires
        )
    }
}

/// One record, when it has a string `path` and `expires`; the schema
/// requires both.
fn record_of(entry: &Value) -> Option<Exemption> {
    Some(Exemption {
        path: entry.get("path")?.as_str()?.to_string(),
        symbol: entry
            .get("symbol")
            .and_then(Value::as_str)
            .map(str::to_string),
        expires: entry.get("expires")?.as_str()?.to_string(),
    })
}

/// The records in `exemptions` whose `layer` is `layer`.
pub(crate) fn for_layer(exemptions: Option<&Value>, layer: &str) -> Vec<Exemption> {
    exemptions
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|entry| entry.get("layer").and_then(Value::as_str) == Some(layer))
        .filter_map(record_of)
        .collect()
}

/// The layers that pass on a test their filter selects. A record for one
/// excuses the absence of such a test, and nothing else.
pub(crate) const PRESENCE_LAYERS: [&str; 4] =
    ["property", "acceptance", "snapshot", "compile-fail"];

/// The protocols whose instances read presence records as the rules above
/// say: the version that added them and its additive successors.
const PRESENCE_PROTOCOLS: [&str; 9] = [
    "1.6.0", "1.7.0", "1.8.0", "1.9.0", "1.10.0", "2.0.0", "2.1.0", "2.2.0", "2.3.0",
];

/// `exemptions` as [`excuses`] and [`presence_problems`] may read them for an
/// instance that declares `protocol`: all of them for 1.6.0 and later
/// additive versions, none for any other, whose records are read as they were
/// before 1.6.0.
pub(crate) fn presence_records<'a>(
    protocol: &str,
    exemptions: Option<&'a Value>,
) -> Option<&'a Value> {
    exemptions.filter(|_| PRESENCE_PROTOCOLS.contains(&protocol))
}

/// A live record that excuses a presence layer its missing test.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Excuse {
    pub layer: &'static str,
    path: String,
    owner: String,
    expires: String,
    reason: String,
}

impl Excuse {
    /// The record, named for a line that says what it excused.
    pub(crate) fn named(&self) -> String {
        format!(
            "the {} exemption (path {}, owner {}, expires {}): {}",
            self.layer, self.path, self.owner, self.expires, self.reason
        )
    }
}

fn entries(exemptions: Option<&Value>) -> impl Iterator<Item = &Value> {
    exemptions.and_then(Value::as_array).into_iter().flatten()
}

fn text<'a>(entry: &'a Value, key: &str) -> &'a str {
    entry.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn names_the_crate(entry: &Value) -> bool {
    matches!(text(entry, "path"), "." | "**") && entry.get("symbol").is_none()
}

/// The first live record that excuses each presence layer, as of `today`.
pub(crate) fn excuses(exemptions: Option<&Value>, today: &str) -> Vec<Excuse> {
    PRESENCE_LAYERS
        .into_iter()
        .filter_map(|layer| {
            let entry = entries(exemptions).find(|entry| {
                text(entry, "layer") == layer
                    && names_the_crate(entry)
                    && record_of(entry).is_some_and(|record| record.live(today))
            })?;
            Some(Excuse {
                layer,
                path: text(entry, "path").to_string(),
                owner: text(entry, "owner").to_string(),
                expires: text(entry, "expires").to_string(),
                reason: text(entry, "reason").to_string(),
            })
        })
        .collect()
}

/// A line for each presence record that does not name the whole crate. Such a
/// record would excuse nothing, so the config is wrong.
pub(crate) fn presence_problems(exemptions: Option<&Value>) -> Vec<String> {
    entries(exemptions)
        .filter(|entry| PRESENCE_LAYERS.contains(&text(entry, "layer")))
        .filter(|entry| !names_the_crate(entry))
        .map(|entry| {
            let symbol = entry
                .get("symbol")
                .map(|symbol| format!(", symbol {symbol}"))
                .unwrap_or_default();
            format!(
                "exemptions: the {} record for path {:?}{symbol}: such a record is for the whole \
                 crate, so its path is \".\" or \"**\" and it has no symbol (PROTOCOL.md §19)",
                text(entry, "layer"),
                text(entry, "path"),
            )
        })
        .collect()
}

/// Today's UTC date as `YYYY-MM-DD`.
pub(crate) fn today() -> String {
    civil_date(epoch_day(SystemTime::now()))
}

/// Whole UTC days from 1970-01-01 to `at`; 0 for a time before it.
fn epoch_day(at: SystemTime) -> u64 {
    at.duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() / 86_400)
}

/// The proleptic Gregorian date `days` after 1970-01-01 (Hinnant's
/// `civil_from_days`, for days on or after the epoch).
pub(crate) fn civil_date(days: u64) -> String {
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

#[cfg(test)]
mod tests {
    use super::{
        civil_date, epoch_day, excuses, for_layer, presence_problems, presence_records, today,
        Excuse, Exemption,
    };
    use serde_json::json;
    use std::time::{Duration, UNIX_EPOCH};

    #[test]
    fn a_day_starts_at_utc_midnight() {
        let at = |secs: u64| UNIX_EPOCH + Duration::from_secs(secs);
        assert_eq!(epoch_day(at(0)), 0);
        assert_eq!(epoch_day(at(86_399)), 0);
        assert_eq!(epoch_day(at(86_400)), 1);
        assert_eq!(epoch_day(at(20_771 * 86_400 + 43_200)), 20_771);
        assert_eq!(epoch_day(UNIX_EPOCH - Duration::from_secs(1)), 0);
    }

    fn exemption(path: &str, symbol: Option<&str>, expires: &str) -> Exemption {
        Exemption {
            path: path.to_string(),
            symbol: symbol.map(str::to_string),
            expires: expires.to_string(),
        }
    }

    #[test]
    fn civil_date_matches_known_days() {
        let cases: &[(u64, &str)] = &[
            (0, "1970-01-01"),
            (31, "1970-02-01"),
            (59, "1970-03-01"),
            (365, "1971-01-01"),
            (10_957, "2000-01-01"),
            (11_016, "2000-02-29"),
            (11_017, "2000-03-01"),
            (19_782, "2024-02-29"),
            (20_771, "2026-11-14"),
            (36_890, "2071-01-01"),
        ];
        for &(days, want) in cases {
            assert_eq!(civil_date(days), want, "{days}");
        }
        assert_eq!(today().len(), 10, "today is YYYY-MM-DD");
        assert!(today().as_str() > "2026-01-01", "the clock is after 2026");
    }

    #[test]
    fn only_the_named_layer_with_a_path_and_expiry_is_read() {
        let records = json!([
            {"path": "src/gen/**", "layer": "crap", "reason": "r", "owner": "o", "expires": "2030-01-01"},
            {"path": "src/a.rs", "symbol": "main", "layer": "crap", "reason": "r", "owner": "o", "expires": "2030-01-01"},
            {"path": "src/b.rs", "layer": "coverage", "reason": "r", "owner": "o", "expires": "2030-01-01"},
            {"layer": "crap", "expires": "2030-01-01"},
            {"path": "src/c.rs", "layer": "crap"},
        ]);
        assert_eq!(
            for_layer(Some(&records), "crap"),
            [
                exemption("src/gen/**", None, "2030-01-01"),
                exemption("src/a.rs", Some("main"), "2030-01-01"),
            ]
        );
        assert_eq!(for_layer(Some(&records), "mutation"), []);
        assert_eq!(for_layer(None, "crap"), []);
        assert_eq!(for_layer(Some(&json!({})), "crap"), []);
    }

    fn presence(layer: &str, path: &str, expires: &str) -> serde_json::Value {
        json!({"path": path, "layer": layer, "reason": "no test yet", "owner": "o", "expires": expires})
    }

    #[test]
    fn only_a_1_6_0_or_later_instance_has_presence_records() {
        let records = json!([presence("property", "src/**", "2030-01-01")]);
        for version in [
            "1.6.0", "1.7.0", "1.8.0", "1.9.0", "1.10.0", "2.0.0", "2.1.0", "2.2.0", "2.3.0",
        ] {
            assert_eq!(
                presence_records(version, Some(&records)),
                Some(&records),
                "{version}"
            );
        }
        for earlier in ["1.5.0", "1.0.0"] {
            assert_eq!(presence_records(earlier, Some(&records)), None, "{earlier}");
        }
        assert_eq!(presence_records("1.6.0", None), None);
        assert_eq!(presence_records("1.10.0", None), None);
    }

    #[test]
    fn a_live_whole_crate_record_excuses_its_presence_layer() {
        let records = json!([
            presence("property", "**", "2027-01-01"),
            presence("property", ".", "2029-01-01"),
            presence("acceptance", ".", "2030-01-01"),
            presence("snapshot", ".", "2030-01-01"),
            presence("compile-fail", "**", "2030-01-01"),
            presence("unit", "**", "2030-01-01"),
        ]);
        let found = excuses(Some(&records), "2026-12-31");
        assert_eq!(
            found.iter().map(Excuse::named).collect::<Vec<_>>(),
            [
                "the property exemption (path **, owner o, expires 2027-01-01): no test yet",
                "the acceptance exemption (path ., owner o, expires 2030-01-01): no test yet",
                "the snapshot exemption (path ., owner o, expires 2030-01-01): no test yet",
                "the compile-fail exemption (path **, owner o, expires 2030-01-01): no test yet",
            ]
        );
        // On its expiry day a record excuses nothing, and the next live one does.
        let later = excuses(Some(&records), "2027-01-01");
        assert_eq!(
            later.first().map(Excuse::named).as_deref(),
            Some("the property exemption (path ., owner o, expires 2029-01-01): no test yet")
        );
        assert_eq!(excuses(Some(&records), "2030-01-01"), []);
        assert_eq!(excuses(None, "2026-01-01"), []);
    }

    #[test]
    fn a_presence_record_that_is_not_for_the_whole_crate_is_named_and_excuses_nothing() {
        let mut symbol = presence("acceptance", "**", "2030-01-01");
        symbol
            .as_object_mut()
            .expect("an object")
            .insert("symbol".into(), json!("run"));
        let records = json!([
            presence("property", "src/**", "2030-01-01"),
            symbol,
            presence("property", "**", "2030-01-01"),
            presence("acceptance", ".", "2030-01-01"),
            presence("crap", "src/**", "2030-01-01"),
        ]);
        assert_eq!(
            presence_problems(Some(&records)),
            [
                "exemptions: the property record for path \"src/**\": such a record is for the whole crate, so its path is \".\" or \"**\" and it has no symbol (PROTOCOL.md §19)",
                "exemptions: the acceptance record for path \"**\", symbol \"run\": such a record is for the whole crate, so its path is \".\" or \"**\" and it has no symbol (PROTOCOL.md §19)",
            ]
        );
        let only = json!([presence("property", "src/**", "2030-01-01")]);
        assert_eq!(excuses(Some(&only), "2026-01-01"), []);
        assert_eq!(presence_problems(None), Vec::<String>::new());
    }

    #[test]
    fn a_record_covers_its_path_and_symbol() {
        let file = exemption("src/gen/**", None, "2030-01-01");
        assert!(file.covers("src/gen/x.rs", Some("parse")));
        assert!(file.covers("src/gen/x.rs", None));
        assert!(!file.covers("src/lib.rs", Some("parse")));
        let symbol = exemption("src/main.rs", Some("run"), "2030-01-01");
        assert!(symbol.covers("src/main.rs", Some("run")));
        assert!(symbol.covers("src/main.rs", Some("Cli::run")));
        assert!(!symbol.covers("src/main.rs", Some("rerun")));
        assert!(!symbol.covers("src/main.rs", Some("run_all")));
        assert!(!symbol.covers("src/lib.rs", Some("run")));
        assert!(symbol.covers("src/main.rs", None));
    }

    #[test]
    fn a_record_counts_until_its_expiry_day() {
        let record = exemption("src/a.rs", None, "2027-01-01");
        assert!(record.live("2026-12-31"));
        assert!(!record.live("2027-01-01"));
        assert!(!record.live("2027-01-02"));
        assert!(!exemption("src/a.rs", None, "2027-02-30").live("2026-01-01"));
        assert!(!exemption("src/a.rs", None, "soon").live("2026-01-01"));
        assert_eq!(
            exemption("src/a.rs", Some("run"), "2027-01-01").expired_problem("crap"),
            "crap: the exemption for src/a.rs (run) expired on 2027-01-01 (or its date is not a day); \
             renew it with a reason or remove it (PROTOCOL.md §19)"
        );
        assert_eq!(
            record.expired_problem("coverage"),
            "coverage: the exemption for src/a.rs expired on 2027-01-01 (or its date is not a day); \
             renew it with a reason or remove it (PROTOCOL.md §19)"
        );
    }

    #[derive(serde::Deserialize)]
    struct LiveCorpus {
        cases: Vec<LiveCase>,
    }

    #[derive(serde::Deserialize)]
    struct LiveCase {
        #[serde(rename = "fn")]
        func: String,
        input: LiveInput,
        expect: serde_json::Value,
    }

    #[derive(serde::Deserialize)]
    struct LiveInput {
        #[serde(default)]
        day: Option<u64>,
        #[serde(default)]
        today: u64,
    }

    fn check_live_case(case: &LiveCase, base_day: u64, invalid: &str) -> (usize, usize, usize) {
        match case.func.as_str() {
            "live" => {
                let expires = case
                    .input
                    .day
                    .map_or_else(|| invalid.to_string(), |d| civil_date(base_day + d));
                let today_str = civil_date(base_day + case.input.today);
                let expect = case.expect.as_bool().expect("live expect bool");
                assert_eq!(
                    exemption("src/a.rs", None, &expires).live(&today_str),
                    expect,
                    "live day={:?} today={}",
                    case.input.day,
                    case.input.today
                );
                (0, 0, 1)
            }
            "runs_verdict" => (1, 0, 0),
            "layer_verdict" => (0, 1, 0),
            other => {
                assert_eq!(other, "", "unexpected fn in corpus: {other}");
                (0, 0, 0)
            }
        }
    }

    #[test]
    fn corpus_matches_exemption_live() {
        const BASE_DAY: u64 = 20_000;
        const INVALID_EXPIRY: &str = "not-a-day";
        assert!(
            !super::expiry::valid_expiry(INVALID_EXPIRY),
            "invalid sentinel must fail valid_expiry"
        );
        let raw = include_str!("../../../conformance/tops_core.json");
        let corpus: LiveCorpus = serde_json::from_str(raw).expect("parse tops_core.json");
        assert_eq!(
            corpus.cases.len(),
            3_335,
            "expected 3,335 total corpus cases"
        );
        let (mut runs_count, mut layer_count, mut live_count) = (0usize, 0usize, 0usize);
        for case in &corpus.cases {
            let (r, l, v) = check_live_case(case, BASE_DAY, INVALID_EXPIRY);
            runs_count += r;
            layer_count += l;
            live_count += v;
        }
        assert_eq!(live_count, 992, "expected 992 live cases");
        assert_eq!(
            runs_count + layer_count + live_count,
            3_335,
            "unaccounted corpus cases"
        );
    }
}
