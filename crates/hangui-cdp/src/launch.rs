//! `hangui launch --cdp` (§5): the application starts with
//! `--remote-debugging-port=0`, Chromium picks a free port and says which —
//! on stderr (`DevTools listening on ws://127.0.0.1:<port>/…`) and in
//! `<user-data-dir>/DevToolsActivePort`. The process that listens on it is
//! the browser; it goes into the [`registry`](crate::registry).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use hangui_core::{Error, ErrorCode, Result};

use crate::registry::{self, Endpoint};

#[derive(Debug, Clone)]
pub struct Launched {
    /// The browser process (the one listening on `port`), which may be a
    /// child of the one started.
    pub pid: u32,
    pub program: PathBuf,
    pub port: u16,
    pub app: String,
    /// Where the application's stdout and stderr go.
    pub log: PathBuf,
}

const PORT_FLAG: &str = "--remote-debugging-port";

fn resolve(program: &str, cwd: Option<&Path>) -> Result<PathBuf> {
    if program.contains('/') || program.contains('\\') {
        let path = match cwd {
            Some(dir) if Path::new(program).is_relative() => dir.join(program),
            _ => PathBuf::from(program),
        };
        return if path.is_file() {
            Ok(path)
        } else {
            Err(Error::not_found(format!("{program}: no such file")))
        };
    }
    let names: Vec<String> = if cfg!(windows) {
        vec![program.to_owned(), format!("{program}.exe")]
    } else {
        vec![program.to_owned()]
    };
    std::env::var_os("PATH")
        .into_iter()
        .flat_map(|paths| std::env::split_paths(&paths).collect::<Vec<_>>())
        .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
        .find(|path| path.is_file())
        .ok_or_else(|| {
            Error::not_found(format!("{program} is not in PATH"))
                .with_fix("give the path to the Chromium/Electron binary")
        })
}

/// The port from the `DevTools listening on ws://host:port/…` line.
pub(crate) fn port_in_log(text: &str) -> Option<u16> {
    let line = text
        .lines()
        .find(|line| line.contains("DevTools listening on ws://"))?;
    let rest = &line[line.find("ws://")? + 5..];
    let hostport = rest.split('/').next()?;
    hostport.rsplit_once(':')?.1.trim().parse().ok()
}

/// `DevToolsActivePort`: the port on its first line.
fn port_in_profile(dir: &Path) -> Option<u16> {
    std::fs::read_to_string(dir.join("DevToolsActivePort"))
        .ok()?
        .lines()
        .next()?
        .trim()
        .parse()
        .ok()
}

/// `--user-data-dir=<dir>` among the arguments.
fn user_data_dir(args: &[String]) -> Option<PathBuf> {
    args.iter()
        .find_map(|arg| arg.strip_prefix("--user-data-dir="))
        .map(PathBuf::from)
}

/// The arguments with the port flag first, unless the caller chose a port.
pub(crate) fn with_port_flag(args: &[String]) -> Vec<String> {
    if args.iter().any(|arg| arg.starts_with(PORT_FLAG)) {
        return args.to_vec();
    }
    let mut out = vec![format!("{PORT_FLAG}=0")];
    out.extend_from_slice(args);
    out
}

fn log_tail(path: &Path) -> String {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(8)..].join("\n")
}

/// Starts `command` with a DevTools port and waits up to `timeout` until it
/// listens. `env` is added to the inherited environment; a relative program
/// path is taken from `cwd`.
pub fn launch(
    command: &[String],
    timeout: Duration,
    env: &[(String, String)],
    cwd: Option<&Path>,
) -> Result<Launched> {
    let (program, args) = command
        .split_first()
        .ok_or_else(|| Error::usage("`launch` needs a command after `--`"))?;
    let program = resolve(program, cwd)?;
    let args = with_port_flag(args);
    let profile = user_data_dir(&args);
    let stale_port = profile.as_deref().and_then(port_in_profile);

    let dir = registry::dir();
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
    cmd.args(&args)
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err)
        .envs(env.iter().map(|(key, value)| (key, value)));
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Its own process group: Ctrl+C in hangui's terminal does not reach it.
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0000_0200); // CREATE_NEW_PROCESS_GROUP
    }
    let mut child = cmd
        .spawn()
        .map_err(|err| Error::internal(format!("cannot start {}: {err}", program.display())))?;
    let started = child.id();
    let app = program.file_stem().map_or_else(
        || "chromium".to_owned(),
        |s| s.to_string_lossy().into_owned(),
    );

    let deadline = Instant::now() + timeout;
    let mut exited = None;
    loop {
        let from_log = std::fs::read_to_string(&log)
            .ok()
            .as_deref()
            .and_then(port_in_log);
        let from_profile = profile
            .as_deref()
            .and_then(port_in_profile)
            .filter(|port| Some(*port) != stale_port);
        if let Some(port) = from_log.or(from_profile) {
            let pid = listener_of(port).unwrap_or(started);
            registry::register(&Endpoint {
                pid,
                port,
                app: app.clone(),
                program: program.display().to_string(),
            })?;
            return Ok(Launched {
                pid,
                program,
                port,
                app,
                log,
            });
        }
        if exited.is_none()
            && let Ok(Some(status)) = child.try_wait()
        {
            // A launcher that hands over to a running instance (VS Code,
            // Chromium with the same profile) exits at once and never
            // listens. Give a forked browser a moment to write its line.
            exited = Some((status, Instant::now()));
        }
        if let Some((status, when)) = exited
            && when.elapsed() > Duration::from_secs(2)
        {
            return Err(Error::internal(format!(
                "{} exited ({status}) and nothing listens for DevTools; its output ({}):\n{}",
                program.display(),
                log.display(),
                log_tail(&log)
            ))
            .with_fix(
                "an instance of it may be running already and took the request: close it, \
                 or give this one its own profile (`--user-data-dir=<dir>`); a launcher \
                 script that detaches the browser hides the port — launch the binary itself",
            ));
        }
        if Instant::now() >= deadline {
            return Err(Error::new(
                ErrorCode::Timeout,
                format!(
                    "pid {started} runs, but no DevTools port appeared in {} ms; its output ({}):\n{}",
                    timeout.as_millis(),
                    log.display(),
                    log_tail(&log)
                ),
            )
            .with_fix(
                "is it Chromium/Electron (`hangui doctor <app>`)? An application that drops \
                 unknown switches never opens the port; `kill` it if it should not keep running",
            ));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// The process that listens on loopback `port` (`/proc/net/tcp*` → socket
/// inode → `/proc/<pid>/fd`).
#[cfg(target_os = "linux")]
fn listener_of(port: u16) -> Option<u32> {
    let wanted = format!(":{port:04X}");
    let mut inodes = Vec::new();
    for table in ["/proc/net/tcp", "/proc/net/tcp6"] {
        let Ok(text) = std::fs::read_to_string(table) else {
            continue;
        };
        for line in text.lines().skip(1) {
            let fields: Vec<&str> = line.split_whitespace().collect();
            // local_address, rem_address, st (0A = LISTEN), …, inode (field 9)
            if fields.len() > 9 && fields[1].ends_with(&wanted) && fields[3] == "0A" {
                inodes.push(format!("socket:[{}]", fields[9]));
            }
        }
    }
    if inodes.is_empty() {
        return None;
    }
    let procs = std::fs::read_dir("/proc").ok()?;
    for entry in procs.flatten() {
        let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        let Ok(fds) = std::fs::read_dir(entry.path().join("fd")) else {
            continue;
        };
        for fd in fds.flatten() {
            if let Ok(link) = std::fs::read_link(fd.path())
                && inodes
                    .iter()
                    .any(|inode| link.as_os_str() == inode.as_str())
            {
                return Some(pid);
            }
        }
    }
    None
}

#[cfg(not(target_os = "linux"))]
fn listener_of(_port: u16) -> Option<u32> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_port_comes_from_the_devtools_line() {
        let log = "[123:ERROR:x.cc] noise\n\nDevTools listening on ws://127.0.0.1:41235/devtools/browser/0f1e-22\n";
        assert_eq!(port_in_log(log), Some(41235));
        assert_eq!(port_in_log("nothing here"), None);
    }

    #[test]
    fn the_port_flag_goes_first_unless_given() {
        let args = vec!["--user-data-dir=/tmp/p".to_owned(), "file.txt".to_owned()];
        assert_eq!(
            with_port_flag(&args),
            vec![
                "--remote-debugging-port=0".to_owned(),
                "--user-data-dir=/tmp/p".to_owned(),
                "file.txt".to_owned()
            ]
        );
        let own = vec!["--remote-debugging-port=9222".to_owned()];
        assert_eq!(with_port_flag(&own), own);
        assert_eq!(user_data_dir(&args), Some(PathBuf::from("/tmp/p")));
    }

    #[test]
    fn the_profile_file_gives_the_port_too() {
        let dir = std::env::temp_dir().join(format!("hangui-cdp-prof-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("DevToolsActivePort"),
            "39001\n/devtools/browser/x\n",
        )
        .unwrap();
        assert_eq!(port_in_profile(&dir), Some(39001));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
