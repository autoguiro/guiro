//! The wire: the DevTools HTTP endpoint (`/json/list`) and one WebSocket per
//! page target, both on loopback. Commands are `{id, method, params}`; the
//! reply with the same `id` is the answer, events in between are dropped
//! (the provider reads, it does not subscribe).

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use guiro_core::{Error, ErrorCode, Result};
use serde_json::{Value, json};
use tungstenite::{Message, WebSocket};

/// A large page's tree takes a moment to serialize; a renderer stuck in a
/// script (a breakpoint, a busy loop) should not hang guiro for good.
const IO_TIMEOUT: Duration = Duration::from_secs(15);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
/// The list of pages is a few KB; more is not from a browser.
const MAX_ANSWER: usize = 16 * 1024 * 1024;

fn addr(port: u16) -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], port))
}

fn gone(port: u16, err: &std::io::Error) -> Error {
    Error::stale(format!(
        "the DevTools endpoint on port {port} does not answer: {err}"
    ))
    .with_fix(
        "the application has exited or closed its port: start it again with `guiro launch --cdp`",
    )
}

fn connect(port: u16) -> Result<TcpStream> {
    let stream =
        TcpStream::connect_timeout(&addr(port), CONNECT_TIMEOUT).map_err(|err| gone(port, &err))?;
    stream
        .set_read_timeout(Some(IO_TIMEOUT))
        .and_then(|()| stream.set_write_timeout(Some(IO_TIMEOUT)))
        .map_err(|err| Error::internal(format!("socket: {err}")))?;
    let _ = stream.set_nodelay(true);
    ours(port)?;
    Ok(stream)
}

/// The port of an application that has exited may be taken by a program of
/// another user, who would then read what is typed into "the page".
#[cfg(target_os = "linux")]
fn ours(port: u16) -> Result<()> {
    use std::os::unix::fs::MetadataExt;
    let Ok(me) = std::fs::metadata("/proc/self").map(|meta| meta.uid()) else {
        return Ok(());
    };
    let owner = ["/proc/net/tcp", "/proc/net/tcp6"]
        .iter()
        .filter_map(|path| std::fs::read_to_string(path).ok())
        .find_map(|table| listener_uid(&table, port));
    match owner {
        Some(uid) if uid != me => Err(Error::new(
            ErrorCode::PermissionDenied,
            format!("port {port} is served by another user (uid {uid}), not by your application"),
        )
        .with_fix("start the application again with `guiro launch --cdp`")),
        _ => Ok(()),
    }
}

/// guiro offers `--cdp` on Linux only.
#[cfg(not(target_os = "linux"))]
#[allow(clippy::unnecessary_wraps)]
fn ours(_port: u16) -> Result<()> {
    Ok(())
}

/// Who listens on `port`, from a table of `/proc/net/tcp`:
/// `sl local_address rem_address st tx:rx tr:tm retrnsmt uid …`, where the
/// state `0A` is LISTEN.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn listener_uid(table: &str, port: u16) -> Option<u32> {
    table.lines().find_map(|line| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let (_, at) = fields.get(1)?.rsplit_once(':')?;
        let listens = *fields.get(3)? == "0A" && u16::from_str_radix(at, 16) == Ok(port);
        listens.then(|| fields.get(7)?.parse().ok())?
    })
}

/// `GET <path>` from the DevTools HTTP server; the body.
pub fn http_get(port: u16, path: &str) -> Result<String> {
    let mut stream = connect(port)?;
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
    )
    .map_err(|err| gone(port, &err))?;
    // The DevTools server keeps the connection open despite `close`: read
    // until the body has its `Content-Length`, not until EOF.
    let mut raw = Vec::new();
    let mut chunk = [0u8; 16 * 1024];
    let deadline = Instant::now() + IO_TIMEOUT;
    loop {
        // Each read has a limit of its own; so does the whole, in time and size.
        if raw.len() > MAX_ANSWER || Instant::now() > deadline {
            return Err(Error::internal(format!(
                "port {port}: the answer to GET {path} does not end"
            )));
        }
        let read = stream.read(&mut chunk).map_err(|err| gone(port, &err))?;
        if read == 0 {
            break;
        }
        raw.extend_from_slice(&chunk[..read]);
        if complete(&raw) {
            break;
        }
    }
    let text = String::from_utf8_lossy(&raw);
    let (head, body) = text
        .split_once("\r\n\r\n")
        .ok_or_else(|| Error::internal(format!("port {port}: not an HTTP answer to GET {path}")))?;
    let status = head.lines().next().unwrap_or_default();
    if !status.contains(" 200") {
        return Err(Error::internal(format!(
            "port {port}: GET {path} answered {status:?}"
        )));
    }
    if head
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        return Ok(dechunk(body));
    }
    Ok(body.to_owned())
}

/// Whether `raw` holds a whole HTTP answer: headers and `Content-Length`
/// bytes of body, or a chunked body up to its last chunk.
fn complete(raw: &[u8]) -> bool {
    let Some(end) = raw.windows(4).position(|w| w == b"\r\n\r\n") else {
        return false;
    };
    let head = String::from_utf8_lossy(&raw[..end]).to_ascii_lowercase();
    let body = &raw[end + 4..];
    if let Some(length) = head
        .lines()
        .find_map(|line| line.strip_prefix("content-length:"))
        .and_then(|value| value.trim().parse::<usize>().ok())
    {
        return body.len() >= length;
    }
    head.contains("transfer-encoding: chunked") && body.ends_with(b"0\r\n\r\n")
}

/// A chunked body joined (the DevTools server sends `Content-Length`, but a
/// proxy in between may not).
fn dechunk(body: &str) -> String {
    let mut out = String::new();
    let mut rest = body;
    while let Some((size, tail)) = rest.split_once("\r\n") {
        let Ok(size) = usize::from_str_radix(size.trim(), 16) else {
            break;
        };
        // `None` past the end, or inside a character.
        let (Some(part), true) = (tail.get(..size), size > 0) else {
            break;
        };
        out.push_str(part);
        rest = tail[size..].trim_start_matches("\r\n");
    }
    out
}

/// One entry of `/json/list`.
#[derive(Debug, Clone, PartialEq)]
pub struct Target {
    pub id: String,
    /// `page`, `iframe`, `webview`, `service_worker`, …
    pub kind: String,
    pub title: String,
    pub url: String,
    pub ws: String,
}

pub fn parse_targets(port: u16, body: &str) -> Result<Vec<Target>> {
    let list: Value = serde_json::from_str(body)
        .map_err(|err| Error::internal(format!("port {port}: /json/list: {err}")))?;
    let text = |item: &Value, key: &str| {
        item.get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    Ok(list
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter_map(|item| {
            let id = text(item, "id");
            if id.is_empty() {
                return None;
            }
            // A target another client holds exclusively has no URL in old
            // builds; the path is the same for every page.
            let mut ws = text(item, "webSocketDebuggerUrl");
            if ws.is_empty() {
                ws = format!("ws://127.0.0.1:{port}/devtools/page/{id}");
            }
            Some(Target {
                kind: text(item, "type"),
                title: text(item, "title"),
                url: text(item, "url"),
                ws,
                id,
            })
        })
        .collect())
}

/// The targets of the browser on `port`.
pub fn targets(port: u16) -> Result<Vec<Target>> {
    parse_targets(port, &http_get(port, "/json/list")?)
}

/// A WebSocket to one target.
pub struct Session {
    socket: WebSocket<TcpStream>,
    next: u64,
}

impl Session {
    pub fn open(port: u16, ws: &str) -> Result<Self> {
        let stream = connect(port)?;
        let (socket, _) = tungstenite::client::client(ws, stream).map_err(|err| {
            Error::stale(format!("cannot open {ws}: {err}"))
                .with_fix("the page has closed; `guiro tree` lists the pages that are open now")
        })?;
        Ok(Self { socket, next: 1 })
    }

    /// Sends `method` and waits for its answer.
    pub fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        let id = self.next;
        self.next += 1;
        let request = json!({ "id": id, "method": method, "params": params }).to_string();
        self.socket
            .send(Message::text(request))
            .map_err(|err| Error::stale(format!("{method}: the page closed ({err})")))?;
        loop {
            let message = self.socket.read().map_err(|err| match err {
                tungstenite::Error::Io(io)
                    if matches!(
                        io.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    Error::new(
                        ErrorCode::Timeout,
                        format!(
                            "{method}: no answer in {} s (a script is stuck in the page?)",
                            IO_TIMEOUT.as_secs()
                        ),
                    )
                }
                other => Error::stale(format!("{method}: the page closed ({other})")),
            })?;
            let Message::Text(text) = message else {
                continue;
            };
            let Ok(reply) = serde_json::from_str::<Value>(text.as_str()) else {
                continue;
            };
            if reply.get("id").and_then(Value::as_u64) != Some(id) {
                continue; // an event, or a late answer
            }
            if let Some(error) = reply.get("error") {
                let message = error
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("error");
                return Err(protocol_error(method, message));
            }
            return Ok(reply.get("result").cloned().unwrap_or(Value::Null));
        }
    }
}

/// A CDP error as §6: a node that went away is `stale`, a method the build
/// does not have is `unsupported`.
fn protocol_error(method: &str, message: &str) -> Error {
    let lower = message.to_ascii_lowercase();
    if lower.contains("no node")
        || lower.contains("could not find node")
        || lower.contains("does not belong to the document")
        || lower.contains("node is detached")
        || lower.contains("cannot find context")
    {
        Error::stale(format!("{method}: {message}"))
    } else if lower.contains("wasn't found") || lower.contains("not found") {
        Error::unsupported(format!("{method}: {message}"))
    } else {
        Error::internal(format!("{method}: {message}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_parse_and_fill_a_missing_socket_url() {
        let body = r#"[
          {"id":"A1","type":"page","title":"Welcome","url":"vscode-file://x",
           "webSocketDebuggerUrl":"ws://127.0.0.1:9/devtools/page/A1"},
          {"id":"B2","type":"iframe","title":"","url":"about:blank"},
          {"type":"page"}
        ]"#;
        let targets = parse_targets(9, body).unwrap();
        assert_eq!(targets.len(), 2);
        assert_eq!(targets[0].title, "Welcome");
        assert_eq!(targets[1].ws, "ws://127.0.0.1:9/devtools/page/B2");
        assert_eq!(targets[1].kind, "iframe");
    }

    #[test]
    fn an_answer_is_complete_at_its_length() {
        let head = b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\n";
        assert!(!complete(head));
        assert!(!complete(&[head.as_slice(), b"[1,"].concat()));
        assert!(complete(&[head.as_slice(), b"[1,2]"].concat()));
        assert!(complete(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n[]\r\n0\r\n\r\n"
        ));
    }

    #[test]
    fn a_chunked_body_is_joined() {
        assert_eq!(dechunk("4\r\nWiki\r\n5\r\npedia\r\n0\r\n\r\n"), "Wikipedia");
        // A size that ends inside a character, or past the end: no panic.
        assert_eq!(dechunk("1\r\né\r\n0\r\n\r\n"), "");
        assert_eq!(dechunk("ffffffffffffffff\r\nx"), "");
    }

    #[test]
    fn an_endless_answer_is_given_up() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (mut stream, _) = server.accept().unwrap();
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\n\r\n");
            while stream.write_all(&[b' '; 64 * 1024]).is_ok() {}
        });
        let err = http_get(port, "/json/list").unwrap_err();
        assert_eq!(err.code, ErrorCode::Internal);
        assert!(err.message.contains("does not end"), "{}", err.message);
    }

    #[test]
    fn the_listener_of_a_port_is_found_with_its_user() {
        let table = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
   0: 0100007F:2328 0100007F:C350 01 00000000:00000000 00:00000000 00000000  1000        0 11 1
   1: 0100007F:2328 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1001        0 12 1
";
        assert_eq!(listener_uid(table, 9000), Some(1001));
        assert_eq!(listener_uid(table, 9001), None);
    }

    #[test]
    fn protocol_errors_map_onto_section_six() {
        assert_eq!(
            protocol_error("DOM.focus", "No node with given id found").code,
            ErrorCode::Stale
        );
        assert_eq!(
            protocol_error("X.y", "'X.y' wasn't found").code,
            ErrorCode::Unsupported
        );
        assert_eq!(
            protocol_error("DOM.focus", "Element is not focusable").code,
            ErrorCode::Internal
        );
    }
}
