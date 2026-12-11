//! Probe pipes of §9 on Windows: `\\.\pipe\hangui-<toolkit>-<pid>` (batch
//! 12). The Qt probe listens with `QLocalServer`, which on Windows is a named
//! pipe of that name; a pipe disappears with its process, so there is nothing
//! to clean up.

use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::os::windows::io::AsRawHandle;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use hangui_core::{Error, Result};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{
    FindClose, FindFirstFileW, FindNextFileW, WIN32_FIND_DATAW,
};
use windows::Win32::System::IO::CancelIoEx;
use windows::core::w;

use crate::protocol::Transport;
use crate::provider::Connector;

/// As on Unix: a stuck application must not hang hangui for good.
const IO_TIMEOUT: Duration = Duration::from_secs(10);

/// `hangui-qt5-1234` → (`qt5`, 1234).
fn parse_name(name: &str) -> Option<(&str, u32)> {
    let rest = name.strip_prefix("hangui-")?;
    let (toolkit, pid) = rest.rsplit_once('-')?;
    if toolkit.is_empty() {
        return None;
    }
    Some((toolkit, pid.parse().ok()?))
}

/// The pipe a probe of `toolkit` in `pid` listens on.
#[must_use]
pub fn pipe_path(toolkit: &str, pid: u32) -> String {
    format!(r"\\.\pipe\hangui-{toolkit}-{pid}")
}

/// Every probe pipe on this machine, as (toolkit, pid, path).
#[must_use]
pub fn pipes() -> Vec<(String, u32, String)> {
    let mut out = Vec::new();
    let mut data = WIN32_FIND_DATAW::default();
    // SAFETY: `data` is written by the calls; the search handle is closed
    // below.
    unsafe {
        let Ok(search) = FindFirstFileW(w!(r"\\.\pipe\*"), &raw mut data) else {
            return out;
        };
        loop {
            let len = data
                .cFileName
                .iter()
                .position(|&unit| unit == 0)
                .unwrap_or(data.cFileName.len());
            let name = String::from_utf16_lossy(&data.cFileName[..len]);
            if let Some((toolkit, pid)) = parse_name(&name) {
                out.push((toolkit.to_owned(), pid, pipe_path(toolkit, pid)));
            }
            if FindNextFileW(search, &raw mut data).is_err() {
                break;
            }
        }
        let _ = FindClose(search);
    }
    out.sort_by_key(|(_, pid, _)| *pid);
    out
}

pub struct PipeTransport {
    pipe: Arc<Mutex<BufReader<File>>>,
    raw: isize,
}

impl PipeTransport {
    pub fn connect(path: &str) -> Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
            .map_err(|err| Error::stale(format!("probe pipe {path}: {err}")))?;
        let raw = file.as_raw_handle() as isize;
        Ok(Self {
            pipe: Arc::new(Mutex::new(BufReader::new(file))),
            raw,
        })
    }
}

impl Transport for PipeTransport {
    /// A pipe opened for synchronous I/O has no timeout: the exchange runs on
    /// a thread, and a probe that does not answer in time has its read
    /// cancelled (`CancelIoEx`).
    fn request(&mut self, line: &str) -> Result<String> {
        let pipe = Arc::clone(&self.pipe);
        let line = format!("{line}\n");
        let (done, answer) = mpsc::sync_channel(1);
        std::thread::spawn(move || {
            let result = (|| -> std::io::Result<String> {
                let mut pipe = pipe
                    .lock()
                    .map_err(|_| std::io::Error::other("the pipe lock is poisoned"))?;
                pipe.get_mut().write_all(line.as_bytes())?;
                pipe.get_mut().flush()?;
                let mut reply = String::new();
                if pipe.read_line(&mut reply)? == 0 {
                    return Err(std::io::Error::other("the probe closed the connection"));
                }
                Ok(reply)
            })();
            let _ = done.send(result);
        });
        match answer.recv_timeout(IO_TIMEOUT) {
            Ok(Ok(reply)) => Ok(reply.trim_end().to_owned()),
            Ok(Err(err)) => Err(Error::stale(format!("the probe stopped answering: {err}"))),
            Err(_) => {
                // SAFETY: the handle belongs to the file the thread holds;
                // cancelling its pending I/O makes that thread return.
                let _ = unsafe { CancelIoEx(HANDLE(self.raw as *mut _), None) };
                Err(Error::stale(format!(
                    "the probe did not answer within {} s",
                    IO_TIMEOUT.as_secs()
                )))
            }
        }
    }
}

/// The probes of this machine (pipes are per machine, not per session; a
/// pipe of another user's process refuses the connection).
#[derive(Default)]
pub struct PipeConnector;

impl Connector for PipeConnector {
    fn pids(&self) -> Vec<u32> {
        pipes().into_iter().map(|(_, pid, _)| pid).collect()
    }

    fn connect(&self, pid: u32) -> Result<Box<dyn Transport>> {
        let path = pipes()
            .into_iter()
            .find(|(_, found, _)| *found == pid)
            .map(|(_, _, path)| path)
            .ok_or_else(|| Error::stale(format!("no probe pipe for pid {pid}")))?;
        Ok(Box::new(PipeTransport::connect(&path)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pipe_names() {
        assert_eq!(parse_name("hangui-qt5-1234"), Some(("qt5", 1234)));
        assert_eq!(parse_name("hangui-qt5-x"), None);
        assert_eq!(parse_name("mojo.1234"), None);
        assert_eq!(pipe_path("qt5", 7), r"\\.\pipe\hangui-qt5-7");
    }

    /// A pipe server of our own stands in for a probe: one request, one reply.
    #[test]
    fn a_request_gets_the_reply_line() {
        use windows::Win32::Storage::FileSystem::PIPE_ACCESS_DUPLEX;
        use windows::Win32::System::Pipes::{
            ConnectNamedPipe, CreateNamedPipeW, PIPE_READMODE_BYTE, PIPE_TYPE_BYTE, PIPE_WAIT,
        };
        use windows::core::HSTRING;

        let pid = std::process::id();
        let path = pipe_path("test", pid);
        let name = HSTRING::from(path.as_str());
        // SAFETY: a plain pipe instance; the handle moves into a File.
        let server = unsafe {
            CreateNamedPipeW(
                &name,
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
                1,
                4096,
                4096,
                0,
                None,
            )
        };
        assert!(!server.is_invalid());
        let raw = server.0 as isize;
        let serve = std::thread::spawn(move || {
            use std::os::windows::io::FromRawHandle;
            let handle = HANDLE(raw as *mut _);
            // SAFETY: waits for the client on the instance created above.
            let _ = unsafe { ConnectNamedPipe(handle, None) };
            // SAFETY: the handle is owned by this File from here on.
            let file = unsafe { File::from_raw_handle(raw as *mut _) };
            let mut reader = BufReader::new(file);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert_eq!(line, "{\"cmd\":\"hello\"}\n");
            reader.get_mut().write_all(b"{\"ok\":true}\n").unwrap();
        });
        assert!(
            pipes()
                .iter()
                .any(|(toolkit, found, _)| toolkit == "test" && *found == pid)
        );
        let mut transport = PipeTransport::connect(&path).unwrap();
        assert_eq!(
            transport.request("{\"cmd\":\"hello\"}").unwrap(),
            "{\"ok\":true}"
        );
        serve.join().unwrap();
    }
}
