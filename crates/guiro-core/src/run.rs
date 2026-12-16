//! The per-user runtime directory (contracts.md §10.1): the state files of
//! `guiro serve`, the probe sockets (§9), the DevTools endpoints and, while a
//! recording runs, the shared marks (§12).
//!
//! What lies there is trusted: a token that starts programs, sockets that
//! receive typed text. Without `$XDG_RUNTIME_DIR` the directory is in the
//! shared temp directory, where another user can create it first, so it is
//! used only when it belongs to this user (batch 30).

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, SystemTime};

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

/// Variables with secrets of guiro's own, which an application that `launch`
/// starts must not inherit: the token would let it drive every other one.
pub const SECRET_ENV: &[&str] = &["GUIRO_TOKEN"];

/// Logs of `launch` older than this are removed by the next one.
const LOG_AGE: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// A new file for the output of an application `launch` starts. It is in
/// [`run_dir`], not in the shared temp directory: the output may be private,
/// and there another user could have put a link of that name first.
///
/// # Errors
/// What [`run_dir`] returns; `internal` when the file cannot be created.
pub fn launch_log() -> Result<(PathBuf, File)> {
    // Two launches of one process may read the same time: the clock of macOS
    // counts in microseconds.
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    let dir = run_dir()?;
    sweep_logs(&dir, LOG_AGE);
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |since| since.as_nanos());
    let path = dir.join(format!("launch-{stamp}-{}-{count}.log", std::process::id()));
    let mut options = File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options
        .open(&path)
        .map_err(|err| Error::internal(format!("cannot create {}: {err}", path.display())))?;
    Ok((path, file))
}

fn sweep_logs(dir: &Path, age: Duration) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let is_log = entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.starts_with("launch-") && name.ends_with(".log"));
        let old = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|modified| now.duration_since(modified).ok())
            .is_some_and(|since| since >= age);
        if is_log && old {
            let _ = std::fs::remove_file(entry.path());
        }
    }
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

#[cfg(test)]
mod log_tests {
    use super::*;

    #[test]
    fn a_launch_log_is_new_and_in_the_private_directory() {
        let (path, _) = launch_log().unwrap();
        assert_eq!(path.parent().unwrap(), run_dir().unwrap());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn launches_at_the_same_moment_have_logs_of_their_own() {
        let start = std::sync::Barrier::new(8);
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    start.wait();
                    for _ in 0..50 {
                        std::fs::remove_file(launch_log().unwrap().0).unwrap();
                    }
                });
            }
        });
    }

    #[test]
    fn only_old_logs_are_swept() {
        let dir = std::env::temp_dir().join(format!("guiro-sweep-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["launch-1.log", "serve-7357.json"] {
            std::fs::write(dir.join(name), "x").unwrap();
        }
        sweep_logs(&dir, Duration::from_secs(60));
        assert!(dir.join("launch-1.log").exists());
        sweep_logs(&dir, Duration::ZERO);
        assert!(!dir.join("launch-1.log").exists());
        assert!(dir.join("serve-7357.json").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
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
