//! Windows, pixels and input for the `vision` rung (batch 07): what batch 06
//! built for `screenshot` and `click --at`, offered without a tree.

use guiro_core::{Action, Bounds, Image, Node, Result};

use crate::capture::{self, X11Capture};

/// A top-level X11 (or XWayland) window with a pid, where it is on the screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TopWindow {
    pub id: u32,
    pub pid: u32,
    /// `WM_CLASS` (the class part), else the process name.
    pub app: String,
    pub title: String,
    pub rect: Bounds,
}

/// Top-level windows that carry `_NET_WM_PID`, as the X server sees them.
///
/// # Errors
/// `unsupported` without an X server (a native Wayland session has no
/// window list to read pixels from).
pub fn top_windows() -> Result<Vec<TopWindow>> {
    let x11 = X11Capture::connect()?;
    Ok(x11
        .windows()
        .into_iter()
        .map(|window| TopWindow {
            app: if window.class.is_empty() {
                capture::process_name(window.pid).unwrap_or_default()
            } else {
                window.class
            },
            id: window.id,
            pid: window.pid,
            title: window.name,
            rect: window.rect,
        })
        .collect())
}

/// The pixels of one window (`GetImage`, no consent needed: batch 00).
///
/// # Errors
/// `stale` when the window is gone, `unsupported` when it is not shown.
pub fn capture_window(id: u32) -> Result<Image> {
    X11Capture::connect()?.window(id)
}

/// OS input (batch 06): a click at `at` in screen coordinates; keys and text
/// go to the window under `focus_at` first.
///
/// # Errors
/// What the input backend reports (portal refused, no X server).
pub fn send_input(
    action: &Action,
    at: Option<(i32, i32)>,
    focus_at: Option<(i32, i32)>,
) -> Result<()> {
    crate::desktop::input_into(action, at, focus_at)
}

/// The window of `node` in front of whatever covers `at`, before a click
/// there (the vision rung, §9).
///
/// # Errors
/// `unsupported` when another window still covers the point.
pub fn in_front(node: &Node, at: (i32, i32)) -> Result<()> {
    crate::desktop::in_front(node, at.0, at.1)
}

/// The input path of this session, for `--dry-run`.
#[must_use]
pub fn input_backend() -> &'static str {
    crate::desktop::backend_name()
}
