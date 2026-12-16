//! macOS provider of guiro: the Accessibility API (AX) for the tree,
//! hit-test, focus and events (batch 13); semantic actions over AX, input
//! through `CGEvent`, window capture through ScreenCaptureKit and the OCR of
//! the OS (Vision) for the vision rung (batch 14).
//!
//! The AX → contracts table (`map`) and the key table (`keys`) are plain
//! data and build on every OS, so their tests run on Linux and Windows too.

// Only the tests use them off macOS.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod keys;
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
mod map;

#[cfg(target_os = "macos")]
mod act;
#[cfg(target_os = "macos")]
mod apps;
#[cfg(target_os = "macos")]
mod ax;
#[cfg(target_os = "macos")]
mod capture;
#[cfg(target_os = "macos")]
mod doctor;
#[cfg(target_os = "macos")]
mod events;
#[cfg(target_os = "macos")]
pub mod helper;
#[cfg(target_os = "macos")]
mod input;
#[cfg(target_os = "macos")]
pub mod ocr;
#[cfg(target_os = "macos")]
mod provider;
#[cfg(target_os = "macos")]
mod stream;

#[cfg(target_os = "macos")]
pub use capture::{
    TopWindow, capture_screen, capture_window, request_screen_recording, screen_recording,
    top_windows,
};
#[cfg(target_os = "macos")]
pub use doctor::{checks as doctor, request as request_accessibility};
#[cfg(target_os = "macos")]
pub use provider::AxProvider;

/// OS input for the vision rung (§8 `input`; `guiro_vision::Screen`): a click
/// at `at`, keys and text into the application under `focus_at`.
///
/// # Errors
/// `permission_denied` without the right to post events or on a locked
/// screen, `usage` for a bad chord.
#[cfg(target_os = "macos")]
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
#[cfg(target_os = "macos")]
pub fn in_front(node: &guiro_core::Node, at: (i32, i32)) -> guiro_core::Result<()> {
    input::in_front(node, at.0, at.1)
}

/// The input path, for `--dry-run`.
#[cfg(target_os = "macos")]
#[must_use]
pub fn input_backend() -> &'static str {
    input::BACKEND
}
