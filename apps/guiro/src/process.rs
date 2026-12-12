//! Whether a process runs, and closing one: `POST /v1/close`, the stop of
//! `guiro serve` without `--keep-apps`, `--exit-with` (batch 16).

use std::time::Duration;
#[cfg(unix)]
use std::time::Instant;

use guiro_core::Result;

/// Unix: `SIGTERM` (a toolkit closes its windows on it), then `SIGKILL`.
#[cfg(unix)]
pub fn close(pid: u32, timeout: Duration) -> Result<bool> {
    let Ok(raw) = i32::try_from(pid) else {
        return Err(guiro_core::Error::usage(format!("{pid} is not a pid")));
    };
    // SAFETY: `kill` has no memory preconditions.
    if unsafe { libc::kill(raw, libc::SIGTERM) } != 0 {
        // Already gone (`ESRCH`) is a closed application, not an error.
        return if alive(pid) {
            Err(guiro_core::Error::new(
                guiro_core::ErrorCode::PermissionDenied,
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

/// When the process `pid` started, in the units of the OS: with the pid it
/// names one process, since a pid is reused after its owner exits. `None` when
/// no process has that pid.
#[cfg(target_os = "linux")]
pub fn started(pid: u32) -> Option<u64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // Field 22, `starttime`; the fields after the `(comm)` begin at field 3.
    stat.rsplit_once(')')?
        .1
        .split_whitespace()
        .nth(19)?
        .parse()
        .ok()
}

#[cfg(target_os = "macos")]
pub fn started(pid: u32) -> Option<u64> {
    let raw = i32::try_from(pid).ok()?;
    let size = i32::try_from(std::mem::size_of::<libc::proc_bsdinfo>()).ok()?;
    // SAFETY: `proc_bsdinfo` is plain data, valid when zeroed.
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    // SAFETY: `info` is `size` bytes and outlives the call.
    let read =
        unsafe { libc::proc_pidinfo(raw, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size) };
    (read == size).then(|| info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec)
}

#[cfg(windows)]
pub fn started(pid: u32) -> Option<u64> {
    guiro_windows::lifecycle::started(pid)
}

/// Other Unixes are not supported platforms: the pid alone names the process.
#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
pub fn started(_pid: u32) -> Option<u64> {
    Some(0)
}

#[cfg(windows)]
pub fn close(pid: u32, timeout: Duration) -> Result<bool> {
    guiro_windows::lifecycle::close(pid, timeout)
}

#[cfg(windows)]
pub fn alive(pid: u32) -> bool {
    guiro_windows::lifecycle::alive(pid)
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
