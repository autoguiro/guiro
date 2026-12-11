//! What `hangui launch` decides before it starts anything, on every OS:
//! which probe goes into the program (batch 05 task 3; Windows: batch 12).

use std::path::{Path, PathBuf};

use hangui_core::{Error, Result};

use crate::builds::{ProbeBuild, find_build};
use crate::detect::{Detected, QtInfo, detect_qt};
use crate::protocol::Hello;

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

/// How the library search path is set for an application here.
const SEARCH_PATH_FIX: &str = if cfg!(windows) {
    "put the application's Qt5Core.dll next to it or on PATH, or pass --probe none"
} else if cfg!(target_os = "macos") {
    "the QtCore framework the binary names (@rpath, LC_RPATH) was not found; pass --probe none"
} else {
    "set LD_LIBRARY_PATH the way the application's own launcher does, or pass --probe none"
};

/// The probe for `program`, or why there is none (`Ok((None, None, note))`).
pub(crate) fn choose(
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
    let without = |message: String, qt: Option<QtInfo>| {
        Ok((
            qt,
            None,
            Some(format!("started without a probe: {message}")),
        ))
    };
    let detected = detect_qt(program)?;
    // macOS (batch 14): dyld ignores DYLD_INSERT_LIBRARIES for a hardened or
    // SIP-protected binary; its rungs are AX and the pixels.
    if cfg!(target_os = "macos")
        && matches!(detected, Detected::Qt(_))
        && let Some(why) = crate::detect::injection_blocker(program)
    {
        let qt = match detected {
            Detected::Qt(info) => Some(info),
            _ => None,
        };
        let message = format!("the probe cannot go in: {why}");
        return if explicit {
            Err(Error::unsupported(message).with_fix(
                "launch with `--probe none`: the accessibility tree and `--source vision` \
                 still read it",
            ))
        } else {
            without(message, qt)
        };
    }
    match detected {
        Detected::NotElf => {
            let message = format!(
                "{name} is not an executable binary (a launcher script?): the probe has to go \
                 into the binary itself"
            );
            if explicit {
                Err(Error::usage(message)
                    .with_fix("launch the binary the script starts, with the environment it sets"))
            } else {
                without(message, None)
            }
        }
        Detected::NotQt => {
            let message = format!("{name} does not link QtCore");
            if explicit {
                Err(Error::unsupported(message))
            } else {
                without(message, None)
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
                without(message, Some(info))
            }
        }
        Detected::Qt(info) => {
            let Some(version) = info.minor() else {
                return Err(Error::unsupported(format!(
                    "{name} links Qt 5, but its QtCore was not found or names no version"
                ))
                .with_fix(SEARCH_PATH_FIX));
            };
            let build = find_build("qt5", version)?;
            Ok((Some(info), Some(build), None))
        }
    }
}

pub(crate) fn log_tail(path: &Path) -> String {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(8)..].join("\n")
}

#[cfg(test)]
mod tests {
    use hangui_core::ErrorCode;

    use super::*;

    #[test]
    fn a_script_gets_no_probe_under_auto() {
        let dir = std::env::temp_dir().join(format!("hangui-launch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("run.sh");
        std::fs::write(&script, "#!/bin/sh\n").unwrap();
        let (_, build, note) = choose(&script, ProbeChoice::Auto).unwrap();
        assert!(build.is_none());
        assert!(note.unwrap().contains("not an executable binary"));
        assert_eq!(
            choose(&script, ProbeChoice::Qt5).unwrap_err().code,
            ErrorCode::Usage
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
