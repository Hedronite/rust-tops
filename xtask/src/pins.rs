//! `cargo run -p xtask -- pins [--root DIR]`.
//!
//! The drop-in workflow installs `cargo-tops` at a pinned version. This check
//! reads every `cargo ... install cargo-tops ... --version X` line in
//! `config/drop-in/rust-tops.yml` and exits 1 when any `X` differs from the
//! workspace version in `Cargo.toml`, or when the file has no such line.
//! A pin that lags the release installs the wrong gate, and nothing else
//! notices.
use anyhow::{anyhow, bail, Context, Result};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const DROP_IN: &str = "config/drop-in/rust-tops.yml";
/// The files `init` writes, as recorded: their links to the kit name a version.
const GOLDEN: &str = "crates/cargo-tops/tests/golden/init";
const AGENTS: &str = "shared/AGENTS.md";
const KIT_LINK: &str = "github.com/Hedronite/rust-tops/blob/v";
const USAGE: &str = "usage: cargo run -p xtask -- pins [--root DIR]";

/// Run the `pins` task over the arguments after the task name.
pub(crate) fn run(args: impl Iterator<Item = String>) -> ExitCode {
    let root = match parse_root(args) {
        Ok(root) => root,
        Err(err) => {
            eprintln!("error: {err}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match check(&root) {
        Ok(problems) if problems.is_empty() => {
            println!("pins: the drop-in install line matches the workspace version");
            ExitCode::SUCCESS
        }
        Ok(problems) => {
            println!("pins: {} problem(s)", problems.len());
            for problem in &problems {
                println!("  - {problem}");
            }
            ExitCode::from(1)
        }
        Err(err) => {
            eprintln!("error: {err:#}");
            ExitCode::from(2)
        }
    }
}

fn parse_root(mut args: impl Iterator<Item = String>) -> Result<PathBuf> {
    let mut root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--root" => {
                root = args
                    .next()
                    .map(PathBuf::from)
                    .ok_or_else(|| anyhow!("--root needs a directory"))?;
            }
            other => bail!("unknown argument {other}"),
        }
    }
    Ok(root)
}

/// Every way the drop-in pin disagrees with the workspace version.
fn check(root: &Path) -> Result<Vec<String>> {
    let version = workspace_version(root)?;
    let path = root.join(DROP_IN);
    let text = fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
    let pins = install_pins(&text);
    if pins.is_empty() {
        return Ok(vec![format!(
            "{DROP_IN} has no `install cargo-tops --version X` line"
        )]);
    }
    let mut problems: Vec<String> = pins
        .into_iter()
        .filter(|(_, pin)| *pin != version)
        .map(|(line, pin)| {
            format!("{DROP_IN}:{line} installs cargo-tops {pin}, the workspace is {version}")
        })
        .collect();
    problems.extend(golden_links(root, &version)?);
    Ok(problems)
}

/// Every recorded kit link at another version than the workspace's, and an
/// `AGENTS.md` that pins none. A tree with no goldens has nothing to check.
fn golden_links(root: &Path, version: &str) -> Result<Vec<String>> {
    let golden = root.join(GOLDEN);
    if !golden.is_dir() {
        return Ok(Vec::new());
    }
    let mut files = vec![golden.join(AGENTS)];
    for entry in fs::read_dir(&golden).with_context(|| format!("read {}", golden.display()))? {
        let record = entry?.path().join("RUST-TOPS.md");
        if record.is_file() {
            files.push(record);
        }
    }
    files.sort();
    let mut problems = Vec::new();
    for file in files {
        let text = fs::read_to_string(&file).with_context(|| format!("read {}", file.display()))?;
        let shown = file
            .strip_prefix(root)
            .unwrap_or(&file)
            .display()
            .to_string();
        let links = linked_versions(&text);
        if links.is_empty() {
            problems.push(format!("{shown} has no link pinned to a kit version"));
        }
        problems.extend(links.into_iter().filter(|(_, found)| found != version).map(
            |(line, found)| {
                format!("{shown}:{line} links cargo-tops v{found}, the workspace is {version}")
            },
        ));
    }
    Ok(problems)
}

/// `(line number, version)` for each link into the kit.
fn linked_versions(text: &str) -> Vec<(usize, String)> {
    (1..)
        .zip(text.lines())
        .flat_map(|(number, line)| {
            line.split(KIT_LINK).skip(1).map(move |after| {
                let version = after.split('/').next().unwrap_or_default();
                (number, version.to_string())
            })
        })
        .collect()
}

fn workspace_version(root: &Path) -> Result<String> {
    let path = root.join("Cargo.toml");
    let raw = fs::read_to_string(&path).with_context(|| format!("read {}", path.display()))?;
    let manifest: toml::Table =
        toml::from_str(&raw).with_context(|| format!("parse {}", path.display()))?;
    manifest
        .get("workspace")
        .and_then(|table| table.get("package"))
        .and_then(|table| table.get("version"))
        .and_then(toml::Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| anyhow!("{} has no [workspace.package] version", path.display()))
}

/// `(line number, version)` for each non-comment line that installs
/// `cargo-tops` with `--version`.
fn install_pins(text: &str) -> Vec<(usize, String)> {
    text.lines()
        .enumerate()
        .filter(|(_, line)| !line.trim_start().starts_with('#'))
        .filter_map(|(index, line)| {
            let words: Vec<&str> = line.split_whitespace().collect();
            let install = words.iter().position(|word| *word == "install")?;
            if words.get(install + 1) != Some(&"cargo-tops") {
                return None;
            }
            let flag = words.iter().position(|word| *word == "--version")?;
            let pin = words.get(flag + 1)?;
            Some((index + 1, (*pin).to_owned()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{golden_links, install_pins, linked_versions, AGENTS, GOLDEN};

    #[test]
    fn each_kit_link_is_read_with_its_line_and_version() {
        let link = "<https://github.com/Hedronite/rust-tops/blob/v";
        let text = format!("a\n{link}0.4.0/PROTOCOL.md> and {link}0.5.0/x>\n[b](PROTOCOL.md)\n");
        assert_eq!(
            linked_versions(&text),
            [(2, "0.4.0".to_owned()), (2, "0.5.0".to_owned())]
        );
    }

    #[test]
    fn a_golden_link_at_another_version_or_none_at_all_is_a_problem() {
        let root = std::env::temp_dir().join(format!("xtask-pins-golden-{}", std::process::id()));
        std::fs::remove_dir_all(&root).ok();
        assert_eq!(golden_links(&root, "1.0.0").expect("no goldens"), [""; 0]);
        let golden = root.join(GOLDEN);
        std::fs::create_dir_all(golden.join("shared")).expect("mkdir");
        std::fs::create_dir_all(golden.join("core")).expect("mkdir");
        let link = "https://github.com/Hedronite/rust-tops/blob/v";
        std::fs::write(golden.join(AGENTS), "[p](PROTOCOL.md)\n").expect("write");
        std::fs::write(golden.join("core/RUST-TOPS.md"), format!("{link}0.9.0/P\n"))
            .expect("write");
        assert_eq!(
            golden_links(&root, "1.0.0").expect("read"),
            [
                format!(
                    "{GOLDEN}/core/RUST-TOPS.md:1 links cargo-tops v0.9.0, the workspace is 1.0.0"
                ),
                format!("{GOLDEN}/{AGENTS} has no link pinned to a kit version"),
            ]
        );
        std::fs::write(golden.join(AGENTS), format!("{link}1.0.0/P\n")).expect("write");
        std::fs::write(golden.join("core/RUST-TOPS.md"), format!("{link}1.0.0/P\n"))
            .expect("write");
        assert_eq!(golden_links(&root, "1.0.0").expect("read"), [""; 0]);
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_pin_is_read_from_an_install_line_and_comments_are_skipped() {
        let text = "a: 1\n      - run: cargo +1.99.1 install cargo-tops --version 0.4.0 --locked\n# cargo install cargo-tops --version 9.9.9\n      - run: cargo install other --version 1.0.0\n";
        assert_eq!(install_pins(text), vec![(2, "0.4.0".to_owned())]);
    }
}
