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

/// The base a fixture lives under: the gate names one, so a fixture is
/// removed even when its test child is killed.
fn base() -> PathBuf {
    std::env::var_os("CARGO_TOPS_TEST_TMPDIR")
        .filter(|path| !path.is_empty())
        .map_or_else(std::env::temp_dir, PathBuf::from)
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
