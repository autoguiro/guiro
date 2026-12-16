//! What the conformance suite cannot reach on a fixture server: a handler
//! that panics, `--exit-with`, and the bookkeeping of launched applications.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use guiro_core::{
    Action, ActionOutcome, Check, ErrorCode, Event, EventKind, FixtureProvider, Handle, Host,
    LaunchRequest, Launched, Node, Provider, Result,
};
use guiro_http::{Options, Reply, Service, serve, state_dir};
use serde_json::{Value, json};

fn sample() -> FixtureProvider {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/sample-app.json");
    FixtureProvider::from_file(&path).unwrap()
}

/// A provider whose `apps` panics, as a buggy platform call would.
struct Panics;

impl Provider for Panics {
    fn apps(&self) -> Result<Vec<(Handle, Node)>> {
        panic!("the platform call blew up");
    }
    fn children(&self, _of: &Handle) -> Result<Vec<(Handle, Node)>> {
        Ok(Vec::new())
    }
    fn node(&self, handle: &Handle) -> Result<Node> {
        Err(guiro_core::Error::stale(handle.key()))
    }
    fn at_point(&self, _x: i32, _y: i32) -> Result<Option<(Handle, Node)>> {
        Ok(None)
    }
    fn focused(&self) -> Result<Option<(Handle, Node)>> {
        Ok(None)
    }
    fn parent(&self, _handle: &Handle) -> Result<Option<Handle>> {
        Ok(None)
    }
    fn perform(&self, handle: &Handle, _action: &Action) -> Result<ActionOutcome> {
        Err(guiro_core::Error::stale(handle.key()))
    }
    fn subscribe(&self, _kinds: &[EventKind]) -> Result<()> {
        Ok(())
    }
    fn next_event(&self, _timeout: Duration) -> Result<Option<Event>> {
        Ok(None)
    }
    fn pointer(&self) -> Result<(i32, i32)> {
        Ok((0, 0))
    }
    fn doctor(&self) -> Vec<Check> {
        Vec::new()
    }
}

#[derive(Default)]
struct Record {
    closed: Vec<u32>,
    dead: Vec<u32>,
}

/// A host over the sample fixture whose `launch` "starts" pid 4242 (the
/// fixture's application) without telling which application it is.
struct TestHost {
    panics: bool,
    record: Arc<Mutex<Record>>,
}

impl Host for TestHost {
    fn open(&self) -> Result<Box<dyn Provider>> {
        if self.panics {
            Ok(Box::new(Panics))
        } else {
            Ok(Box::new(sample()))
        }
    }
    fn launch(&self, request: &LaunchRequest) -> Result<Launched> {
        assert_eq!(request.command, ["sample-app", "--flag"]);
        assert_eq!(request.env, [("LANG".to_owned(), "C".to_owned())]);
        assert_eq!(request.probe, "none");
        Ok(Launched {
            pid: 4242,
            app: None,
            log: None,
            note: None,
        })
    }
    fn doctor(&self, _app: Option<&str>) -> Vec<Check> {
        Vec::new()
    }
    fn close(&self, pid: u32, _timeout: Duration) -> Result<bool> {
        self.record.lock().unwrap().closed.push(pid);
        Ok(false)
    }
    fn alive(&self, pid: u32) -> bool {
        !self.record.lock().unwrap().dead.contains(&pid)
    }
}

fn host(panics: bool) -> (TestHost, Arc<Mutex<Record>>) {
    let record = Arc::new(Mutex::new(Record::default()));
    (
        TestHost {
            panics,
            record: record.clone(),
        },
        record,
    )
}

#[test]
fn launch_waits_for_the_window_and_close_forgets_the_pid() {
    let (test_host, record) = host(false);
    let mut service = Service::new(Arc::new(test_host), None);
    let none = BTreeMap::new();
    let body = json!({
        "command": "sample-app", "args": ["--flag"], "env": { "LANG": "C" },
        "probe": "none", "timeout_ms": 500
    });
    let Reply::Json(launched) = service.dispatch("POST", "/v1/launch", &none, body).unwrap() else {
        panic!("not JSON");
    };
    assert_eq!(launched["pid"], 4242);
    assert_eq!(launched["app"]["name"], "sample-app");
    assert_eq!(launched["sources"], json!(["a11y"]));

    let Reply::Json(closed) = service
        .dispatch("POST", "/v1/close", &none, json!({ "pid": 4242 }))
        .unwrap()
    else {
        panic!("not JSON");
    };
    assert_eq!(closed, json!({ "ok": true, "killed": false }));
    assert_eq!(record.lock().unwrap().closed, [4242]);
    // Closed once: a second `close` is about a pid this server no longer owns.
    let err = service
        .dispatch("POST", "/v1/close", &none, json!({ "pid": 4242 }))
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);
}

#[test]
fn a_launched_application_that_exits_is_an_error_not_a_wait() {
    let (test_host, record) = host(false);
    record.lock().unwrap().dead.push(4242);
    let mut service = Service::new(Arc::new(test_host), None);
    let started = Instant::now();
    let err = service
        .dispatch(
            "POST",
            "/v1/launch",
            &BTreeMap::new(),
            json!({ "command": "sample-app", "args": ["--flag"], "env": { "LANG": "C" },
                    "probe": "none", "timeout_ms": 5000 }),
        )
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Internal, "{err:?}");
    assert!(started.elapsed() < Duration::from_secs(2));
}

#[test]
fn stopping_closes_what_was_launched_unless_kept() {
    for keep in [false, true] {
        let (test_host, record) = host(false);
        let test_host = Arc::new(test_host);
        let mut service = Service::new(test_host.clone(), None);
        service
            .dispatch(
                "POST",
                "/v1/launch",
                &BTreeMap::new(),
                json!({ "command": "sample-app", "args": ["--flag"], "env": { "LANG": "C" },
                        "probe": "none" }),
            )
            .unwrap();
        if !keep {
            service.launched().close(&*test_host);
        }
        let expected: &[u32] = if keep { &[] } else { &[4242] };
        assert_eq!(record.lock().unwrap().closed, expected);
    }
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn token(port: u16) -> String {
    let path = state_dir().unwrap().join(format!("serve-{port}.json"));
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok(text) = std::fs::read_to_string(&path)
            && let Ok(state) = serde_json::from_str::<Value>(&text)
        {
            return state["token"].as_str().unwrap().to_owned();
        }
        assert!(
            Instant::now() < deadline,
            "no state file {}",
            path.display()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn request(port: u16, token: &str, method: &str, path: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\n\
         Content-Length: 0\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut raw = String::new();
    stream.read_to_string(&mut raw).unwrap();
    let status = raw.split_whitespace().nth(1).unwrap().parse().unwrap();
    let body = raw.split("\r\n\r\n").nth(1).unwrap_or("").to_owned();
    (status, body)
}

#[test]
fn a_handler_that_panics_is_a_500_and_the_server_goes_on() {
    let port = free_port();
    let (test_host, _) = host(true);
    let server = std::thread::spawn(move || {
        serve(
            Options {
                port,
                ..Options::default()
            },
            Box::new(test_host),
        )
    });
    let token = token(port);
    for _ in 0..2 {
        let (status, body) = request(port, &token, "GET", "/v1/apps");
        assert_eq!(status, 500, "{body}");
        assert!(body.contains("\"error\":\"internal\""), "{body}");
    }
    assert_eq!(request(port, &token, "GET", "/v1/health").0, 200);
    assert_eq!(request(port, &token, "POST", "/v1/shutdown").0, 200);
    server.join().unwrap().unwrap();
    assert!(
        !state_dir()
            .unwrap()
            .join(format!("serve-{port}.json"))
            .exists()
    );
}

#[test]
fn the_server_exits_with_the_process_it_follows() {
    let port = free_port();
    let (test_host, record) = host(false);
    record.lock().unwrap().dead.push(999_999);
    let started = Instant::now();
    serve(
        Options {
            port,
            exit_with: Some(999_999),
            ..Options::default()
        },
        Box::new(test_host),
    )
    .unwrap();
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[test]
fn a_port_in_use_is_port_in_use() {
    let taken = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = taken.local_addr().unwrap().port();
    let (test_host, _) = host(false);
    let err = serve(
        Options {
            port,
            ..Options::default()
        },
        Box::new(test_host),
    )
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::PortInUse);
    assert_eq!(err.exit_code(), 10);
    assert!(err.fix.unwrap().contains("--port 0"));
}

/// UIA by default, the probe's tree when a request names `source` (Windows,
/// where UIA lists every application with a tree; contracts §8).
struct ProbeHost;

impl Host for ProbeHost {
    fn open(&self) -> Result<Box<dyn Provider>> {
        Ok(Box::new(sample()))
    }
    fn open_for(&self, source: guiro_core::Source) -> Result<Box<dyn Provider>> {
        assert_eq!(source, guiro_core::Source::Probe);
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/kesl-gui-probe.json");
        Ok(Box::new(FixtureProvider::from_file(&path)?))
    }
    fn launch(&self, _: &LaunchRequest) -> Result<Launched> {
        unreachable!()
    }
    fn doctor(&self, _: Option<&str>) -> Vec<Check> {
        Vec::new()
    }
}

#[test]
fn source_reads_that_sources_tree() {
    let mut service = Service::new(Arc::new(ProbeHost), None);
    let none = BTreeMap::new();
    let view = r#"*[name="View"]"#;
    let err = service
        .dispatch("POST", "/v1/find", &none, json!({ "selector": view }))
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);
    let Reply::Json(found) = service
        .dispatch(
            "POST",
            "/v1/find",
            &none,
            json!({ "selector": view, "source": "probe" }),
        )
        .unwrap()
    else {
        panic!("not JSON");
    };
    assert!(!found["nodes"].as_array().unwrap().is_empty());
    assert!(
        found["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|n| n["source"] == "probe")
    );
    let err = service
        .dispatch(
            "POST",
            "/v1/find",
            &none,
            json!({ "selector": view, "source": "nonsense" }),
        )
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Usage);
}

/// Batch 22: `screenshot` with `marks: true` draws guiro's last action — a
/// click on the fixture's Scan button is a red circle on the button — and
/// without it the picture is the screen as it is.
#[test]
fn screenshot_with_marks_shows_the_last_click() {
    let (test_host, _) = host(false);
    let mut service = Service::new(Arc::new(test_host), None);
    let none = BTreeMap::new();
    let body = json!({ "action": "click", "selector": r#"button[name="Scan"]"# });
    service.dispatch("POST", "/v1/act", &none, body).unwrap();

    let shot = |service: &mut Service, marks: bool| {
        let body = json!({ "app": "sample-app", "marks": marks });
        let Reply::Png(bytes) = service
            .dispatch("POST", "/v1/screenshot", &none, body)
            .unwrap()
        else {
            panic!("not a PNG");
        };
        let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
        let mut reader = decoder.read_info().unwrap();
        let mut buf = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut buf).unwrap();
        (info.width, buf)
    };
    // The window is at (100, 100), the button's centre at (160, 492).
    let (width, marked) = shot(&mut service, true);
    let at = usize::try_from((392 * width + 60) * 4).unwrap();
    let pixel = &marked[at..at + 3];
    assert!(pixel[0] > 0xd0 && pixel[1] < 0xa0, "{pixel:?}");
    let (_, plain) = shot(&mut service, false);
    assert_eq!(&plain[at..at + 3], [0xc0, 0xc0, 0xc0]);

    // Typing into the password field: a blue plaque of dots at the bottom,
    // and the click is no longer the last action.
    let body =
        json!({ "action": "type", "text": "hunter2", "selector": r#"edit[name="Password"]"# });
    service.dispatch("POST", "/v1/act", &none, body).unwrap();
    let (width, typed) = shot(&mut service, true);
    assert_eq!(&typed[at..at + 3], [0xc0, 0xc0, 0xc0]);
    let blue = typed
        .chunks(4)
        .filter(|p| p[2] > 0xd0 && p[0] < 0x90)
        .count();
    assert!(blue > 1000, "{blue} blue pixels in a {width}-wide picture");
}

/// Batch 30: `out` that may not be written is refused before the recording is
/// looked for, and a refused or failed stop leaves no file behind.
#[test]
fn record_stop_checks_out_first() {
    let (test_host, _) = host(false);
    let mut service = Service::new(Arc::new(test_host), None);
    let none = BTreeMap::new();
    let mut stop = |out: &Path| {
        service
            .dispatch(
                "POST",
                "/v1/record/stop",
                &none,
                json!({ "id": "r1", "out": out }),
            )
            .map(|_| ())
            .unwrap_err()
    };
    let taken = std::env::temp_dir().join(format!("guiro-taken-{}.mp4", std::process::id()));
    std::fs::write(&taken, "kept").unwrap();
    assert_eq!(stop(&taken).code, ErrorCode::Usage);
    assert_eq!(std::fs::read_to_string(&taken).unwrap(), "kept");
    std::fs::remove_file(&taken).unwrap();

    assert_eq!(stop(&taken.with_extension("txt")).code, ErrorCode::Usage);
    // No recording `r1`: the reserved name is given back.
    assert_eq!(stop(&taken).code, ErrorCode::NotFound);
    assert!(!taken.exists());
}
