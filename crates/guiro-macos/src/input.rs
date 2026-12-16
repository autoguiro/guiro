//! OS input on macOS (batch 14 task 2): `CGEvent`s posted at the HID tap.
//!
//! - Mouse: points from the top-left of the main display, the coordinates of
//!   AX (§1), so a node's `bounds` centre is where the click lands.
//! - `key`: by position (evdev → `kVK_*`, `keys.rs`), modifiers pressed first
//!   and their flags set on every event of the chord (lumepeer ADR 0108).
//! - `type`: the characters of the text through
//!   `CGEventKeyboardSetUnicodeString` (layout-independent), line breaks and
//!   tabs as their keys. Never for a chord: the string carries no key code.
//!
//! Posting needs the Accessibility permission (`CGPreflightPostEventAccess`):
//! without it macOS drops the events silently, so it is checked first, as is
//! a locked screen, where the events reach the login window.

use std::time::{Duration, Instant};

use guiro_core::{Action, ActionKind, Chord, Error, ErrorCode, MouseButton, Node, Result};
use objc2_core_foundation::CGPoint;
use objc2_core_graphics::{
    CGEvent, CGEventField, CGEventFlags, CGEventTapLocation, CGEventType, CGMouseButton,
    CGPreflightPostEventAccess,
};

use crate::keys::{self, Typed};
use crate::{apps, ax, capture};

/// What `--dry-run` names as the input path.
pub(crate) const BACKEND: &str = "CGEvent";

/// Between the events of one key and the next character: applications read
/// their event queue on the main thread, and a burst of key events reaches
/// them in order, but a field that autocompletes needs a moment per key.
const KEY_PACE: Duration = Duration::from_millis(8);
/// After the pointer moves, before the button: AppKit updates the tracking
/// areas (hover) on the move.
const MOVE_SETTLE: Duration = Duration::from_millis(30);
/// How long an application may take to become the active one.
const FRONT_SETTLE: Duration = Duration::from_millis(500);

/// `click --at`, `type`, `key` (§8 `input`); keys and text go to the
/// application under `focus_at` first, when given (`type --into`, vision).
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
    check()?;
    if let Some(pid) = focus_at.and_then(|(x, y)| activate_at(x, y)) {
        require_front(pid)?;
    }
    match (action.kind, at, chord) {
        (ActionKind::Click, Some((x, y)), _) => click(x, y, action.button, action.count),
        (ActionKind::Key, _, Some(chord)) => press(&chord),
        _ => type_text(action.text.as_deref().unwrap_or_default()),
    }
}

/// Whether macOS will deliver what guiro posts.
pub(crate) fn check() -> Result<()> {
    if !CGPreflightPostEventAccess() {
        return Err(Error::new(
            ErrorCode::PermissionDenied,
            "macOS has not given this process the right to post input events",
        )
        .with_fix(crate::doctor::grant_fix()));
    }
    if crate::doctor::screen_locked() {
        return Err(Error::new(
            ErrorCode::PermissionDenied,
            "the screen is locked: input would reach the login window",
        )
        .with_fix("unlock the Mac (System Settings → Lock Screen keeps it unlocked)"));
    }
    Ok(())
}

fn post(event: Option<objc2_core_foundation::CFRetained<CGEvent>>) -> Result<()> {
    let event = event.ok_or_else(|| Error::internal("CGEvent could not be created"))?;
    CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&event));
    Ok(())
}

/// Moves the pointer to `(x, y)` and clicks `count` times (a double click
/// carries click states 1 and 2, as a real one does).
pub(crate) fn click(x: i32, y: i32, button: MouseButton, count: u32) -> Result<()> {
    check()?;
    let point = CGPoint::new(f64::from(x), f64::from(y));
    let (down, up, which) = match button {
        MouseButton::Left => (
            CGEventType::LeftMouseDown,
            CGEventType::LeftMouseUp,
            CGMouseButton::Left,
        ),
        MouseButton::Right => (
            CGEventType::RightMouseDown,
            CGEventType::RightMouseUp,
            CGMouseButton::Right,
        ),
        MouseButton::Middle => (
            CGEventType::OtherMouseDown,
            CGEventType::OtherMouseUp,
            CGMouseButton::Center,
        ),
    };
    post(CGEvent::new_mouse_event(
        None,
        CGEventType::MouseMoved,
        point,
        CGMouseButton::Left,
    ))?;
    std::thread::sleep(MOVE_SETTLE);
    for state in 1..=i64::from(count.max(1)) {
        for kind in [down, up] {
            let event = CGEvent::new_mouse_event(None, kind, point, which)
                .ok_or_else(|| Error::internal("CGEvent could not be created"))?;
            CGEvent::set_integer_value_field(
                Some(&event),
                CGEventField::MouseEventClickState,
                state,
            );
            CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&event));
        }
    }
    Ok(())
}

fn key_event(code: u16, down: bool, flags: u64) -> Result<()> {
    let event = CGEvent::new_keyboard_event(None, code, down)
        .ok_or_else(|| Error::internal("CGEvent could not be created"))?;
    CGEvent::set_flags(Some(&event), CGEventFlags(flags));
    CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&event));
    Ok(())
}

/// Presses a chord by position: modifiers in order, the key, releases in
/// reverse; each event carries the flags of the modifiers held at it.
pub(crate) fn press(chord: &Chord) -> Result<()> {
    check()?;
    let codes: Vec<(u16, u64)> = chord
        .modifiers
        .iter()
        .chain(std::iter::once(&chord.key))
        .map(|&evdev| {
            keys::key_code(evdev)
                .map(|code| (code, keys::modifier_flag(evdev)))
                .ok_or_else(|| {
                    Error::unsupported(format!("key code {evdev} has no key on a Mac keyboard"))
                        .with_fix("PrintScreen, ScrollLock, Pause, NumLock, Insert, Menu and F21-F24 do not exist on a Mac")
                })
        })
        .collect::<Result<_>>()?;
    let mut flags = 0;
    for &(code, flag) in &codes {
        flags |= flag;
        key_event(code, true, flags)?;
        std::thread::sleep(Duration::from_millis(2));
    }
    for &(code, flag) in codes.iter().rev() {
        key_event(code, false, flags)?;
        flags &= !flag;
        std::thread::sleep(Duration::from_millis(2));
    }
    Ok(())
}

/// Types `text` as characters (`CGEventKeyboardSetUnicodeString` on a key
/// event without flags), line breaks and tabs as their keys.
pub(crate) fn type_text(text: &str) -> Result<()> {
    check()?;
    for item in keys::typed(text) {
        match item {
            Typed::Key(code) => {
                key_event(code, true, 0)?;
                key_event(code, false, 0)?;
            }
            Typed::Text(units) => {
                for down in [true, false] {
                    // Key code 0 is a placeholder: the string replaces it.
                    let event = CGEvent::new_keyboard_event(None, 0, down)
                        .ok_or_else(|| Error::internal("CGEvent could not be created"))?;
                    CGEvent::set_flags(Some(&event), CGEventFlags(0));
                    // SAFETY: `units` lives across the call and its length is
                    // passed with it; the event copies the string.
                    unsafe {
                        CGEvent::keyboard_set_unicode_string(
                            Some(&event),
                            units.len() as _,
                            units.as_ptr(),
                        );
                    }
                    CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&event));
                }
            }
        }
        std::thread::sleep(KEY_PACE);
    }
    Ok(())
}

/// Brings the application whose element is under `(x, y)` forward, with
/// that window raised, so that keys reach it (vision's `type`, `key`).
/// Returns its pid.
pub(crate) fn activate_at(x: i32, y: i32) -> Option<u32> {
    let system = ax::system_wide();
    let element = ax::at_position(&system, x, y).ok()??;
    let pid = ax::pid(&element).ok()?;
    let window = ax::element(&element, "AXWindow").ok().flatten();
    activate(pid, window.as_ref());
    Some(pid)
}

/// The keyboard goes to the active application. macOS answers success to
/// `AXFrontmost` and may still leave another application active (a program
/// started from an SSH shell, macOS 26): the text, a password included, would
/// land there. A menu-bar agent takes keys without being active, so only
/// applications with a Dock icon are held to this.
pub(crate) fn require_front(pid: u32) -> Result<()> {
    let deadline = Instant::now() + FRONT_SETTLE;
    while !ax::is_frontmost(&ax::application(pid)) {
        if Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
            continue;
        }
        // Which one is in front stays unsaid: over SSH NSRunningApplication
        // does not list applications of the desktop session.
        return match apps::running().iter().find(|app| app.pid == pid) {
            Some(target) => Err(Error::unsupported(format!(
                "macOS did not bring {} to the front: the keys would go to another application",
                target.name
            ))
            .with_fix(
                "start the application in the desktop session (`open App.app`): macOS does not \
                 activate a program started from an SSH shell; `guiro do set_value` needs no \
                 keyboard where the element offers it",
            )),
            None => Ok(()),
        };
    }
    Ok(())
}

/// Before a click lands on `node` at `(x, y)`: the window of its process in
/// front of whatever covers that point, else an error — the click would go to
/// the window above and still look done.
pub(crate) fn in_front(node: &Node, x: i32, y: i32) -> Result<()> {
    let Some(pid) = node.pid else {
        return Ok(());
    };
    let front_at = || {
        capture::top_windows()
            .into_iter()
            .find(|window| capture::holds(window, x, y))
            .map(|window| window.pid)
    };
    // A menu or another window above the normal level is in no list of
    // `top_windows`, and a process without a window there has nothing to raise.
    if front_at().is_none_or(|front| front == pid) || capture::window_at(pid, x, y).is_none() {
        return Ok(());
    }
    let window = ax::at_position(&ax::application(pid), x, y)
        .ok()
        .flatten()
        .and_then(|element| ax::element(&element, "AXWindow").ok().flatten());
    activate(pid, window.as_ref());
    let deadline = Instant::now() + FRONT_SETTLE;
    while front_at() != Some(pid) {
        if Instant::now() >= deadline {
            return Err(Error::unsupported(format!(
                "{} is not in front at {x},{y}: another window covers it, and a click there \
                 would go to that window",
                guiro_core::label(node.role, node.name.as_deref())
            ))
            .with_fix(
                "close or move what covers it, then run again; a semantic action (`guiro do \
                 invoke`, `do set_value`) needs no free point",
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

/// `AXFrontmost` on the application and `AXRaise` + `AXMain` on its window.
pub(crate) fn activate(pid: u32, window: Option<&ax::Ax>) {
    let app = ax::application(pid);
    let _ = ax::set_true(&app, "AXFrontmost");
    if let Some(window) = window {
        let _ = ax::perform(window, "AXRaise");
        let _ = ax::set_true(window, "AXMain");
    }
    std::thread::sleep(Duration::from_millis(100));
}
