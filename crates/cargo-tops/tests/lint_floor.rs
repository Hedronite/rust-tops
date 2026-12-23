//! Lint floor (L3) spellings via `cargo tops check` and `gate-artifacts`.
#[path = "support/lints.rs"]
mod lints;

mod support {
    pub(crate) mod scratch;
}
pub(crate) use support::scratch;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn scratch(name: &str) -> support::scratch::Scratch {
    support::scratch::Scratch::temp(&format!("tops-lint-floor-{name}")).expect("scratch")
}

/// Write only the lints the table names itself, without the `all` group
/// members: those are the point of the group tests.
fn write_named_table(dir: &Path) {
    use lints::strict_lints::{named_clippy_lints, table_rows, ClassLints, LintTool, TableRow};
    const TOPS_STRICT: &str = include_str!("../templates/lints/tops-strict.toml");
    let named = named_clippy_lints(TOPS_STRICT, ClassLints::Library);
    let rows: Vec<TableRow> = table_rows(TOPS_STRICT, ClassLints::Library)
        .into_iter()
        .filter(|row| named.contains(&row.key) || row.tool == LintTool::Rust)
        .collect();
    lints::write_rows(dir, &rows);
}

fn write_min_repo_with_yaml(dir: &Path, yaml: &str, manifest_extra: &str) {
    fs::create_dir_all(dir.join("src")).expect("src");
    fs::write(dir.join("src/lib.rs"), "pub fn ok() {}\n").expect("lib");
    fs::write(
        dir.join("Cargo.toml"),
        format!(
            "[package]\nname = \"demo\"\nversion = \"0.0.0\"\nedition = \"2021\"\n{manifest_extra}"
        ),
    )
    .expect("manifest");
    fs::write(dir.join("rust-tops.yaml"), yaml).expect("yaml");
    Command::new("git")
        .args(["init", "-q"])
        .current_dir(dir)
        .status()
        .expect("git init");
    Command::new("git")
        .args(["add", "."])
        .current_dir(dir)
        .status()
        .expect("git add");
}

fn write_min_repo(dir: &Path, enforce: &str, manifest_extra: &str) {
    let yaml =
        include_str!("golden/init/library-core/rust-tops.yaml").replace("golden-crate", "demo");
    let yaml = if enforce.is_empty() {
        yaml.replace("enforce: \"ratchet\"", "# enforce omitted")
    } else {
        yaml.replace("enforce: \"ratchet\"", &format!("enforce: \"{enforce}\""))
    };
    write_min_repo_with_yaml(dir, &yaml, manifest_extra);
}

/// The fixture with the class-filtered table written, so the only floor
/// problem left is the spelling under test.
fn write_clean_repo(dir: &Path, enforce: &str, manifest_extra: &str) {
    write_min_repo(dir, enforce, manifest_extra);
    lints::write_strict_table(dir);
}

fn write_clean_repo_with_yaml(dir: &Path, yaml: &str, manifest_extra: &str) {
    write_min_repo_with_yaml(dir, yaml, manifest_extra);
    lints::write_strict_table(dir);
}

fn tops_with_env(args: &[&str], dir: &Path, env: &[(&str, &str)]) -> std::process::Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_cargo-tops"));
    cmd.args(args).arg("--path").arg(dir);
    for (name, value) in env {
        cmd.env(name, value);
    }
    cmd.output().expect("cargo-tops")
}

fn tops(args: &[&str], dir: &Path) -> std::process::Output {
    tops_with_env(args, dir, &[])
}

fn text_of(out: &std::process::Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stderr),
        String::from_utf8_lossy(&out.stdout)
    )
}

#[test]
fn omitted_enforce_is_a_schema_error() {
    let dir = scratch("omitted");
    write_min_repo(&dir, "", "");
    let out = tops(&["check"], &dir);
    assert_eq!(out.status.code(), Some(2), "{:?}", text_of(&out));
    assert!(
        text_of(&out).contains("missing required key enforce"),
        "{:?}",
        text_of(&out)
    );
}

#[test]
fn missing_strict_lint_trips_check_with_exit_2() {
    let dir = scratch("missing");
    write_min_repo(&dir, "ratchet", "");
    let out = tops(&["check"], &dir);
    assert_eq!(out.status.code(), Some(2), "{:?}", text_of(&out));
    let text = text_of(&out);
    assert!(text.contains("gates.lint"), "{text}");
    assert!(text.contains("clippy::"), "{text}");
}

#[test]
fn manifest_allow_trips_check_exit_2() {
    let dir = scratch("allow-manifest");
    write_clean_repo(&dir, "ratchet", "[lints.clippy]\nunwrap_used = \"allow\"\n");
    let out = tops(&["check"], &dir);
    assert_eq!(out.status.code(), Some(2), "{:?}", text_of(&out));
    assert!(text_of(&out).contains("unwrap_used"), "{}", text_of(&out));
}

#[test]
fn a_root_package_without_the_defer_line_fails() {
    // A package that is also a workspace root inherits `[workspace.lints]`
    // only through its own `[lints] workspace = true`.
    let base = scratch("root-package-no-defer");
    fs::create_dir_all(base.join("src")).expect("src");
    fs::write(base.join("src/lib.rs"), "pub fn ok() {}\n").expect("lib");
    fs::write(
        base.join("Cargo.toml"),
        "[package]\nname = \"root\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n",
    )
    .expect("manifest");
    lints::write_strict_table(&base);
    let manifest = fs::read_to_string(base.join("Cargo.toml")).expect("manifest");
    fs::write(
        base.join("Cargo.toml"),
        manifest.replace("[lints.", "[workspace.lints."),
    )
    .expect("workspace table");
    let yaml =
        include_str!("golden/init/library-core/rust-tops.yaml").replace("golden-crate", "root");
    fs::write(base.join("rust-tops.yaml"), yaml).expect("yaml");
    let out = tops(&["check"], &base);
    assert_eq!(out.status.code(), Some(2), "{}", text_of(&out));
    assert!(text_of(&out).contains("gates.lint"), "{}", text_of(&out));
}

#[test]
fn an_unknown_level_is_not_a_pass() {
    let dir = scratch("unknown-level");
    write_clean_repo(&dir, "ratchet", "");
    let manifest = fs::read_to_string(dir.join("Cargo.toml")).expect("manifest");
    fs::write(
        dir.join("Cargo.toml"),
        manifest.replace("unwrap_used = \"warn\"", "unwrap_used = \"sometimes\""),
    )
    .expect("unknown level");
    let out = tops(&["check"], &dir);
    assert_eq!(out.status.code(), Some(2), "{}", text_of(&out));
    assert!(text_of(&out).contains("unwrap_used"), "{}", text_of(&out));
}

#[test]
fn a_manifest_group_below_a_row_it_contains_fails() {
    for (table, line, lint) in [
        (
            "[lints.clippy]",
            "pedantic = { level = \"allow\", priority = 1 }",
            "missing_panics_doc",
        ),
        (
            "[lints.clippy]",
            "restriction = { level = \"allow\", priority = 5 }",
            "unwrap_used",
        ),
        ("[lints.rust]", "warnings = \"allow\"", "unwrap_used"),
        (
            "[lints.clippy]",
            "pedantic = \"allow\"",
            "cast_possible_truncation",
        ),
        (
            "[lints.clippy]",
            "restriction = { level = \"allow\", priority = -1 }",
            "expect_used",
        ),
    ] {
        let dir = scratch("group-lowered");
        write_clean_repo(&dir, "ratchet", "");
        let manifest = fs::read_to_string(dir.join("Cargo.toml")).expect("manifest");
        let header = format!("{table}\n");
        assert!(manifest.contains(&header), "{table}: {manifest}");
        fs::write(
            dir.join("Cargo.toml"),
            manifest.replace(&header, &format!("{header}{line}\n")),
        )
        .expect("group lowering");
        let out = tops(&["check"], &dir);
        assert_eq!(out.status.code(), Some(2), "{line}: {}", text_of(&out));
        assert!(text_of(&out).contains(lint), "{line}: {}", text_of(&out));
    }
}

#[test]
fn a_warn_row_below_a_deny_row_fails() {
    let dir = scratch("deny-row-warn");
    write_clean_repo(&dir, "ratchet", "");
    let manifest = fs::read_to_string(dir.join("Cargo.toml")).expect("manifest");
    assert!(manifest.contains("expect_used = \"deny\""), "{manifest}");
    fs::write(
        dir.join("Cargo.toml"),
        manifest.replace("expect_used = \"deny\"", "expect_used = \"warn\""),
    )
    .expect("warn");
    let out = tops(&["check"], &dir);
    assert_eq!(out.status.code(), Some(2), "{}", text_of(&out));
    assert!(text_of(&out).contains("expect_used"), "{}", text_of(&out));
}

#[test]
fn manifest_warn_satisfies_the_floor_for_that_lint_only() {
    let dir = scratch("warn");
    write_clean_repo(&dir, "ratchet", "[lints.clippy]\nunwrap_used = \"warn\"\n");
    let out = tops(&["check"], &dir);
    assert!(out.status.success(), "{:?}", text_of(&out));
}

#[test]
fn group_allow_in_rustflags_trips_check() {
    // `warnings` and a clippy group the table's rows sit in lower them; the
    // table's own `all` row is lowered by `-A clippy::all` as well.
    for flags in ["-A warnings", "-A clippy::all", "--allow=warnings"] {
        let dir = scratch("group");
        write_clean_repo(&dir, "ratchet", "");
        let out = tops_with_env(&["check"], &dir, &[("RUSTFLAGS", flags)]);
        assert_eq!(out.status.code(), Some(2), "{flags}: {}", text_of(&out));
    }
    // A group that holds no table row lowers nothing.
    let none = scratch("group-empty");
    write_clean_repo(&none, "ratchet", "");
    let out = tops_with_env(&["check"], &none, &[("RUSTFLAGS", "-A clippy::cargo")]);
    assert!(out.status.success(), "{}", text_of(&out));
}

#[test]
fn group_allow_in_the_manifest_trips_check() {
    let dir = scratch("group-manifest");
    write_clean_repo(&dir, "ratchet", "[lints.clippy]\nall = \"allow\"\n");
    let out = tops(&["check"], &dir);
    assert_eq!(out.status.code(), Some(2), "{:?}", text_of(&out));
}

/// A binary-cli fixture: the table's `[lib]` rows are written but not
/// required, so the deny row `expect_used` is not judged there.
fn binary_repo(dir: &Path) {
    let yaml =
        include_str!("golden/init/binary-cli/rust-tops.yaml").replace("golden-crate", "demo");
    write_clean_repo_with_yaml(dir, &yaml, "");
}

#[test]
fn a_cap_below_a_rows_level_fails_the_deny_row_end_to_end() {
    let lib = scratch("cap-lib");
    write_clean_repo(&lib, "ratchet", "");
    let out = tops_with_env(&["check"], &lib, &[("RUSTFLAGS", "--cap-lints warn")]);
    assert_eq!(out.status.code(), Some(2), "{}", text_of(&out));
    assert!(
        text_of(&out).contains("expect_used"),
        "the deny row is named: {}",
        text_of(&out)
    );

    let bin = scratch("cap-bin");
    binary_repo(&bin);
    let out = tops_with_env(&["check"], &bin, &[("RUSTFLAGS", "--cap-lints warn")]);
    assert!(out.status.success(), "{}", text_of(&out));
}

#[test]
fn an_unknown_name_fails_every_row_in_lints_and_in_rustflags() {
    for (tag, manifest_extra, flags) in [
        (
            "unknown-rust-lints",
            "[lints.rust]\nno_such_group = \"allow\"\n",
            None,
        ),
        (
            "unknown-clippy-lints",
            "[lints.clippy]\nno_such_group = \"allow\"\n",
            None,
        ),
        ("unknown-rust-flags", "", Some("-A no_such_group")),
        ("unknown-clippy-flags", "", Some("-A clippy::no_such_group")),
    ] {
        let dir = scratch(tag);
        write_clean_repo(&dir, "ratchet", manifest_extra);
        let env: Vec<(&str, &str)> = flags.map(|f| ("RUSTFLAGS", f)).into_iter().collect();
        let out = tops_with_env(&["check"], &dir, &env);
        assert_eq!(out.status.code(), Some(2), "{tag}: {}", text_of(&out));
        assert!(
            text_of(&out).contains("missing_docs"),
            "{tag}: every row is named: {}",
            text_of(&out)
        );
    }
}

#[test]
fn a_rustc_group_is_judged_by_its_listing_in_lints_and_in_rustflags() {
    let in_lints = scratch("compat-lints");
    write_clean_repo(
        &in_lints,
        "ratchet",
        "[lints.rust]\nrust_2024_compatibility = \"allow\"\n",
    );
    let out = tops(&["check"], &in_lints);
    assert_eq!(out.status.code(), Some(2), "{}", text_of(&out));
    assert!(
        text_of(&out).contains("unsafe_op_in_unsafe_fn"),
        "{}",
        text_of(&out)
    );
    assert!(
        !text_of(&out).contains("missing_docs"),
        "a group names only its own rows: {}",
        text_of(&out)
    );

    let in_flags = scratch("compat-flags");
    write_clean_repo(&in_flags, "ratchet", "");
    let out = tops_with_env(
        &["check"],
        &in_flags,
        &[("RUSTFLAGS", "-A rust_2024_compatibility")],
    );
    assert_eq!(out.status.code(), Some(2), "{}", text_of(&out));
    assert!(
        text_of(&out).contains("unsafe_op_in_unsafe_fn"),
        "{}",
        text_of(&out)
    );
    assert!(
        !text_of(&out).contains("missing_docs"),
        "a snake-case group is not an unknown name: {}",
        text_of(&out)
    );
}

#[test]
fn a_kebab_case_lint_in_rustflags_lowers_the_row() {
    for (tag, flag, row) in [
        ("idioms", "-A rust-2018-idioms", "rust_2018_idioms"),
        ("unwrap", "-A clippy::unwrap-used", "clippy::unwrap_used"),
        ("docs", "-A missing-docs", "missing_docs"),
    ] {
        let dir = scratch(&format!("kebab-{tag}"));
        write_clean_repo(&dir, "ratchet", "");
        let out = tops_with_env(&["check"], &dir, &[("RUSTFLAGS", flag)]);
        assert_eq!(out.status.code(), Some(2), "{tag}: {}", text_of(&out));
        assert!(text_of(&out).contains(row), "{tag}: {}", text_of(&out));
    }
}

#[test]
fn a_snake_case_rustc_group_in_rustflags_is_judged_by_its_listing() {
    for group in ["nonstandard_style", "future_incompatible", "let_underscore"] {
        let dir = scratch(&format!("snake-{group}"));
        write_clean_repo(&dir, "ratchet", "");
        let out = tops_with_env(&["check"], &dir, &[("RUSTFLAGS", &format!("-A {group}"))]);
        assert!(out.status.success(), "{group}: {}", text_of(&out));
    }
}

#[test]
fn a_kebab_case_manifest_key_lowers_the_row_too() {
    for (tag, manifest_extra, row) in [
        (
            "kebab-idioms",
            "[lints.rust]\nrust-2018-idioms = \"allow\"\n",
            "rust_2018_idioms",
        ),
        (
            "kebab-unwrap",
            "[lints.clippy]\nunwrap-used = \"allow\"\n",
            "clippy::unwrap_used",
        ),
        (
            "kebab-both",
            "[lints.clippy]\nunwrap_used = \"warn\"\nunwrap-used = \"allow\"\n",
            "clippy::unwrap_used",
        ),
        (
            "kebab-first-warn",
            "[lints.clippy]\nunwrap-used = \"warn\"\nunwrap_used = \"allow\"\n",
            "clippy::unwrap_used",
        ),
    ] {
        let dir = scratch(tag);
        write_clean_repo(&dir, "ratchet", manifest_extra);
        let out = tops(&["check"], &dir);
        assert_eq!(out.status.code(), Some(2), "{tag}: {}", text_of(&out));
        assert!(text_of(&out).contains(row), "{tag}: {}", text_of(&out));
    }
}

fn tops_at(args: &[&str], cwd: &Path, path: &Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_cargo-tops"))
        .args(args)
        .arg("--path")
        .arg(path)
        .current_dir(cwd)
        .output()
        .expect("cargo-tops")
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "workspace member path forms and lowered lint rows share one fixture"
)]
fn member_reads_the_workspace_root_table() {
    let root = scratch("member-root");
    fs::create_dir_all(root.join("m/src")).expect("m/src");
    fs::write(root.join("Cargo.toml"), "[workspace]\nmembers = [\"m\"]\n").expect("root");
    fs::write(
        root.join("m/Cargo.toml"),
        "[package]\nname = \"m\"\nversion = \"0.0.0\"\nedition = \"2021\"\n[lints]\nworkspace = true\n",
    )
    .expect("member");
    fs::write(root.join("m/src/lib.rs"), "pub fn ok() {}\n").expect("lib");
    let yaml = include_str!("golden/init/library-core/rust-tops.yaml").replace("golden-crate", "m");
    fs::write(root.join("m/rust-tops.yaml"), yaml).expect("yaml");
    lints::write_strict_table(&root.join("m"));
    let member = root.join("m");
    let forms: Vec<(PathBuf, PathBuf)> = vec![
        (root.to_path_buf(), member.clone()),
        (root.to_path_buf(), PathBuf::from("m")),
        (root.to_path_buf(), PathBuf::from("./m")),
        (member.clone(), PathBuf::from(".")),
        (member.join("src"), PathBuf::from("..")),
        (member.join("src"), PathBuf::from("../../m")),
    ];
    for (cwd, path) in &forms {
        let out = tops_at(&["check"], cwd, path);
        assert!(
            out.status.success(),
            "clean cwd {} path {}: {}",
            cwd.display(),
            path.display(),
            text_of(&out)
        );
    }
    let root_manifest = fs::read_to_string(root.join("Cargo.toml")).expect("root");
    fs::write(
        root.join("Cargo.toml"),
        root_manifest.replace("unwrap_used = \"warn\"", "unwrap_used = \"allow\""),
    )
    .expect("allow");
    for (cwd, path) in &forms {
        let out = tops_at(&["check"], cwd, path);
        assert_eq!(
            out.status.code(),
            Some(2),
            "lowered cwd {} path {}: {}",
            cwd.display(),
            path.display(),
            text_of(&out)
        );
        assert!(
            text_of(&out).contains("unwrap_used"),
            "lowered cwd {} path {}: {}",
            cwd.display(),
            path.display(),
            text_of(&out)
        );
    }
}

fn workspace_at(name: &str) -> (support::scratch::Scratch, PathBuf) {
    let base = scratch(name);
    let ws = base.join("ws");
    let member = ws.join("m");
    fs::create_dir_all(member.join("src")).expect("member src");
    fs::write(ws.join("Cargo.toml"), "[workspace]\nmembers = [\"m\"]\n").expect("root");
    fs::write(
        member.join("Cargo.toml"),
        "[package]\nname = \"m\"\nversion = \"0.0.0\"\nedition = \"2021\"\n[lints]\nworkspace = true\n",
    )
    .expect("member");
    fs::write(member.join("src/lib.rs"), "pub fn ok() {}\n").expect("lib");
    let yaml = include_str!("golden/init/library-core/rust-tops.yaml").replace("golden-crate", "m");
    fs::write(member.join("rust-tops.yaml"), yaml).expect("yaml");
    lints::write_strict_table(&member);
    (base, member)
}

fn write_rustflags(dir: &Path, lint: &str) {
    fs::create_dir_all(dir.join(".cargo")).expect(".cargo");
    fs::write(
        dir.join(".cargo/config.toml"),
        format!("[build]\nrustflags = [\"-A\", \"{lint}\"]\n"),
    )
    .expect("config");
}

fn write_flag_at(dir: &Path, rel: &str, table: &str, flag: &str, lint: &str) {
    let path = dir.join(rel);
    fs::create_dir_all(path.parent().expect("parent")).expect("config dir");
    fs::write(
        &path,
        format!("{table}\nrustflags = [\"{flag}\", \"{lint}\"]\n"),
    )
    .expect("config");
}

fn tops_at_env(
    args: &[&str],
    cwd: &Path,
    path: &Path,
    env: &[(&str, &str)],
) -> std::process::Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_cargo-tops"));
    cmd.args(args).arg("--path").arg(path).current_dir(cwd);
    for (name, value) in env {
        cmd.env(name, value);
    }
    cmd.output().expect("cargo-tops")
}

#[test]
fn an_all_member_the_table_does_not_name_is_not_required() {
    // `ptr_arg` and `too_many_arguments` are members of `clippy::all` that
    // the table does not name: the table's own rows are the required set.
    let dir = scratch("group-member-absent");
    write_min_repo(&dir, "ratchet", "");
    write_named_table(&dir);
    let manifest = fs::read_to_string(dir.join("Cargo.toml")).expect("manifest");
    fs::write(
        dir.join("Cargo.toml"),
        manifest.replace("[lints.clippy]\n", "[lints.clippy]\nall = \"warn\"\n"),
    )
    .expect("all warn");
    let out = tops(&["check"], &dir);
    assert!(out.status.success(), "{}", text_of(&out));

    let supplied = scratch("group-member-named");
    write_min_repo(&supplied, "ratchet", "");
    write_named_table(&supplied);
    let manifest = fs::read_to_string(supplied.join("Cargo.toml")).expect("manifest");
    fs::write(
        supplied.join("Cargo.toml"),
        manifest.replace(
            "[lints.clippy]\n",
            "[lints.clippy]\nall = \"warn\"\nptr_arg = \"allow\"\n",
        ),
    )
    .expect("ptr_arg allow");
    let out = tops(&["check"], &supplied);
    assert!(out.status.success(), "{}", text_of(&out));
    assert!(!text_of(&out).contains("ptr_arg"), "{}", text_of(&out));
}

#[test]
fn a_legacy_config_lowering_fails_beside_a_toml_raising_token() {
    for (legacy, toml) in [("-A", "-W"), ("-W", "-A")] {
        let (base, member) = workspace_at("b14-two-files");
        let ws = base.join("ws");
        write_flag_at(
            &ws,
            ".cargo/config",
            "[build]",
            legacy,
            "clippy::unwrap_used",
        );
        write_flag_at(
            &ws,
            ".cargo/config.toml",
            "[build]",
            toml,
            "clippy::unwrap_used",
        );
        let out = tops_at(&["check"], &member, Path::new("."));
        let said = text_of(&out);
        assert_eq!(out.status.code(), Some(2), "{legacy}/{toml}: {said}");
        assert!(said.contains("unwrap_used"), "{legacy}/{toml}: {said}");
        assert!(said.contains("config"), "{legacy}/{toml}: {said}");
    }
}

#[test]
fn a_target_table_lowering_is_not_cancelled_by_a_build_raising_token() {
    let (base, member) = workspace_at("b14-target-build");
    let ws = base.join("ws");
    write_flag_at(
        &ws,
        ".cargo/config.toml",
        "[target.'cfg(all())']",
        "-A",
        "clippy::unwrap_used",
    );
    write_flag_at(
        &member,
        ".cargo/config.toml",
        "[build]",
        "-W",
        "clippy::unwrap_used",
    );
    let out = tops_at(&["check"], &member, Path::new("."));
    let said = text_of(&out);
    assert_eq!(out.status.code(), Some(2), "{said}");
    assert!(said.contains("unwrap_used"), "{said}");
    assert!(said.contains("config.toml"), "{said}");
}

#[test]
fn a_target_cfg_all_lowering_fails() {
    let (base, member) = workspace_at("b14-target-only");
    write_flag_at(
        &base.join("ws"),
        ".cargo/config.toml",
        "[target.'cfg(all())']",
        "-A",
        "clippy::unwrap_used",
    );
    let out = tops_at(&["check"], &member, Path::new("."));
    let said = text_of(&out);
    assert_eq!(out.status.code(), Some(2), "{said}");
    assert!(said.contains("unwrap_used"), "{said}");
    assert!(said.contains("config.toml"), "{said}");
}

#[test]
fn a_raising_env_token_does_not_cancel_an_allow() {
    let (_base, member) = workspace_at("b14-env");
    let out = tops_at_env(
        &["check"],
        &member,
        Path::new("."),
        &[("RUSTFLAGS", "-A clippy::unwrap_used -W clippy::unwrap_used")],
    );
    let said = text_of(&out);
    assert_eq!(out.status.code(), Some(2), "{said}");
    assert!(said.contains("unwrap_used"), "{said}");
    assert!(said.contains("RUSTFLAGS"), "{said}");
}

#[test]
fn only_raising_tokens_pass() {
    let (base, member) = workspace_at("b14-raising");
    write_flag_at(
        &base.join("ws"),
        ".cargo/config.toml",
        "[build]",
        "-W",
        "clippy::unwrap_used",
    );
    let out = tops_at_env(
        &["check"],
        &member,
        Path::new("."),
        &[("RUSTFLAGS", "-D clippy::unwrap_used")],
    );
    assert!(out.status.success(), "{}", text_of(&out));
}

#[test]
fn a_clean_tree_passes_with_an_empty_cargo_home() {
    let (base, member) = workspace_at("b14-empty-home");
    let home = base.join("empty-home");
    fs::create_dir_all(&home).expect("home");
    let out = tops_at_env(
        &["check"],
        &member,
        Path::new("."),
        &[("CARGO_HOME", &home.to_string_lossy())],
    );
    assert!(out.status.success(), "{}", text_of(&out));
}

#[test]
fn an_ancestor_cargo_config_lowering_trips_check() {
    for level in ["root", "grandparent"] {
        let (base, member) = workspace_at("ancestor-config");
        let dir = if level == "root" {
            base.join("ws")
        } else {
            base.to_path_buf()
        };
        write_rustflags(&dir, "clippy::unwrap_used");
        let out = tops_at(&["check"], &member, Path::new("."));
        let said = text_of(&out);
        assert_eq!(out.status.code(), Some(2), "{level}: {said}");
        assert!(said.contains("unwrap_used"), "{level}: {said}");
        assert!(
            said.contains("config.toml"),
            "{level} names the file: {said}"
        );
    }
}

#[test]
fn a_cargo_home_config_lowering_trips_check() {
    let (base, member) = workspace_at("cargo-home-config");
    let home = base.join("home");
    fs::create_dir_all(&home).expect("cargo home");
    fs::write(
        home.join("config.toml"),
        "[build]\nrustflags = [\"-A\", \"clippy::unwrap_used\"]\n",
    )
    .expect("home config");
    let out = tops_at_env(
        &["check"],
        &member,
        Path::new("."),
        &[("CARGO_HOME", &home.to_string_lossy())],
    );
    let said = text_of(&out);
    assert_eq!(out.status.code(), Some(2), "{said}");
    assert!(said.contains("unwrap_used"), "{said}");
    assert!(said.contains("config.toml"), "{said}");
}

#[test]
fn a_clean_ancestor_cargo_config_passes() {
    let (base, member) = workspace_at("clean-ancestor");
    write_rustflags(&base.join("ws"), "unused_variables");
    let out = tops_at(&["check"], &member, Path::new("."));
    assert!(out.status.success(), "{}", text_of(&out));
}

/// Turn the workspace root's `unwrap_used` row from warn to allow.
fn lower_unwrap_used(ws: &Path) {
    let root = ws.join("Cargo.toml");
    let root_manifest = fs::read_to_string(&root).expect("root manifest");
    fs::write(
        &root,
        root_manifest.replace("unwrap_used = \"warn\"", "unwrap_used = \"allow\""),
    )
    .expect("allow");
}

#[cfg(unix)]
#[test]
fn a_symlinked_member_path_gives_the_same_verdict() {
    use std::os::unix::fs::symlink;
    let (base, member) = workspace_at("member-link");
    let link = base.join("link-out");
    symlink(&member, &link).expect("symlink");
    let forms = [
        (base.to_path_buf(), link.clone()),
        (link, PathBuf::from(".")),
    ];
    for (cwd, path) in &forms {
        let out = tops_at(&["check"], cwd, path);
        assert!(
            out.status.success(),
            "clean cwd {} path {}: {}",
            cwd.display(),
            path.display(),
            text_of(&out)
        );
    }
    lower_unwrap_used(&base.join("ws"));
    for (cwd, path) in &forms {
        let out = tops_at(&["check"], cwd, path);
        assert_eq!(
            out.status.code(),
            Some(2),
            "lowered cwd {} path {}: {}",
            cwd.display(),
            path.display(),
            text_of(&out)
        );
        assert!(
            text_of(&out).contains("unwrap_used"),
            "lowered cwd {} path {}: {}",
            cwd.display(),
            path.display(),
            text_of(&out)
        );
    }
}

#[test]
fn cargo_config_rustflags_allow_trips_check() {
    let dir = scratch("cfg-allow");
    write_clean_repo(&dir, "ratchet", "");
    fs::create_dir_all(dir.join(".cargo")).expect(".cargo");
    fs::write(
        dir.join(".cargo/config.toml"),
        "[build]\nrustflags = [\"-A\", \"clippy::unwrap_used\"]\n",
    )
    .expect("config");
    let out = tops(&["check"], &dir);
    assert_eq!(out.status.code(), Some(2), "{:?}", text_of(&out));
    assert!(text_of(&out).contains("unwrap_used"), "{}", text_of(&out));
}

#[test]
fn cargo_encoded_rustflags_allow_trips_check() {
    let dir = scratch("encoded");
    write_clean_repo(&dir, "ratchet", "");
    let out = tops_with_env(
        &["check"],
        &dir,
        &[("CARGO_ENCODED_RUSTFLAGS", "-A\x1fclippy::unwrap_used")],
    );
    assert_eq!(out.status.code(), Some(2), "{:?}", text_of(&out));
    assert!(text_of(&out).contains("unwrap_used"), "{}", text_of(&out));
}

#[test]
fn narrow_static_lint_exemption_does_not_excuse_allow() {
    let dir = scratch("exempt-path");
    let yaml = include_str!("golden/init/library-core/rust-tops.yaml")
        .replace("golden-crate", "demo")
        .replace(
            "exemptions: []",
            "exemptions:\n  - layer: static-lint\n    path: src/only-other.rs\n    symbol: unwrap_used\n    expires: \"2099-06-01\"\n",
        );
    write_clean_repo_with_yaml(&dir, &yaml, "[lints.clippy]\nunwrap_used = \"allow\"\n");
    let out = tops(&["check"], &dir);
    assert_eq!(out.status.code(), Some(2), "{:?}", text_of(&out));
}

#[test]
fn static_lint_exemption_needs_matching_symbol() {
    let dir = scratch("exempt-symbol");
    let yaml = include_str!("golden/init/library-core/rust-tops.yaml")
        .replace("golden-crate", "demo")
        .replace(
            "exemptions: []",
            "exemptions:\n  - layer: static-lint\n    path: \"**\"\n    symbol: expect_used\n    expires: \"2099-06-01\"\n",
        );
    write_clean_repo_with_yaml(&dir, &yaml, "[lints.clippy]\nunwrap_used = \"allow\"\n");
    let out = tops(&["check"], &dir);
    assert_eq!(out.status.code(), Some(2), "{:?}", text_of(&out));
}

#[test]
fn a_live_whole_crate_exemption_lifts_the_floor_for_that_lint() {
    let dir = scratch("exempt-lifts");
    let yaml = include_str!("golden/init/library-core/rust-tops.yaml")
        .replace("golden-crate", "demo")
        .replace(
            "exemptions: []",
            "exemptions:\n  - layer: static-lint\n    path: \"**\"\n    symbol: unwrap_used\n    reason: the caller checked it\n    owner: protocol\n    expires: \"2099-06-01\"\n",
        );
    write_clean_repo_with_yaml(&dir, &yaml, "[lints.clippy]\nunwrap_used = \"allow\"\n");
    let out = tops(&["check"], &dir);
    assert!(out.status.success(), "{:?}", text_of(&out));
}

#[test]
fn rustflags_env_allow_trips_check() {
    let dir = scratch("env-allow");
    write_clean_repo(&dir, "ratchet", "");
    let out = tops_with_env(&["check"], &dir, &[("RUSTFLAGS", "-A clippy::unwrap_used")]);
    assert_eq!(out.status.code(), Some(2), "{:?}", text_of(&out));
    assert!(text_of(&out).contains("unwrap_used"), "{}", text_of(&out));
}

#[test]
fn cap_lints_allow_in_rustflags_trips_check() {
    let dir = scratch("cap");
    write_clean_repo(&dir, "ratchet", "");
    let out = tops_with_env(&["check"], &dir, &[("RUSTFLAGS", "--cap-lints allow")]);
    assert_eq!(out.status.code(), Some(2), "{:?}", text_of(&out));
}

#[test]
fn bare_allow_in_rustflags_does_not_trip_check() {
    let dir = scratch("allow-alone");
    write_clean_repo(&dir, "ratchet", "");
    let out = tops_with_env(&["check"], &dir, &[("RUSTFLAGS", "allow")]);
    assert!(out.status.success(), "{:?}", text_of(&out));
}

#[test]
fn cap_lints_allow_as_separate_rustflags_trips_check() {
    let dir = scratch("cap-split");
    write_clean_repo(&dir, "ratchet", "");
    fs::create_dir_all(dir.join(".cargo")).expect(".cargo");
    fs::write(
        dir.join(".cargo/config.toml"),
        "[build]\nrustflags = [\"--cap-lints\", \"allow\"]\n",
    )
    .expect("config");
    let out = tops(&["check"], &dir);
    assert_eq!(out.status.code(), Some(2), "{:?}", text_of(&out));
}

#[test]
fn gate_artifacts_writes_lint_and_suppression_ledgers() {
    let dir = scratch("artifacts");
    write_min_repo(&dir, "ratchet", "");
    let report = dir.join("target/rust-tops");
    fs::create_dir_all(&report).expect("report");
    fs::write(
        report.join("clippy.jsonl"),
        format!(
            r#"{{"reason":"compiler-message","message":{{"level":"warning","code":{{"code":"clippy::unwrap_used"}},"message":"x","spans":[{{"file_name":"{}/src/lib.rs"}}]}}}}"#,
            dir.display()
        ),
    )
    .expect("stream");
    let out = tops(&["gate-artifacts"], &dir);
    assert!(out.status.success(), "{:?}", text_of(&out));
    let lints = fs::read_to_string(report.join("lints.json")).expect("lints");
    assert!(lints.contains("unwrap_used"), "{lints}");
    assert!(report.join("suppressions.json").is_file());
}

#[test]
fn an_explicit_allow_beats_a_group_warn() {
    let dir = scratch("group-warn-allow");
    write_clean_repo(
        &dir,
        "ratchet",
        "[lints.clippy]\nall = \"warn\"\nunwrap_used = \"allow\"\n",
    );
    let out = tops(&["check"], &dir);
    assert_eq!(out.status.code(), Some(2), "{:?}", text_of(&out));
    assert!(text_of(&out).contains("unwrap_used"), "{}", text_of(&out));
}

#[test]
fn a_group_warn_alone_does_not_supply_the_named_lints() {
    let dir = scratch("group-warn-alone");
    write_min_repo(&dir, "ratchet", "[lints.clippy]\nall = \"warn\"\n");
    let out = tops(&["check"], &dir);
    assert_eq!(out.status.code(), Some(2), "{:?}", text_of(&out));
    assert!(text_of(&out).contains("clippy::"), "{}", text_of(&out));
}
