//! The platform side of the servers (`hangui mcp`, batch 08; `hangui serve`,
//! batch 16): which provider they read, how `launch`, `close` and `doctor`
//! run here.

use std::path::PathBuf;
use std::time::Duration;

use hangui_core::{
    Check, Error, FixtureProvider, Host, LaunchRequest, Launched, Provider, Result, Source,
};

use crate::cli::ProbeArg;

pub struct PlatformHost {
    /// `--fixture`: a recorded tree instead of the OS (tests, demos).
    pub fixture: Option<PathBuf>,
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
fn platform_provider(_prefer: Option<Source>) -> Result<Box<dyn Provider>> {
    Ok(Box::new(hangui_macos::AxProvider::connect()?))
}

#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
fn platform_provider(_prefer: Option<Source>) -> Result<Box<dyn Provider>> {
    Err(crate::no_provider())
}
