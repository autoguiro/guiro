//! Marks across processes while a recording runs (§12, D23): `guiro record`
//! in one terminal, `guiro click` in another. Every process that records a
//! mark appends it to `<run>/guiro/marks.jsonl` — but only while some
//! process records (`<run>/guiro/recording-<pid>.json`, refreshed every
//! second); the recorder reads what the others appended. No recording, no
//! file.

use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use serde::{Deserialize, Serialize};

use super::Mark;
use crate::error::Result;
use crate::run::{existing_run_dir, run_dir};

const MARKS_FILE: &str = "marks.jsonl";
/// A recording flag older than this belongs to a recorder that died.
const FRESH: Duration = Duration::from_secs(5);
/// How often a recorder refreshes its flag.
const REFRESH: Duration = Duration::from_secs(1);

/// One line of `marks.jsonl`: the mark and the pid of the process that made it.
#[derive(Serialize, Deserialize)]
struct Line {
    by: u32,
    #[serde(flatten)]
    mark: Mark,
}

/// Appends `mark` to the shared file when a recording runs in another
/// process. Failures are silent: a mark is never worth failing an action.
pub(super) fn publish(mark: &Mark) {
    let Some(dir) = existing_run_dir() else {
        return;
    };
    if !recording(&dir, Some(std::process::id())) {
        return;
    }
    let Ok(text) = serde_json::to_string(&Line {
        by: std::process::id(),
        mark: mark.clone(),
    }) else {
        return;
    };
    let mut options = std::fs::OpenOptions::new();
    options.append(true).create(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    if let Ok(mut file) = options.open(dir.join(MARKS_FILE)) {
        // One write per line: appends of a few hundred bytes do not interleave.
        let _ = file.write_all(format!("{text}\n").as_bytes());
    }
}

/// Is a recording running in a process other than `except`?
fn recording(dir: &Path, except: Option<u32>) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    let now = SystemTime::now();
    entries.flatten().any(|entry| {
        let name = entry.file_name();
        let Some(pid) = name
            .to_str()
            .and_then(|name| name.strip_prefix("recording-"))
            .and_then(|rest| rest.strip_suffix(".json"))
            .and_then(|pid| pid.parse::<u32>().ok())
        else {
            return false;
        };
        Some(pid) != except
            && entry
                .metadata()
                .and_then(|meta| meta.modified())
                .ok()
                .and_then(|modified| now.duration_since(modified).ok())
                .is_none_or(|age| age < FRESH)
    })
}

/// Removes the flags of recorders that died (killed, never lowered).
fn sweep(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let is_flag = name
            .to_str()
            .is_some_and(|name| name.starts_with("recording-") && name.ends_with(".json"));
        let stale = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|modified| now.duration_since(modified).ok())
            .is_some_and(|age| age >= FRESH);
        if is_flag && stale {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// The sign that this process records: while it lives (and is refreshed),
/// other processes publish their marks.
pub struct RecordingFlag {
    path: PathBuf,
    touched: Instant,
}

impl RecordingFlag {
    /// Raises the flag; a `marks.jsonl` left by a recorder that died goes.
    ///
    /// # Errors
    /// `internal` when the runtime directory cannot be written.
    pub fn raise() -> Result<Self> {
        let dir = run_dir()?;
        sweep(&dir);
        if !recording(&dir, None) {
            let _ = std::fs::remove_file(dir.join(MARKS_FILE));
        }
        let path = dir.join(format!("recording-{}.json", std::process::id()));
        write_flag(&path)?;
        Ok(Self {
            path,
            touched: Instant::now(),
        })
    }

    /// Keeps the flag fresh; call it at least every few seconds.
    pub fn refresh(&mut self) {
        if self.touched.elapsed() >= REFRESH {
            let _ = write_flag(&self.path);
            self.touched = Instant::now();
        }
    }
}

impl Drop for RecordingFlag {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
        if let Some(dir) = self.path.parent()
            && !recording(dir, None)
        {
            let _ = std::fs::remove_file(dir.join(MARKS_FILE));
        }
    }
}

fn write_flag(path: &Path) -> Result<()> {
    let text = format!(
        "{{\"pid\":{},\"t\":{}}}",
        std::process::id(),
        super::now_ms()
    );
    std::fs::write(path, text)
        .map_err(|err| crate::Error::internal(format!("cannot write {}: {err}", path.display())))
}

/// The recorder's reader of `marks.jsonl`: what other processes appended
/// since it was opened.
pub struct SharedMarks {
    path: PathBuf,
    offset: u64,
}

impl SharedMarks {
    /// Starts at the current end of the file: earlier marks are not this
    /// recording's.
    #[must_use]
    pub fn open() -> Self {
        // No directory of ours: an empty path, which never opens.
        let path = existing_run_dir()
            .map(|dir| dir.join(MARKS_FILE))
            .unwrap_or_default();
        let offset = std::fs::metadata(&path).map_or(0, |meta| meta.len());
        Self { path, offset }
    }

    /// Marks appended since the last call, without this process's own (the
    /// recorder takes those from its journal). A line still being written
    /// waits for the next call.
    pub fn read_new(&mut self) -> Vec<Mark> {
        let Ok(mut file) = std::fs::File::open(&self.path) else {
            self.offset = 0;
            return Vec::new();
        };
        let len = file.metadata().map_or(0, |meta| meta.len());
        if len < self.offset {
            // Removed and created again: read it from the start.
            self.offset = 0;
        }
        let mut text = String::new();
        if file.seek(SeekFrom::Start(self.offset)).is_err()
            || file.read_to_string(&mut text).is_err()
        {
            return Vec::new();
        }
        let Some(end) = text.rfind('\n') else {
            return Vec::new();
        };
        self.offset += end as u64 + 1;
        let own = std::process::id();
        text[..end]
            .lines()
            .filter_map(|line| serde_json::from_str::<Line>(line).ok())
            .filter(|line| line.by != own)
            .map(|line| line.mark)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::{ActionKind, Via};
    use crate::marks::MarkKind;

    #[test]
    fn a_line_carries_its_writer_and_reads_back_as_the_mark() {
        let mark = Mark {
            t: 5,
            kind: MarkKind::Keys,
            at: None,
            bounds: None,
            window_bounds: None,
            pid: Some(7),
            button: None,
            count: None,
            chord: Some("ctrl+s".into()),
            text: None,
            protected: false,
            action: ActionKind::Key,
            via: Via::Input,
        };
        let text = serde_json::to_string(&Line {
            by: 42,
            mark: mark.clone(),
        })
        .unwrap();
        assert!(text.starts_with("{\"by\":42,\"t\":5,"), "{text}");
        let back: Line = serde_json::from_str(&text).unwrap();
        assert_eq!(back.by, 42);
        assert_eq!(back.mark, mark);
    }

    #[test]
    fn a_flag_names_a_live_recording_until_it_is_lowered() {
        let dir = std::env::temp_dir().join(format!("guiro-flag-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!recording(&dir, None));
        std::fs::write(dir.join("recording-999999.json"), "{}").unwrap();
        assert!(recording(&dir, None));
        assert!(!recording(&dir, Some(999_999)));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
