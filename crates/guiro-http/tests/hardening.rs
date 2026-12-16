//! Batch 31: what a client without the token, or with an unreasonable
//! request, can do to `guiro serve`.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use guiro_core::{
    Check, Error, ErrorCode, FixtureProvider, Host, LaunchRequest, Launched, Provider, Result,
};
use guiro_http::{Options, Service, serve, state_dir};
use serde_json::{Value, json};

const FIRST: &str = "first-0123456789abcdef-0123";
const SECOND: &str = "second-0123456789abcdef-012";

/// The sample fixture; `launch` "starts" pid 4242, and `doctor` hangs.
#[derive(Default)]
struct TestHost {
    closed: Mutex<Vec<u32>>,
    hanging: AtomicBool,
    parent_gone: AtomicBool,
}

impl Host for TestHost {
    fn open(&self) -> Result<Box<dyn Provider>> {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/sample-app.json");
        Ok(Box::new(FixtureProvider::from_file(&path)?))
    }
    fn launch(&self, _: &LaunchRequest) -> Result<Launched> {
        Ok(Launched {
            pid: 4242,
            app: None,
            log: None,
            note: None,
        })
    }
    fn doctor(&self, _: Option<&str>) -> Vec<Check> {
        self.hanging.store(true, Ordering::SeqCst);
        std::thread::sleep(Duration::from_secs(60));
        Vec::new()
    }
    fn close(&self, pid: u32, _: Duration) -> Result<bool> {
        self.closed.lock().unwrap().push(pid);
        Ok(false)
    }
    fn alive(&self, pid: u32) -> bool {
        pid == 4242 || !self.parent_gone.load(Ordering::SeqCst)
    }
}

/// `serve` takes a `Box`; the test keeps looking at the host.
struct SharedHost(Arc<TestHost>);

impl Host for SharedHost {
    fn open(&self) -> Result<Box<dyn Provider>> {
        self.0.open()
    }
    fn launch(&self, request: &LaunchRequest) -> Result<Launched> {
        self.0.launch(request)
    }
    fn doctor(&self, app: Option<&str>) -> Vec<Check> {
        self.0.doctor(app)
    }
    fn close(&self, pid: u32, timeout: Duration) -> Result<bool> {
        self.0.close(pid, timeout)
    }
    fn alive(&self, pid: u32) -> bool {
        self.0.alive(pid)
    }
}

struct Server {
    port: u16,
    token: String,
    host: Arc<TestHost>,
    thread: JoinHandle<Result<()>>,
}

impl Server {
    fn start(options: Options) -> Self {
        let port = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        let host = Arc::new(TestHost::default());
        let served = SharedHost(host.clone());
        let options = Options { port, ..options };
        let thread = std::thread::spawn(move || serve(options, Box::new(served)));
        let path = state_dir().unwrap().join(format!("serve-{port}.json"));
        let deadline = Instant::now() + Duration::from_secs(10);
        let token = loop {
            if let Ok(text) = std::fs::read_to_string(&path)
                && let Ok(state) = serde_json::from_str::<Value>(&text)
            {
                break state["token"].as_str().unwrap().to_owned();
            }
            assert!(Instant::now() < deadline, "the server did not start");
            std::thread::sleep(Duration::from_millis(20));
        };
        Self {
            port,
            token,
            host,
            thread,
        }
    }

    fn connect(&self) -> TcpStream {
        let stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(30)))
            .unwrap();
        stream
    }

    /// Sends the head of a request and `body`, which may be shorter than
    /// `length` says.
    fn send(&self, token: &str, method: &str, path: &str, length: usize, body: &str) -> TcpStream {
        let mut stream = self.connect();
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {token}\r\n\
             Content-Length: {length}\r\n\r\n{body}",
            self.port
        )
        .unwrap();
        stream
    }

    fn request(&self, token: &str, method: &str, path: &str, body: &Value) -> (u16, String) {
        let body = body.to_string();
        answer(&mut self.send(token, method, path, body.len(), &body))
    }

    fn stop(self) {
        let (status, _) = self.request(&self.token, "POST", "/v1/shutdown", &json!({}));
        assert_eq!(status, 200);
        self.thread.join().unwrap().unwrap();
    }
}

fn answer(stream: &mut TcpStream) -> (u16, String) {
    let mut raw = String::new();
    stream.read_to_string(&mut raw).unwrap();
    let status = raw.split_whitespace().nth(1).expect("no answer");
    let body = raw.split("\r\n\r\n").nth(1).unwrap_or("");
    (status.parse().unwrap(), body.to_owned())
}

#[test]
fn a_wrong_token_is_refused_before_the_body_arrives_and_learns_nothing() {
    let server = Server::start(Options::default());
    let started = Instant::now();
    // A megabyte is promised and never sent.
    let (status, body) = answer(&mut server.send(FIRST, "POST", "/v1/act", 1 << 20, "{"));
    assert_eq!(status, 403, "{body}");
    assert!(body.contains("wrong token"), "{body}");
    assert!(started.elapsed() < Duration::from_secs(5));
    // The pause after a wrong guess.
    assert!(started.elapsed() >= Duration::from_millis(500));
    assert!(!body.contains("serve-"), "{body}");
    assert!(!body.contains(&server.token), "{body}");
    server.stop();
}

#[test]
fn a_refused_request_gets_its_answer_after_a_large_body() {
    let server = Server::start(Options::default());
    let body = "x".repeat(1 << 20);
    let (status, _) = answer(&mut server.send(FIRST, "POST", "/v1/act", body.len(), &body));
    assert_eq!(status, 403);
    server.stop();
}

#[test]
fn a_body_over_the_limit_is_a_usage_error() {
    let server = Server::start(Options::default());
    let token = server.token.clone();
    let (status, body) = answer(&mut server.send(&token, "POST", "/v1/find", 3 << 20, "{"));
    assert_eq!(status, 400, "{body}");
    assert!(body.contains("\"error\":\"usage\""), "{body}");
    server.stop();
}

#[test]
fn connections_that_say_nothing_do_not_lock_the_others_out() {
    let server = Server::start(Options::default());
    // More than the server serves at a time, half of them in mid-header.
    let idle: Vec<TcpStream> = (0..80)
        .map(|n| {
            let mut stream = server.connect();
            if n % 2 == 0 {
                write!(stream, "GET /v1/health HTTP/1.1\r\nHost: ").unwrap();
            }
            stream
        })
        .collect();
    let started = Instant::now();
    let (status, _) = server.request(&server.token, "GET", "/v1/health", &json!({}));
    assert_eq!(status, 200);
    assert!(started.elapsed() < Duration::from_secs(25));
    // The first ones were closed by the server, not only passed by.
    for mut stream in idle.into_iter().take(10) {
        let mut rest = Vec::new();
        let _ = stream.read_to_end(&mut rest);
    }
    server.stop();
}

#[test]
fn a_token_of_the_config_works_until_it_is_replaced() {
    let path = temp("rotate");
    write_config(&path, FIRST);
    let server = Server::start(Options {
        config: Some(path.clone()),
        token: Some("option-0123456789abcdef-0123".to_owned()),
        ..Options::default()
    });
    let apps = |token: &str| server.request(token, "GET", "/v1/apps", &json!({})).0;
    assert_eq!(apps(FIRST), 200);
    assert_eq!(apps("option-0123456789abcdef-0123"), 200);
    assert_eq!(apps(&server.token), 200);
    assert_eq!(apps(SECOND), 403);
    write_config(&path, SECOND);
    assert_eq!(apps(FIRST), 403);
    assert_eq!(apps(SECOND), 200);
    // A weak one in the file is no token, whatever the client sends.
    write_config(&path, "weak");
    assert_eq!(apps("weak"), 403);
    let state = state_dir()
        .unwrap()
        .join(format!("serve-{}.json", server.port));
    let state = std::fs::read_to_string(state).unwrap();
    assert!(!state.contains("option-"), "a lasting token on disk");
    server.stop();
    std::fs::remove_file(path).unwrap();
}

#[test]
fn a_weak_token_or_an_open_address_does_not_start() {
    let refused = |options: Options| {
        let host = SharedHost(Arc::default());
        let err = serve(Options { port: 0, ..options }, Box::new(host)).unwrap_err();
        assert_eq!(err.code, ErrorCode::Usage);
        guiro_core::error_text(&err)
    };
    for weak in ["", "hunter2", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"] {
        let text = refused(Options {
            token: Some(weak.to_owned()),
            ..Options::default()
        });
        assert!(weak.is_empty() || !text.contains(weak), "{text}");
    }
    // With a token, but nobody agreed to sending it in the clear.
    let text = refused(Options {
        host: "0.0.0.0".to_owned(),
        token: Some(FIRST.to_owned()),
        ..Options::default()
    });
    assert!(text.contains("not encrypted"), "{text}");
    let text = refused(Options {
        host: "0.0.0.0".to_owned(),
        insecure_http: true,
        ..Options::default()
    });
    assert!(text.contains("guiro token"), "{text}");
}

#[test]
fn a_request_that_hangs_holds_neither_the_stop_nor_the_applications() {
    let server = Server::start(Options {
        exit_with: Some(1),
        ..Options::default()
    });
    let launch = json!({ "command": "sample-app", "probe": "none" });
    let (status, body) = server.request(&server.token, "POST", "/v1/launch", &launch);
    assert_eq!(status, 200, "{body}");
    let _hanging = server.send(&server.token, "GET", "/v1/doctor", 0, "");
    while !server.host.hanging.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(10));
    }
    let started = Instant::now();
    server.host.parent_gone.store(true, Ordering::SeqCst);
    server.thread.join().unwrap().unwrap();
    assert!(
        started.elapsed() < Duration::from_secs(15),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(*server.host.closed.lock().unwrap(), [4242]);
}

fn dispatch(service: &mut Service, path: &str, body: Value) -> Result<()> {
    service
        .dispatch("POST", path, &BTreeMap::new(), body)
        .map(|_| ())
}

#[test]
fn read_only_looks_and_does_not_touch() {
    let mut service = Service::new(Arc::new(TestHost::default()), None).read_only(true);
    for (path, body) in [
        ("/v1/launch", json!({ "command": "x" })),
        ("/v1/close", json!({ "pid": 1 })),
        (
            "/v1/act",
            json!({ "action": "invoke", "selector": r#"button[name="Scan"]"# }),
        ),
        ("/v1/record/start", json!({ "screen": true })),
        ("/v1/record/stop", json!({ "id": "r1" })),
        ("/v1/fixture/reset", json!({})),
    ] {
        let err = dispatch(&mut service, path, body).unwrap_err();
        assert_eq!(err.code, ErrorCode::Forbidden, "{path}");
    }
    for path in [
        "/v1/tree",
        "/v1/find",
        "/v1/inspect",
        "/v1/wait",
        "/v1/selector",
    ] {
        let body = json!({ "selector": r#"button[name="Scan"]"# });
        dispatch(&mut service, path, body).unwrap();
    }
    dispatch(
        &mut service,
        "/v1/screenshot",
        json!({ "app": "sample-app" }),
    )
    .unwrap();
}

#[test]
fn unreasonable_times_are_usage_errors() {
    let mut service = Service::new(Arc::new(TestHost::default()), None);
    let mut code = |path: &str, body: Value| {
        dispatch(&mut service, path, body)
            .map_err(|err: Error| err.code)
            .unwrap_err()
    };
    let none = r#"button[name="None"]"#;
    for path in ["/v1/find", "/v1/wait", "/v1/inspect", "/v1/selector"] {
        let body = json!({ "selector": none, "timeout_ms": u64::MAX });
        assert_eq!(code(path, body), ErrorCode::Usage, "{path}");
    }
    let act = json!({ "action": "invoke", "selector": none, "timeout_ms": u64::MAX });
    assert_eq!(code("/v1/act", act), ErrorCode::Usage);
    let launch = json!({ "command": "x", "timeout_ms": u64::MAX });
    assert_eq!(code("/v1/launch", launch), ErrorCode::Usage);
    // `Duration::from_secs_f64` panics on the first.
    for seconds in [1e300, 1e9, 3601.0, -1.0] {
        let body = json!({ "screen": true, "max_seconds": seconds });
        assert_eq!(
            code("/v1/record/start", body),
            ErrorCode::Usage,
            "{seconds}"
        );
    }
}

fn temp(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "guiro-hardening-{name}-{}.toml",
        std::process::id()
    ))
}

fn write_config(path: &Path, token: &str) {
    let _ = std::fs::remove_file(path);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path).unwrap();
    writeln!(file, "token = \"{token}\"").unwrap();
}
