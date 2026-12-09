//! Applications started with `hangui launch --cdp`: one file per process,
//! `<dir>/cdp-<pid>.json` with the DevTools port, next to the probe sockets of
//! §9 (`$XDG_RUNTIME_DIR/hangui`). A file whose process is gone is removed
//! when the directory is read.

use std::path::{Path, PathBuf};

use hangui_core::{Error, Result};
use serde_json::{Value, json};

/// One application with a DevTools endpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    /// The browser process: the one that listens on `port`.
    pub pid: u32,
    pub port: u16,
    /// The application's name in the map: the executable's file name.
    pub app: String,
    pub program: String,
}

/// Where the endpoint files live: the probes' directory (§9).
#[must_use]
pub fn dir() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .or_else(|| std::env::var_os("TMPDIR"))
        .map_or_else(std::env::temp_dir, PathBuf::from)
        .join("hangui")
}

fn file_of(dir: &Path, pid: u32) -> PathBuf {
    dir.join(format!("cdp-{pid}.json"))
}

/// Records `endpoint`; the file is written whole and renamed into place, so
/// a reader never sees half of it.
pub fn register(endpoint: &Endpoint) -> Result<PathBuf> {
    register_in(&dir(), endpoint)
}

pub(crate) fn register_in(dir: &Path, endpoint: &Endpoint) -> Result<PathBuf> {
    std::fs::create_dir_all(dir)
        .map_err(|err| Error::internal(format!("cannot create {}: {err}", dir.display())))?;
    let path = file_of(dir, endpoint.pid);
    let partial = path.with_extension("json.part");
    let text = json!({
        "pid": endpoint.pid,
        "port": endpoint.port,
        "app": endpoint.app,
        "program": endpoint.program,
    })
    .to_string();
    std::fs::write(&partial, text)
        .and_then(|()| std::fs::rename(&partial, &path))
        .map_err(|err| Error::internal(format!("cannot write {}: {err}", path.display())))?;
    Ok(path)
}

#[cfg(target_os = "linux")]
pub(crate) fn alive(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

/// Without `/proc` a dead endpoint shows itself by refusing the connection.
#[cfg(not(target_os = "linux"))]
pub(crate) fn alive(_pid: u32) -> bool {
    true
}

/// Every recorded endpoint whose process is alive, in pid order.
#[must_use]
pub fn endpoints() -> Vec<Endpoint> {
    endpoints_in(&dir())
}

pub(crate) fn endpoints_in(dir: &Path) -> Vec<Endpoint> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(pid) = name
            .strip_prefix("cdp-")
            .and_then(|rest| rest.strip_suffix(".json"))
            .and_then(|pid| pid.parse::<u32>().ok())
        else {
            continue;
        };
        if !alive(pid) {
            let _ = std::fs::remove_file(entry.path());
            continue;
        }
        let Ok(text) = std::fs::read_to_string(entry.path()) else {
            continue;
        };
        if let Some(endpoint) = parse(&text)
            && endpoint.pid == pid
        {
            out.push(endpoint);
        }
    }
    out.sort_by_key(|endpoint| endpoint.pid);
    out
}

/// Forgets the endpoint of `pid` (its port no longer answers).
pub fn forget(pid: u32) {
    let _ = std::fs::remove_file(file_of(&dir(), pid));
}

fn parse(text: &str) -> Option<Endpoint> {
    let value: Value = serde_json::from_str(text).ok()?;
    Some(Endpoint {
        pid: u32::try_from(value.get("pid")?.as_u64()?).ok()?,
        port: u16::try_from(value.get("port")?.as_u64()?).ok()?,
        app: value.get("app")?.as_str()?.to_owned(),
        program: value
            .get("program")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_endpoint_round_trips_and_a_dead_one_is_dropped() {
        let dir = std::env::temp_dir().join(format!("hangui-cdp-reg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let me = Endpoint {
            pid: std::process::id(),
            port: 9222,
            app: "code".to_owned(),
            program: "/opt/code/code".to_owned(),
        };
        register_in(&dir, &me).unwrap();
        std::fs::write(dir.join("cdp-x.json"), "{}").unwrap();
        std::fs::write(dir.join("qt5-1.sock"), "").unwrap();
        assert_eq!(endpoints_in(&dir), vec![me]);
        if cfg!(target_os = "linux") {
            // pid 0x7fff_fff0 is never alive.
            std::fs::write(
                dir.join("cdp-2147483632.json"),
                r#"{"pid":2147483632,"port":1,"app":"gone"}"#,
            )
            .unwrap();
            assert_eq!(endpoints_in(&dir).len(), 1);
            assert!(!dir.join("cdp-2147483632.json").exists());
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
