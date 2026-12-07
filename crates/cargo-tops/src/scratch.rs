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
    /// A fresh directory under the process temp directory, named for
    /// `label`.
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
        fs::remove_dir_all(&self.0).ok();
    }
}

/// The base a test fixture may live under. A scratch crate inside another
/// cargo tree would be read as one of its packages, so under a gate (whose
/// `TMPDIR` is inside the target directory) the OS temp root is used.
#[cfg(test)]
fn test_base() -> PathBuf {
    let temp = std::env::temp_dir();
    #[cfg(unix)]
    if temp.ancestors().any(|at| at.join("Cargo.toml").is_file()) {
        return PathBuf::from("/tmp");
    }
    temp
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

    #[test]
    fn two_scratch_directories_never_share_a_path() {
        let first = Scratch::temp("unique").expect("first");
        let second = Scratch::temp("unique").expect("second");
        assert_ne!(first.0, second.0);
    }
}
