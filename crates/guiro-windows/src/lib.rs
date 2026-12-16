//! Windows provider of guiro: UI Automation (`CUIAutomation8` on a COM MTA
//! thread) for the tree, hit-test, focus and events (batch 11); actions over
//! UIA patterns, `SendInput`, window capture and the OCR of the OS for the
//! vision rung (batch 12).
//!
//! The ControlType → §2 table (`map`) and the key table (`keys`) are plain
//! data and build on every OS, so their tests run on Linux too.

// Only the tests use them off Windows.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
mod keys;
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
mod map;

#[cfg(target_os = "windows")]
mod act;
#[cfg(target_os = "windows")]
mod capture;
#[cfg(target_os = "windows")]
mod com;
#[cfg(target_os = "windows")]
mod doctor;
#[cfg(target_os = "windows")]
mod events;
#[cfg(target_os = "windows")]
mod input;
#[cfg(target_os = "windows")]
pub mod lifecycle;
#[cfg(target_os = "windows")]
pub mod ocr;
#[cfg(target_os = "windows")]
mod process;
#[cfg(target_os = "windows")]
mod provider;
#[cfg(target_os = "windows")]
mod stream;
#[cfg(target_os = "windows")]
mod uia;

#[cfg(target_os = "windows")]
pub use doctor::{app_query, checks as doctor};
#[cfg(target_os = "windows")]
pub use provider::UiaProvider;

#[cfg(target_os = "windows")]
pub use capture::{TopWindow, capture_screen, capture_window, capture_window_drawn, top_windows};

/// OS input for the vision rung (§8 `input`; `guiro_vision::Screen`): a click
/// at `at`, keys and text into the window under `focus_at`.
///
/// # Errors
/// `permission_denied` when Windows drops the input (UIPI, a locked
/// workstation), `usage` for a bad chord.
#[cfg(target_os = "windows")]
pub fn send_input(
    action: &guiro_core::Action,
    at: Option<(i32, i32)>,
    focus_at: Option<(i32, i32)>,
) -> guiro_core::Result<()> {
    input::send(action, at, focus_at)
}

/// The window of `node` in front of whatever covers `at`, before a click
/// there (the vision rung, §9).
///
/// # Errors
/// `unsupported` when another window still covers the point.
#[cfg(target_os = "windows")]
pub fn in_front(node: &guiro_core::Node, at: (i32, i32)) -> guiro_core::Result<()> {
    input::in_front(node, at.0, at.1)
}

/// The input path, for `--dry-run`.
#[cfg(target_os = "windows")]
#[must_use]
pub fn input_backend() -> &'static str {
    input::BACKEND
}
