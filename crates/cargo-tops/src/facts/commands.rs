//! Command, workflow and CI-system matching for the `laws` fact readers.
//!
//! Every helper reads parsed shell segments from the #98 tokenizer rather than
//! job ids, names or raw strings. A command that only echoes another command is
//! never a cargo command, and job labels never satisfy a reader.

use std::fs;
use std::path::Path;

use serde_json::Value;

use super::{jobs, steps, yaml_at, ShellOp, ShellSegment, Workflow};

/// Which CI system the directory uses. Only GitHub Actions workflows are read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum CiSystem {
    GitHubActions,
    Other,
    None,
}

const OTHER_CI_MARKERS: [&str; 11] = [
    ".gitlab-ci.yml",
    "azure-pipelines.yml",
    "Jenkinsfile",
    ".circleci/config.yml",
    "bitbucket-pipelines.yml",
    ".buildkite/pipeline.yml",
    ".drone.yml",
    ".woodpecker.yml",
    "appveyor.yml",
    ".travis.yml",
    "cirrus.yml",
];

pub(super) fn ci_system(dir: &Path) -> CiSystem {
    if has_github_workflows(dir) {
        return CiSystem::GitHubActions;
    }
    if OTHER_CI_MARKERS.iter().any(|rel| dir.join(rel).exists()) {
        CiSystem::Other
    } else {
        CiSystem::None
    }
}

fn has_github_workflows(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir.join(".github/workflows")) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let path = entry.path();
        path.is_file()
            && matches!(
                path.extension().and_then(|ext| ext.to_str()),
                Some("yml" | "yaml")
            )
            && fs::read_to_string(&path)
                .ok()
                .and_then(|raw| super::parse_yaml(&raw).ok())
                .is_some()
    })
}

/// What one parsed cargo command names.
struct Call<'a> {
    toolchain: Option<&'a str>,
    sub: &'a str,
    args: &'a [String],
}

fn cargo_call(words: &[String]) -> Option<Call<'_>> {
    let (first, tail) = words.split_first()?;
    if first.contains('=') {
        return cargo_call(tail);
    }
    if first != "cargo" {
        return None;
    }
    cargo_options(tail)
}

fn cargo_options(rest: &[String]) -> Option<Call<'_>> {
    let mut toolchain = None;
    let mut rest = rest;
    while let Some((token, tail)) = rest.split_first() {
        if let Some(value) = token.strip_prefix('+') {
            toolchain = Some(value);
            rest = tail;
            continue;
        }
        if !token.starts_with('-') {
            return Some(Call {
                toolchain,
                sub: token.as_str(),
                args: tail,
            });
        }
        rest = tail;
    }
    None
}

fn first_arg<'a>(call: &Call<'a>) -> Option<&'a str> {
    call.args
        .iter()
        .find(|word| !word.starts_with('-'))
        .map(String::as_str)
}

fn is_real_cargo(call: &Call<'_>) -> bool {
    let sub = matches!(call.sub, "check" | "build" | "test" | "nextest" | "clippy");
    sub && !call
        .args
        .iter()
        .any(|arg| arg == "--version" || arg == "-V")
}

fn all_runs(wfs: &[Workflow]) -> Vec<&str> {
    wfs.iter()
        .flat_map(jobs)
        .flat_map(|(_, job)| steps(job))
        .filter_map(|step| step.get("run").and_then(Value::as_str))
        .collect()
}

fn all_segments(wfs: &[Workflow]) -> Vec<ShellSegment> {
    all_runs(wfs)
        .into_iter()
        .flat_map(super::shell_segments)
        .collect()
}

/// Segments that can decide a shell exit: a command followed by `||`, `;` or
/// `|` on the same logical line is neutralized, not a gate.
fn live_in(segments: &[ShellSegment]) -> Vec<ShellSegment> {
    segments
        .iter()
        .enumerate()
        .filter(|(index, _)| !neutralized(segments, *index))
        .map(|(_, segment)| segment.clone())
        .collect()
}

fn live_segments(wfs: &[Workflow]) -> Vec<ShellSegment> {
    all_runs(wfs)
        .into_iter()
        .flat_map(|run| live_in(&super::shell_segments(run)))
        .collect()
}

fn job_live_segments(job: &Value) -> Vec<ShellSegment> {
    steps(job)
        .iter()
        .filter_map(|step| step.get("run").and_then(Value::as_str))
        .flat_map(|run| live_in(&super::shell_segments(run)))
        .collect()
}

fn gate_args(segment: &ShellSegment) -> Option<&[String]> {
    let call = cargo_call(&segment.words)?;
    if call.sub != "tops" {
        return None;
    }
    let (gate, rest) = call.args.split_first()?;
    (gate == "gate").then_some(rest)
}

fn gate_live(args: &[String]) -> bool {
    !args.iter().any(|arg| arg == "--dry-run")
}

fn extend_only(selected: &mut Option<Vec<String>>, value: &str) {
    let list = selected.get_or_insert_with(Vec::new);
    for part in value.split(',') {
        let layer = part.trim();
        if !layer.is_empty() {
            list.push(layer.to_string());
        }
    }
}

fn gate_only(args: &[String]) -> Option<Vec<String>> {
    let mut selected = None;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "--only" {
            if let Some(value) = iter.next() {
                extend_only(&mut selected, value);
            }
            continue;
        }
        if let Some(value) = arg.strip_prefix("--only=") {
            extend_only(&mut selected, value);
        }
    }
    selected
}

fn gate_max_tier(args: &[String]) -> u8 {
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        if arg == "--max-tier" {
            return iter
                .next()
                .and_then(|value| value.parse().ok())
                .unwrap_or(0);
        }
        if let Some(value) = arg.strip_prefix("--max-tier=") {
            return value.parse().unwrap_or(0);
        }
    }
    1
}

fn gate_covers(segment: &ShellSegment, layer: &str) -> bool {
    let Some(args) = gate_args(segment) else {
        return false;
    };
    if !gate_live(args) {
        return false;
    }
    let tier = crate::tiers::tier_of(layer).unwrap_or(0);
    if tier > gate_max_tier(args) {
        return false;
    }
    gate_only(args).is_none_or(|selected| selected.iter().any(|id| id == layer))
}

fn is_full_live_gate(segment: &ShellSegment) -> bool {
    let Some(args) = gate_args(segment) else {
        return false;
    };
    gate_live(args) && gate_only(args).is_none() && gate_max_tier(args) >= 1
}

fn neutralized(segments: &[ShellSegment], index: usize) -> bool {
    let Some(current) = segments.get(index) else {
        return false;
    };
    let Some(next) = segments.get(index + 1) else {
        return false;
    };
    next.line == current.line && matches!(next.op, ShellOp::Or | ShellOp::Semi | ShellOp::Pipe)
}

fn is_fmt_check(segment: &ShellSegment) -> bool {
    cargo_call(&segment.words)
        .is_some_and(|call| call.sub == "fmt" && call.args.iter().any(|arg| arg == "--check"))
}

pub(super) fn workflow_gates_live_layer(wfs: &[Workflow], layer: &str) -> bool {
    live_segments(wfs)
        .iter()
        .any(|segment| gate_covers(segment, layer))
}

pub(super) fn fmt_workflow_gated(wfs: &[Workflow]) -> bool {
    live_segments(wfs)
        .iter()
        .any(|segment| is_fmt_check(segment) || gate_covers(segment, "static-lint"))
}

const KEYWORD_LAYERS: [(&str, &[&str]); 8] = [
    ("clippy", &["static-lint"]),
    ("nextest", &["unit", "integration"]),
    ("coverage", &["coverage"]),
    ("fuzz", &["fuzz"]),
    ("miri", &["miri"]),
    ("kani", &["formal-kani"]),
    ("callgrind", &["bench-callgrind"]),
    ("loom", &["concurrency"]),
];

fn keyword_layers(keyword: &str) -> &'static [&'static str] {
    KEYWORD_LAYERS
        .iter()
        .find(|(name, _)| *name == keyword)
        .map_or(&[], |(_, layers)| *layers)
}

const KEYWORD_COMMANDS: [(&str, &str, Option<&str>); 7] = [
    ("clippy", "clippy", None),
    ("nextest", "nextest", Some("run")),
    ("coverage", "llvm-cov", None),
    ("fuzz", "fuzz", Some("run")),
    ("miri", "miri", Some("test")),
    ("kani", "kani", None),
    ("callgrind", "bench", None),
];

fn sub_command_matches(call: &Call<'_>, sub: &str, first: Option<&str>) -> bool {
    call.sub == sub && first.is_none_or(|want| first_arg(call) == Some(want))
}

fn loom_matches(segment: &ShellSegment, call: &Call<'_>) -> bool {
    matches!(call.sub, "test" | "run") && segment.words.iter().any(|word| word.contains("loom"))
}

fn direct_keyword(segment: &ShellSegment, keyword: &str) -> bool {
    let Some(call) = cargo_call(&segment.words) else {
        return false;
    };
    if keyword == "loom" {
        return loom_matches(segment, &call);
    }
    KEYWORD_COMMANDS
        .iter()
        .find(|(name, _, _)| *name == keyword)
        .is_some_and(|(_, sub, first)| sub_command_matches(&call, sub, *first))
}

pub(super) fn class_commands_match(wfs: &[Workflow], keywords: &[&str]) -> bool {
    let segments = live_segments(wfs);
    keywords.iter().all(|keyword| {
        segments
            .iter()
            .any(|segment| direct_keyword(segment, keyword))
            || keyword_layers(keyword)
                .iter()
                .any(|layer| segments.iter().any(|segment| gate_covers(segment, layer)))
    })
}

fn version_triplet(version: &str) -> Option<(u32, u32, u32)> {
    let mut parts = version.trim().split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next().map_or(Some(0), |part| part.parse().ok())?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

fn versions_match(left: &str, right: &str) -> bool {
    let (left, right) = (left.trim(), right.trim());
    left == right
        || matches!(
            (version_triplet(left), version_triplet(right)),
            (Some(a), Some(b)) if a == b
        )
}

pub(super) fn file_channel(dir: &Path) -> Option<String> {
    let (_, raw) = super::toolchain_text(dir)?;
    let channel = super::toolchain_channel(&raw)?;
    super::versioned(&channel).then_some(channel)
}

pub(super) fn is_msrv_target(ctx: &super::Ctx<'_>) -> Option<String> {
    file_channel(ctx.dir).or_else(|| {
        yaml_at(&ctx.yaml, &["crate", "msrv"])
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    })
}

fn dynamic_steps_id(value: &str) -> Option<&str> {
    let inner = value.trim().strip_prefix("${{")?.strip_suffix("}}")?.trim();
    let rest = inner.strip_prefix("steps.")?;
    rest.strip_suffix(".outputs.channel").map(str::trim)
}

fn reads_toolchain_file(run: &str) -> bool {
    let reader = |word: &str| {
        word.split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
            .any(|token| matches!(token, "sed" | "cat" | "grep" | "awk" | "head" | "tail"))
    };
    super::shell_segments(run).iter().any(|segment| {
        let mut saw_reader = false;
        segment.words.iter().any(|word| {
            saw_reader |= reader(word);
            saw_reader && word.contains("rust-toolchain.toml")
        })
    })
}

fn step_id_reads_toolchain(job: &Value, id: &str) -> bool {
    steps(job).iter().any(|step| {
        step.get("id").and_then(Value::as_str) == Some(id)
            && step
                .get("run")
                .and_then(Value::as_str)
                .is_some_and(reads_toolchain_file)
    })
}

fn step_toolchain(step: &Value, job: &Value, channel: Option<&str>) -> Option<String> {
    let uses = step.get("uses").and_then(Value::as_str)?;
    let reference = uses.strip_prefix("dtolnay/rust-toolchain@")?;
    if let Some(input) = yaml_at(step, &["with", "toolchain"]).and_then(Value::as_str) {
        let input = input.trim();
        if super::versioned(input) {
            return Some(input.to_string());
        }
        let id = dynamic_steps_id(input)?;
        return step_id_reads_toolchain(job, id)
            .then(|| {
                channel
                    .filter(|value| super::versioned(value))
                    .map(str::to_string)
            })
            .flatten();
    }
    super::versioned(reference).then(|| reference.to_string())
}

fn job_pins_toolchain(job: &Value, channel: Option<&str>) -> bool {
    steps(job)
        .iter()
        .any(|step| step_toolchain(step, job, channel).is_some())
}

fn job_pins_expected(job: &Value, expected: &str, channel: Option<&str>) -> bool {
    steps(job).iter().any(|step| {
        step_toolchain(step, job, channel).is_some_and(|found| versions_match(&found, expected))
    })
}

fn job_uses_cargo_toolchain(job: &Value, expected: &str) -> bool {
    job_live_segments(job).iter().any(|segment| {
        cargo_call(&segment.words).is_some_and(|call| {
            is_real_cargo(&call)
                && call
                    .toolchain
                    .is_some_and(|found| versions_match(found, expected))
        })
    })
}

fn job_runs_real_cargo(job: &Value) -> bool {
    job_live_segments(job)
        .iter()
        .any(|segment| cargo_call(&segment.words).is_some_and(|call| is_real_cargo(&call)))
}

fn job_msrv_ok(job: &Value, expected: &str, channel: Option<&str>) -> bool {
    (job_pins_expected(job, expected, channel) || job_uses_cargo_toolchain(job, expected))
        && job_runs_real_cargo(job)
}

pub(super) fn msrv_jobs_match(wfs: &[Workflow], expected: &str, channel: Option<&str>) -> bool {
    wfs.iter()
        .flat_map(jobs)
        .map(|(_, job)| job)
        .any(|job| job_msrv_ok(job, expected, channel))
}

fn job_runs_clippy_or_gate(job: &Value) -> bool {
    job_live_segments(job).iter().any(|segment| {
        cargo_call(&segment.words).is_some_and(|call| call.sub == "clippy")
            || gate_args(segment).is_some()
    })
}

pub(super) fn clippy_jobs_pinned(wfs: &[Workflow], channel: Option<&str>) -> bool {
    let clippy: Vec<&Value> = wfs
        .iter()
        .flat_map(jobs)
        .map(|(_, job)| job)
        .filter(|job| job_runs_clippy_or_gate(job))
        .collect();
    !clippy.is_empty() && clippy.iter().all(|job| job_pins_toolchain(job, channel))
}

fn find_job<'a>(wfs: &'a [Workflow], id: &str) -> Option<&'a Value> {
    wfs.iter()
        .flat_map(jobs)
        .find(|(job_id, _)| *job_id == id)
        .map(|(_, job)| job)
}

fn job_runs_full_gate(job: &Value) -> bool {
    job_live_segments(job).iter().any(is_full_live_gate)
}

fn job_needs(job: &Value, id: &str) -> bool {
    match job.get("needs") {
        Some(Value::String(value)) => value == id,
        Some(Value::Array(values)) => values.iter().any(|value| value.as_str() == Some(id)),
        _ => false,
    }
}

fn floor_msrv_ok(msrv: &Value, expected: Option<&str>, channel: Option<&str>) -> bool {
    match expected {
        Some(expected) => job_msrv_ok(msrv, expected, channel),
        None => job_runs_real_cargo(msrv),
    }
}

fn floor_gate_ok(wfs: &[Workflow], gate: &Value) -> bool {
    match find_job(wfs, "tops-gate-member") {
        Some(member) => job_runs_full_gate(member) && job_needs(gate, "tops-gate-member"),
        None => job_runs_full_gate(gate),
    }
}

pub(super) fn drop_in_floor_ok(
    wfs: &[Workflow],
    expected: Option<&str>,
    channel: Option<&str>,
) -> bool {
    let Some(msrv) = find_job(wfs, "msrv") else {
        return false;
    };
    if !floor_msrv_ok(msrv, expected, channel) {
        return false;
    }
    let Some(gate) = find_job(wfs, "tops-gate") else {
        return false;
    };
    floor_gate_ok(wfs, gate)
}

fn is_coverage_command(segment: &ShellSegment) -> bool {
    cargo_call(&segment.words).is_some_and(|call| call.sub == "llvm-cov")
}

fn is_test_command(segment: &ShellSegment) -> bool {
    cargo_call(&segment.words).is_some_and(|call| match call.sub {
        "nextest" => first_arg(&call) == Some("run"),
        "test" => !call.args.iter().any(|arg| arg == "--doc"),
        _ => false,
    })
}

pub(super) fn coverage_features(wfs: &[Workflow]) -> Option<bool> {
    let segments = live_segments(wfs);
    let coverage: Vec<&ShellSegment> = segments
        .iter()
        .filter(|segment| is_coverage_command(segment))
        .collect();
    let tests: Vec<&ShellSegment> = segments
        .iter()
        .filter(|segment| is_test_command(segment))
        .collect();
    if coverage.is_empty() || tests.is_empty() {
        return workflow_gates_live_layer(wfs, "coverage").then_some(true);
    }
    let narrow = ["--all-features", "--workspace"].iter().any(|flag| {
        tests.iter().any(|segment| super::has(&segment.words, flag))
            && coverage
                .iter()
                .any(|segment| !super::has(&segment.words, flag))
    });
    Some(!narrow)
}

/// What the workflow's artifact `test -s` checks came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ArtifactCheck {
    Folded,
    Covered,
    Missing,
}

fn is_test_s(segment: &ShellSegment) -> bool {
    segment.words.first().map(String::as_str) == Some("test")
        && segment.words.get(1).map(String::as_str) == Some("-s")
        && segment.words.get(2).is_some_and(|path| !path.is_empty())
}

fn has_test_s_args(words: &[String]) -> bool {
    words.windows(2).any(|pair| {
        pair.first().map(String::as_str) == Some("test")
            && pair.get(1).map(String::as_str) == Some("-s")
    })
}

fn record_test_s(
    segments: &[ShellSegment],
    index: usize,
    segment: &ShellSegment,
    own: &mut bool,
    folded: &mut bool,
) {
    if neutralized(segments, index) {
        *folded = true;
        return;
    }
    if segment.op == ShellOp::Start {
        *own = true;
    }
    let with_cargo = segments
        .iter()
        .any(|other| other.line == segment.line && cargo_call(&other.words).is_some());
    if with_cargo {
        *folded = true;
    }
}

fn run_artifact(run: &str, own: &mut bool, folded: &mut bool) {
    let segments = super::shell_segments(run);
    for (index, segment) in segments.iter().enumerate() {
        if is_test_s(segment) {
            record_test_s(&segments, index, segment, own, folded);
        }
        if cargo_call(&segment.words).is_some() && has_test_s_args(&segment.words) {
            *folded = true;
        }
    }
}

pub(super) fn artifact_check(wfs: &[Workflow]) -> ArtifactCheck {
    let mut own = false;
    let mut folded = false;
    for run in all_runs(wfs) {
        run_artifact(run, &mut own, &mut folded);
    }
    if folded {
        return ArtifactCheck::Folded;
    }
    if own || workflow_gates_live_layer(wfs, "coverage") || workflow_gates_live_layer(wfs, "crap") {
        ArtifactCheck::Covered
    } else {
        ArtifactCheck::Missing
    }
}

fn flag_value_tokens(key: &str, raw: &str) -> Vec<String> {
    if key == "CARGO_ENCODED_RUSTFLAGS" {
        super::cargo_encoded_flag_parts(raw)
            .flat_map(super::flag_tokens)
            .collect()
    } else {
        super::flag_tokens(raw)
    }
}

const FLAG_ENV_KEYS: [&str; 2] = ["RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS"];

fn workflow_env_tokens(wfs: &[Workflow]) -> Vec<String> {
    let mut tokens = Vec::new();
    for wf in wfs {
        for key in FLAG_ENV_KEYS {
            for raw in super::env_values(wf, key) {
                tokens.extend(flag_value_tokens(key, raw));
            }
        }
    }
    tokens
}

fn command_prefix_tokens(wfs: &[Workflow]) -> Vec<String> {
    let mut tokens = Vec::new();
    for segment in all_segments(wfs) {
        for word in segment.words.iter().take_while(|word| word.contains('=')) {
            let Some((key, value)) = word.split_once('=') else {
                continue;
            };
            if FLAG_ENV_KEYS.contains(&key) {
                tokens.extend(flag_value_tokens(key, value));
            }
        }
    }
    tokens
}

fn workflow_command_tokens(wfs: &[Workflow]) -> Vec<String> {
    all_segments(wfs)
        .into_iter()
        .flat_map(|segment| segment.words)
        .collect()
}

pub(super) fn workflow_enables_group(wfs: &[Workflow], groups: &[&str]) -> bool {
    let mut tokens = workflow_env_tokens(wfs);
    tokens.extend(command_prefix_tokens(wfs));
    tokens.extend(workflow_command_tokens(wfs));
    groups
        .iter()
        .any(|group| super::sets_level(&tokens, super::ENABLE, group))
}

pub(super) fn workflow_denies_warnings(wfs: &[Workflow]) -> bool {
    let mut tokens = workflow_env_tokens(wfs);
    tokens.extend(command_prefix_tokens(wfs));
    super::sets_level(&tokens, super::DENY, "warnings")
}

fn yaml_pedantic(yaml: &Value) -> bool {
    yaml_at(yaml, &["gates", "lint", "clippy_deny"])
        .and_then(Value::as_array)
        .is_some_and(|lints| {
            lints.iter().any(|lint| {
                lint.as_str()
                    .is_some_and(|text| super::GROUPS.contains(&text))
            })
        })
}

fn manifest_pedantic(ctx: &super::Ctx<'_>, manifest: &toml::Table, read: &mut Vec<String>) -> bool {
    ["pedantic", "restriction"].iter().any(|name| {
        super::applied_level(ctx.dir, manifest, "clippy", name, read)
            .is_some_and(|level| matches!(level.as_str(), "warn" | "deny" | "forbid"))
    })
}

pub(super) fn pedantic_group(ctx: &super::Ctx<'_>, read: &mut Vec<String>) -> Result<bool, String> {
    let mut group = yaml_pedantic(&ctx.yaml);
    if let Some(manifest) = super::read_toml(ctx.dir, "Cargo.toml", read) {
        group |= manifest_pedantic(ctx, &manifest, read);
    }
    let config = config_flag_tokens(ctx.dir, read);
    group |= super::GROUPS
        .iter()
        .any(|group| super::sets_level(&config, super::ENABLE, group));
    let Some(wfs) = ctx.workflows.checked()? else {
        return Ok(group);
    };
    read.extend(wfs.iter().map(|wf| wf.rel.clone()));
    group |= workflow_enables_group(wfs, &super::GROUPS);
    Ok(group)
}

pub(super) fn config_flag_tokens(dir: &Path, read: &mut Vec<String>) -> Vec<String> {
    let start = super::instance_dir(dir).unwrap_or_else(|_| dir.to_path_buf());
    let mut tokens = Vec::new();
    for file in super::cargo_config_files(&start) {
        let Ok(raw) = fs::read_to_string(&file) else {
            continue;
        };
        let name = file
            .strip_prefix(&start)
            .map(|rel| rel.display().to_string())
            .unwrap_or_else(|_| file.display().to_string());
        read.push(name);
        if let Ok(table) = raw.parse::<toml::Table>() {
            tokens.extend(super::rustflags_tokens(&table));
        }
    }
    tokens
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::{parse_yaml, shell_segments, ShellOp, Workflow};
    use super::{
        artifact_check, cargo_call, ci_system, gate_covers, gate_max_tier, gate_only,
        is_real_cargo, is_test_command, job_needs, loom_matches, neutralized, reads_toolchain_file,
        step_id_reads_toolchain, version_triplet, versions_match, yaml_pedantic, ArtifactCheck,
        Call, CiSystem,
    };
    use std::fs;

    fn call<'a>(sub: &'a str, args: &'a [String]) -> Call<'a> {
        Call {
            toolchain: None,
            sub,
            args,
        }
    }

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_string()).collect()
    }

    fn workflow(doc: &str) -> Vec<Workflow> {
        vec![Workflow {
            rel: "ci.yml".to_string(),
            doc: parse_yaml(doc).expect("workflow yaml"),
        }]
    }

    #[test]
    fn cargo_call_reads_toolchains_flags_prefixes_and_rejects_echo() {
        let words =
            shell_segments("RUSTFLAGS=-Dwarnings cargo +nightly --locked clippy -- -D warnings");
        let call = cargo_call(&words.first().expect("segment").words).expect("cargo call");
        assert_eq!(call.toolchain, Some("nightly"));
        assert_eq!(call.sub, "clippy");
        let echo = shell_segments("echo cargo clippy");
        assert!(cargo_call(&echo.first().expect("segment").words).is_none());
    }

    #[test]
    fn versions_match_numeric_triplets_and_exact_channels() {
        assert!(versions_match("1.95", "1.95.0"));
        assert!(versions_match("1.99.1", "1.99.1"));
        assert!(versions_match("nightly-2026-11-16", "nightly-2026-11-16"));
        assert!(!versions_match("1.99.1", "1.99.2"));
        assert!(!versions_match("stable", "1.99.1"));
        assert_eq!(version_triplet("1.95"), Some((1, 95, 0)));
        assert_eq!(version_triplet("1.2.3"), Some((1, 2, 3)));
        assert_eq!(version_triplet("1.2.3.4"), None);
        assert_eq!(version_triplet("1"), None);
        assert_eq!(version_triplet("1.x.3"), None);
        assert_eq!(version_triplet(""), None);
    }

    #[test]
    fn is_real_cargo_requires_build_subcommands_without_version_flags() {
        let empty: &[String] = &[];
        let version = args(&["--version"]);
        let short = args(&["-V"]);
        assert!(is_real_cargo(&call("check", empty)));
        assert!(is_real_cargo(&call("nextest", empty)));
        assert!(!is_real_cargo(&call("fmt", empty)));
        assert!(!is_real_cargo(&call("check", &version)));
        assert!(!is_real_cargo(&call("check", &short)));
    }

    #[test]
    fn gate_argument_parsing_keeps_tiers_and_only_layers() {
        assert_eq!(
            gate_only(&args(&["--only", "static-lint,unit"])),
            Some(vec!["static-lint".to_string(), "unit".to_string()])
        );
        assert_eq!(
            gate_only(&args(&["--only=static-lint,,unit"])),
            Some(vec!["static-lint".to_string(), "unit".to_string()])
        );
        assert_eq!(gate_only(&args(&[])), None);
        assert_eq!(gate_max_tier(&args(&["--max-tier", "3"])), 3);
        assert_eq!(gate_max_tier(&args(&["--max-tier=0"])), 0);
        assert_eq!(gate_max_tier(&args(&[])), 1);
    }

    #[test]
    fn gate_covers_a_layer_at_its_exact_tier() {
        let segments = shell_segments("cargo tops gate --max-tier 1");
        let gate = segments.first().expect("gate segment");
        assert!(gate_covers(gate, "integration"));
        assert!(!gate_covers(gate, "fuzz"));
        let only = shell_segments("cargo tops gate --max-tier 1 --only coverage");
        let gate = only.first().expect("only gate");
        assert!(gate_covers(gate, "coverage"));
        assert!(!gate_covers(gate, "unit"));
    }

    #[test]
    fn neutralized_requires_same_line_separator() {
        let and = shell_segments("cargo fmt --check && cargo clippy");
        assert!(!neutralized(&and, 0));
        let next_line_or = shell_segments("cargo fmt --check\n|| true");
        assert!(!neutralized(&next_line_or, 0));
        let same_line_or = shell_segments("cargo fmt --check || true");
        assert!(neutralized(&same_line_or, 0));
    }

    #[test]
    fn shell_segments_keep_or_and_pipe_operators() {
        let or = shell_segments("a || b");
        assert_eq!(or.get(1).expect("or rhs").op, ShellOp::Or);
        let pipe = shell_segments("a | b");
        assert_eq!(pipe.get(1).expect("pipe rhs").op, ShellOp::Pipe);
    }

    #[test]
    fn loom_matches_requires_a_test_or_run_with_a_loom_word() {
        let yes = shell_segments("cargo test --workspace --features loom");
        let yes_seg = yes.first().expect("segment");
        let yes_call = cargo_call(&yes_seg.words).expect("cargo call");
        assert!(loom_matches(yes_seg, &yes_call));
        let no = shell_segments("cargo test --workspace");
        let no_seg = no.first().expect("segment");
        let no_call = cargo_call(&no_seg.words).expect("cargo call");
        assert!(!loom_matches(no_seg, &no_call));
        let build = shell_segments("cargo build --features loom");
        let build_seg = build.first().expect("segment");
        let build_call = cargo_call(&build_seg.words).expect("cargo call");
        assert!(!loom_matches(build_seg, &build_call));
    }

    #[test]
    fn toolchain_reader_matches_sed_and_step_identity() {
        assert!(reads_toolchain_file("sed -n p rust-toolchain.toml"));
        assert!(!reads_toolchain_file("echo rust-toolchain.toml"));
        assert!(!reads_toolchain_file("sed -n p other.toml"));
        let reading = json!({
            "steps": [{"id": "toolchain", "run": "sed -n p rust-toolchain.toml"}]
        });
        assert!(step_id_reads_toolchain(&reading, "toolchain"));
        assert!(!step_id_reads_toolchain(&reading, "other"));
        let echo = json!({
            "steps": [{"id": "toolchain", "run": "echo rust-toolchain.toml"}]
        });
        assert!(!step_id_reads_toolchain(&echo, "toolchain"));
    }

    #[test]
    fn job_needs_reads_string_or_array() {
        let string_job = json!({"needs": "tops-gate-member"});
        assert!(job_needs(&string_job, "tops-gate-member"));
        assert!(!job_needs(&string_job, "other"));
        let array_job = json!({"needs": ["a", "tops-gate-member"]});
        assert!(job_needs(&array_job, "tops-gate-member"));
        assert!(!job_needs(&array_job, "b"));
        assert!(!job_needs(&json!({}), "tops-gate-member"));
    }

    #[test]
    fn test_command_excludes_doc_and_requires_nextest_run() {
        let is_test = |run: &str| {
            let segments = shell_segments(run);
            is_test_command(segments.first().expect("segment"))
        };
        assert!(is_test("cargo nextest run"));
        assert!(!is_test("cargo nextest list"));
        assert!(is_test("cargo test --workspace"));
        assert!(!is_test("cargo test --doc"));
        assert!(!is_test("cargo fmt"));
    }

    #[test]
    fn artifact_check_accepts_each_live_gate_layer_and_standalone_check() {
        let coverage = workflow(
            "jobs:\n  cov:\n    steps:\n      - run: cargo tops gate --max-tier 1 --only coverage\n",
        );
        assert_eq!(artifact_check(&coverage), ArtifactCheck::Covered);
        let crap = workflow(
            "jobs:\n  crap:\n    steps:\n      - run: cargo tops gate --max-tier 1 --only crap\n",
        );
        assert_eq!(artifact_check(&crap), ArtifactCheck::Covered);
        let own = workflow(
            "jobs:\n  cov:\n    steps:\n      - run: test -s target/rust-tops/lcov.info\n",
        );
        assert_eq!(artifact_check(&own), ArtifactCheck::Covered);
        let missing = workflow("jobs:\n  cov:\n    steps:\n      - run: echo ok\n");
        assert_eq!(artifact_check(&missing), ArtifactCheck::Missing);
    }

    #[test]
    fn yaml_pedantic_reads_clippy_deny_group() {
        let grouped = json!({"gates": {"lint": {"clippy_deny": ["warnings", "clippy::pedantic"]}}});
        assert!(yaml_pedantic(&grouped));
        let per_lint = json!({"gates": {"lint": {"clippy_deny": ["clippy::needless_return"]}}});
        assert!(!yaml_pedantic(&per_lint));
        assert!(!yaml_pedantic(&json!({})));
    }

    #[test]
    fn ci_system_distinguishes_github_other_and_none() {
        let base = crate::scratch::Scratch::temp("tops-ci-system").expect("scratch");
        assert_eq!(ci_system(&base), CiSystem::None);
        fs::create_dir_all(base.join(".github/workflows")).expect("mk github");
        fs::write(
            base.join(".github/workflows/ci.yml"),
            "on: push\njobs: {}\n",
        )
        .expect("write");
        assert_eq!(ci_system(&base), CiSystem::GitHubActions);
        fs::remove_dir_all(base.join(".github")).expect("rm github");
        fs::write(base.join(".gitlab-ci.yml"), "stages: []\n").expect("write gitlab");
        assert_eq!(ci_system(&base), CiSystem::Other);
        drop(fs::remove_dir_all(&base));
    }

    #[test]
    fn ci_system_ignores_non_yaml_and_broken_workflow_entries() {
        let base = crate::scratch::Scratch::temp("tops-ci-probe").expect("scratch");
        fs::create_dir_all(base.join(".github/workflows")).expect("mk github");
        fs::write(base.join(".github/workflows/README.md"), "name: notes\n").expect("readme");
        assert_eq!(ci_system(&base), CiSystem::None);
        fs::write(
            base.join(".github/workflows/broken.yml"),
            "jobs: [unclosed\n",
        )
        .expect("broken workflow");
        assert_eq!(ci_system(&base), CiSystem::None);
        drop(fs::remove_dir_all(&base));
    }

    #[test]
    fn a_workflow_segment_keeps_newlines_apart_from_and_chains() {
        let segments = shell_segments("cargo build && test -s x\necho y");
        assert_eq!(segments.get(1).expect("segment").op, ShellOp::And);
        assert_eq!(segments.get(2).expect("segment").op, ShellOp::Start);
        assert_eq!(segments.get(2).expect("segment").line, 1);
    }
}
