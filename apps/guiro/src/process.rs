//! Whether a process runs, and closing one: `POST /v1/close`, the stop of
//! `hangui serve` without `--keep-apps`, `--exit-with` (batch 16).

use std::time::Duration;
#[cfg(unix)]
use std::time::Instant;

use hangui_core::Result;

/// Unix: `SIGTERM` (a toolkit closes its windows on it), then `SIGKILL`.
#[cfg(unix)]
pub fn close(pid: u32, timeout: Duration) -> Result<bool> {
    let Ok(raw) = i32::try_from(pid) else {
        return Err(hangui_core::Error::usage(format!("{pid} is not a pid")));
    };
    // SAFETY: `kill` has no memory preconditions.
    if unsafe { libc::kill(raw, libc::SIGTERM) } != 0 {
        // Already gone (`ESRCH`) is a closed application, not an error.
        return if alive(pid) {
            Err(hangui_core::Error::new(
                hangui_core::ErrorCode::PermissionDenied,
                format!(
                    "cannot signal pid {pid}: {}",
                    std::io::Error::last_os_error()
                ),
            ))
        } else {
            Ok(false)
        };
    }
    if gone_within(pid, timeout) {
        return Ok(false);
    }
    // SAFETY: as above.
    unsafe { libc::kill(raw, libc::SIGKILL) };
    gone_within(pid, Duration::from_millis(2000));
    Ok(true)
}

/// Reaps the process when it is this server's child, so an exited
/// application does not stay as a zombie that `kill(pid, 0)` still finds.
#[cfg(unix)]
pub fn alive(pid: u32) -> bool {
    let Ok(raw) = i32::try_from(pid) else {
        return false;
    };
    let mut status = 0;
    // SAFETY: `status` outlives the call; `WNOHANG` does not block.
    let reaped = unsafe { libc::waitpid(raw, &raw mut status, libc::WNOHANG) };
    if reaped == raw {
        return false;
    }
    if reaped == 0 {
        return true;
    }
    // Not a child of ours: ask whether it exists.
    // SAFETY: signal 0 only checks the pid.
    if unsafe { libc::kill(raw, 0) } != 0 {
        return std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM);
    }
    // A zombie of another parent has exited too.
    std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .ok()
        .and_then(|stat| {
            stat.rsplit_once(')')
                .map(|(_, rest)| rest.trim_start().starts_with('Z'))
        })
        != Some(true)
}

#[cfg(windows)]
pub fn close(pid: u32, timeout: Duration) -> Result<bool> {
    hangui_windows::lifecycle::close(pid, timeout)
}

#[cfg(windows)]
pub fn alive(pid: u32) -> bool {
    hangui_windows::lifecycle::alive(pid)
}

#[cfg(unix)]
fn gone_within(pid: u32, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if !alive(pid) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}
