//! Probe sockets of §9 on Unix: `$XDG_RUNTIME_DIR/hangui/<toolkit>-<pid>.sock`
//! (else `$TMPDIR`, as the probe's `QDir::tempPath()`).

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

use hangui_core::{Error, Result};

use crate::protocol::Transport;
use crate::provider::Connector;

/// A large application's tree takes a while to serialize; an application
/// that is stuck (a modal loop in another thread, a debugger) should not
/// hang hangui for good.
const IO_TIMEOUT: Duration = Duration::from_secs(10);

/// The directory the probes listen in.
#[must_use]
pub fn socket_dir() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .or_else(|| std::env::var_os("TMPDIR"))
        .map_or_else(|| PathBuf::from("/tmp"), PathBuf::from)
        .join("hangui")
}

/// `qt5-1234.sock` → (`qt5`, 1234).
fn parse_name(name: &str) -> Option<(&str, u32)> {
    let stem = name.strip_suffix(".sock")?;
    let (toolkit, pid) = stem.rsplit_once('-')?;
    Some((toolkit, pid.parse().ok()?))
}

#[cfg(target_os = "linux")]
fn alive(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

/// Without `/proc` a dead socket shows itself by refusing the connection.
#[cfg(not(target_os = "linux"))]
fn alive(_pid: u32) -> bool {
    true
}

/// Every probe socket whose process is alive, as (toolkit, pid, path);
/// sockets of processes that are gone (a crash leaves the file) are removed.
#[must_use]
pub fn sockets() -> Vec<(String, u32, PathBuf)> {
    let Ok(entries) = std::fs::read_dir(socket_dir()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some((toolkit, pid)) = parse_name(&name) else {
            continue;
        };
        if !alive(pid) {
            let _ = std::fs::remove_file(entry.path());
            continue;
        }
        out.push((toolkit.to_owned(), pid, entry.path()));
    }
    out.sort_by_key(|(_, pid, _)| *pid);
    out
}

pub struct UnixTransport {
    reader: BufReader<UnixStream>,
    writer: UnixStream,
}

impl UnixTransport {
    pub fn connect(path: &Path) -> Result<Self> {
        let stream = UnixStream::connect(path)
            .map_err(|err| Error::stale(format!("probe socket {}: {err}", path.display())))?;
        let io = |err: std::io::Error| Error::internal(format!("probe socket: {err}"));
        stream.set_read_timeout(Some(IO_TIMEOUT)).map_err(io)?;
        stream.set_write_timeout(Some(IO_TIMEOUT)).map_err(io)?;
        let writer = stream.try_clone().map_err(io)?;
        Ok(Self {
            reader: BufReader::new(stream),
            writer,
        })
    }
}

impl Transport for UnixTransport {
    fn request(&mut self, line: &str) -> Result<String> {
        let gone =
            |err: std::io::Error| Error::stale(format!("the probe stopped answering: {err}"));
        self.writer.write_all(line.as_bytes()).map_err(gone)?;
        self.writer.write_all(b"\n").map_err(gone)?;
        self.writer.flush().map_err(gone)?;
        let mut reply = String::new();
        let read = self.reader.read_line(&mut reply).map_err(gone)?;
        if read == 0 {
            return Err(Error::stale("the probe closed the connection"));
        }
        Ok(reply.trim_end().to_owned())
    }
}

/// The probes of this user's session.
#[derive(Default)]
pub struct SocketConnector;

impl Connector for SocketConnector {
    fn pids(&self) -> Vec<u32> {
        sockets().into_iter().map(|(_, pid, _)| pid).collect()
    }

    fn connect(&self, pid: u32) -> Result<Box<dyn Transport>> {
        let path = sockets()
            .into_iter()
            .find(|(_, found, _)| *found == pid)
            .map(|(_, _, path)| path)
            .ok_or_else(|| Error::stale(format!("no probe socket for pid {pid}")))?;
        Ok(Box::new(UnixTransport::connect(&path)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn socket_names() {
        assert_eq!(parse_name("qt5-1234.sock"), Some(("qt5", 1234)));
        assert_eq!(parse_name("serve-7357.json"), None);
        assert_eq!(parse_name("qt5-x.sock"), None);
    }
}
