//! `guiro doctor [<app>]`, the probe rung (batch 05 task 6): which Qt the
//! application runs on, whether that Qt can publish an AT-SPI tree at all,
//! and whether a probe can go in — or is in already.

use std::path::{Path, PathBuf};

use guiro_core::{Check, CheckStatus};

use crate::builds::{find_build, probe_dirs};
use crate::detect::{Detected, detect_qt};

fn check(name: &str, status: CheckStatus, detail: String, fix: Option<String>) -> Check {
    Check {
        name: name.to_owned(),
        status,
        detail: Some(detail),
        fix,
    }
}

/// Running processes as (pid, executable): `/proc/<pid>/exe`.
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

/// Running processes as (pid, executable): a process snapshot, each image
/// path read with `QueryFullProcessImageNameW` (batch 12).
#[cfg(target_os = "windows")]
fn processes() -> Vec<(u32, PathBuf)> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    use windows::core::PWSTR;

    let mut out = Vec::new();
    // SAFETY: a process snapshot walked and closed; each process handle is
    // query-only and closed; `buffer` holds `len` units.
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return out;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: u32::try_from(std::mem::size_of::<PROCESSENTRY32W>()).unwrap_or(0),
            ..Default::default()
        };
        let mut more = Process32FirstW(snapshot, &raw mut entry).is_ok();
        while more {
            let pid = entry.th32ProcessID;
            if let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                let mut buffer = [0u16; 1024];
                let mut len = 1024u32;
                if QueryFullProcessImageNameW(
                    process,
                    PROCESS_NAME_WIN32,
                    PWSTR(buffer.as_mut_ptr()),
                    &raw mut len,
                )
                .is_ok()
                {
                    let path = String::from_utf16_lossy(&buffer[..len as usize]);
                    out.push((pid, PathBuf::from(path)));
                }
                let _ = CloseHandle(process);
            }
            more = Process32NextW(snapshot, &raw mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
    }
    out
}

/// Running processes as (pid, executable): `proc_listallpids` and
/// `proc_pidpath` (batch 14).
#[cfg(target_os = "macos")]
fn processes() -> Vec<(u32, PathBuf)> {
    use std::os::unix::ffi::OsStrExt;

    let mut pids = vec![0i32; 4096];
    let bytes = i32::try_from(pids.len() * std::mem::size_of::<i32>()).unwrap_or(i32::MAX);
    // SAFETY: `pids` holds `bytes` bytes.
    let count = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
    let count = usize::try_from(count).unwrap_or(0).min(pids.len());
    pids[..count]
        .iter()
        .filter_map(|&pid| {
            let mut buffer = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
            // SAFETY: `buffer` holds as many bytes as passed.
            let len = unsafe {
                libc::proc_pidpath(
                    pid,
                    buffer.as_mut_ptr().cast(),
                    u32::try_from(buffer.len()).unwrap_or(0),
                )
            };
            let len = usize::try_from(len).ok().filter(|len| *len > 0)?;
            let path = PathBuf::from(std::ffi::OsStr::from_bytes(&buffer[..len]));
            Some((u32::try_from(pid).ok()?, path))
        })
        .collect()
}

#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
fn processes() -> Vec<(u32, PathBuf)> {
    Vec::new()
}

/// macOS (batch 14 task 5): whether dyld will insert the probe into `exe`
/// at all; when it will not, the a11y and vision rungs are what is left.
fn injection_check(exe: &Path) -> Option<Check> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    Some(match crate::detect::injection_blocker(exe) {
        Some(why) => check(
            "injection",
            CheckStatus::Warning,
            format!("probe: cannot go in — {why}"),
            Some(
                "read it through Accessibility (`guiro tree`) and its pixels \
                 (`guiro tree --source vision`)"
                    .to_owned(),
            ),
        ),
        None => check(
            "injection",
            CheckStatus::Ok,
            "probe: no hardened runtime, dyld accepts DYLD_INSERT_LIBRARIES".to_owned(),
            None,
        ),
    })
}

/// The executable `app` names: a path, a running process with that file
/// name, or a program in `PATH`; with the pids that run it.
fn executable(app: &str) -> Option<(PathBuf, Vec<u32>)> {
    let running = processes();
    let pids_of = |exe: &Path| -> Vec<u32> {
        running
            .iter()
            .filter(|(_, path)| path == exe)
            .map(|(pid, _)| *pid)
            .collect()
    };
    let bundle;
    let mut path = Path::new(app);
    if cfg!(target_os = "macos")
        && path.is_dir()
        && path.extension().is_some_and(|ext| ext == "app")
        && let Some(stem) = path.file_stem()
    {
        bundle = path.join("Contents").join("MacOS").join(stem);
        path = &bundle;
    }
    if (app.contains('/') || app.contains('\\')) && path.is_file() {
        let exe = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        let pids = pids_of(&exe);
        return Some((exe, pids));
    }
    if let Some((_, exe)) = running.iter().find(|(_, exe)| {
        exe.file_name().is_some_and(|name| name == app)
                // Windows: `notepad` names `Notepad.exe`.
                || (cfg!(windows)
                    && exe
                        .file_stem()
                        .is_some_and(|stem| stem.to_string_lossy().eq_ignore_ascii_case(app)))
    }) {
        let pids = pids_of(exe);
        return Some((exe.clone(), pids));
    }
    std::env::var_os("PATH")
        .into_iter()
        .flat_map(|paths| std::env::split_paths(&paths).collect::<Vec<_>>())
        .map(|dir| dir.join(app))
        .find(|path| path.is_file())
        .map(|exe| (exe, Vec::new()))
}

/// Pids that run with a probe now.
fn probed_pids() -> Vec<u32> {
    #[cfg(unix)]
    {
        crate::socket::sockets()
            .into_iter()
            .map(|(_, pid, _)| pid)
            .collect()
    }
    #[cfg(target_os = "windows")]
    {
        crate::pipe::pipes()
            .into_iter()
            .map(|(_, pid, _)| pid)
            .collect()
    }
    #[cfg(not(any(unix, target_os = "windows")))]
    {
        Vec::new()
    }
}

#[must_use]
pub fn checks(app: Option<&str>) -> Vec<Check> {
    let Some(app) = app else {
        return vec![overview()];
    };
    let Some((exe, pids)) = executable(app) else {
        return vec![check(
            "probe",
            CheckStatus::Missing,
            format!("{app}: not running, not a file, not in PATH: nothing to look into"),
            Some("pass the path to the binary: `guiro doctor /path/to/app`".to_owned()),
        )];
    };
    let shown = exe.display().to_string();
    let info = match detect_qt(&exe) {
        Ok(Detected::Qt(info)) => info,
        Ok(Detected::NotQt) => {
            return vec![check(
                "toolkit",
                CheckStatus::Ok,
                format!("{shown} does not link Qt: the Qt probe does not apply"),
                None,
            )];
        }
        Ok(Detected::NotElf) => {
            return vec![check(
                "toolkit",
                CheckStatus::Warning,
                format!("{shown} is not an executable binary (a launcher script?)"),
                Some("run `guiro doctor` on the binary the script starts".to_owned()),
            )];
        }
        Err(err) => {
            return vec![check("toolkit", CheckStatus::Missing, err.message, err.fix)];
        }
    };

    let version = info
        .version
        .clone()
        .unwrap_or_else(|| format!("{}.?", info.major));
    let mut out = vec![check(
        "toolkit",
        if info.core.is_some() {
            CheckStatus::Ok
        } else {
            CheckStatus::Warning
        },
        match &info.core {
            Some(core) => format!("Qt {version} ({})", core.display()),
            None => format!("links Qt {}, but its QtCore was not found", info.major),
        },
        info.core.is_none().then(|| {
            if cfg!(windows) {
                "put the application's Qt5Core.dll next to it or on PATH".to_owned()
            } else {
                "set LD_LIBRARY_PATH the way the application's launcher does".to_owned()
            }
        }),
    )];
    // Qt on Windows always carries its UIA bridge, on macOS its AX one:
    // nothing to look into there.
    if let Some(injection) = injection_check(&exe) {
        let blocked = injection.status != CheckStatus::Ok;
        out.push(injection);
        if blocked {
            return out;
        }
    }
    if !cfg!(windows) && !cfg!(target_os = "macos") {
        out.push(match info.atspi_bridge {
            Some(false) => check(
                "atspi_bridge",
                CheckStatus::Warning,
                format!("AT-SPI: no bridge (Qt {version} built without atspi): no a11y tree, ever"),
                Some(format!("use the probe: `guiro launch -- {shown}`")),
            ),
            Some(true) => check(
                "atspi_bridge",
                CheckStatus::Ok,
                format!("AT-SPI: Qt {version} has the bridge"),
                Some(
                    "if the tree is empty, start the application with \
                 QT_LINUX_ACCESSIBILITY_ALWAYS_ON=1"
                        .to_owned(),
                ),
            ),
            None => check(
                "atspi_bridge",
                CheckStatus::Warning,
                format!("AT-SPI: the xcb platform code of Qt {version} was not found to look into"),
                None,
            ),
        });
    }

    let probed: Vec<u32> = probed_pids();
    let connected: Vec<u32> = pids
        .iter()
        .copied()
        .filter(|pid| probed.contains(pid))
        .collect();
    out.push(if !connected.is_empty() {
        check(
            "probe",
            CheckStatus::Ok,
            format!(
                "probe: connected (pid {})",
                connected
                    .iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            None,
        )
    } else if info.major != 5 {
        check(
            "probe",
            CheckStatus::Missing,
            format!("probe: none for Qt {} yet", info.major),
            None,
        )
    } else {
        match info.minor().map(|minor| find_build("qt5", minor)) {
            Some(Ok(build)) => check(
                "probe",
                CheckStatus::Ok,
                format!(
                    "probe: available through `guiro launch -- {shown}` (build for Qt {}.{}: {}){}",
                    build.version.0,
                    build.version.1,
                    build.path.display(),
                    if pids.is_empty() {
                        String::new()
                    } else {
                        "; the running instance was not started that way".to_owned()
                    }
                ),
                None,
            ),
            Some(Err(err)) => check("probe", CheckStatus::Missing, err.message, err.fix),
            None => check(
                "probe",
                CheckStatus::Missing,
                "probe: the Qt version is unknown, so no build can be picked".to_owned(),
                None,
            ),
        }
    });
    out
}

/// Without an application: which probe builds there are.
fn overview() -> Check {
    let mut builds: Vec<String> = Vec::new();
    for dir in probe_dirs() {
        let Ok(entries) = std::fs::read_dir(dir.join("qt5")) else {
            continue;
        };
        for entry in entries.flatten() {
            if entry
                .path()
                .join(crate::builds::build_file("qt5"))
                .is_file()
            {
                builds.push(format!("qt5 {}", entry.file_name().to_string_lossy()));
            }
        }
    }
    // Inside the binary: unpacked at the first `launch`.
    for probe in crate::embedded::probes() {
        let mut parts = probe.path.split('/');
        if let (Some(toolkit), Some(version)) = (parts.next(), parts.next()) {
            builds.push(format!("{toolkit} {version} (in the binary)"));
        }
    }
    builds.sort();
    builds.dedup();
    if builds.is_empty() {
        check(
            "probe_builds",
            CheckStatus::Warning,
            "no probe builds: `guiro launch` cannot inject a probe".to_owned(),
            Some(
                "build one (probes/qt5/build.sh) into $GUIRO_PROBE_DIR/qt5/<major.minor>/"
                    .to_owned(),
            ),
        )
    } else {
        check(
            "probe_builds",
            CheckStatus::Ok,
            format!("probe builds: {}", builds.join(", ")),
            None,
        )
    }
}
