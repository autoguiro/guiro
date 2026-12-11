//! `hangui doctor` on macOS (§5, D10): the Accessibility permission (TCC),
//! the running applications and, for one application, whether it has a tree.

use hangui_core::{Check, CheckStatus, Provider};
use objc2_application_services::{AXIsProcessTrustedWithOptions, kAXTrustedCheckOptionPrompt};
use objc2_core_foundation::{CFBoolean, CFDictionary, CFRetained, CFString, CFType};

use crate::apps;
use crate::ax;
use crate::provider::AxProvider;

fn check(name: &str, status: CheckStatus, detail: String, fix: Option<String>) -> Check {
    Check {
        name: name.to_owned(),
        status,
        detail: Some(detail),
        fix,
    }
}

/// Which program macOS asks the permission for: TCC grants it to the
/// "responsible" process — the terminal application, or for an SSH session
/// the SSH server's wrapper.
fn grantee() -> String {
    if std::env::var_os("SSH_CONNECTION").is_some() {
        return "/usr/libexec/sshd-keygen-wrapper (hangui runs over SSH; every SSH login \
                then has the permission)"
            .to_owned();
    }
    match std::env::var("TERM_PROGRAM").as_deref() {
        Ok("Apple_Terminal") => "Terminal".to_owned(),
        Ok("iTerm.app") => "iTerm".to_owned(),
        Ok("vscode") => "Visual Studio Code".to_owned(),
        Ok(other) if !other.is_empty() => other.to_owned(),
        _ => std::env::current_exe().map_or_else(
            |_| "the program that runs hangui".to_owned(),
            |path| path.display().to_string(),
        ),
    }
}

/// The `fix` of `permission_denied` (§6).
pub(crate) fn grant_fix() -> String {
    format!(
        "System Settings → Privacy & Security → Accessibility: switch on the program \
         that starts hangui — {}; `hangui doctor --request` adds it to that list. \
         Start that program anew after switching it on",
        grantee()
    )
}

/// The `fix` of a capture without Screen Recording (§6, batch 14).
pub(crate) fn screen_recording_fix() -> String {
    format!(
        "System Settings → Privacy & Security → Screen & System Audio Recording: switch on \
         the program that starts hangui — {}; `hangui doctor --request` adds it to that \
         list. Start that program anew after switching it on",
        grantee()
    )
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGSessionCopyCurrentDictionary() -> *mut CFDictionary;
}

/// Whether the console session is locked. A locked Mac hides every window
/// from Accessibility: applications answer with their menu bar only
/// (measured on macOS 26 — CGWindowList still lists the windows).
pub(crate) fn screen_locked() -> bool {
    // SAFETY: a Copy function: the dictionary is owned from here.
    let Some(session) = std::ptr::NonNull::new(unsafe { CGSessionCopyCurrentDictionary() }) else {
        return false;
    };
    // SAFETY: a +1 reference to a dictionary of CFString keys.
    let session: CFRetained<CFDictionary<CFString, CFType>> =
        unsafe { CFRetained::cast_unchecked(CFRetained::from_raw(session)) };
    session
        .get(&CFString::from_static_str("CGSSessionScreenIsLocked"))
        .and_then(|value| value.downcast_ref::<CFBoolean>().map(CFBoolean::as_bool))
        .unwrap_or(false)
}

/// Asks macOS for the Accessibility and Screen Recording permissions: the
/// system's prompts, which put the responsible program in both lists.
/// `true` when both are already there.
#[must_use]
pub fn request() -> bool {
    // SAFETY: reading an immutable CF constant.
    let key: &CFString = unsafe { kAXTrustedCheckOptionPrompt };
    let value: &CFType = CFBoolean::new(true);
    let options = CFDictionary::<CFString, CFType>::from_slices(&[key], &[value]);
    // SAFETY: a dictionary with the one documented option.
    let accessibility = unsafe { AXIsProcessTrustedWithOptions(Some(options.as_ref())) };
    let screen = crate::capture::request_screen_recording();
    accessibility && screen
}

/// The Screen Recording line: capture (`screenshot`, the vision rung) needs
/// it; the tree and actions do not.
fn screen_recording_check() -> Check {
    if crate::capture::screen_recording() {
        check(
            "screen_recording",
            CheckStatus::Ok,
            format!("granted ({}): screenshot and vision", grantee()),
            None,
        )
    } else {
        check(
            "screen_recording",
            CheckStatus::Warning,
            "macOS has not given this process Screen Recording: `screenshot` and \
             `--source vision` answer permission_denied (the tree and actions work)"
                .to_owned(),
            Some(screen_recording_fix()),
        )
    }
}

/// Every check; with `app` (a name or a pid), whether that application can be
/// read.
#[must_use]
pub fn checks(app: Option<&str>) -> Vec<Check> {
    let mut out = Vec::new();
    if !ax::trusted() {
        out.push(check(
            "accessibility",
            CheckStatus::Missing,
            "macOS has not given this process the Accessibility permission: \
             no application can be read"
                .to_owned(),
            Some(grant_fix()),
        ));
        return out;
    }
    out.push(check(
        "accessibility",
        CheckStatus::Ok,
        format!("granted ({}): tree, actions and input", grantee()),
        None,
    ));
    out.push(screen_recording_check());
    if screen_locked() {
        out.push(check(
            "session",
            CheckStatus::Warning,
            "the screen is locked: macOS hides application windows from Accessibility, \
             only menu bars can be read"
                .to_owned(),
            Some(
                "unlock the Mac; for unattended runs keep the session unlocked \
                  (System Settings → Lock Screen)"
                    .to_owned(),
            ),
        ));
    }
    let running = apps::running();
    out.push(check(
        "applications",
        CheckStatus::Ok,
        format!("{} running with a Dock icon", running.len()),
        None,
    ));
    let Some(want) = app else {
        return out;
    };
    let found = running.iter().find(|candidate| {
        candidate.name.eq_ignore_ascii_case(want)
            || candidate.pid.to_string() == want
            || candidate.bundle_id.as_deref() == Some(want)
    });
    let Some(found) = found else {
        out.push(check(
            "app",
            CheckStatus::Missing,
            format!("no running application named {want:?}"),
            Some("`hangui apps` lists the names".to_owned()),
        ));
        return out;
    };
    let chromium = apps::is_chromium(found);
    let tree = AxProvider::connect().and_then(|provider| {
        let (handle, node) = provider
            .apps()?
            .into_iter()
            .find(|(_, node)| node.pid == Some(found.pid))
            .ok_or_else(|| hangui_core::Error::stale("the application exited"))?;
        let windows = provider.children(&handle)?.len();
        Ok((node.child_count, windows))
    });
    out.push(match tree {
        Ok((_, windows)) if windows > 0 => check(
            "app",
            CheckStatus::Ok,
            format!(
                "{} (pid {}): {windows} top-level elements{}",
                found.name,
                found.pid,
                if chromium {
                    "; Chromium/Electron, tree switched on"
                } else {
                    ""
                }
            ),
            None,
        ),
        Ok(_) => check(
            "app",
            CheckStatus::Warning,
            format!("{} (pid {}) answers no tree", found.name, found.pid),
            Some(if chromium {
                "Chromium builds its tree a moment after hangui asks: run the command again"
                    .to_owned()
            } else {
                "the application may still be starting, or draws without AppKit accessibility"
                    .to_owned()
            }),
        ),
        Err(err) => check(
            "app",
            CheckStatus::Missing,
            format!("{} (pid {}): {}", found.name, found.pid, err.message),
            err.fix,
        ),
    });
    out
}
