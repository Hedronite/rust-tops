#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]
pub(crate) const AGENTS_MD: &str = include_str!("../templates/AGENTS.md");
pub(crate) const CLIPPY_TOML: &str = include_str!("../templates/drop-in/clippy.toml");
pub(crate) const TOPS_STRICT: &str = include_str!("../templates/lints/tops-strict.toml");

/// Whether `[lib]`-only lints of tops-strict apply to this class.
pub(crate) fn library_only(class: &str) -> bool {
    !matches!(class, "binary-cli" | "binary-service" | "workspace-root")
}

/// `clippy.toml` for `class`. Binaries set `avoid-breaking-exported-api` to
/// false because that is the file clippy reads. Libraries keep clippy's default.
pub(crate) fn clippy_toml(class: &str) -> Result<String, crate::profile_data::ProfileError> {
    let mut text = CLIPPY_TOML.to_string();
    if !text.ends_with('\n') {
        text.push('\n');
    }
    if !crate::profile_data::avoid_breaking_exported_api(class)? {
        text.push_str("avoid-breaking-exported-api = false\n");
    }
    Ok(text)
}
pub(crate) const NEXTEST_TOML: &str = include_str!("../templates/drop-in/nextest.toml");
pub(crate) const MUTANTS_TOML: &str = include_str!("../templates/drop-in/mutants.toml");
pub(crate) const CARGO_CRAP_TOML: &str = include_str!("../templates/drop-in/cargo-crap.toml");
pub(crate) const DENY_TOML: &str = include_str!("../templates/drop-in/deny.toml");
/// The kit's file `path` at the version that writes the link.
fn kit_url(path: &str) -> String {
    format!(
        "https://github.com/Hedronite/rust-tops/blob/v{}/{path}",
        env!("CARGO_PKG_VERSION")
    )
}

/// `AGENTS.md` as it is written into a repo: each link to a kit file that the
/// same run does not write (`also_written` are those it does, beside
/// `RUST-TOPS.md`) points at that file in the kit, at this version.
pub(crate) fn agents_md(also_written: &[&str]) -> String {
    ["PROTOCOL.md", "POLICIES.md", "docs/REVIEW.md"]
        .into_iter()
        .filter(|file| !also_written.contains(file))
        .fold(AGENTS_MD.to_string(), |text, file| {
            text.replace(&format!("]({file})"), &format!("]({})", kit_url(file)))
        })
}

/// A skill file as it is written: `docs/REVIEW.md` links the kit's protocol,
/// which no adopter has beside it.
pub(crate) fn pinned_protocol_links(text: &str) -> String {
    text.replace(
        "](../PROTOCOL.md)",
        &format!("]({})", kit_url("PROTOCOL.md")),
    )
}

/// The adoption record template (PROTOCOL.md §14.4), with `{{mark}}`s.
pub(crate) const RUST_TOPS_MD: &str = include_str!("../templates/drop-in/RUST-TOPS.md");

/// Each `{{mark}}` in [`RUST_TOPS_MD`], the instance key that fills it, and
/// the text for an instance that has no such key.
const RECORD_MARKS: [(&str, &str, &str); 10] = [
    ("{{protocol}}", "/protocol/version", "not set"),
    ("{{crate}}", "/crate/name", "not set"),
    ("{{class}}", "/crate/class", "not set"),
    ("{{line}}", "/gates/coverage/line_min_pct", "per package"),
    (
        "{{region}}",
        "/gates/coverage/region_min_pct",
        "per package",
    ),
    (
        "{{per_file}}",
        "/gates/coverage/per_file_line_min_pct",
        "per package",
    ),
    ("{{agent}}", "/gates/crap/threshold_agent", "per package"),
    ("{{human}}", "/gates/crap/threshold_human", "per package"),
    (
        "{{baseline}}",
        "/gates/crap/baseline",
        "`crap-baseline.json` in the Cargo target directory (the default; not tracked)",
    ),
    ("{{cargo_tops}}", "", env!("CARGO_PKG_VERSION")),
];

/// `RUST-TOPS.md` for the instance `yaml`: [`RUST_TOPS_MD`] with every mark
/// filled from that instance and this cargo-tops version.
pub(crate) fn adoption_record(yaml: &str) -> String {
    let doc = crate::facts::parse_yaml(yaml).unwrap_or_default();
    let baseline = doc
        .pointer("/baseline")
        .and_then(serde_json::Value::as_str)
        .map(|s| format!("`{s}`"))
        .or_else(|| {
            doc.pointer("/enforce")
                .map(|_| "`rust-tops-baseline.json`".to_string())
        });
    RECORD_MARKS
        .iter()
        .fold(RUST_TOPS_MD.to_string(), |text, (mark, pointer, absent)| {
            if *mark == "{{baseline}}" {
                if let Some(val) = &baseline {
                    return text.replace(mark, val);
                }
            }
            let value = doc.pointer(pointer).filter(|_| !pointer.is_empty());
            text.replace(mark, &record_value(value, absent))
        })
}

fn record_value(value: Option<&serde_json::Value>, absent: &str) -> String {
    match value {
        Some(serde_json::Value::String(text)) => format!("`{text}`"),
        Some(serde_json::Value::Number(number)) => number.to_string(),
        _ => absent.to_string(),
    }
}
pub(crate) const WORKFLOW_YML: &str = include_str!("../templates/drop-in/rust-tops.yml");
const JOB_FUZZ: &str = include_str!("../templates/drop-in/jobs/fuzz.yml");
const JOB_MIRI: &str = include_str!("../templates/drop-in/jobs/miri.yml");
const JOB_KANI: &str = include_str!("../templates/drop-in/jobs/kani.yml");
const JOB_CALLGRIND: &str = include_str!("../templates/drop-in/jobs/callgrind.yml");
/// Byte copy of `conformance/laws.json`, which `spec/Gen.lean` writes: the
/// verdict table the `laws` layer judges against.
pub(crate) const LAWS_JSON: &str = include_str!("../templates/laws.json");
/// The SHA-256 of [`LAWS_JSON`], in hex, as `scripts/lean-spec-check.sh`
/// writes it: `cases.json` names the table it was judged against.
pub(crate) const LAWS_SHA256: &str = include_str!("../templates/laws.json.sha256");
/// `rust-tops.lock`, the tool pins `init` writes at the crate root.
pub(crate) const LOCK_TEMPLATE: &str = include_str!("../templates/rust-tops.lock.example");

/// Byte copy of `schema/rust-tops.schema.json`; `cargo tops check` validates
/// against it (`cargo package` ships `templates/`, not the workspace `schema/`).
pub(crate) const SCHEMA_JSON: &str = include_str!("../templates/rust-tops.schema.json");

/// Class jobs `init` appends to the drop-in floor, keyed by the job keyword
/// `facts::class_keywords` asks the workflow to show.
const CLASS_JOBS: [(&str, &str); 4] = [
    ("fuzz", JOB_FUZZ),
    ("miri", JOB_MIRI),
    ("kani", JOB_KANI),
    ("callgrind", JOB_CALLGRIND),
];

/// The drop-in workflow plus one job per keyword this class requires (§4).
pub(crate) fn workflow_yml(class: &str) -> String {
    workflow_for(&[class])
}

/// The one workflow of a repo with members of `classes`: the floor, and each
/// job any of them requires.
pub(crate) fn workflow_for(classes: &[&str]) -> String {
    let mut yaml = WORKFLOW_YML.to_string();
    append_class_jobs(&mut yaml, classes);
    yaml
}

/// The workflow for a workspace with `members` (paths from the root) and
/// `classes`: `msrv`, a `tops-gate-member` matrix job over every member, the
/// lightweight `tops-gate` fan-in aggregator that keeps that check name, and
/// each class overlay any member requires.
pub(crate) fn workflow_for_members(classes: &[&str], members: &[&str]) -> String {
    let mut yaml = multi_member_floor(members);
    append_class_jobs(&mut yaml, classes);
    yaml
}

fn append_class_jobs(yaml: &mut String, classes: &[&str]) {
    let keywords: Vec<&str> = classes
        .iter()
        .flat_map(|class| crate::facts::class_keywords(class).unwrap_or(&[]))
        .copied()
        .collect();
    for (keyword, job) in CLASS_JOBS {
        if keywords.contains(&keyword) {
            yaml.push_str(job);
        }
    }
}

/// The 2-job drop-in floor rewritten for a multi-member workspace: the
/// `tops-gate` job becomes the `tops-gate-member` matrix and a small
/// `tops-gate` fan-in job takes its place as the required check.
fn multi_member_floor(members: &[&str]) -> String {
    let Some((head, tail)) = WORKFLOW_YML.split_once("\n  tops-gate:\n") else {
        return WORKFLOW_YML.to_string();
    };
    let mut sorted: Vec<&str> = members.to_vec();
    sorted.sort_unstable();
    let list = serde_json::to_string(&sorted).unwrap_or_default();
    let strategy = format!(
        "    runs-on: ubuntu-latest\n    strategy:\n      fail-fast: false\n      matrix:\n        member: {list}\n"
    );
    let body = tail
        .replacen("    runs-on: ubuntu-latest\n", &strategy, 1)
        .replacen(
            "- run: cargo tops lock --verify --max-tier 1\n",
            "- run: cargo tops lock --verify --max-tier 1 --path \"${{ matrix.member }}\"\n",
            1,
        )
        .replacen(
            "- run: cargo tops gate --max-tier 1 --base \"origin/${{ github.base_ref || github.event.repository.default_branch }}\"\n",
            "- run: cargo tops gate --max-tier 1 --path \"${{ matrix.member }}\" --base \"origin/${{ github.base_ref || github.event.repository.default_branch }}\"\n",
            1,
        )
        .replacen(
            "- run: cargo tops baseline --check --base \"origin/${{ github.base_ref || github.event.repository.default_branch }}\"\n",
            "- run: cargo tops baseline --check --path \"${{ matrix.member }}\" --base \"origin/${{ github.base_ref || github.event.repository.default_branch }}\"\n",
            1,
        );
    format!(
        "{head}\n  tops-gate-member:\n{body}\n  tops-gate:\n    needs: [tops-gate-member]\n    if: always()\n    runs-on: ubuntu-latest\n    steps:\n      - env:\n          MEMBER_RESULT: ${{{{ needs.tops-gate-member.result }}}}\n        run: |\n          if [ \"${{MEMBER_RESULT}}\" != \"success\" ]; then\n            echo \"tops-gate-member result: ${{MEMBER_RESULT}}\" >&2\n            exit 1\n          fi\n"
    )
}

/// `yaml` with every layer of tier 0 and 1 enabled.
pub(crate) fn with_every_tier_0_and_1_on(yaml: &str) -> String {
    crate::tiers::TIERS
        .iter()
        .filter(|(_, tier)| *tier <= 1)
        .fold(yaml.to_string(), |text, (id, _)| {
            text.replace(
                &format!("enabled: false\n    id: \"{id}\""),
                &format!("enabled: true\n    id: \"{id}\""),
            )
        })
}

/// The instance cell of the record's one row.
const OWN_CELL: &str = "| `rust-tops.yaml` |";

/// The one record at a workspace root, from `(name, instance path, instance,
/// reason)` of each member: [`adoption_record`] with a row for each, and why
/// each has its class.
pub(crate) fn adoption_record_for(members: &[(String, String, String, String)]) -> String {
    let row = |record: &str| {
        record
            .lines()
            .find(|line| line.contains(OWN_CELL))
            .unwrap_or_default()
            .to_string()
    };
    let first = members.first().map_or("", |(_, _, yaml, _)| yaml);
    let record = adoption_record(first);
    let rows: Vec<String> = members
        .iter()
        .map(|(_, at, yaml, _)| {
            row(&adoption_record(yaml)).replace(OWN_CELL, &format!("| `{at}` |"))
        })
        .collect();
    let why: String = members
        .iter()
        .map(|(name, _, _, reason)| format!("- `{name}`: {reason}.\n"))
        .collect();
    let table = record.replace(&row(&record), &rows.join("\n"));
    format!("{table}\n## Why each class\n\n{why}")
}

/// `rust-toolchain.toml` pinned to the instance's `crate.msrv`.
/// The toolchain file `adopt` writes: the exact toolchain its lock pins, and the
/// components the enabled layers run.
pub(crate) fn adopted_toolchain_toml(toolchain: &str) -> String {
    format!(
        "# Written by `cargo tops adopt`: the toolchain rust-tops.lock pins, and the\n\
         # components the enabled layers run (law clippy_toolchain_pinned).\n\
         [toolchain]\n\
         channel = \"{toolchain}\"\n\
         components = [\"clippy\", \"rustfmt\", \"llvm-tools-preview\"]\n"
    )
}

pub(crate) fn rust_toolchain_toml(msrv: &str) -> String {
    format!(
        "# Written by `cargo tops init` from rust-tops.yaml crate.msrv. Local builds\n\
         # and every CI job that is not nightly-only use this channel\n\
         # (law clippy_toolchain_pinned).\n\
         [toolchain]\n\
         channel = \"{msrv}\"\n\
         components = [\"clippy\", \"rustfmt\"]\n"
    )
}

/// `rust-tops.yaml` for `class`: the class profile merged onto the template
/// as data. A class with no profile is an error, never library-core.
pub(crate) fn profile_yaml_with(
    class: &str,
    crate_name: &str,
    settings: &crate::init_meta::Settings,
) -> Result<String, crate::profile_data::ProfileError> {
    crate::profile_data::merge_profile_with(class, crate_name, settings)
}

/// [`profile_yaml_with`] with no crate facts: what `check` merges to learn
/// whether a class has a profile.
pub(crate) fn profile_yaml(
    class: &str,
    crate_name: &str,
) -> Result<String, crate::profile_data::ProfileError> {
    crate::profile_data::merge_profile(class, crate_name)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{LAWS_JSON, LAWS_SHA256, SCHEMA_JSON};

    #[test]
    fn library_only_follows_class_templates() {
        assert!(super::library_only("library-core"));
        assert!(super::library_only("ffi-bridge"));
        assert!(!super::library_only("binary-cli"));
        assert!(!super::library_only("binary-service"));
        assert!(!super::library_only("workspace-root"));
    }

    #[test]
    fn binary_clippy_toml_sets_avoid_breaking_exported_api_false() {
        let bin = super::clippy_toml("binary-cli").unwrap();
        assert!(
            bin.lines()
                .any(|line| line == "avoid-breaking-exported-api = false"),
            "{bin}"
        );
        let lib = super::clippy_toml("library-core").unwrap();
        assert!(
            lib.lines()
                .all(|line| !line.starts_with("avoid-breaking-exported-api")),
            "{lib}"
        );
        assert_eq!(lib, super::CLIPPY_TOML);
    }

    /// The template must be a byte copy of the workspace file it vendors.
    fn expect_vendored(template: &str, workspace_rel: &str, template_name: &str) {
        // `cargo package` does not ship the workspace tree. Skip there; the
        // workspace checkout still compares the template to its source.
        let source = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(workspace_rel);
        if !source.is_file() {
            eprintln!(
                "template drift check: skipped, {workspace_rel} is outside the packaged crate ({})",
                source.display()
            );
            return;
        }
        let body = std::fs::read_to_string(&source).expect("read template file");
        assert_eq!(
            template, body,
            "template drift ({workspace_rel} != crates/cargo-tops/templates/{template_name})"
        );
    }

    const INIT_CLASSES: [&str; 8] = [
        "library-core",
        "parser-codec",
        "no-std-embedded",
        "unsafe-kernel",
        "binary-cli",
        "library-util",
        "ffi-bridge",
        "workspace-root",
    ];

    #[test]
    fn every_init_class_workflow_has_a_job_per_required_keyword() {
        for class in INIT_CLASSES {
            let doc = crate::facts::parse_yaml(&super::workflow_yml(class))
                .expect("parse class workflow");
            let jobs = doc
                .get("jobs")
                .and_then(serde_json::Value::as_object)
                .expect("jobs");
            let keywords = crate::facts::class_keywords(class).expect("init class has a §4 row");
            assert!(jobs.contains_key("msrv"), "{class}");
            let gate = jobs
                .get("tops-gate")
                .expect("tops-gate job")
                .get("steps")
                .and_then(serde_json::Value::as_array)
                .expect("steps")
                .iter()
                .filter_map(|step| step.get("run").and_then(serde_json::Value::as_str))
                .any(|run| run.contains("cargo tops gate"));
            assert!(gate, "{class}: tops-gate does not run cargo tops gate");
            for keyword in keywords {
                let gate_covers = gate && ["clippy", "nextest", "coverage"].contains(keyword);
                assert!(
                    gate_covers || jobs.keys().any(|id| id.contains(keyword)),
                    "{class} workflow lacks a {keyword} job: {:?}",
                    jobs.keys().collect::<Vec<_>>()
                );
            }
            for (keyword, _) in super::CLASS_JOBS {
                let has_job = jobs.keys().any(|id| id.contains(keyword));
                assert_eq!(
                    has_job,
                    keywords.contains(&keyword),
                    "{class}: {keyword} job"
                );
            }
        }
    }

    #[test]
    fn the_drop_in_floor_is_two_jobs() {
        let doc = crate::facts::parse_yaml(super::WORKFLOW_YML).expect("parse");
        let jobs = doc
            .get("jobs")
            .and_then(serde_json::Value::as_object)
            .expect("jobs");
        let mut ids: Vec<&str> = jobs.keys().map(String::as_str).collect();
        ids.sort_unstable();
        assert_eq!(ids, ["msrv", "tops-gate"]);
    }

    #[test]
    #[expect(
        clippy::too_many_lines,
        reason = "one test asserts the matrix, fan-in, and deduplicated overlays of the multi-member workflow"
    )]
    fn a_multi_member_workflow_has_a_matrix_fan_in_and_deduped_overlays() {
        let yaml = super::workflow_for_members(
            &["unsafe-kernel", "unsafe-kernel", "parser-codec"],
            &["crates/z", "crates/a"],
        );
        let doc = crate::facts::parse_yaml(&yaml).expect("parse multi-member workflow");
        let jobs = doc
            .get("jobs")
            .and_then(serde_json::Value::as_object)
            .expect("jobs");
        assert_eq!(
            jobs.get("tops-gate-member")
                .and_then(|job| job.pointer("/strategy/fail-fast")),
            Some(&serde_json::Value::from(false))
        );
        assert_eq!(
            jobs.get("tops-gate-member")
                .and_then(|job| job.pointer("/strategy/matrix/member")),
            Some(&serde_json::json!(["crates/a", "crates/z"]))
        );
        let steps = |id: &str| {
            jobs.get(id)
                .and_then(|job| job.get("steps"))
                .and_then(serde_json::Value::as_array)
                .expect("steps")
                .iter()
                .filter_map(|step| step.get("run").and_then(serde_json::Value::as_str))
                .collect::<Vec<_>>()
        };
        let member_runs = steps("tops-gate-member");
        assert!(member_runs.iter().any(|run| {
            run.contains("cargo tops lock --verify --max-tier 1 --path \"${{ matrix.member }}\"")
        }));
        assert!(member_runs.iter().any(|run| run.contains(
            "cargo tops gate --max-tier 1 --path \"${{ matrix.member }}\" --base \"origin/${{ github.base_ref || github.event.repository.default_branch }}\""
        )));
        assert!(member_runs.iter().any(|run| run.contains(
            "cargo tops baseline --check --path \"${{ matrix.member }}\" --base \"origin/${{ github.base_ref || github.event.repository.default_branch }}\""
        )));
        assert_eq!(
            jobs.get("tops-gate").and_then(|job| job.get("needs")),
            Some(&serde_json::json!(["tops-gate-member"]))
        );
        assert_eq!(
            jobs.get("tops-gate").and_then(|job| job.get("if")),
            Some(&serde_json::Value::from("always()"))
        );
        let fan_in = steps("tops-gate").join("\n");
        assert!(fan_in.contains("MEMBER_RESULT"), "{fan_in}");
        assert!(fan_in.contains("exit 1"), "{fan_in}");
        assert!(jobs.contains_key("msrv"), "{yaml}");
        for overlay in ["fuzz-smoke", "miri", "kani", "callgrind-hot"] {
            assert_eq!(
                yaml.matches(&format!("  {overlay}:")).count(),
                1,
                "{overlay} is not deduplicated"
            );
        }
        assert_eq!(jobs.len(), 7, "{yaml}");
    }

    #[test]
    fn no_workflow_job_installs_stable() {
        for class in INIT_CLASSES {
            let yaml = super::workflow_yml(class);
            assert!(!yaml.contains("rust-toolchain@stable"), "{class}");
            assert!(!yaml.contains("toolchain: stable"), "{class}");
            assert!(!yaml.contains("{MSRV}"), "{class}");
        }
    }

    /// Every job that installs the channel from `rust-toolchain.toml` reads
    /// it in the step just before, with this exact shell line.
    #[test]
    fn toolchain_steps_read_rust_toolchain_toml() {
        let read = r#"echo "channel=$(sed -n 's/^channel *= *"\([^"]*\)".*/\1/p' rust-toolchain.toml)" >> "$GITHUB_OUTPUT""#;
        let doc = crate::facts::parse_yaml(&super::workflow_yml("unsafe-kernel")).expect("yaml");
        let mut pinned_jobs = 0;

        let jobs = doc
            .get("jobs")
            .and_then(serde_json::Value::as_object)
            .expect("jobs")
            .clone();
        for (id, job) in jobs {
            let steps = job
                .get("steps")
                .and_then(serde_json::Value::as_array)
                .expect("steps");
            for (i, step) in steps.iter().enumerate() {
                let toolchain = step
                    .pointer("/with/toolchain")
                    .and_then(serde_json::Value::as_str);
                if toolchain == Some("${{ steps.toolchain.outputs.channel }}") {
                    let prev = steps
                        .get(i.checked_sub(1).expect("toolchain step has a predecessor"))
                        .expect("predecessor step");
                    assert_eq!(
                        prev.get("id"),
                        Some(&serde_json::Value::from("toolchain")),
                        "{id}"
                    );
                    assert_eq!(
                        prev.get("run"),
                        Some(&serde_json::Value::from(read)),
                        "{id}"
                    );
                    pinned_jobs += 1;
                }
            }
        }
        // msrv, tops-gate, kani, callgrind-hot
        assert_eq!(pinned_jobs, 4);
    }

    #[test]
    fn the_adopted_toolchain_file_is_exact_and_lists_what_the_layers_run() {
        let table: toml::Table = super::adopted_toolchain_toml("1.89.0")
            .parse()
            .expect("toml");
        let toolchain = table.get("toolchain").and_then(toml::Value::as_table);
        let channel = toolchain.and_then(|t| t.get("channel")?.as_str());
        assert_eq!(channel, Some("1.89.0"));
        let components: Vec<&str> = toolchain
            .and_then(|t| t.get("components")?.as_array())
            .map(|list| list.iter().filter_map(toml::Value::as_str).collect())
            .unwrap_or_default();
        assert_eq!(components, ["clippy", "rustfmt", "llvm-tools-preview"]);
    }

    #[test]
    fn rust_toolchain_toml_pins_the_msrv() {
        let text = super::rust_toolchain_toml("1.88");
        let table: toml::Table = text.parse().expect("toml");

        let channel = table
            .get("toolchain")
            .and_then(toml::Value::as_table)
            .and_then(|toolchain| toolchain.get("channel"))
            .and_then(toml::Value::as_str);
        assert_eq!(channel, Some("1.88"));
    }

    #[test]
    fn agents_md_matches_the_workspace_and_the_golden() {
        expect_vendored(super::AGENTS_MD, "AGENTS.md", "AGENTS.md");
        let golden =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/init/shared/AGENTS.md");
        let body = std::fs::read_to_string(&golden).expect("golden AGENTS.md");
        assert_eq!(super::agents_md(&[]), body);
    }

    #[test]
    fn the_adoption_record_is_filled_from_the_instance() {
        let core = super::adoption_record(&super::profile_yaml("library-core", "demo").unwrap());
        assert!(!core.contains("{{"), "{core}");
        for want in [
            "| Protocol version | `1.7.0` |",
            "| `demo` | `library-core` | `rust-tops.yaml` | 95 | 90 | 90 | 6 | 4 |",
            concat!(
                "cargo install cargo-tops --version ",
                env!("CARGO_PKG_VERSION")
            ),
            "Baseline: `rust-tops-baseline.json`",
        ] {
            assert!(core.contains(want), "{want}\n{core}");
        }
        let root = super::adoption_record(&super::profile_yaml("workspace-root", "ws").unwrap());
        assert!(
            root.contains(
                "| per package | per package | per package | per package | per package |"
            ),
            "{root}"
        );
        let tracked = "gates:\n  crap:\n    baseline: ci/crap.json\n";
        assert!(super::adoption_record(tracked).contains("Baseline: `ci/crap.json`"));
        assert!(super::adoption_record("[not yaml").contains("| Protocol version | not set |"));
    }

    #[test]
    fn laws_table_matches_the_corpus() {
        expect_vendored(LAWS_JSON, "conformance/laws.json", "laws.json");
        expect_vendored(
            LAWS_SHA256,
            "conformance/laws.json.sha256",
            "laws.json.sha256",
        );
    }

    #[test]
    fn schema_matches_the_workspace_schema() {
        expect_vendored(
            SCHEMA_JSON,
            "schema/rust-tops.schema.json",
            "rust-tops.schema.json",
        );
    }
}
