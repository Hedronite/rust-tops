//! A fixture directory that removes itself on `Drop`.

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
    pub(crate) fn temp(label: &str) -> io::Result<Self> {
        let seq = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = base().join(format!("cargo-tops-{label}-{}-{seq}", std::process::id()));
        fs::create_dir_all(&path)?;
        Ok(Self(fs::canonicalize(&path).unwrap_or(path)))
    }
}

/// The base a fixture may live under. A scratch crate inside another cargo
/// tree would be read as one of its packages, so under a gate (whose `TMPDIR`
/// is inside the target directory) the OS temp root is used.
fn base() -> PathBuf {
    let temp = std::env::temp_dir();
    #[cfg(unix)]
    if temp.ancestors().any(|at| at.join("Cargo.toml").is_file()) {
        return PathBuf::from("/tmp");
    }
    temp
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
