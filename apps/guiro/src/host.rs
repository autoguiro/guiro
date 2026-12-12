//! The platform side of the servers (`guiro mcp`, batch 08; `guiro serve`,
//! batch 16): which provider they read, how `launch`, `close` and `doctor`
//! run here.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use guiro_core::{
    Check, Error, FixtureProvider, Host, LaunchRequest, Launched, Provider, Result, Source,
};

use crate::cli::ProbeArg;

pub struct PlatformHost {
    /// `--fixture`: a recorded tree instead of the OS (tests, demos).
    fixture: Option<PathBuf>,
    /// When each pid of `launch` started (`process::started`). `None`: it had
    /// exited before it could be read.
    launched: Mutex<HashMap<u32, Option<u64>>>,
}

impl PlatformHost {
    pub fn new(fixture: Option<PathBuf>) -> Self {
        Self {
            fixture,
            launched: Mutex::default(),
        }
    }

    fn remember(&self, pid: u32) {
        self.launched
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(pid, crate::process::started(pid));
    }
}

impl Host for PlatformHost {
    fn open(&self) -> Result<Box<dyn Provider>> {
        if let Some(path) = &self.fixture {
            return Ok(Box::new(FixtureProvider::from_file(path)?));
        }
        platform_provider(None)
    }

    fn open_for(&self, source: Source) -> Result<Box<dyn Provider>> {
        if let Some(path) = &self.fixture {
            return Ok(Box::new(FixtureProvider::from_file(path)?));
        }
        platform_provider(Some(source))
    }

    fn launch(&self, request: &LaunchRequest) -> Result<Launched> {
        let probe = match request.probe.as_str() {
            "auto" => ProbeArg::Auto,
            "qt5" => ProbeArg::Qt5,
            "qt6" => ProbeArg::Qt6,
            "none" => ProbeArg::None,
            other => {
                return Err(Error::usage(format!("unknown probe {other:?}"))
                    .with_fix("one of: auto, qt5, qt6, none"));
            }
        };
        let started = crate::probe::start(
            &request.command,
            probe,
            request.cdp,
            u64::try_from(request.timeout.as_millis()).unwrap_or(u64::MAX),
            &request.env,
            request.cwd.as_deref(),
        )?;
        self.remember(started.pid);
        Ok(Launched {
            pid: started.pid,
            app: started.app,
            log: Some(started.log.display().to_string()),
            note: started.note,
        })
    }

    fn doctor(&self, app: Option<&str>) -> Vec<Check> {
        crate::checks(app)
    }

    fn close(&self, pid: u32, timeout: Duration) -> Result<bool> {
        let launched = self
            .launched
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&pid)
            .copied();
        // The application has exited and its pid may belong to another
        // process by now: there is nothing of ours to stop.
        if let Some(then) = launched
            && (then.is_none() || crate::process::started(pid) != then)
        {
            return Ok(false);
        }
        crate::process::close(pid, timeout)
    }

    fn alive(&self, pid: u32) -> bool {
        crate::process::alive(pid)
    }
}

/// A server is long-lived: applications start and stop under it. On Linux
/// the probes are rediscovered on every `apps`, and a missing AT-SPI bus is
/// not fatal (the probes and the desktop's input and capture still answer).
#[cfg(target_os = "linux")]
fn platform_provider(prefer: Option<Source>) -> Result<Box<dyn Provider>> {
    Ok(Box::new(crate::probe::linux_provider(prefer, false)?))
}

#[cfg(target_os = "windows")]
fn platform_provider(prefer: Option<Source>) -> Result<Box<dyn Provider>> {
    Ok(Box::new(crate::probe::windows_provider(prefer, false)?))
}

#[cfg(target_os = "macos")]
fn platform_provider(prefer: Option<Source>) -> Result<Box<dyn Provider>> {
    Ok(Box::new(crate::probe::macos_provider(prefer)?))
}

#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
fn platform_provider(_prefer: Option<Source>) -> Result<Box<dyn Provider>> {
    Err(crate::no_provider())
}

#[cfg(all(test, any(windows, target_os = "linux", target_os = "macos")))]
mod tests {
    use std::process::{Child, Command, Stdio};
    use std::time::Instant;

    use super::*;

    /// A program that does not quit when asked, as one that hides in the tray:
    /// no window on Windows, `SIGTERM` ignored elsewhere. It says `ready` once
    /// that holds.
    fn stubborn() -> Vec<String> {
        let command: &[&str] = if cfg!(windows) {
            &["cmd", "/c", "echo ready& ping -n 30 127.0.0.1 >nul"]
        } else {
            &["sh", "-c", "trap '' TERM; echo ready; exec sleep 30"]
        };
        command.iter().map(|part| (*part).to_owned()).collect()
    }

    fn launch(host: &PlatformHost) -> u32 {
        let mut request = LaunchRequest::new(stubborn());
        request.probe = "none".to_owned();
        let launched = host.launch(&request).unwrap();
        let log = launched.log.unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !std::fs::read_to_string(&log).is_ok_and(|text| text.contains("ready")) {
            assert!(Instant::now() < deadline, "the program did not start");
            std::thread::sleep(Duration::from_millis(20));
        }
        launched.pid
    }

    /// The same program, not started through guiro.
    fn foreign() -> Child {
        let command = stubborn();
        Command::new(&command[0])
            .args(&command[1..])
            .stdout(Stdio::null())
            .spawn()
            .unwrap()
    }

    #[test]
    fn close_kills_what_does_not_quit_and_leaves_the_others() {
        let host = PlatformHost::new(None);
        let pid = launch(&host);
        let mut other = foreign();
        assert!(host.close(pid, Duration::from_millis(300)).unwrap());
        assert!(!host.alive(pid));
        assert!(other.try_wait().unwrap().is_none(), "another process ended");
        other.kill().unwrap();
        other.wait().unwrap();
    }

    #[test]
    fn close_leaves_a_process_that_took_the_pid_of_an_exited_one() {
        let host = PlatformHost::new(None);
        let pid = launch(&host);
        // As if the pid now named a process that started later.
        let then = crate::process::started(pid).unwrap();
        host.launched.lock().unwrap().insert(pid, Some(then - 1));
        assert!(!host.close(pid, Duration::from_millis(300)).unwrap());
        assert!(host.alive(pid), "a process guiro did not start was stopped");
        host.launched.lock().unwrap().insert(pid, Some(then));
        assert!(host.close(pid, Duration::from_millis(300)).unwrap());
    }
}
