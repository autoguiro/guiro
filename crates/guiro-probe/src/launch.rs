//! `hangui launch` on Linux (batch 05 task 3) and macOS (batch 14): start the
//! application with the probe in `LD_PRELOAD` (macOS: `DYLD_INSERT_LIBRARIES`),
//! without a shell in between (a shell would load the probe too), and wait
//! until the probe says `hello`.
//!
//! On macOS dyld ignores the variable for a binary with the hardened runtime
//! or under System Integrity Protection: `choose` already started such a
//! program without a probe (or refused `--probe qt5`).

use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use hangui_core::{Error, ErrorCode, Result};

use crate::protocol::{Hello, Transport, hello_request, parse_reply};
use crate::socket::{UnixTransport, socket_dir, sockets};
pub use crate::start::{Launched, ProbeChoice};
use crate::start::{choose, log_tail};

/// The variable dyld or ld.so loads extra libraries from.
const PRELOAD: &str = if cfg!(target_os = "macos") {
    "DYLD_INSERT_LIBRARIES"
} else {
    "LD_PRELOAD"
};

/// An application bundle (`TextEdit.app`) names the binary in
/// `Contents/MacOS`: the one with the bundle's name, else the only one.
fn bundle_binary(bundle: &Path) -> Option<PathBuf> {
    let dir = bundle.join("Contents").join("MacOS");
    let stem = bundle.file_stem()?;
    let named = dir.join(stem);
    if named.is_file() {
        return Some(named);
    }
    let mut files = std::fs::read_dir(&dir)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_file());
    match (files.next(), files.next()) {
        (Some(only), None) => Some(only),
        _ => None,
    }
}

fn resolve(program: &str) -> Result<PathBuf> {
    if program.contains('/') {
        let path = PathBuf::from(program.trim_end_matches('/'));
        if cfg!(target_os = "macos")
            && path.is_dir()
            && path.extension().is_some_and(|ext| ext == "app")
        {
            return bundle_binary(&path).ok_or_else(|| {
                Error::not_found(format!("{program}: no binary in Contents/MacOS"))
            });
        }
        return if path.is_file() {
            Ok(path)
        } else {
            Err(Error::not_found(format!("{program}: no such file")))
        };
    }
    std::env::var_os("PATH")
        .into_iter()
        .flat_map(|paths| std::env::split_paths(&paths).collect::<Vec<_>>())
        .map(|dir| dir.join(program))
        .find(|path| path.is_file())
        .ok_or_else(|| {
            Error::not_found(format!("{program} is not in PATH"))
                .with_fix("give the path to the binary, e.g. /opt/kaspersky/kesl/libexec/kesl-gui")
        })
}

/// Parent pid from `proc_pidinfo(PROC_PIDTBSDINFO)`.
#[cfg(target_os = "macos")]
fn parent_of(pid: u32) -> Option<u32> {
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = i32::try_from(std::mem::size_of::<libc::proc_bsdinfo>()).ok()?;
    // SAFETY: `info` is a buffer of `size` bytes for this flavour.
    let got = unsafe {
        libc::proc_pidinfo(
            i32::try_from(pid).ok()?,
            libc::PROC_PIDTBSDINFO,
            0,
            std::ptr::from_mut(&mut info).cast(),
            size,
        )
    };
    (got == size).then_some(info.pbi_ppid)
}

/// Parent pid from `/proc/<pid>/stat` (the name in parentheses may hold
/// spaces and parentheses itself, so the fields start after the last `)`).
#[cfg(target_os = "linux")]
fn parent_of(pid: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let rest = &stat[stat.rfind(')')? + 1..];
    rest.split_whitespace().nth(1)?.parse().ok()
}

fn descends_from(mut pid: u32, ancestor: u32) -> bool {
    for _ in 0..64 {
        if pid == ancestor {
            return true;
        }
        match parent_of(pid) {
            Some(parent) if parent > 1 => pid = parent,
            _ => return false,
        }
    }
    false
}

/// Starts `command` (program and arguments) and, with a probe, waits up to
/// `timeout` for it to answer.
pub fn launch(command: &[String], choice: ProbeChoice, timeout: Duration) -> Result<Launched> {
    launch_in(command, choice, timeout, &[], None)
}

/// [`launch`] with variables added to the inherited environment and another
/// working directory (§10.3 `launch` `env`, `cwd`; batch 16). A program path
/// with a `/` is taken relative to `cwd`.
pub fn launch_in(
    command: &[String],
    choice: ProbeChoice,
    timeout: Duration,
    env: &[(String, String)],
    cwd: Option<&Path>,
) -> Result<Launched> {
    let (program, args) = command
        .split_first()
        .ok_or_else(|| Error::usage("`launch` needs a command after `--`"))?;
    let program = match cwd {
        Some(dir) if program.contains('/') && !program.starts_with('/') => {
            resolve(&dir.join(program).display().to_string())?
        }
        _ => resolve(program)?,
    };
    let (qt, probe, note) = choose(&program, choice)?;

    let dir = socket_dir();
    std::fs::create_dir_all(&dir)
        .map_err(|err| Error::internal(format!("cannot create {}: {err}", dir.display())))?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let log = dir.join(format!("launch-{stamp}.log"));
    let out = std::fs::File::create(&log)
        .map_err(|err| Error::internal(format!("cannot create {}: {err}", log.display())))?;
    let err = out
        .try_clone()
        .map_err(|err| Error::internal(format!("log file: {err}")))?;

    let mut cmd = Command::new(&program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err)
        // Its own process group: Ctrl+C in hangui's terminal does not reach it.
        .process_group(0);
    cmd.envs(env.iter().map(|(key, value)| (key, value)));
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    if let Some(build) = &probe {
        let preload = match std::env::var(PRELOAD) {
            Ok(existing) if !existing.is_empty() => {
                format!("{}:{existing}", build.path.display())
            }
            _ => build.path.display().to_string(),
        };
        cmd.env(PRELOAD, preload);
    }
    let mut child = cmd
        .spawn()
        .map_err(|err| Error::internal(format!("cannot start {}: {err}", program.display())))?;
    let pid = child.id();

    let mut launched = Launched {
        pid,
        program: program.clone(),
        qt,
        probe,
        hello: None,
        log: log.clone(),
        note,
    };
    if launched.probe.is_none() {
        return Ok(launched);
    }

    let deadline = Instant::now() + timeout;
    loop {
        if let Ok(Some(status)) = child.try_wait() {
            return Err(Error::internal(format!(
                "{} exited ({status}) before the probe answered; its output ({}):\n{}",
                program.display(),
                log.display(),
                log_tail(&log)
            ))
            .with_fix(
                "stop-and-ask (batch 05): does it start without the probe (`--probe none`)?",
            ));
        }
        for (toolkit, found, path) in sockets() {
            if toolkit != "qt5" || !descends_from(found, pid) {
                continue;
            }
            let Ok(mut transport) = UnixTransport::connect(&path) else {
                continue;
            };
            if let Ok(hello) = transport
                .request(&hello_request())
                .and_then(|line| parse_reply::<Hello>(&line))
            {
                launched.hello = Some(hello);
                return Ok(launched);
            }
        }
        if Instant::now() >= deadline {
            return Err(Error::new(
                ErrorCode::Timeout,
                format!(
                    "pid {pid} runs, but its probe did not answer in {} ms; its output ({}):\n{}",
                    timeout.as_millis(),
                    log.display(),
                    log_tail(&log)
                ),
            )
            .with_fix(
                "an application that creates no QCoreApplication never starts the probe; \
                 `kill` it if it should not keep running",
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_process_descends_from_its_parent() {
        let me = std::process::id();
        let parent = parent_of(me).unwrap();
        assert!(descends_from(me, me));
        assert!(descends_from(me, parent));
        assert!(!descends_from(parent, me));
    }
}
