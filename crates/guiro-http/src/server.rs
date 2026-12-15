//! `guiro serve` (§10.1, §10.2): the socket, the checks every request goes
//! through, the state file and the readiness line. Providers are synchronous
//! (D6): each request runs on tokio's blocking pool, one at a time behind a
//! mutex, since a GUI answers one caller at a time anyway.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::net::{IpAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::{HeaderMap, Method, StatusCode, Uri, header};
use axum::response::Response;
use guiro_core::{Error, ErrorCode, Host, PROTOCOL, Result};
use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::service::{Reply, Service};

/// §10.1 default port (D15).
pub const DEFAULT_PORT: u16 = 7357;

/// The flags of §10.1.
#[derive(Debug, Clone)]
pub struct Options {
    /// `0`: a free port chosen by the OS.
    pub port: u16,
    pub host: String,
    pub token: Option<String>,
    pub fixture: Option<PathBuf>,
    pub keep_apps: bool,
    pub exit_with: Option<u32>,
    /// Directories `out` of `record/stop` may name besides the defaults.
    pub out_dirs: Vec<PathBuf>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            port: DEFAULT_PORT,
            host: "127.0.0.1".to_owned(),
            token: None,
            fixture: None,
            keep_apps: false,
            exit_with: None,
            out_dirs: Vec::new(),
        }
    }
}

/// §10.1 readiness line; a struct so the keys keep the documented order.
#[derive(Serialize)]
struct Listening<'a> {
    event: &'static str,
    url: &'a str,
    port: u16,
    pid: u32,
    state_file: &'a Path,
}

/// §10.1 state file: what an SDK on this machine needs to connect.
#[derive(Serialize, serde::Deserialize)]
struct StateFile {
    url: String,
    port: u16,
    pid: u32,
    token: String,
    version: String,
    protocol: u32,
}

/// `GET /v1/health`.
#[derive(Serialize)]
struct Health {
    name: &'static str,
    version: &'static str,
    protocol: u32,
    pid: u32,
    fixture: bool,
    /// What this server can do beyond protocol 1 (batch 24): SDKs tell an
    /// older server from an error by it.
    features: &'static [&'static str],
}

/// `health.features`: fields and paths are only ever added.
pub const FEATURES: &[&str] = &["marks", "record"];

struct Shared {
    service: Arc<Mutex<Service>>,
    token: String,
    /// `Host` values a request may carry (§10.2, DNS rebinding).
    hosts: Vec<String>,
    health: Value,
    state_file: PathBuf,
    stop: Arc<Notify>,
}

/// Runs the server until `POST /v1/shutdown`, Ctrl+C/SIGTERM or the death
/// of `--exit-with`; then closes the applications it launched (unless
/// `--keep-apps`) and removes the state file.
pub fn serve(options: Options, host: Box<dyn Host>) -> Result<()> {
    let loopback = is_loopback(&options.host);
    if !loopback && options.token.is_none() {
        return Err(Error::usage(format!(
            "`--host {}` is reachable from other machines: it needs `--token`",
            options.host
        ))
        .with_fix("pass `--token <secret>` and give the same token to the clients"));
    }
    if options.token.as_deref().is_some_and(str::is_empty) {
        return Err(Error::usage("`--token` must not be empty"));
    }

    let listener = bind(&options.host, options.port)?;
    let port = listener
        .local_addr()
        .map_err(|err| Error::internal(format!("cannot read the bound address: {err}")))?
        .port();
    listener
        .set_nonblocking(true)
        .map_err(|err| Error::internal(format!("cannot configure the socket: {err}")))?;

    let token = match &options.token {
        Some(token) => token.clone(),
        None => random_token()?,
    };
    let url_host = if options.host.contains(':') {
        format!("[{}]", options.host)
    } else {
        options.host.clone()
    };
    let url = format!("http://{url_host}:{port}");
    let pid = std::process::id();
    let state_file = state_dir()?.join(format!("serve-{port}.json"));
    write_state(
        &state_file,
        &StateFile {
            url: url.clone(),
            port,
            pid,
            token: token.clone(),
            version: env!("CARGO_PKG_VERSION").to_owned(),
            protocol: PROTOCOL,
        },
    )?;

    let mut hosts = vec![format!("127.0.0.1:{port}"), format!("localhost:{port}")];
    if !matches!(options.host.as_str(), "127.0.0.1" | "localhost") {
        hosts.push(format!("{url_host}:{port}"));
    }
    let service = Arc::new(Mutex::new(
        Service::new(host, options.fixture.clone()).with_out_dirs(options.out_dirs.clone()),
    ));
    let stop = Arc::new(Notify::new());
    let shared = Arc::new(Shared {
        service: service.clone(),
        token,
        hosts,
        health: json!(Health {
            name: "guiro",
            version: env!("CARGO_PKG_VERSION"),
            protocol: PROTOCOL,
            pid,
            fixture: options.fixture.is_some(),
            features: FEATURES,
        }),
        state_file: state_file.clone(),
        stop: stop.clone(),
    });

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|err| Error::internal(format!("cannot start the runtime: {err}")))?;
    let served = runtime.block_on(async {
        let listener = tokio::net::TcpListener::from_std(listener)
            .map_err(|err| Error::internal(format!("cannot serve the socket: {err}")))?;
        watch_signals(stop.clone());
        if let Some(parent) = options.exit_with {
            watch_parent(parent, service.clone(), stop.clone());
        }
        let line = serde_json::to_string(&Listening {
            event: "listening",
            url: &url,
            port,
            pid,
            state_file: &state_file,
        })?;
        // The one line on stdout (§10.1): an SDK reads it to know the port.
        let mut stdout = std::io::stdout().lock();
        let _ = writeln!(stdout, "{line}");
        let _ = stdout.flush();
        drop(stdout);
        eprintln!(
            "guiro: listening on {url} (state file {})",
            state_file.display()
        );

        let app = Router::new().fallback(handle).with_state(shared);
        axum::serve(listener, app)
            .with_graceful_shutdown(async move { stop.notified().await })
            .await
            .map_err(|err| Error::internal(format!("the server stopped: {err}")))
    });
    // Outside the runtime: a platform provider may own a runtime of its own,
    // and that must not be dropped inside `block_on` (batch 08).
    drop(runtime);
    eprintln!("guiro: stopping");
    service
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .close(!options.keep_apps);
    let _ = std::fs::remove_file(&state_file);
    served
}

fn is_loopback(host: &str) -> bool {
    host == "localhost" || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// §10.1: a port in use is exit 10 `port_in_use`, with who holds it when the
/// state files tell.
fn bind(host: &str, port: u16) -> Result<TcpListener> {
    TcpListener::bind((host, port)).map_err(|err| {
        let taken = matches!(
            err.kind(),
            std::io::ErrorKind::AddrInUse | std::io::ErrorKind::PermissionDenied
        );
        if !taken {
            return Error::usage(format!("cannot listen on {host}:{port}: {err}"));
        }
        let holder = state_dir()
            .ok()
            .map(|dir| dir.join(format!("serve-{port}.json")))
            .and_then(|path| {
                let text = std::fs::read_to_string(&path).ok()?;
                let state: StateFile = serde_json::from_str(&text).ok()?;
                Some(format!(
                    "`guiro serve` pid {} holds it (state file {})",
                    state.pid,
                    path.display()
                ))
            });
        let why = match (holder, err.kind()) {
            (Some(holder), _) => holder,
            (None, std::io::ErrorKind::PermissionDenied) => {
                "the OS refuses it: on Windows it may be in an excluded port range \
                 (`netsh int ipv4 show excludedportrange protocol=tcp`)"
                    .to_owned()
            }
            (None, _) => "another program listens there".to_owned(),
        };
        Error::new(
            ErrorCode::PortInUse,
            format!("port {port} on {host} is taken: {err}"),
        )
        .with_fix(format!(
            "{why}; pass `--port 0` for a free port, or `--port N` for another"
        ))
    })
}

fn random_token() -> Result<String> {
    let mut bytes = [0u8; 24];
    getrandom::fill(&mut bytes)
        .map_err(|err| Error::internal(format!("no randomness for the token: {err}")))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

pub fn state_dir() -> Result<PathBuf> {
    guiro_core::run_dir()
}

/// Owner-only (§10.1): the file holds the token.
fn write_state(path: &Path, state: &StateFile) -> Result<()> {
    let text = serde_json::to_string(state)?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(path)
        .map_err(|err| Error::internal(format!("cannot write {}: {err}", path.display())))?;
    file.write_all(text.as_bytes())
        .map_err(|err| Error::internal(format!("cannot write {}: {err}", path.display())))?;
    Ok(())
}

fn watch_signals(stop: Arc<Notify>) {
    let on_ctrl_c = stop.clone();
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            on_ctrl_c.notify_one();
        }
    });
    #[cfg(unix)]
    tokio::spawn(async move {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut term) = signal(SignalKind::terminate()) {
            term.recv().await;
            stop.notify_one();
        }
    });
}

/// §10.1 `--exit-with PID`: a test run that crashed does not leave the
/// server behind.
fn watch_parent(pid: u32, service: Arc<Mutex<Service>>, stop: Arc<Notify>) {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_millis(500)).await;
            let service = service.clone();
            let alive = tokio::task::spawn_blocking(move || {
                service
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .host()
                    .alive(pid)
            })
            .await
            .unwrap_or(true);
            if !alive {
                eprintln!("guiro: pid {pid} (--exit-with) is gone");
                stop.notify_one();
                return;
            }
        }
    });
}

async fn handle(
    State(shared): State<Arc<Shared>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let started = Instant::now();
    let path = uri.path().to_owned();
    let response = match respond(&shared, &method, &uri, &headers, body).await {
        Ok(Reply::Json(value)) => json_response(StatusCode::OK, &value),
        Ok(Reply::Png(bytes)) => Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "image/png")
            .body(Body::from(bytes))
            .unwrap_or_default(),
        Ok(Reply::Video(video)) => Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "video/mp4")
            .header("X-Guiro-Frames", video.frames)
            .header("X-Guiro-Dropped", video.dropped)
            .header("X-Guiro-Duration-Ms", video.duration_ms)
            .header(
                "X-Guiro-Truncated",
                if video.truncated { "true" } else { "false" },
            )
            .body(Body::from(video.bytes))
            .unwrap_or_default(),
        Err(err) => {
            let value = serde_json::to_value(&err).unwrap_or_else(|_| json!({}));
            json_response(status_of(err.code), &value)
        }
    };
    eprintln!(
        "guiro: {method} {path} {} {} ms",
        response.status().as_u16(),
        started.elapsed().as_millis()
    );
    response
}

async fn respond(
    shared: &Shared,
    method: &Method,
    uri: &Uri,
    headers: &HeaderMap,
    body: Bytes,
) -> Result<Reply> {
    // §10.2, in this order: a browser, a foreign Host, then the token.
    if headers.contains_key(header::ORIGIN) {
        return Err(forbidden(
            "requests from a browser (with an `Origin` header) are refused",
        ));
    }
    let host = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    if !shared.hosts.iter().any(|allowed| allowed == host) {
        return Err(forbidden(format!(
            "`Host: {host}` is not this server (expected {})",
            shared.hosts.join(" or ")
        )));
    }
    let path = uri.path();
    if path == "/v1/health" {
        return if *method == Method::GET {
            Ok(Reply::Json(shared.health.clone()))
        } else {
            Err(Error::usage(format!("{path} is `GET`, not `{method}`")))
        };
    }
    let presented = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "));
    match presented {
        None => {
            return Err(
                forbidden("no `Authorization: Bearer <token>`").with_fix(format!(
                    "the token is in the state file {}",
                    shared.state_file.display()
                )),
            );
        }
        Some(token) if !same(token.as_bytes(), shared.token.as_bytes()) => {
            return Err(forbidden("wrong token").with_fix(format!(
                "the token is in the state file {}",
                shared.state_file.display()
            )));
        }
        Some(_) => {}
    }
    if path == "/v1/shutdown" {
        if *method != Method::POST {
            return Err(Error::usage(format!("{path} is `POST`, not `{method}`")));
        }
        // Graceful: this answer is still sent, then the server stops.
        shared.stop.notify_one();
        return Ok(Reply::Json(json!({ "ok": true })));
    }

    let body: Value = if body.iter().all(u8::is_ascii_whitespace) {
        json!({})
    } else {
        serde_json::from_slice(&body)
            .map_err(|err| Error::usage(format!("the body is not JSON: {err}")))?
    };
    let query = parse_query(uri.query().unwrap_or(""));
    let method = method.as_str().to_owned();
    let path = path.to_owned();
    let service = shared.service.clone();
    tokio::task::spawn_blocking(move || {
        // A request that panicked leaves the service as it was; the server
        // goes on rather than refusing every later request.
        service
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .dispatch(&method, &path, &query, body)
    })
    .await
    .unwrap_or_else(|join| Err(Error::internal(format!("the request failed: {join}"))))
}

fn forbidden(message: impl Into<String>) -> Error {
    Error::new(ErrorCode::Forbidden, message)
}

/// Compares without stopping at the first difference.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// §10.3: the code decides the status; clients read `error`, the status is
/// for people and `curl`.
#[must_use]
pub fn status_of(code: ErrorCode) -> StatusCode {
    match code {
        ErrorCode::Usage => StatusCode::BAD_REQUEST,
        ErrorCode::Forbidden | ErrorCode::PermissionDenied => StatusCode::FORBIDDEN,
        ErrorCode::NotFound => StatusCode::NOT_FOUND,
        ErrorCode::Timeout => StatusCode::REQUEST_TIMEOUT,
        ErrorCode::Ambiguous => StatusCode::CONFLICT,
        ErrorCode::Stale => StatusCode::GONE,
        ErrorCode::Disabled => StatusCode::UNPROCESSABLE_ENTITY,
        ErrorCode::Unsupported => StatusCode::NOT_IMPLEMENTED,
        ErrorCode::Internal | ErrorCode::PortInUse => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

fn json_response(status: StatusCode, value: &Value) -> Response {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(value.to_string()))
        .unwrap_or_default()
}

/// `a=b&c=d`, percent-decoded (`GET /v1/doctor?app=…`).
fn parse_query(query: &str) -> BTreeMap<String, String> {
    query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            (decode(key), decode(value))
        })
        .collect()
}

fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => out.push(b' '),
            b'%' if index + 2 < bytes.len() => {
                let hex = |byte: u8| (byte as char).to_digit(16);
                match (hex(bytes[index + 1]), hex(bytes[index + 2])) {
                    (Some(high), Some(low)) => {
                        out.push(u8::try_from(high * 16 + low).unwrap_or(b'?'));
                        index += 2;
                    }
                    _ => out.push(b'%'),
                }
            }
            byte => out.push(byte),
        }
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_query_is_percent_decoded() {
        let query = parse_query("app=kesl%2Dgui&x=a+b&flag");
        assert_eq!(query["app"], "kesl-gui");
        assert_eq!(query["x"], "a b");
        assert_eq!(query["flag"], "");
        assert_eq!(decode("100%"), "100%");
        assert_eq!(decode("%zz"), "%zz");
    }

    #[test]
    fn every_code_has_the_status_of_the_contract() {
        assert_eq!(status_of(ErrorCode::Usage), 400);
        assert_eq!(status_of(ErrorCode::Forbidden), 403);
        assert_eq!(status_of(ErrorCode::PermissionDenied), 403);
        assert_eq!(status_of(ErrorCode::NotFound), 404);
        assert_eq!(status_of(ErrorCode::Timeout), 408);
        assert_eq!(status_of(ErrorCode::Ambiguous), 409);
        assert_eq!(status_of(ErrorCode::Stale), 410);
        assert_eq!(status_of(ErrorCode::Disabled), 422);
        assert_eq!(status_of(ErrorCode::Internal), 500);
        assert_eq!(status_of(ErrorCode::Unsupported), 501);
    }

    #[test]
    fn only_loopback_listens_without_a_token() {
        assert!(is_loopback("127.0.0.1"));
        assert!(is_loopback("::1"));
        assert!(is_loopback("localhost"));
        assert!(!is_loopback("0.0.0.0"));
        assert!(!is_loopback("192.168.1.5"));
    }

    #[test]
    fn tokens_compare_in_full() {
        assert!(same(b"abc", b"abc"));
        assert!(!same(b"abc", b"abd"));
        assert!(!same(b"abc", b"ab"));
    }
}
