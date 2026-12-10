//! Running applications: processes with the regular activation policy (a
//! Dock icon and menus), as batch 13 asks.
//!
//! `NSWorkspace.runningApplications` is not used: it is updated through the
//! main thread's run loop, which `hangui serve`/`mcp` never run, so in a
//! long-lived process the list froze at its first read (measured on macOS 26:
//! Calculator started under `serve` never appeared). Instead every call lists
//! the pids (`proc_listallpids`) and asks `NSRunningApplication` for each.

use std::path::PathBuf;

use objc2_app_kit::{NSApplicationActivationPolicy, NSRunningApplication};

#[derive(Debug, Clone)]
pub(crate) struct Running {
    pub pid: u32,
    pub name: String,
    pub bundle_id: Option<String>,
    pub bundle: Option<PathBuf>,
}

fn describe(app: &NSRunningApplication) -> Option<Running> {
    let pid = u32::try_from(app.processIdentifier()).ok()?;
    let bundle = app
        .bundleURL()
        .and_then(|url| url.path())
        .map(|path| PathBuf::from(path.to_string()));
    let name = app
        .localizedName()
        .map(|name| name.to_string())
        .or_else(|| {
            bundle
                .as_ref()
                .and_then(|b| b.file_stem())
                .map(|s| s.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| format!("pid {pid}"));
    Some(Running {
        pid,
        name,
        bundle_id: app.bundleIdentifier().map(|id| id.to_string()),
        bundle,
    })
}

/// Every pid of this machine, ascending (≈ launch order).
fn pids() -> Vec<libc::pid_t> {
    // SAFETY: a null buffer asks for the count only.
    let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    let Ok(count) = usize::try_from(count) else {
        return Vec::new();
    };
    // Room for processes started between the two calls.
    let mut pids: Vec<libc::pid_t> = vec![0; count + 64];
    let bytes = i32::try_from(pids.len() * std::mem::size_of::<libc::pid_t>()).unwrap_or(i32::MAX);
    // SAFETY: the buffer holds `bytes` bytes.
    let got = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
    pids.truncate(usize::try_from(got).unwrap_or(0));
    pids.retain(|pid| *pid > 0);
    pids.sort_unstable();
    pids
}

/// Applications with a Dock icon, in launch order.
pub(crate) fn running() -> Vec<Running> {
    objc2::rc::autoreleasepool(|_| {
        pids()
            .into_iter()
            .filter_map(NSRunningApplication::runningApplicationWithProcessIdentifier)
            .filter(|app| {
                app.activationPolicy() == NSApplicationActivationPolicy::Regular
                    && !app.isTerminated()
            })
            .filter_map(|app| describe(&app))
            .collect()
    })
}

/// One process, whatever its activation policy (a menu-bar agent can own
/// the element under the pointer).
pub(crate) fn by_pid(pid: u32) -> Option<Running> {
    let pid_t = libc::pid_t::try_from(pid).ok()?;
    objc2::rc::autoreleasepool(|_| {
        NSRunningApplication::runningApplicationWithProcessIdentifier(pid_t)
            .and_then(|app| describe(&app))
    })
}

/// Chromium-based: Chrome, Edge, Electron apps. They build their AX tree only
/// when an assistive client asks for it (batch 13 task 7).
pub(crate) fn is_chromium(app: &Running) -> bool {
    let Some(bundle) = &app.bundle else {
        return false;
    };
    let Ok(entries) = std::fs::read_dir(bundle.join("Contents/Frameworks")) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let name = entry.file_name().to_string_lossy().into_owned();
        name.starts_with("Electron Framework")
            || (name.ends_with(" Framework.framework")
                && (name.contains("Chrome") || name.contains("Chromium") || name.contains("Edge")))
    })
}
