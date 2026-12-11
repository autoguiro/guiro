//! `hangui doctor [<app>]`, the CDP rung: which applications have a DevTools
//! port, and whether `<app>` is Chromium/Electron — then its web content has
//! a tree only over CDP (or over AT-SPI with `--force-renderer-accessibility`).

use std::path::{Path, PathBuf};

use hangui_core::{Check, CheckStatus};

use crate::registry;

/// Chromium and Electron ship their resources next to the binary; Firefox
/// and other browsers do not have these files.
#[must_use]
pub fn is_chromium(exe: &Path) -> bool {
    let Some(dir) = exe.parent() else {
        return false;
    };
    dir.join("resources.pak").is_file()
        && (dir.join("v8_context_snapshot.bin").is_file()
            || dir.join("snapshot_blob.bin").is_file())
}

/// Running processes as (pid, executable).
#[cfg(target_os = "linux")]
fn processes() -> Vec<(u32, PathBuf)> {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let pid: u32 = entry.file_name().to_string_lossy().parse().ok()?;
            let exe = std::fs::read_link(entry.path().join("exe")).ok()?;
            Some((pid, exe))
        })
        .collect()
}

#[cfg(not(target_os = "linux"))]
fn processes() -> Vec<(u32, PathBuf)> {
    Vec::new()
}

/// The executable `app` names — a path, a running process with that file
/// name, or a program in `PATH` (symlinks resolved: `/usr/bin/chromium` is
/// often a script or a link) — with the pids that run it.
fn executable(app: &str) -> Option<(PathBuf, Vec<u32>)> {
    let running = processes();
    let pids_of = |exe: &Path| -> Vec<u32> {
        running
            .iter()
            .filter(|(_, path)| path == exe)
            .map(|(pid, _)| *pid)
            .collect()
    };
    let path = Path::new(app);
    if (app.contains('/') || app.contains('\\')) && path.is_file() {
        let exe = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        let pids = pids_of(&exe);
        return Some((exe, pids));
    }
    if let Ok(pid) = app.parse::<u32>()
        && let Some((_, exe)) = running.iter().find(|(p, _)| *p == pid)
    {
        return Some((exe.clone(), vec![pid]));
    }
    if let Some((_, exe)) = running.iter().find(|(_, exe)| {
        exe.file_name()
            .is_some_and(|name| name.to_string_lossy().eq_ignore_ascii_case(app))
    }) {
        let exe = exe.clone();
        let pids = pids_of(&exe);
        return Some((exe, pids));
    }
    let found = std::env::var_os("PATH")
        .into_iter()
        .flat_map(|paths| std::env::split_paths(&paths).collect::<Vec<_>>())
        .map(|dir| dir.join(app))
        .find(|candidate| candidate.is_file())?;
    let exe = found.canonicalize().unwrap_or(found);
    let pids = pids_of(&exe);
    Some((exe, pids))
}

fn check(status: CheckStatus, detail: String, fix: Option<String>) -> Check {
    Check {
        name: "cdp".to_owned(),
        status,
        detail: Some(detail),
        fix,
    }
}

/// The CDP lines of `doctor`.
#[must_use]
pub fn doctor(app: Option<&str>) -> Vec<Check> {
    let endpoints = registry::endpoints();
    let Some(app) = app else {
        let detail = if endpoints.is_empty() {
            "cdp: no application started with `hangui launch --cdp`".to_owned()
        } else {
            format!(
                "cdp: {}",
                endpoints
                    .iter()
                    .map(|e| format!("{} (pid {}, port {})", e.app, e.pid, e.port))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        return vec![check(CheckStatus::Ok, detail, None)];
    };
    let wanted = app.to_lowercase();
    if let Some(endpoint) = endpoints.iter().find(|e| {
        e.app.to_lowercase() == wanted
            || e.pid.to_string() == wanted
            || e.program.to_lowercase() == wanted
    }) {
        return vec![check(
            CheckStatus::Ok,
            format!(
                "cdp: connected — {} (pid {}) listens for DevTools on port {}",
                endpoint.app, endpoint.pid, endpoint.port
            ),
            None,
        )];
    }
    let Some((exe, pids)) = executable(app) else {
        return Vec::new();
    };
    if !is_chromium(&exe) {
        return Vec::new();
    }
    if let Some(endpoint) = endpoints.iter().find(|e| pids.contains(&e.pid)) {
        return vec![check(
            CheckStatus::Ok,
            format!(
                "cdp: connected — pid {} listens for DevTools on port {}",
                endpoint.pid, endpoint.port
            ),
            None,
        )];
    }
    vec![check(
        CheckStatus::Warning,
        format!(
            "cdp: {} is Chromium/Electron; without CDP its web content has a tree only \
             with `--force-renderer-accessibility` (AT-SPI)",
            exe.display()
        ),
        Some(format!(
            "hangui launch --cdp -- {} (close a running instance first, or add \
             --user-data-dir=<dir>: a second instance hands over to the first and exits)",
            exe.display()
        )),
    )]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chromium_is_known_by_the_files_next_to_it() {
        let dir = std::env::temp_dir().join(format!("hangui-cdp-doc-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("code");
        std::fs::write(&exe, "").unwrap();
        assert!(!is_chromium(&exe));
        std::fs::write(dir.join("resources.pak"), "").unwrap();
        assert!(!is_chromium(&exe));
        std::fs::write(dir.join("v8_context_snapshot.bin"), "").unwrap();
        assert!(is_chromium(&exe));
        let lines = doctor(Some(&exe.display().to_string()));
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].status, CheckStatus::Warning);
        assert!(lines[0].fix.as_deref().unwrap().contains("launch --cdp"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
