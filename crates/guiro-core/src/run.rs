//! The per-user runtime directory (contracts.md §10.1): the state files of
//! `guiro serve`, the probe sockets (§9), the DevTools endpoints and, while a
//! recording runs, the shared marks (§12).
//!
//! What lies there is trusted: a token that starts programs, sockets that
//! receive typed text. Without `$XDG_RUNTIME_DIR` the directory is in the
//! shared temp directory, where another user can create it first, so it is
//! used only when it belongs to this user (batch 30).

use std::path::{Path, PathBuf};

use crate::error::{Error, Result};

/// `$XDG_RUNTIME_DIR/guiro/` (else `$TMPDIR/guiro-<uid>/`) on Linux and
/// macOS, `%LOCALAPPDATA%\guiro\run\` on Windows; created owner-only.
///
/// # Errors
/// `internal` when the directory cannot be created, `permission_denied` when
/// it belongs to another user.
pub fn run_dir() -> Result<PathBuf> {
    let dir = run_path();
    private_dir(&dir)?;
    Ok(dir)
}

/// [`run_dir`] without creating it, for readers: `None` when there is none or
/// it is not this user's, so there is nothing to read.
#[must_use]
pub fn existing_run_dir() -> Option<PathBuf> {
    let dir = run_path();
    ours(&dir).then_some(dir)
}

fn run_path() -> PathBuf {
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

/// A real directory (not a link to one) that this user owns. Elsewhere than
/// on Unix the directory is inside the user's profile.
#[cfg(unix)]
fn ours(dir: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    // SAFETY: `geteuid` has no preconditions and cannot fail.
    let me = unsafe { libc::geteuid() };
    std::fs::symlink_metadata(dir).is_ok_and(|meta| meta.is_dir() && meta.uid() == me)
}

#[cfg(not(unix))]
fn ours(dir: &Path) -> bool {
    dir.is_dir()
}

/// Creates `dir` readable by its owner only, or takes the one that is there
/// if it is this user's.
fn private_dir(dir: &Path) -> Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    let cannot =
        |err: std::io::Error| Error::internal(format!("cannot create {}: {err}", dir.display()));
    builder.create(dir).map_err(cannot)?;
    if !ours(dir) {
        return Err(Error::new(
            crate::ErrorCode::PermissionDenied,
            format!(
                "{} is a link or belongs to another user: guiro keeps its token and sockets there",
                dir.display()
            ),
        )
        .with_fix(
            "set XDG_RUNTIME_DIR to a directory of your own (`mkdir -m 700 ~/.guiro-run; \
             export XDG_RUNTIME_DIR=~/.guiro-run`)",
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).map_err(cannot)?;
    }
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};

    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("guiro-run-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn an_open_directory_of_ours_is_closed() {
        let dir = scratch("open");
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o777)).unwrap();
        private_dir(&dir).unwrap();
        assert_eq!(std::fs::metadata(&dir).unwrap().mode() & 0o777, 0o700);
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn a_link_or_a_directory_of_another_user_is_refused() {
        let target = scratch("target");
        let link = scratch("link");
        std::fs::create_dir(&target).unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();
        assert!(!ours(&link));
        let err = private_dir(&link).unwrap_err();
        assert_eq!(err.code, crate::ErrorCode::PermissionDenied);
        assert!(err.fix.unwrap().contains("XDG_RUNTIME_DIR"));
        std::fs::remove_file(&link).unwrap();
        std::fs::remove_dir(&target).unwrap();

        // SAFETY: `geteuid` has no preconditions and cannot fail.
        if unsafe { libc::geteuid() } != 0 {
            let err = private_dir(Path::new("/usr")).unwrap_err();
            assert_eq!(err.code, crate::ErrorCode::PermissionDenied);
        }
    }
}
