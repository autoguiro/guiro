//! `hangui launch` on Linux (batch 05 task 3): start the application with the
//! probe in `LD_PRELOAD`, without a shell in between (a shell would load the
//! probe too), and wait until the probe says `hello`.

use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use hangui_core::{Error, ErrorCode, Result};

use crate::builds::{ProbeBuild, find_build};
use crate::detect::{Detected, QtInfo, detect_qt};
use crate::protocol::{Hello, Transport, hello_request, parse_reply};
use crate::socket::{UnixTransport, socket_dir, sockets};

/// `--probe auto|qt5|qt6|none` (§5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeChoice {
    Auto,
    Qt5,
    Qt6,
    None,
}

#[derive(Debug, Clone)]
pub struct Launched {
    pub pid: u32,
    pub program: PathBuf,
    pub qt: Option<QtInfo>,
    pub probe: Option<ProbeBuild>,
    /// The probe's `hello`: the process that answers may be a child of the
    /// one started (a launcher that execs is the same pid; one that forks is not).
    pub hello: Option<Hello>,
    /// Where the application's stdout and stderr go.
    pub log: PathBuf,
    /// Why there is no probe, when `auto` decided to start without one.
    pub note: Option<String>,
}

fn resolve(program: &str) -> Result<PathBuf> {
    if program.contains('/') {
        let path = PathBuf::from(program);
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

/// The probe for `program`, or why there is none (`Ok((None, note))`).
fn choose(
    program: &Path,
    choice: ProbeChoice,
) -> Result<(Option<QtInfo>, Option<ProbeBuild>, Option<String>)> {
    if choice == ProbeChoice::None {
        return Ok((None, None, None));
    }
    if choice == ProbeChoice::Qt6 {
        return Err(Error::unsupported(
            "there is no Qt 6 probe yet (a batch of its own)",
        ));
    }
    let explicit = choice == ProbeChoice::Qt5;
    let name = program.display();
    match detect_qt(program)? {
        Detected::NotElf => {
            let message = format!(
                "{name} is not an ELF binary (a launcher script?): the probe has to go into \
                 the binary itself"
            );
            if explicit {
                Err(Error::usage(message)
                    .with_fix("launch the binary the script starts, with the environment it sets"))
            } else {
                Ok((
                    None,
                    None,
                    Some(format!("started without a probe: {message}")),
                ))
            }
        }
        Detected::NotQt => {
            let message = format!("{name} does not link QtCore");
            if explicit {
                Err(Error::unsupported(message))
            } else {
                Ok((
                    None,
                    None,
                    Some(format!("started without a probe: {message}")),
                ))
            }
        }
        Detected::Qt(info) if info.major != 5 => {
            let message = format!(
                "{name} runs on Qt {}: there is no probe for it yet",
                info.major
            );
            if explicit {
                Err(Error::unsupported(message))
            } else {
                Ok((
                    Some(info),
                    None,
                    Some(format!("started without a probe: {message}")),
                ))
            }
        }
        Detected::Qt(info) => {
            let Some(version) = info.minor() else {
                return Err(Error::unsupported(format!(
                    "{name} links Qt 5, but its QtCore was not found or names no version"
                ))
                .with_fix(
                    "set LD_LIBRARY_PATH the way the application's own launcher does, \
                     or pass --probe none",
                ));
            };
            let build = find_build("qt5", version)?;
            Ok((Some(info), Some(build), None))
        }
    }
}

/// Parent pid from `/proc/<pid>/stat` (the name in parentheses may hold
/// spaces and parentheses itself, so the fields start after the last `)`).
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

fn log_tail(path: &Path) -> String {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(8)..].join("\n")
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
        let preload = match std::env::var("LD_PRELOAD") {
            Ok(existing) if !existing.is_empty() => {
                format!("{}:{existing}", build.path.display())
            }
            _ => build.path.display().to_string(),
        };
        cmd.env("LD_PRELOAD", preload);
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

    #[test]
    fn a_script_gets_no_probe_under_auto() {
        let dir = std::env::temp_dir().join(format!("hangui-launch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("run.sh");
        std::fs::write(&script, "#!/bin/sh\n").unwrap();
        let (_, build, note) = choose(&script, ProbeChoice::Auto).unwrap();
        assert!(build.is_none());
        assert!(note.unwrap().contains("not an ELF binary"));
        assert_eq!(
            choose(&script, ProbeChoice::Qt5).unwrap_err().code,
            ErrorCode::Usage
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
