//! Pictures taken by a child process that runs from a copy of guiro.
//!
//! macOS tells the clients of its capture service apart by the file of the
//! program. While one process of a file takes pictures, the next process of
//! the same file gets no answer (10 s, then an error), and neither does the
//! first until the second is gone: `guiro screenshot` beside `guiro record`
//! failed and left the recording with a few frames, and so did several
//! screenshots at once (platform-notes.md, batch 27). A copy of the program is
//! another client, so every guiro takes its pictures through a copy of its
//! own. On APFS the copy is a clone; a screenshot takes 0.6 s with it, as
//! it did without.
//!
//! The child is a child, not a replaced process, because macOS grants Screen
//! Recording to the program responsible for it (the terminal, the SSH
//! server), which a child inherits.
//!
//! Requests are lines on the child's stdin (`screen`, `window <id>`); an
//! answer is a line of JSON, for a picture followed by its RGBA bytes.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use guiro_core::{Error, Image, Result};
use serde::{Deserialize, Serialize};

use crate::capture;

/// The first argument that makes guiro the child. Not in `guiro --help`.
pub const ARGUMENT: &str = "capture-helper";
/// Names of the copies in the run directory: `capture-<pid of the parent>`.
const PREFIX: &str = "capture-";

static WANTED: AtomicBool = AtomicBool::new(false);
static CHILD: Mutex<Slot> = Mutex::new(Slot::NotStarted);

enum Slot {
    NotStarted,
    Running(Helper),
    /// It could not be started or stopped answering: this process takes the
    /// pictures itself.
    GivenUp,
}

struct Helper {
    child: Child,
    requests: ChildStdin,
    answers: BufReader<ChildStdout>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Answer {
    Ready { version: String },
    Picture { width: u32, height: u32 },
    Failed(Error),
}

/// From now on pictures of this process are taken by a child, which starts
/// with the first one. The program that calls this answers to [`ARGUMENT`].
pub fn use_helper() {
    WANTED.store(true, Ordering::Relaxed);
}

/// The picture the child takes for `request`, or `None` when this process has
/// to take it itself.
pub(crate) fn ask(request: &str) -> Option<Result<Image>> {
    if !WANTED.load(Ordering::Relaxed) {
        return None;
    }
    let mut slot = CHILD.lock().unwrap_or_else(PoisonError::into_inner);
    if matches!(*slot, Slot::NotStarted) {
        *slot = Helper::start().map_or(Slot::GivenUp, Slot::Running);
    }
    let Slot::Running(helper) = &mut *slot else {
        return None;
    };
    match helper.ask(request) {
        Some(answer) => Some(answer),
        None => {
            *slot = Slot::GivenUp;
            None
        }
    }
}

impl Helper {
    fn start() -> Option<Self> {
        let dir = guiro_core::run_dir().ok()?;
        remove_stale(&dir);
        let copy = dir.join(format!("{PREFIX}{}", std::process::id()));
        let _ = std::fs::remove_file(&copy);
        // On APFS this is a clone: instant, and takes no space.
        std::fs::copy(std::env::current_exe().ok()?, &copy).ok()?;
        let helper = Self::spawn(&copy);
        if helper.is_none() {
            let _ = std::fs::remove_file(&copy);
        }
        helper
    }

    fn spawn(copy: &Path) -> Option<Self> {
        let mut child = Command::new(copy)
            .arg(ARGUMENT)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            // Ctrl+C ends a recording, which still has a picture to wait for.
            .process_group(0)
            .spawn()
            .ok()?;
        let requests = child.stdin.take()?;
        let answers = BufReader::new(child.stdout.take()?);
        let mut helper = Self {
            child,
            requests,
            answers,
        };
        // guiro may have been replaced by another version since this process
        // started: its helper may speak otherwise.
        match helper.answer()? {
            Answer::Ready { version } if version == env!("CARGO_PKG_VERSION") => Some(helper),
            _ => None,
        }
    }

    /// `None`: the child is gone or does not make sense.
    fn ask(&mut self, request: &str) -> Option<Result<Image>> {
        writeln!(self.requests, "{request}").ok()?;
        match self.answer()? {
            Answer::Picture { width, height } => {
                let size = usize::try_from(u64::from(width) * u64::from(height) * 4).ok()?;
                let mut rgba = vec![0; size];
                self.answers.read_exact(&mut rgba).ok()?;
                Some(Image::new(width, height, rgba))
            }
            Answer::Failed(err) => Some(Err(err)),
            Answer::Ready { .. } => None,
        }
    }

    fn answer(&mut self) -> Option<Answer> {
        let mut line = String::new();
        self.answers.read_line(&mut line).ok()?;
        serde_json::from_str(&line).ok()
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        // A child that stopped making sense; a healthy one ends with stdin.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Removes copies whose process is gone (killed before its child could).
fn remove_stale(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid) = name
            .to_str()
            .and_then(|name| name.strip_prefix(PREFIX))
            .and_then(|pid| pid.parse::<i32>().ok())
        else {
            continue;
        };
        // SAFETY: signal 0 only asks whether the process exists.
        if unsafe { libc::kill(pid, 0) } != 0 {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// The child's side: answers requests until stdin ends, then removes the copy
/// it runs from.
///
/// # Errors
/// `internal` when the parent stopped reading.
pub fn run() -> Result<()> {
    let served = serve();
    if let Some(copy) = own_copy() {
        let _ = std::fs::remove_file(copy);
    }
    served.map_err(|err| Error::internal(format!("capture helper: {err}")))
}

/// The file of this process when it is a copy made by [`Helper::start`], not
/// the guiro somebody installed.
fn own_copy() -> Option<PathBuf> {
    let file = std::env::current_exe().ok()?;
    let copied = file.file_name()?.to_str()?.starts_with(PREFIX);
    copied.then_some(file)
}

fn serve() -> std::io::Result<()> {
    let mut out = std::io::stdout().lock();
    let mut say = |answer: &Answer, pixels: &[u8]| -> std::io::Result<()> {
        writeln!(out, "{}", serde_json::to_string(answer)?)?;
        out.write_all(pixels)?;
        out.flush()
    };
    let version = env!("CARGO_PKG_VERSION").to_owned();
    say(&Answer::Ready { version }, &[])?;
    for line in std::io::stdin().lock().lines() {
        let line = line?;
        let taken = match line.split_once(' ') {
            None if line == "screen" => capture::take_screen(),
            Some(("window", id)) => match id.parse() {
                Ok(id) => capture::take_window(id),
                Err(_) => Err(Error::usage(format!("{id:?} is not a window"))),
            },
            _ => Err(Error::usage(format!("unknown request {line:?}"))),
        };
        match taken {
            Ok(Image {
                width,
                height,
                rgba,
            }) => say(&Answer::Picture { width, height }, &rgba)?,
            Err(err) => say(&Answer::Failed(err), &[])?,
        }
    }
    Ok(())
}
