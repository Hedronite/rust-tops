//! The lookup `gate`, the laws and `doctor` share for the files a workspace
//! keeps once: a member with no file of its own reads the one above it, up to
//! the workspace root and never above. Its own file wins.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

use std::fs;
use std::path::{Path, PathBuf};

/// `from` and each directory above it that is not above `top`. A `from` that
/// `top` does not hold is alone.
pub(crate) fn up_to<'a>(from: &'a Path, top: &'a Path) -> impl Iterator<Item = &'a Path> {
    from.ancestors()
        .take_while(move |at| *at == from || at.starts_with(top))
}

/// What `read` makes of the first directory it makes anything of: `dir`, then
/// each one above it up to the workspace root. `cargo` is asked for that root
/// only when `dir` has nothing of its own. The directory is `dir` as given,
/// or the canonical path of one above it.
pub(crate) fn inherited<T>(
    dir: &Path,
    mut read: impl FnMut(&Path) -> Option<T>,
) -> Option<(PathBuf, T)> {
    if let Some(found) = read(dir) {
        return Some((dir.to_path_buf(), found));
    }
    let here = dir.canonicalize().ok()?;
    let top = top_of(&here);
    let above = up_to(&here, &top)
        .skip(1)
        .find_map(|at| Some((at.to_path_buf(), read(at)?)));
    above
}

/// The workspace root that bounds the lookups for `dir`, a canonical path: the
/// one `cargo metadata` names, or when it names none the one the manifests
/// declare. Without either, or with a root that does not hold `dir`, `dir`.
fn top_of(dir: &Path) -> PathBuf {
    crate::laws::workspace_root(dir)
        .and_then(|root| root.canonicalize().ok())
        .or_else(|| declared_root(dir))
        .filter(|root| dir.starts_with(root))
        .unwrap_or_else(|| dir.to_path_buf())
}

/// The nearest directory from `dir` upward that holds a `.git`.
pub(crate) fn repository(dir: &Path) -> Option<&Path> {
    dir.ancestors()
        .find(|at| fs::symlink_metadata(at.join(".git")).is_ok())
}

/// The nearest directory from `dir` upward, not above its repository, whose
/// manifest declares a workspace.
pub(crate) fn declared_root(dir: &Path) -> Option<PathBuf> {
    let repo = repository(dir);
    dir.ancestors()
        .take_while(|at| repo.is_none_or(|repo| at.starts_with(repo)))
        .find(|at| declares_workspace(at))
        .map(Path::to_path_buf)
}

fn declares_workspace(dir: &Path) -> bool {
    let Ok(raw) = fs::read_to_string(dir.join("Cargo.toml")) else {
        return false;
    };
    match raw.parse::<toml::Table>() {
        Ok(manifest) => manifest.contains_key("workspace"),
        // One that does not parse, which `cargo` cannot list either, is read
        // for its table headers.
        Err(_) => raw
            .lines()
            .map(str::trim_start)
            .any(|line| line.starts_with("[workspace]") || line.starts_with("[workspace.")),
    }
}

/// `path` named from `from`: below it, or by as many `..` as reach it.
pub(crate) fn shown(path: &Path, from: &Path) -> String {
    let near = from
        .ancestors()
        .enumerate()
        .find_map(|(up, base)| Some((up, path.strip_prefix(base).ok()?)));
    let (up, rest) = near.unwrap_or((0, path));
    format!("{}{}", "../".repeat(up), rest.display())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{declared_root, inherited};

    /// A fresh directory of its own with a `.git` at `repo` under it.
    fn tree(name: &str, repo: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("nearest-{name}-{}", std::process::id()));
        fs::remove_dir_all(&root).ok();
        fs::create_dir_all(root.join(repo).join(".git")).expect("mkdir");
        root
    }

    #[test]
    fn the_search_for_a_declared_root_stops_at_the_repository() {
        let outer = tree("repo", "repo");
        let member = outer.join("repo/member");
        fs::create_dir_all(&member).expect("mkdir");
        fs::write(outer.join("Cargo.toml"), "[workspace]\n").expect("manifest");
        let found = declared_root(&member);
        fs::remove_dir_all(&outer).ok();
        assert_eq!(found, None);
    }

    #[test]
    fn a_manifest_that_does_not_parse_is_read_for_its_headers() {
        for (name, header) in [("table", "[workspace]"), ("sub", "[workspace.package]")] {
            let root = tree(name, "");
            fs::write(root.join("Cargo.toml"), format!("{header}\n[bad\n")).expect("manifest");
            let found = declared_root(&root);
            fs::remove_dir_all(&root).ok();
            assert_eq!(found, Some(root), "{header}");
        }
    }

    #[test]
    fn nothing_above_the_workspace_root_is_read() {
        let outer = std::env::temp_dir().join(format!("nearest-top-{}", std::process::id()));
        fs::remove_dir_all(&outer).ok();
        let root = outer.join("ws");
        let member = root.join("member");
        fs::create_dir_all(&member).expect("mkdir");
        fs::create_dir_all(root.join(".git")).expect("mkdir");
        fs::write(root.join("Cargo.toml"), "[workspace]\n").expect("manifest");
        fs::write(outer.join("marker"), "").expect("marker");
        let find = || {
            inherited(&member, |at| at.join("marker").is_file().then_some(())).map(|(at, ())| at)
        };
        assert_eq!(find(), None);
        fs::write(root.join("marker"), "").expect("marker");
        let found = find();
        let want = root.canonicalize().expect("root");
        fs::remove_dir_all(&outer).ok();
        assert_eq!(found, Some(want));
    }
}
