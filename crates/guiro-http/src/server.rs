//! `guiro serve` (§10.1, §10.2): the socket, the checks every request goes
//! through, the state file and the readiness line. Providers are synchronous
//! (D6): each request runs on tokio's blocking pool, one at a time behind a
//! mutex, since a GUI answers one caller at a time anyway.
//!
//! Any program of any user of the machine can connect. Until a request has
//! shown the token it costs the server little (batch 31): its body is not
//! kept, its headers have a deadline and the connections a limit.

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::io::Write as _;
use std::net::{IpAddr, SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, TryLockError};
use std::time::{Duration, Instant};

use guiro_core::{Error, ErrorCode, Host, PROTOCOL, Result, printable};
use http_body_util::{BodyExt as _, Full, LengthLimitError, Limited};
use hyper::body::{Body, Bytes, Incoming};
use hyper::header::{self, HeaderMap};
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode, Uri};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde::Serialize;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::sync::{Notify, Semaphore, watch};
use tokio::task::JoinSet;

use crate::config;
use crate::service::{Reply, Service};

/// Requests served at the same time; more wait to be accepted.
const MAX_CONNECTIONS: usize = 64;
/// For the request line and the headers.
const HEADER_TIMEOUT: Duration = Duration::from_secs(10);
/// For the body, and its size.
const BODY_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_BODY: usize = 2 * 1024 * 1024;
/// What a refused request may still send before its connection closes.
const DRAIN_TIMEOUT: Duration = Duration::from_secs(1);
/// Before the answer to a wrong token.
const WRONG_TOKEN_DELAY: Duration = Duration::from_millis(500);
/// How long a stop waits for the requests that are still being answered.
const STOP_GRACE: Duration = Duration::from_secs(5);

/// §10.1 default port (D15).
pub const DEFAULT_PORT: u16 = 7357;

/// The flags of §10.1.
#[derive(Debug, Clone)]
pub struct Options {
    /// `0`: a free port chosen by the OS.
    pub port: u16,
    pub host: String,
    /// A token the clients may present besides the one of the state file.
    pub token: Option<String>,
    /// The `config.toml` whose token is accepted too. It is read at every
    /// request: `guiro token --rotate` holds at once.
    pub config: Option<PathBuf>,
    /// Listen on an address other machines reach although HTTP is plain text.
    pub insecure_http: bool,
    /// Only look: no launch, act or recording.
    pub read_only: bool,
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
            config: None,
            insecure_http: false,
            read_only: false,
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
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    read_only: bool,
}

/// `health.features`: fields and paths are only ever added.
pub const FEATURES: &[&str] = &["marks", "record"];

struct Shared {
    service: Arc<Mutex<Service>>,
    /// The random one of this start, and `Options::token`.
    tokens: Vec<String>,
    config: Option<PathBuf>,
    /// `Host` values a request may carry (§10.2, DNS rebinding).
    hosts: Vec<String>,
    /// Listening on every address: `Host` may be any literal address with
    /// this port. Rebinding needs a name, and names stay refused.
    any_address: Option<u16>,
    health: Value,
    stop: Arc<Notify>,
}

impl Shared {
    fn knows(&self, presented: &str) -> bool {
        let config = self.config.as_deref().and_then(config::current_token);
        // No early exit: the time does not tell which one was close.
        self.tokens
            .iter()
            .chain(&config)
            .fold(false, |known, token| {
                known | same(presented.as_bytes(), token.as_bytes())
            })
    }

    fn is_this_server(&self, host: &str) -> bool {
        self.hosts.iter().any(|allowed| allowed == host)
            || self
                .any_address
                .is_some_and(|port| is_literal_address(host, port))
    }
}

fn is_literal_address(host: &str, port: u16) -> bool {
    host.parse::<SocketAddr>()
        .is_ok_and(|addr| addr.port() == port)
}

/// Runs the server until `POST /v1/shutdown`, Ctrl+C/SIGTERM or the death
/// of `--exit-with`; then closes the applications it launched (unless
/// `--keep-apps`) and removes the state file.
pub fn serve(options: Options, host: Box<dyn Host>) -> Result<()> {
    let host: Arc<dyn Host> = host.into();
    if !is_loopback(&options.host) {
        if !options.insecure_http {
            return Err(Error::usage(format!(
                "`--host {}` is reachable from other machines, and HTTP is not encrypted: \
                 whoever is on the way reads the token and everything else",
                options.host
            ))
            .with_fix(format!(
                "keep 127.0.0.1 and let the other machine come through SSH: \
                 `ssh -L {port}:127.0.0.1:{port} <this computer>`; in a network where \
                 nobody listens, `--insecure-http`",
                port = options.port
            )));
        }
        let config = options.config.as_deref().and_then(config::current_token);
        if options.token.is_none() && config.is_none() {
            return Err(Error::usage(format!(
                "`--host {}` needs a token that the other machines can be given",
                options.host
            ))
            .with_fix("`guiro token` creates one in your config and prints it"));
        }
        eprintln!(
            "guiro: warning: {} is served without encryption, the token can be read on the way",
            options.host
        );
    }
    if let Some(token) = &options.token {
        config::check_token(token, "`GUIRO_TOKEN` or `--token`")?;
    }

    let listener = bind(&options.host, options.port)?;
    let port = listener
        .local_addr()
        .map_err(|err| Error::internal(format!("cannot read the bound address: {err}")))?
        .port();
    listener
        .set_nonblocking(true)
        .map_err(|err| Error::internal(format!("cannot configure the socket: {err}")))?;

    // A new one at every start, for the programs of this user on this machine
    // (the state file). A token that lasts is never written there.
    let token = config::random_token()?;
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
    let any_address = options
        .host
        .parse::<IpAddr>()
        .is_ok_and(|ip| ip.is_unspecified())
        .then_some(port);
    let service = Service::new(host.clone(), options.fixture.clone())
        .with_out_dirs(options.out_dirs.clone())
        .read_only(options.read_only);
    let launched = service.launched();
    let service = Arc::new(Mutex::new(service));
    let stop = Arc::new(Notify::new());
    let shared = Arc::new(Shared {
        service: service.clone(),
        tokens: std::iter::once(token)
            .chain(options.token.clone())
            .collect(),
        config: options.config.clone(),
        hosts,
        any_address,
        health: json!(Health {
            name: "guiro",
            version: env!("CARGO_PKG_VERSION"),
            protocol: PROTOCOL,
            pid,
            fixture: options.fixture.is_some(),
            features: FEATURES,
            read_only: options.read_only,
        }),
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
            watch_parent(parent, host.clone(), stop.clone());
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

        accept(listener, shared, &stop).await;
        Ok(())
    });
    eprintln!("guiro: stopping");
    // First: what follows may wait for a request that hangs, and its clients
    // are to find no server here.
    let _ = std::fs::remove_file(&state_file);
    // Not `drop`, which waits for the request that is running, however long.
    runtime.shutdown_timeout(Duration::from_millis(100));
    if !options.keep_apps {
        launched.close(&*host);
    }
    // Outside the runtime: a platform provider may own a runtime of its own,
    // and that must not be dropped inside `block_on` (batch 08).
    finish(&service);
    served
}

/// Ends the recording and drops the provider, unless a request still holds
/// them after [`STOP_GRACE`]: the process exits without it then.
fn finish(service: &Mutex<Service>) {
    let deadline = Instant::now() + STOP_GRACE;
    loop {
        match service.try_lock() {
            Ok(mut service) => return service.close(),
            Err(TryLockError::Poisoned(service)) => return service.into_inner().close(),
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(TryLockError::WouldBlock) => {
                eprintln!("guiro: a request is still running, stopping without it");
                return;
            }
        }
    }
}

/// Serves connections until `stop`, then gives the open ones [`STOP_GRACE`]
/// to send their answer.
async fn accept(listener: tokio::net::TcpListener, shared: Arc<Shared>, stop: &Notify) {
    let slots = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    let (stopping, stopped) = watch::channel(());
    let mut open = JoinSet::new();
    let accepting = async {
        loop {
            let Ok(slot) = slots.clone().acquire_owned().await else {
                return;
            };
            match listener.accept().await {
                Ok((stream, _)) => {
                    let serving = connection(stream, shared.clone(), stopped.clone());
                    open.spawn(async move {
                        serving.await;
                        drop(slot);
                    });
                }
                // A connection that was gone already, or no descriptors left:
                // neither ends the server.
                Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
            }
            while open.try_join_next().is_some() {}
        }
    };
    tokio::select! {
        () = accepting => {}
        () = stop.notified() => {}
    }
    drop(listener);
    drop(stopping);
    let _ = tokio::time::timeout(STOP_GRACE, async {
        while open.join_next().await.is_some() {}
    })
    .await;
}

/// One connection, one request: an idle one would hold a slot, and closing it
/// on a timer would race with the client's next request.
async fn connection(stream: TcpStream, shared: Arc<Shared>, mut stopped: watch::Receiver<()>) {
    let _ = stream.set_nodelay(true);
    let service = service_fn(move |request| {
        let shared = shared.clone();
        async move { Ok::<_, Infallible>(handle(&shared, request).await) }
    });
    let connection = hyper::server::conn::http1::Builder::new()
        .timer(TokioTimer::new())
        .header_read_timeout(HEADER_TIMEOUT)
        .keep_alive(false)
        .serve_connection(TokioIo::new(stream), service);
    let mut connection = std::pin::pin!(connection);
    tokio::select! {
        _ = connection.as_mut() => return,
        _ = stopped.changed() => {}
    }
    connection.as_mut().graceful_shutdown();
    let _ = connection.await;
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

pub fn state_dir() -> Result<PathBuf> {
    guiro_core::run_dir()
}

/// Owner-only (§10.1): the file holds the token.
fn write_state(path: &Path, state: &StateFile) -> Result<()> {
    let text = serde_json::to_string(state)?;
    // What a server that was killed left, and whatever its permissions are.
    let _ = std::fs::remove_file(path);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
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
/// server behind, not even with a request that hangs.
fn watch_parent(pid: u32, host: Arc<dyn Host>, stop: Arc<Notify>) {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_millis(500)).await;
            let host = host.clone();
            let alive = tokio::task::spawn_blocking(move || host.alive(pid))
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

async fn handle(shared: &Shared, request: Request<Incoming>) -> Response<Full<Bytes>> {
    let started = Instant::now();
    let (head, mut body) = request.into_parts();
    let (method, uri) = (head.method, head.uri);
    let path = uri.path().to_owned();
    let response = match respond(shared, &method, &uri, &head.headers, &mut body).await {
        Ok(Reply::Json(value)) => json_response(StatusCode::OK, &value),
        Ok(Reply::Png(bytes)) => Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "image/png")
            .body(Full::from(bytes))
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
            .body(Full::from(video.bytes))
            .unwrap_or_default(),
        Err(err) => {
            let value = serde_json::to_value(&err).unwrap_or_else(|_| json!({}));
            json_response(status_of(err.code), &value)
        }
    };
    // A connection closed with data unread is reset, and the client may lose
    // the answer: what a refused request still sends is read and dropped.
    let _ = tokio::time::timeout(DRAIN_TIMEOUT, drain(body)).await;
    eprintln!(
        "guiro: {method} {} {} {} ms",
        printable(&path),
        response.status().as_u16(),
        started.elapsed().as_millis()
    );
    response
}

async fn drain(mut body: Incoming) {
    let mut left = MAX_BODY;
    while let Some(Ok(frame)) = body.frame().await {
        left = match left.checked_sub(frame.data_ref().map_or(0, Bytes::len)) {
            Some(left) => left,
            None => return,
        };
    }
}

/// The whole body, within [`MAX_BODY`] and [`BODY_TIMEOUT`].
async fn read_body(body: &mut Incoming) -> Result<Bytes> {
    let too_large = || Error::usage(format!("the body is larger than {MAX_BODY} bytes"));
    if body.size_hint().lower() > MAX_BODY as u64 {
        return Err(too_large());
    }
    match tokio::time::timeout(BODY_TIMEOUT, Limited::new(body, MAX_BODY).collect()).await {
        Ok(Ok(body)) => Ok(body.to_bytes()),
        Ok(Err(err)) if err.is::<LengthLimitError>() => Err(too_large()),
        Ok(Err(err)) => Err(Error::usage(format!("the body did not arrive: {err}"))),
        Err(_) => Err(Error::new(
            ErrorCode::Timeout,
            format!("no whole body in {} s", BODY_TIMEOUT.as_secs()),
        )),
    }
}

async fn respond(
    shared: &Shared,
    method: &Method,
    uri: &Uri,
    headers: &HeaderMap,
    body: &mut Incoming,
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
    if !shared.is_this_server(host) {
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
    // No path in the answer: whoever asks has not shown who they are.
    let fix = "the user who runs the server gets the token from `guiro token`; an SDK on the \
               same machine reads it from the server's state file";
    match presented {
        None => return Err(forbidden("no `Authorization: Bearer <token>`").with_fix(fix)),
        Some(token) if !shared.knows(token) => {
            tokio::time::sleep(WRONG_TOKEN_DELAY).await;
            return Err(forbidden("wrong token").with_fix(fix));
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

    let body = read_body(body).await?;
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

fn json_response(status: StatusCode, value: &Value) -> Response<Full<Bytes>> {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Full::from(value.to_string()))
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
    fn on_every_address_names_are_still_refused() {
        assert!(is_literal_address("192.168.1.5:7357", 7357));
        assert!(is_literal_address("[fe80::1]:7357", 7357));
        assert!(!is_literal_address("192.168.1.5:80", 7357));
        assert!(!is_literal_address("evil.example:7357", 7357));
        assert!(!is_literal_address("", 7357));
    }

    #[test]
    fn tokens_compare_in_full() {
        assert!(same(b"abc", b"abc"));
        assert!(!same(b"abc", b"abd"));
        assert!(!same(b"abc", b"ab"));
    }
}
