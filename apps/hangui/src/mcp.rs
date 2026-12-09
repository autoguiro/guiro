//! `hangui mcp` (batch 08): the platform side of the MCP session — which
//! provider it reads, how `launch` and `doctor` run here.

use std::path::PathBuf;

use hangui_core::{Check, Error, FixtureProvider, Provider, Result, Source};
use hangui_mcp::{Host, Launched, Session, serve_stdio};

use crate::cli::ProbeArg;

/// `hangui mcp` serves until the client closes stdin. Nothing else may write
/// to stdout: it is the protocol.
pub fn serve(fixture: Option<PathBuf>) -> Result<()> {
    serve_stdio(Session::new(Box::new(CliHost { fixture })))
}

struct CliHost {
    /// `--fixture`: a recorded tree instead of the OS (tests, demos).
    fixture: Option<PathBuf>,
}

impl Host for CliHost {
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

    fn launch(&self, command: &[String], probe: &str) -> Result<Launched> {
        let probe = match probe {
            "auto" => ProbeArg::Auto,
            "qt5" => ProbeArg::Qt5,
            "qt6" => ProbeArg::Qt6,
            "none" => ProbeArg::None,
            other => {
                return Err(Error::usage(format!("unknown probe {other:?}"))
                    .with_fix("one of: auto, qt5, qt6, none"));
            }
        };
        // Same default as `hangui launch --timeout`.
        let started = crate::probe::start(command, probe, 10_000)?;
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
}

/// A session is long: applications start and stop under it. On Linux the
/// probes are rediscovered on every `apps`, and a missing AT-SPI bus is not
/// fatal (the probes and the desktop's input and capture still answer).
#[cfg(target_os = "linux")]
fn platform_provider(prefer: Option<Source>) -> Result<Box<dyn Provider>> {
    Ok(Box::new(crate::probe::linux_provider(prefer, false)?))
}

#[cfg(target_os = "windows")]
fn platform_provider(_prefer: Option<Source>) -> Result<Box<dyn Provider>> {
    Ok(Box::new(hangui_windows::UiaProvider::connect(false)?))
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
fn platform_provider(_prefer: Option<Source>) -> Result<Box<dyn Provider>> {
    Err(crate::no_provider())
}
