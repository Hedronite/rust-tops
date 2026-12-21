//! The embedded per-law metadata: `laws/H-01.toml` through `laws/H-53.toml`.
//!
//! Each file holds `id`, `name`, `severity`, `reader`, `rationale` and `fix`.
//! The profile YAML files own `required_laws`; no class list is duplicated here.

use serde::Deserialize;

/// The hard or soft severity of a law.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Severity {
    Hard,
    Soft,
}

impl Severity {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Hard => "hard",
            Self::Soft => "soft",
        }
    }
}

/// What kind of fact the law reader can read.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Reader {
    None,
    File,
    Git,
    Workflow,
    Run,
    Source,
}

impl Reader {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::File => "file",
            Self::Git => "git",
            other => other.as_str_tail(),
        }
    }

    fn as_str_tail(self) -> &'static str {
        match self {
            Self::Workflow => "workflow",
            Self::Run => "run",
            _ => "source",
        }
    }
}

/// One law's metadata, parsed from its embedded TOML file.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LawMeta {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) severity: Severity,
    pub(crate) reader: Reader,
    pub(crate) rationale: String,
    pub(crate) fix: String,
}

const LAW_FILES: [&str; 53] = [
    include_str!("../../templates/laws/H-01.toml"),
    include_str!("../../templates/laws/H-02.toml"),
    include_str!("../../templates/laws/H-03.toml"),
    include_str!("../../templates/laws/H-04.toml"),
    include_str!("../../templates/laws/H-05.toml"),
    include_str!("../../templates/laws/H-06.toml"),
    include_str!("../../templates/laws/H-07.toml"),
    include_str!("../../templates/laws/H-08.toml"),
    include_str!("../../templates/laws/H-09.toml"),
    include_str!("../../templates/laws/H-10.toml"),
    include_str!("../../templates/laws/H-11.toml"),
    include_str!("../../templates/laws/H-12.toml"),
    include_str!("../../templates/laws/H-13.toml"),
    include_str!("../../templates/laws/H-14.toml"),
    include_str!("../../templates/laws/H-15.toml"),
    include_str!("../../templates/laws/H-16.toml"),
    include_str!("../../templates/laws/H-17.toml"),
    include_str!("../../templates/laws/H-18.toml"),
    include_str!("../../templates/laws/H-19.toml"),
    include_str!("../../templates/laws/H-20.toml"),
    include_str!("../../templates/laws/H-21.toml"),
    include_str!("../../templates/laws/H-22.toml"),
    include_str!("../../templates/laws/H-23.toml"),
    include_str!("../../templates/laws/H-24.toml"),
    include_str!("../../templates/laws/H-25.toml"),
    include_str!("../../templates/laws/H-26.toml"),
    include_str!("../../templates/laws/H-27.toml"),
    include_str!("../../templates/laws/H-28.toml"),
    include_str!("../../templates/laws/H-29.toml"),
    include_str!("../../templates/laws/H-30.toml"),
    include_str!("../../templates/laws/H-31.toml"),
    include_str!("../../templates/laws/H-32.toml"),
    include_str!("../../templates/laws/H-33.toml"),
    include_str!("../../templates/laws/H-34.toml"),
    include_str!("../../templates/laws/H-35.toml"),
    include_str!("../../templates/laws/H-36.toml"),
    include_str!("../../templates/laws/H-37.toml"),
    include_str!("../../templates/laws/H-38.toml"),
    include_str!("../../templates/laws/H-39.toml"),
    include_str!("../../templates/laws/H-40.toml"),
    include_str!("../../templates/laws/H-41.toml"),
    include_str!("../../templates/laws/H-42.toml"),
    include_str!("../../templates/laws/H-43.toml"),
    include_str!("../../templates/laws/H-44.toml"),
    include_str!("../../templates/laws/H-45.toml"),
    include_str!("../../templates/laws/H-46.toml"),
    include_str!("../../templates/laws/H-47.toml"),
    include_str!("../../templates/laws/H-48.toml"),
    include_str!("../../templates/laws/H-49.toml"),
    include_str!("../../templates/laws/H-50.toml"),
    include_str!("../../templates/laws/H-51.toml"),
    include_str!("../../templates/laws/H-52.toml"),
    include_str!("../../templates/laws/H-53.toml"),
];

/// Every law's metadata in `H-01`..`H-53` order.
pub(crate) fn all() -> Result<Vec<LawMeta>, String> {
    LAW_FILES
        .iter()
        .enumerate()
        .map(|(index, text)| parse(index, text))
        .collect()
}

fn parse(index: usize, text: &str) -> Result<LawMeta, String> {
    let name = format!("laws/H-{:02}.toml", index + 1);
    let law: LawMeta = toml::from_str(text).map_err(|err| format!("{name}: {err}"))?;
    let want_id = format!("H-{:02}", index + 1);
    if law.id != want_id {
        return Err(format!("{name}: id {} does not match {want_id}", law.id));
    }
    if law.rationale.trim().is_empty() || law.fix.trim().is_empty() {
        return Err(format!("{name}: rationale and fix must be non-empty"));
    }
    Ok(law)
}

/// Find a law by `H-NN`, `h-nn`, or its exact snake name.
pub(crate) fn find(query: &str) -> Result<Option<LawMeta>, String> {
    let key = query.trim();
    let lower = key.to_ascii_lowercase();
    Ok(all()?
        .into_iter()
        .find(|law| law.name == key || law.id.to_ascii_lowercase() == lower))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use serde_json::Value;

    use super::{all, find, parse, Reader};

    fn law_rows() -> Vec<(String, String)> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let names = fs::read_to_string(root.join("laws/NAMES")).expect("NAMES");
        let table: Value = serde_json::from_str(
            &fs::read_to_string(root.join("conformance/laws.json")).expect("laws.json"),
        )
        .expect("laws.json");
        let rows = table.get("laws").and_then(Value::as_array).expect("laws");
        names
            .lines()
            .zip(rows)
            .map(|(name, row)| {
                (
                    name.to_string(),
                    row.get("severity")
                        .and_then(Value::as_str)
                        .expect("severity")
                        .to_string(),
                )
            })
            .collect()
    }

    #[test]
    fn the_catalog_matches_names_and_severity() {
        let rows = law_rows();
        let laws = all().expect("catalog");
        assert_eq!(laws.len(), 53);
        assert_eq!(rows.len(), 53);
        for (index, (law, (name, severity))) in laws.iter().zip(&rows).enumerate() {
            assert_eq!(law.id, format!("H-{:02}", index + 1));
            assert_eq!(&law.name, name);
            assert_eq!(law.severity.as_str(), severity);
            assert!(!law.rationale.trim().is_empty(), "{}", law.name);
            assert!(!law.fix.trim().is_empty(), "{}", law.name);
        }
    }

    #[test]
    fn reader_presence_matches_the_fact_table() {
        for law in all().expect("catalog") {
            let has_fact = crate::facts::FACTS.iter().any(|fact| fact.law == law.name);
            assert_eq!(law.reader != Reader::None, has_fact, "{}", law.name);
        }
    }

    #[test]
    fn reader_names_cover_every_variant() {
        for (reader, name) in [
            (Reader::None, "none"),
            (Reader::File, "file"),
            (Reader::Git, "git"),
            (Reader::Workflow, "workflow"),
            (Reader::Run, "run"),
            (Reader::Source, "source"),
        ] {
            assert_eq!(reader.as_str(), name);
        }
    }

    #[test]
    fn find_accepts_ids_in_either_case_and_exact_names() {
        for query in ["H-24", "h-24", "msrv_enforced", " H-24 "] {
            let law = find(query).expect("lookup").expect("law");
            assert_eq!(law.id, "H-24");
            assert_eq!(law.name, "msrv_enforced");
        }
        assert!(find("bogus").expect("lookup").is_none());
        assert!(find("H-54").expect("lookup").is_none());
    }

    #[test]
    fn a_malformed_file_is_refused_with_its_path() {
        assert!(parse(0, "id = ")
            .expect_err("bad toml")
            .contains("laws/H-01.toml"));
        let wrong = "id = \"H-02\"\nname = \"n\"\nseverity = \"hard\"\nreader = \"none\"\nrationale = \"r\"\nfix = \"f\"\n";
        assert!(parse(0, wrong)
            .expect_err("wrong id")
            .contains("does not match H-01"));
        let empty = "id = \"H-01\"\nname = \"n\"\nseverity = \"hard\"\nreader = \"none\"\nrationale = \" \"\nfix = \"f\"\n";
        assert!(parse(0, empty)
            .expect_err("empty rationale")
            .contains("non-empty"));
        let no_fix = "id = \"H-01\"\nname = \"n\"\nseverity = \"hard\"\nreader = \"none\"\nrationale = \"r\"\nfix = \"\"\n";
        assert!(parse(0, no_fix)
            .expect_err("empty fix")
            .contains("non-empty"));
    }
}
