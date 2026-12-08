//! Win32 facts about processes and windows that UIA does not give: the
//! executable name, the integrity level (UIPI), the process behind a UWP
//! frame, DPI awareness and the pointer.

use std::path::Path;

use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, POINT};
use windows::Win32::Security::{
    GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TOKEN_MANDATORY_LABEL,
    TOKEN_QUERY, TokenIntegrityLevel,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::HiDpi::{
    AreDpiAwarenessContextsEqual, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    GetDpiAwarenessContextForProcess, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GW_OWNER, GetClassNameW, GetCursorPos, GetWindow,
    GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
};
use windows::core::{BOOL, PWSTR};

/// `fix` of every UIPI refusal (platform-notes.md, Windows).
pub(crate) const ELEVATION_FIX: &str = "Windows does not let a process read the windows of a \
     more privileged one (UIPI): run hangui from an elevated terminal (Run as administrator), \
     or start the application without elevation";

/// Mandatory integrity levels (`SECURITY_MANDATORY_*_RID`).
pub(crate) const MEDIUM: u32 = 0x2000;
pub(crate) const HIGH: u32 = 0x3000;

pub(crate) fn level_name(rid: u32) -> &'static str {
    match rid {
        0..0x1000 => "untrusted",
        0x1000..0x2000 => "low",
        0x2000..0x3000 => "medium",
        0x3000..0x4000 => "high",
        _ => "system",
    }
}

/// Owned process handle.
struct Process(HANDLE);

impl Process {
    fn open(pid: u32) -> Option<Self> {
        // SAFETY: plain query-only open; the handle is closed in `Drop`.
        unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }
            .ok()
            .map(Self)
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        // SAFETY: the handle came from `OpenProcess` and is closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// File stem of the process image (`notepad` for `C:\Windows\notepad.exe`).
pub(crate) fn exe_name(pid: u32) -> Option<String> {
    let process = Process::open(pid)?;
    let mut buffer = [0u16; 1024];
    let mut len = u32::try_from(buffer.len()).ok()?;
    // SAFETY: `buffer` holds `len` UTF-16 units; the call writes at most that.
    unsafe {
        QueryFullProcessImageNameW(
            process.0,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &raw mut len,
        )
    }
    .ok()?;
    let path = String::from_utf16_lossy(&buffer[..usize::try_from(len).ok()?]);
    Path::new(&path)
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
}

/// Integrity level of a process, or of this one with `None`. `None` back
/// when the OS will not show the token, which for a process with windows on
/// this desktop means it runs above us.
pub(crate) fn integrity(pid: Option<u32>) -> Option<u32> {
    let owned;
    let process = match pid {
        Some(pid) => {
            owned = Process::open(pid)?;
            owned.0
        }
        // SAFETY: the pseudo-handle of this process needs no closing.
        None => unsafe { GetCurrentProcess() },
    };
    let mut token = HANDLE::default();
    // SAFETY: `token` receives a handle that is closed below.
    unsafe { OpenProcessToken(process, TOKEN_QUERY, &raw mut token) }.ok()?;
    let token = Process(token);
    let mut buffer = [0u64; 16];
    let mut len = 0u32;
    // SAFETY: the buffer is 128 bytes, aligned for TOKEN_MANDATORY_LABEL, and
    // its size is passed; a label with its SID needs about 32.
    let rid = unsafe {
        GetTokenInformation(
            token.0,
            TokenIntegrityLevel,
            Some(buffer.as_mut_ptr().cast()),
            u32::try_from(std::mem::size_of_val(&buffer)).ok()?,
            &raw mut len,
        )
        .ok()?;
        let label = &*buffer.as_ptr().cast::<TOKEN_MANDATORY_LABEL>();
        let sid = label.Label.Sid;
        let count = *GetSidSubAuthorityCount(sid);
        *GetSidSubAuthority(sid, u32::from(count.checked_sub(1)?))
    };
    Some(rid)
}

/// What UIPI makes of `pid`, seen from this process: `Some(level)` when it
/// runs above us and its windows cannot be read, `None` when it can be.
pub(crate) fn elevated_above_us(pid: u32, ours: Option<u32>) -> Option<&'static str> {
    let ours = ours.unwrap_or(MEDIUM);
    match integrity(Some(pid)) {
        Some(theirs) if theirs > ours => Some(level_name(theirs)),
        Some(_) => None,
        // An elevated hangui can open any token on its desktop; a token it
        // cannot open belongs to a process above it.
        None if ours < HIGH => Some("high"),
        None => None,
    }
}

/// UWP windows are frames of `ApplicationFrameHost`; the application itself
/// is the process of the `CoreWindow` inside. `None` when the frame has none
/// (a suspended app) or it is the frame's own process.
pub(crate) fn uwp_app(frame: HWND, frame_pid: u32) -> Option<u32> {
    let mut found: (u32, u32) = (frame_pid, 0);
    // SAFETY: the callback only reads window facts and writes `found`, which
    // outlives the synchronous enumeration.
    unsafe {
        let _ = EnumChildWindows(
            Some(frame),
            Some(core_window),
            LPARAM(std::ptr::addr_of_mut!(found) as isize),
        );
    }
    (found.1 != 0 && found.1 != frame_pid).then_some(found.1)
}

unsafe extern "system" fn core_window(hwnd: HWND, data: LPARAM) -> BOOL {
    let mut class = [0u16; 64];
    // SAFETY: `class` holds 64 units, the length passed.
    let len = unsafe { GetClassNameW(hwnd, &mut class) };
    let len = usize::try_from(len).unwrap_or(0);
    if String::from_utf16_lossy(&class[..len]) != "Windows.UI.Core.CoreWindow" {
        return BOOL(1);
    }
    let mut pid = 0u32;
    // SAFETY: `data` is the `(frame_pid, found_pid)` pair `uwp_app` passed.
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&raw mut pid));
        let found = &mut *(data.0 as *mut (u32, u32));
        if pid != found.0 {
            found.1 = pid;
            return BOOL(0);
        }
    }
    BOOL(1)
}

/// Visible titled top-level windows as Win32 sees them: (pid, title), in
/// z-order. UIA leaves out the windows of processes above our integrity
/// level (measured with Task Manager); this is how they are still listed.
pub(crate) fn visible_windows() -> Vec<(u32, String)> {
    let mut found: Vec<(u32, String)> = Vec::new();
    // SAFETY: the callback writes only `found`, which outlives the
    // synchronous enumeration.
    unsafe {
        let _ = EnumWindows(
            Some(visible_window),
            LPARAM(std::ptr::addr_of_mut!(found) as isize),
        );
    }
    found
}

unsafe extern "system" fn visible_window(hwnd: HWND, data: LPARAM) -> BOOL {
    // SAFETY: plain window queries; `data` is the vector `visible_windows`
    // passed.
    unsafe {
        if !IsWindowVisible(hwnd).as_bool()
            || !GetWindow(hwnd, GW_OWNER).unwrap_or_default().is_invalid()
        {
            return BOOL(1);
        }
        let mut title = [0u16; 512];
        let len = usize::try_from(GetWindowTextW(hwnd, &mut title)).unwrap_or(0);
        if len == 0 {
            return BOOL(1);
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&raw mut pid));
        let found = &mut *(data.0 as *mut Vec<(u32, String)>);
        found.push((pid, String::from_utf16_lossy(&title[..len])));
    }
    BOOL(1)
}

/// Per-Monitor-V2:`BoundingRectangle`, `ElementFromPoint` and the pointer
/// then all speak physical pixels (§1). Fails harmlessly when a manifest or an
/// earlier call already set the awareness.
pub(crate) fn declare_dpi_awareness() {
    // SAFETY: process-wide setting with no pointers involved.
    let _ = unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
}

pub(crate) fn is_per_monitor_v2() -> bool {
    // SAFETY: queries on this process's pseudo-handle.
    unsafe {
        let context = GetDpiAwarenessContextForProcess(GetCurrentProcess());
        AreDpiAwarenessContextsEqual(context, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).as_bool()
    }
}

/// Pointer position in physical pixels (same coordinates as `at_point`).
pub(crate) fn cursor() -> windows::core::Result<(i32, i32)> {
    let mut point = POINT::default();
    // SAFETY: `point` is written by the call.
    unsafe { GetCursorPos(&raw mut point) }?;
    Ok((point.x, point.y))
}
