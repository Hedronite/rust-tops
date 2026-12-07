//! A directory this process owns and deletes when it goes out of scope.
//!
//! The gate gives every run one `TMPDIR` under its target directory; the
//! tests give each fixture one under the process temp directory. Both use
//! this guard, so neither leaves a directory behind on return or error.

use std::fs;
use std::io;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// A scratch directory removed by [`Drop`].
#[derive(Debug)]
pub(crate) struct Scratch(pub(crate) PathBuf);

static NEXT: AtomicU64 = AtomicU64::new(0);

impl Scratch {
    /// A fresh directory under the test temp root the gate names, or the
    /// process temp directory when there is none.
    #[cfg(test)]
    pub(crate) fn temp(label: &str) -> io::Result<Self> {
        Self::create(&test_base(), &format!("cargo-tops-{label}"))
    }

    /// A fresh directory under the process temp directory, for a test.
    #[cfg(test)]
    pub(crate) fn new(label: &str) -> Self {
        Self::temp(label).expect("scratch")
    }

    /// A fresh directory under `parent`, named `<prefix>-<pid>-<seq>`.
    pub(crate) fn under(parent: &Path, prefix: &str) -> io::Result<Self> {
        Self::create(parent, prefix)
    }

    fn create(parent: &Path, prefix: &str) -> io::Result<Self> {
        let seq = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = parent.join(format!("{prefix}-{}-{seq}", std::process::id()));
        fs::create_dir_all(&path)?;
        Ok(Self(fs::canonicalize(&path).unwrap_or(path)))
    }
}

impl AsRef<Path> for Scratch {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl Deref for Scratch {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if fs::remove_dir_all(&self.0).is_ok() {
            return;
        }
        #[cfg(unix)]
        restore_owner(&self.0);
        fs::remove_dir_all(&self.0).ok();
    }
}

/// Give this process owner access under `path`, so a read-only fixture can be
/// removed. Symlinks are not followed.
#[cfg(unix)]
fn restore_owner(path: &Path) {
    use std::os::unix::fs::PermissionsExt;

    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    if meta.is_dir() {
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).ok();
        if let Ok(entries) = fs::read_dir(path) {
            for entry in entries.flatten() {
                restore_owner(&entry.path());
            }
        }
    } else if meta.file_type().is_file() {
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).ok();
    }
}

/// The base a test fixture lives under: the gate names one, so a fixture is
/// removed even when its test child is killed.
#[cfg(test)]
fn test_base() -> PathBuf {
    std::env::var_os("CARGO_TOPS_TEST_TMPDIR")
        .filter(|path| !path.is_empty())
        .map_or_else(std::env::temp_dir, PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::Scratch;

    #[test]
    fn a_scratch_directory_is_removed_when_it_goes_out_of_scope() {
        let path = {
            let holder = Scratch::temp("unit").expect("scratch");
            std::fs::create_dir_all(holder.join("inner")).expect("inner");
            assert!(holder.join("inner").is_dir());
            holder.0.clone()
        };
        assert!(!path.exists(), "the directory is removed on drop");
    }

    #[cfg(unix)]
    #[test]
    fn a_read_only_fixture_is_removed_on_drop() {
        use std::os::unix::fs::PermissionsExt;

        let path = {
            let holder = Scratch::temp("read-only").expect("scratch");
            let locked = holder.join("locked");
            std::fs::create_dir(&locked).expect("locked dir");
            let file = locked.join("file");
            std::fs::write(&file, "x").expect("file");
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o400))
                .expect("read-only file");
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o555))
                .expect("read-only dir");
            holder.0.clone()
        };
        assert!(!path.exists(), "a read-only fixture is removed on drop");
    }

    #[test]
    fn two_scratch_directories_never_share_a_path() {
        let first = Scratch::temp("unique").expect("first");
        let second = Scratch::temp("unique").expect("second");
        assert_ne!(first.0, second.0);
    }
}
