//! Whether a process runs, and closing one (batch 16: `POST /v1/close`,
//! `guiro serve --exit-with`).

use std::time::Duration;

use guiro_core::{Error, ErrorCode, Result};
use windows::Win32::Foundation::{
    CloseHandle, FILETIME, HANDLE, HWND, LPARAM, STILL_ACTIVE, WAIT_OBJECT_0, WPARAM,
};
use windows::Win32::System::Threading::{
    GetExitCodeProcess, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, TerminateProcess, WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowThreadProcessId, PostMessageW, WM_CLOSE,
};
use windows::core::BOOL;

struct Owned(HANDLE);

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: the handle came from `OpenProcess` and is closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// The process runs (it may be one this user cannot open: then `false`).
#[must_use]
pub fn alive(pid: u32) -> bool {
    // SAFETY: query-only open; the handle is closed by `Owned`.
    let Ok(handle) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        return false;
    };
    let handle = Owned(handle);
    let mut code = 0u32;
    // SAFETY: `code` outlives the call.
    unsafe { GetExitCodeProcess(handle.0, &raw mut code) }.is_ok()
        && code == u32::try_from(STILL_ACTIVE.0).unwrap_or(259)
}

/// The creation time of the process `pid` (`FILETIME` as one number): with the
/// pid it names one process. `None` when the process cannot be opened.
#[must_use]
pub fn started(pid: u32) -> Option<u64> {
    // SAFETY: query-only open; the handle is closed by `Owned`.
    let handle = Owned(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?);
    let mut created = FILETIME::default();
    let (mut exited, mut kernel, mut user) = (created, created, created);
    // SAFETY: the four outputs outlive the call.
    unsafe {
        GetProcessTimes(
            handle.0,
            &raw mut created,
            &raw mut exited,
            &raw mut kernel,
            &raw mut user,
        )
    }
    .ok()?;
    Some((u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
}

/// Asks every top-level window of `pid` to close (`WM_CLOSE`, as the title
/// bar's × does), waits `timeout`, then terminates the process. `Ok(true)`
/// when it had to be terminated.
pub fn close(pid: u32, timeout: Duration) -> Result<bool> {
    let access = PROCESS_SYNCHRONIZE | PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION;
    // SAFETY: the handle is closed by `Owned`.
    let handle = match unsafe { OpenProcess(access, false, pid) } {
        Ok(handle) => Owned(handle),
        Err(_) if !alive(pid) => return Ok(false),
        Err(err) => {
            return Err(Error::new(
                ErrorCode::PermissionDenied,
                format!("cannot open pid {pid} to close it: {err}"),
            ));
        }
    };
    let mut target = pid;
    // SAFETY: the callback reads only `target`, which outlives the
    // synchronous enumeration.
    unsafe {
        let _ = EnumWindows(
            Some(post_close),
            LPARAM(std::ptr::addr_of_mut!(target) as isize),
        );
    }
    let millis = u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX);
    // SAFETY: a plain wait on a handle opened with `SYNCHRONIZE`.
    if unsafe { WaitForSingleObject(handle.0, millis) } == WAIT_OBJECT_0 {
        return Ok(false);
    }
    // SAFETY: the handle was opened with `PROCESS_TERMINATE`.
    unsafe { TerminateProcess(handle.0, 1) }
        .map_err(|err| Error::internal(format!("cannot terminate pid {pid}: {err}")))?;
    // SAFETY: as above.
    let _ = unsafe { WaitForSingleObject(handle.0, 2000) };
    Ok(true)
}

unsafe extern "system" fn post_close(hwnd: HWND, data: LPARAM) -> BOOL {
    let mut pid = 0u32;
    // SAFETY: `data` is the pid `close` passed; posting `WM_CLOSE` does not
    // wait for the window.
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&raw mut pid));
        if pid == *(data.0 as *const u32) {
            let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
    BOOL(1)
}
