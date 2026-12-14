//! The per-user runtime directory (contracts.md §10.1): the state files of
//! `guiro serve` and, while a recording runs, the shared marks (§12).

use std::path::PathBuf;

use crate::error::{Error, Result};

/// `$XDG_RUNTIME_DIR/guiro/` (else `$TMPDIR/guiro-<uid>/`) on Linux and
/// macOS, `%LOCALAPPDATA%\guiro\run\` on Windows; created owner-only.
///
/// # Errors
/// `internal` when the directory cannot be created.
pub fn run_dir() -> Result<PathBuf> {
    let dir = run_path();
    std::fs::create_dir_all(&dir)
        .map_err(|err| Error::internal(format!("cannot create {}: {err}", dir.display())))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    }
    Ok(dir)
}

/// [`run_dir`] without creating it: a reader that finds nothing there is done.
#[must_use]
pub fn run_path() -> PathBuf {
    #[cfg(windows)]
    let dir = std::env::var_os("LOCALAPPDATA")
        .map_or_else(std::env::temp_dir, PathBuf::from)
        .join("guiro")
        .join("run");
    #[cfg(unix)]
    let dir = match std::env::var_os("XDG_RUNTIME_DIR").filter(|dir| !dir.is_empty()) {
        Some(runtime) => PathBuf::from(runtime).join("guiro"),
        // SAFETY: `getuid` has no preconditions and cannot fail.
        None => std::env::temp_dir().join(format!("guiro-{}", unsafe { libc::getuid() })),
    };
    #[cfg(not(any(unix, windows)))]
    let dir = std::env::temp_dir().join("guiro");
    dir
}
