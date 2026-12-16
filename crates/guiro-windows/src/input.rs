//! OS input on Windows (batch 12 task 2): `SendInput` with the mouse in
//! absolute coordinates of the virtual screen, keys by scan code
//! (`keys.rs`), text as characters (`KEYEVENTF_UNICODE`).
//!
//! The coordinates are physical pixels, the same as UIA's `BoundingRectangle`
//! (§1): the provider declares Per-Monitor-V2 before anything else
//! (platform-notes.md, Windows).

use std::time::{Duration, Instant};

use guiro_core::{Action, ActionKind, Bounds, Chord, Error, ErrorCode, MouseButton, Node, Result};
use windows::Win32::Foundation::{GetLastError, HWND, POINT};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, GetKeyboardLayout, HKL, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE,
    KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE,
    KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC_EX, MOUSE_EVENT_FLAGS, MOUSEEVENTF_ABSOLUTE,
    MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP,
    MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK,
    MOUSEINPUT, MapVirtualKeyExW, SendInput, VIRTUAL_KEY, VK_CAPITAL, VkKeyScanExW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GA_ROOT, GUITHREADINFO, GetAncestor, GetForegroundWindow, GetGUIThreadInfo, GetSystemMetrics,
    GetWindowThreadProcessId, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
    SM_YVIRTUALSCREEN, SetCursorPos, SetForegroundWindow, WindowFromPoint,
};

use crate::keys::{self, Stroke, Typed};
use crate::{capture, process};

/// What `--dry-run` names as the input path.
pub(crate) const BACKEND: &str = "SendInput";

/// `click --at`, `type`, `key` (§8 `input`); keys and text go to the window
/// under `focus_at` first, when given (`type --into`, vision's `type`).
pub(crate) fn send(
    action: &Action,
    at: Option<(i32, i32)>,
    focus_at: Option<(i32, i32)>,
) -> Result<()> {
    action.validate()?;
    // Parse before anything moves: a typo must not click first.
    let chord = match action.kind {
        ActionKind::Key => Some(Chord::parse(action.chord.as_deref().unwrap_or_default())?),
        ActionKind::Click if at.is_none() => {
            return Err(Error::usage("`click` needs a position or an element"));
        }
        ActionKind::Click | ActionKind::Type => None,
        other => {
            return Err(Error::usage(format!(
                "`{other}` is a semantic action, not OS input"
            )));
        }
    };
    if let Some((x, y)) = focus_at {
        activate_at(x, y);
    }
    match (action.kind, at, chord) {
        (ActionKind::Click, Some((x, y)), _) => click(x, y, action.button, action.count),
        (ActionKind::Key, _, Some(chord)) => press(&chord),
        _ => type_text(action.text.as_deref().unwrap_or_default()),
    }
}

/// Moves the pointer to `(x, y)` and clicks `count` times.
pub(crate) fn click(x: i32, y: i32, button: MouseButton, count: u32) -> Result<()> {
    check_target(Some((x, y)))?;
    let (dx, dy) = normalized(x, y);
    let absolute = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;
    send_all(&[mouse(absolute, dx, dy)])?;
    // The normalized grid is coarser than a pixel on a wide virtual screen:
    // put the pointer exactly where it was asked.
    if process::cursor().ok() != Some((x, y)) {
        // SAFETY: plain call with screen coordinates.
        let _ = unsafe { SetCursorPos(x, y) };
    }
    let (down, up) = match button {
        MouseButton::Left => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP),
        MouseButton::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP),
        MouseButton::Middle => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP),
    };
    // One batch: a double click must reach the queue inside the system's
    // double-click time, with nothing in between.
    let mut events = Vec::new();
    for _ in 0..count.max(1) {
        events.push(mouse(down, 0, 0));
        events.push(mouse(up, 0, 0));
    }
    send_all(&events)
}

/// Presses a chord: modifiers in order, the key, releases in reverse.
pub(crate) fn press(chord: &Chord) -> Result<()> {
    check_target(None)?;
    let strokes: Vec<Stroke> = chord
        .modifiers
        .iter()
        .chain(std::iter::once(&chord.key))
        .map(|&code| {
            keys::stroke(code).ok_or_else(|| {
                Error::unsupported(format!("key code {code} has no Windows equivalent"))
            })
        })
        .collect::<Result<_>>()?;
    let mut events: Vec<INPUT> = strokes.iter().map(|&s| key(s, false)).collect();
    events.extend(strokes.iter().rev().map(|&s| key(s, true)));
    send_all(&events)
}

/// Pause after a key of `type`: Windows 11 Notepad drops keys sent 2 ms apart
/// (10 of 12 texts lost some), none at 10 ms (platform-notes.md).
const KEY_PACE: Duration = Duration::from_millis(10);
/// Pause after a `VK_PACKET` character: an application reads the character
/// of a packet from its thread's input state when it translates the message,
/// so packets that queue up while it is busy all come out as the last one
/// (Windows 11 Notepad: "ab cd" typed at once gives "ab dd"; 15 ms apart
/// was enough there, platform-notes.md).
const PACKET_PACE: Duration = Duration::from_millis(25);

/// Types `text`: a character the keyboard layout of the foreground window
/// has goes as its key (scan code, with Shift), any other as a
/// `KEYEVENTF_UNICODE` packet; line breaks and tabs as their keys.
pub(crate) fn type_text(text: &str) -> Result<()> {
    check_target(None)?;
    let layout = Layout::of_foreground();
    for item in keys::typed(text) {
        let (events, pace) = match item {
            Typed::Skip => continue,
            Typed::Key(stroke) => (vec![key(stroke, false), key(stroke, true)], KEY_PACE),
            Typed::Unit(unit) => match layout.strokes(unit) {
                Some(events) => (events, KEY_PACE),
                None => (vec![unicode(unit, false), unicode(unit, true)], PACKET_PACE),
            },
        };
        send_all(&events)?;
        std::thread::sleep(pace);
    }
    Ok(())
}

/// The keyboard layout of the thread that gets the keys, and Caps Lock.
struct Layout {
    hkl: HKL,
    caps: bool,
}

impl Layout {
    fn of_foreground() -> Self {
        // SAFETY: plain queries about the foreground window and key state.
        unsafe {
            let mut thread = GetWindowThreadProcessId(GetForegroundWindow(), None);
            // The keys go to the focused control, and a layout belongs to its
            // thread: Windows 11 Notepad's frame thread answers with a layout
            // the user left long ago (Spanish) while its editor's thread has
            // the one in use (Russian), so "Hello" came out as "Руддщ".
            let mut info = GUITHREADINFO {
                cbSize: u32::try_from(std::mem::size_of::<GUITHREADINFO>()).unwrap_or(72),
                ..Default::default()
            };
            if GetGUIThreadInfo(thread, &raw mut info).is_ok() && !info.hwndFocus.is_invalid() {
                thread = GetWindowThreadProcessId(info.hwndFocus, None);
            }
            Self {
                hkl: GetKeyboardLayout(thread),
                caps: GetKeyState(i32::from(VK_CAPITAL.0)) & 1 != 0,
            }
        }
    }

    /// The key events that type `unit` on this layout: the key alone or with
    /// Shift. `None` for a character the layout lacks or reaches only with
    /// Ctrl/Alt (AltGr), and for surrogates.
    fn strokes(&self, unit: u16) -> Option<Vec<INPUT>> {
        let ch = char::from_u32(u32::from(unit))?;
        // SAFETY: layout queries by value.
        let found = unsafe { VkKeyScanExW(unit, self.hkl) };
        if found == -1 {
            return None;
        }
        let [vk, mods] = found.to_le_bytes();
        let mut shift = match mods {
            0 => false,
            1 => true,
            _ => return None,
        };
        // Caps Lock flips Shift for letters (layouts with CAPLOK do so).
        if self.caps && ch.is_alphabetic() {
            shift = !shift;
        }
        // SAFETY: layout query by value.
        let scan = unsafe { MapVirtualKeyExW(u32::from(vk), MAPVK_VK_TO_VSC_EX, Some(self.hkl)) };
        let code = u16::try_from(scan & 0xFF).ok().filter(|&c| c != 0)?;
        let stroke = Stroke::Scan {
            code,
            extended: scan & 0xFF00 == 0xE000,
        };
        let shift_key = Stroke::Scan {
            code: 0x2A,
            extended: false,
        };
        let mut events = Vec::with_capacity(4);
        if shift {
            events.push(key(shift_key, false));
        }
        events.push(key(stroke, false));
        events.push(key(stroke, true));
        if shift {
            events.push(key(shift_key, true));
        }
        Some(events)
    }
}

/// Brings the window under `(x, y)` to the foreground, so the keys go there
/// (Linux: `activate_at`). Windows lets only the foreground process move the
/// foreground; a press of Alt first is what it accepts as user intent.
pub(crate) fn activate_at(x: i32, y: i32) {
    activate(root_at(x, y));
}

/// The top-level window that gets a click at `(x, y)`.
fn root_at(x: i32, y: i32) -> HWND {
    // SAFETY: window lookups by point and handle; no pointers kept.
    unsafe { GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT) }
}

/// The application a top-level window belongs to: for a UWP frame, the one
/// inside it, as in `capture::top_windows`.
fn owner_of(window: HWND) -> u32 {
    let mut pid = 0u32;
    // SAFETY: `pid` is written by the call.
    unsafe { GetWindowThreadProcessId(window, Some(&raw mut pid)) };
    if process::exe_name(pid).as_deref() != Some("ApplicationFrameHost") {
        return pid;
    }
    process::uwp_app(window, pid).unwrap_or(pid)
}

/// How long a window may take to come in front of the others.
const FRONT_SETTLE: Duration = Duration::from_millis(1000);

/// Before input lands on `node` at `(x, y)`: the window of its process in
/// front of whatever covers that point, else an error — the input would go to
/// the window above and still look done.
pub(crate) fn in_front(node: &Node, x: i32, y: i32) -> Result<()> {
    let Some(pid) = node.pid else {
        return Ok(());
    };
    let reaches = || owner_of(root_at(x, y)) == pid;
    if reaches() {
        return Ok(());
    }
    // No window of that process there: an element another process draws (a
    // host with embedded windows). Nothing to decide.
    let Some(own) = capture::top_windows()
        .into_iter()
        .find(|window| window.pid == pid && holds(window.rect, x, y))
    else {
        return Ok(());
    };
    activate(HWND(own.id as *mut core::ffi::c_void));
    let deadline = Instant::now() + FRONT_SETTLE;
    while !reaches() {
        if Instant::now() >= deadline {
            return Err(Error::unsupported(format!(
                "{} is not in front at {x},{y}: another window covers it, and input there \
                 would go to that window",
                guiro_core::label(node.role, node.name.as_deref())
            ))
            .with_fix(
                "close or move what covers it, then run again; a semantic action (`guiro do \
                 invoke`, `do set_value`) needs no free point",
            ));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

fn holds(rect: Bounds, x: i32, y: i32) -> bool {
    x >= rect.x && y >= rect.y && x < rect.x + rect.w && y < rect.y + rect.h
}

fn activate(window: HWND) {
    // SAFETY: calls on a window handle that may have died; each fails then.
    unsafe {
        if window.is_invalid() || GetForegroundWindow() == window {
            return;
        }
        if !SetForegroundWindow(window).as_bool() {
            let alt = Stroke::Scan {
                code: 0x38,
                extended: false,
            };
            let _ = send_all(&[key(alt, false), key(alt, true)]);
            let _ = SetForegroundWindow(window);
        }
    }
    // Let the activation reach the window before the keys do.
    std::thread::sleep(Duration::from_millis(50));
}

/// UIPI drops input aimed at a more privileged window without a word
/// (platform-notes.md, Windows): refuse it here instead of reporting "ok".
fn check_target(at: Option<(i32, i32)>) -> Result<()> {
    // SAFETY: window lookups; no pointers kept.
    let window: HWND = unsafe {
        match at {
            Some((x, y)) => GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT),
            None => GetForegroundWindow(),
        }
    };
    if window.is_invalid() {
        return Ok(());
    }
    let mut pid = 0u32;
    // SAFETY: `pid` is written by the call.
    unsafe { GetWindowThreadProcessId(window, Some(&raw mut pid)) };
    if pid == 0 {
        return Ok(());
    }
    match process::elevated_above_us(pid, process::integrity(None)) {
        None => Ok(()),
        Some(level) => {
            let name = process::exe_name(pid).unwrap_or_else(|| format!("pid {pid}"));
            Err(Error::new(
                ErrorCode::PermissionDenied,
                format!(
                    "{name} runs at {level} integrity: Windows drops input sent to it from \
                     this process"
                ),
            )
            .with_fix(process::ELEVATION_FIX))
        }
    }
}

fn send_all(events: &[INPUT]) -> Result<()> {
    if events.is_empty() {
        return Ok(());
    }
    let size = i32::try_from(std::mem::size_of::<INPUT>()).unwrap_or(i32::MAX);
    // SAFETY: `events` are fully initialized INPUT structures.
    let sent = unsafe { SendInput(events, size) };
    if usize::try_from(sent).unwrap_or(0) == events.len() {
        return Ok(());
    }
    // SAFETY: reads this thread's last error.
    let err = unsafe { GetLastError() };
    Err(Error::new(
        ErrorCode::PermissionDenied,
        format!(
            "SendInput delivered {sent} of {} events ({err:?})",
            events.len()
        ),
    )
    .with_fix(
        "Windows blocks synthetic input while the workstation is locked or a secure desktop \
         (UAC, Ctrl+Alt+Del) is shown: unlock it and retry",
    ))
}

/// Screen pixel → the 0..65535 grid of `MOUSEEVENTF_ABSOLUTE` over the whole
/// virtual screen. Windows maps `n` back to `n * width / 65536`, so the
/// rounding here is upwards.
fn normalized(x: i32, y: i32) -> (i32, i32) {
    // SAFETY: plain metric queries.
    let (left, top, width, height) = unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1),
            GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1),
        )
    };
    (grid(x - left, width), grid(y - top, height))
}

fn grid(offset: i32, size: i32) -> i32 {
    let offset = i64::from(offset.clamp(0, size - 1));
    let size = i64::from(size);
    i32::try_from((offset * 65_536 + size - 1) / size).unwrap_or(65_535)
}

fn mouse(flags: MOUSE_EVENT_FLAGS, dx: i32, dy: i32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn key(stroke: Stroke, up: bool) -> INPUT {
    let (vk, scan, mut flags) = match stroke {
        Stroke::Scan { code, extended } => {
            let mut flags = KEYEVENTF_SCANCODE;
            if extended {
                flags |= KEYEVENTF_EXTENDEDKEY;
            }
            (0, code, flags)
        }
        Stroke::Vk(vk) => (vk, 0, KEYBD_EVENT_FLAGS(0)),
    };
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    keyboard(vk, scan, flags)
}

fn unicode(unit: u16, up: bool) -> INPUT {
    let mut flags = KEYEVENTF_UNICODE;
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    keyboard(0, unit, flags)
}

fn keyboard(vk: u16, scan: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk),
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grid_lands_on_the_pixel_asked_for() {
        for size in [1920, 2560, 3840, 5760, 7] {
            for offset in [0, 1, size / 2, size - 1] {
                let n = i64::from(grid(offset, size));
                assert!(n <= 65_535, "{offset}/{size}");
                assert_eq!(
                    n * i64::from(size) / 65_536,
                    i64::from(offset),
                    "{offset}/{size}"
                );
            }
        }
    }
}
