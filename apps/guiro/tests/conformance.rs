//! Batch 16 task 10: `conformance/cases.json` against `guiro serve`, by the
//! rules of `conformance/README.md` (the same ones `conformance/run.py` and
//! the SDK repositories implement).
//!
//! `GUIRO_BIN` replaces the binary under test (the release build of task
//! 12), `GUIRO_CONFORMANCE_DIR` the suite (an unpacked release archive).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

fn binary() -> PathBuf {
    std::env::var_os("GUIRO_BIN")
        .map_or_else(|| PathBuf::from(env!("CARGO_BIN_EXE_guiro")), PathBuf::from)
}

fn suite_dir() -> PathBuf {
    std::env::var_os("GUIRO_CONFORMANCE_DIR").map_or_else(
        || Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance"),
        PathBuf::from,
    )
}

/// The subset rule of the README: every expected key matches, arrays match
/// item by item, `"$any"` is any present value, `"$absent"` a missing key.
fn mismatches(expected: &Value, actual: Option<&Value>, path: &str, out: &mut Vec<String>) {
    match (expected, actual) {
        (Value::String(any), Some(_)) if any == "$any" => {}
        (Value::String(absent), None) if absent == "$absent" => {}
        (Value::String(absent), Some(got)) if absent == "$absent" => {
            out.push(format!("{path}: expected absent, got {got}"));
        }
        (_, None) => out.push(format!("{path}: missing")),
        (Value::Object(want), Some(Value::Object(got))) => {
            for (key, value) in want {
                mismatches(value, got.get(key), &format!("{path}.{key}"), out);
            }
        }
        (Value::Array(want), Some(Value::Array(got))) if want.len() == got.len() => {
            for (index, (value, item)) in want.iter().zip(got).enumerate() {
                mismatches(value, Some(item), &format!("{path}[{index}]"), out);
            }
        }
        (Value::Number(want), Some(Value::Number(got))) if want.as_f64() == got.as_f64() => {}
        (want, Some(got)) if want == got => {}
        (want, Some(got)) => out.push(format!("{path}: expected {want}, got {got}")),
    }
}

/// guiro without the config and the token of whoever runs the tests.
fn guiro() -> Command {
    let mut command = Command::new(binary());
    command
        .env(
            "GUIRO_CONFIG_DIR",
            std::env::temp_dir().join("guiro-no-config"),
        )
        .env_remove("GUIRO_TOKEN");
    command
}

struct Server {
    child: Child,
    port: u16,
    token: String,
    state_file: PathBuf,
}

struct Answer {
    status: u16,
    content_type: String,
    /// Header names lowercased.
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Server {
    fn start(fixture: &Path) -> Server {
        let mut child = guiro()
            .args(["serve", "--port", "0", "--fixture"])
            .arg(fixture)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("start guiro serve");
        let stdout = child.stdout.take().expect("stdout");
        let (send, receive) = mpsc::channel();
        std::thread::spawn(move || {
            let mut line = String::new();
            let _ = BufReader::new(stdout).read_line(&mut line);
            let _ = send.send(line);
        });
        let line = receive
            .recv_timeout(Duration::from_secs(10))
            .expect("a readiness line within 10 s");
        let ready: Value = serde_json::from_str(&line).expect("the readiness line is JSON");
        assert_eq!(ready["event"], "listening", "{line}");
        let state_file = PathBuf::from(ready["state_file"].as_str().expect("state_file"));
        let state: Value =
            serde_json::from_str(&std::fs::read_to_string(&state_file).expect("state file"))
                .expect("state file is JSON");
        Server {
            child,
            port: u16::try_from(ready["port"].as_u64().expect("port")).expect("a port"),
            token: state["token"].as_str().expect("token").to_owned(),
            state_file,
        }
    }

    fn send(&self, request: &Value) -> Answer {
        let method = request["method"].as_str().expect("method");
        let path = request["path"].as_str().expect("path");
        let mut headers = vec![("Host".to_owned(), format!("127.0.0.1:{}", self.port))];
        if request.get("auth") != Some(&Value::Bool(false)) {
            let token = request["token"].as_str().unwrap_or(&self.token);
            headers.push(("Authorization".to_owned(), format!("Bearer {token}")));
        }
        if let Some(Value::Object(extra)) = request.get("headers") {
            for (key, value) in extra {
                let value = value
                    .as_str()
                    .expect("header value")
                    .replace("{port}", &self.port.to_string());
                headers.retain(|(name, _)| !name.eq_ignore_ascii_case(key));
                headers.push((key.clone(), value));
            }
        }
        let body = match (request.get("raw_body"), request.get("body")) {
            (Some(raw), _) => Some(raw.as_str().expect("raw_body").as_bytes().to_vec()),
            (None, Some(body)) => Some(body.to_string().into_bytes()),
            (None, None) => None,
        };
        let mut head = format!("{method} {path} HTTP/1.1\r\nConnection: close\r\n");
        for (key, value) in &headers {
            head.push_str(&format!("{key}: {value}\r\n"));
        }
        if let Some(body) = &body {
            head.push_str(&format!(
                "Content-Type: application/json\r\nContent-Length: {}\r\n",
                body.len()
            ));
        }
        head.push_str("\r\n");
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).expect("connect");
        stream
            .set_read_timeout(Some(Duration::from_secs(30)))
            .expect("timeout");
        stream.write_all(head.as_bytes()).expect("write");
        if let Some(body) = &body {
            stream.write_all(body).expect("write body");
        }
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).expect("read");
        parse_answer(&raw)
    }

    fn stop(mut self) -> Vec<String> {
        let answer = self.send(&json!({ "method": "POST", "path": "/v1/shutdown" }));
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut problems = Vec::new();
        loop {
            if let Some(status) = self.child.try_wait().expect("wait") {
                if !status.success() {
                    problems.push(format!("exited {status} after shutdown"));
                }
                break;
            }
            if Instant::now() >= deadline {
                let _ = self.child.kill();
                problems.push(format!(
                    "did not exit within 10 s of shutdown (answered {})",
                    answer.status
                ));
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        if self.state_file.exists() {
            problems.push(format!("{} is still there", self.state_file.display()));
        }
        problems
    }
}

fn parse_answer(raw: &[u8]) -> Answer {
    let split = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .expect("an HTTP head");
    let head = String::from_utf8_lossy(&raw[..split]);
    let mut lines = head.lines();
    let status = lines
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse().ok())
        .expect("a status line");
    let mut content_type = String::new();
    let mut chunked = false;
    let mut headers = Vec::new();
    for line in lines {
        if let Some((key, value)) = line.split_once(':') {
            headers.push((key.trim().to_ascii_lowercase(), value.trim().to_owned()));
            match key.trim().to_ascii_lowercase().as_str() {
                "content-type" => value.trim().clone_into(&mut content_type),
                "transfer-encoding" => chunked = value.trim().eq_ignore_ascii_case("chunked"),
                _ => {}
            }
        }
    }
    let mut body = raw[split + 4..].to_vec();
    if chunked {
        body = dechunk(&body);
    }
    Answer {
        status,
        content_type,
        headers,
        body,
    }
}

fn dechunk(mut data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(end) = data.windows(2).position(|window| window == b"\r\n") {
        let size = usize::from_str_radix(
            String::from_utf8_lossy(&data[..end])
                .split(';')
                .next()
                .unwrap_or("0")
                .trim(),
            16,
        )
        .unwrap_or(0);
        if size == 0 {
            break;
        }
        out.extend_from_slice(&data[end + 2..end + 2 + size]);
        data = &data[end + 2 + size + 2..];
    }
    out
}

fn check_step(server: &Server, step: &Value) -> Vec<String> {
    let answer = server.send(&step["request"]);
    let expect = &step["expect"];
    let mut problems = Vec::new();
    if Some(u64::from(answer.status)) != expect["status"].as_u64() {
        problems.push(format!(
            "status: expected {}, got {}: {}",
            expect["status"],
            answer.status,
            String::from_utf8_lossy(&answer.body)
        ));
    }
    if let Some(want) = expect["content_type"].as_str()
        && !answer.content_type.starts_with(want)
    {
        problems.push(format!(
            "content type: expected {want}, got {}",
            answer.content_type
        ));
    }
    if let Some(want) = expect.get("json") {
        match serde_json::from_slice::<Value>(&answer.body) {
            Ok(got) => mismatches(want, Some(&got), "$", &mut problems),
            Err(_) => problems.push(format!(
                "body is not JSON: {}",
                String::from_utf8_lossy(&answer.body)
            )),
        }
    }
    if let Some(want) = expect.get("png") {
        if answer.body.len() < 24 || &answer.body[..8] != b"\x89PNG\r\n\x1a\n" {
            problems.push("body is not a PNG".to_owned());
        } else {
            let size = |range: std::ops::Range<usize>| {
                u32::from_be_bytes(answer.body[range].try_into().expect("4 bytes"))
            };
            let got = json!({ "width": size(16..20), "height": size(20..24) });
            mismatches(want, Some(&got), "png", &mut problems);
        }
    }
    if let Some(want) = expect["prefix_hex"].as_str() {
        let pairs: Vec<&str> = want
            .as_bytes()
            .chunks(2)
            .map(|pair| std::str::from_utf8(pair).unwrap_or("??"))
            .collect();
        let fits = answer.body.len() >= pairs.len()
            && pairs.iter().zip(&answer.body).all(|(pair, byte)| {
                *pair == "??" || u8::from_str_radix(pair, 16).ok() == Some(*byte)
            });
        if !fits {
            problems.push(format!("body does not start with {want}"));
        }
    }
    for (name, want) in expect["headers"].as_object().into_iter().flatten() {
        let got = answer
            .headers
            .iter()
            .find(|(key, _)| *key == name.to_ascii_lowercase())
            .map(|(_, value)| value.as_str());
        let fits = match (want, got) {
            (_, None) => false,
            (Value::String(any), Some(_)) if any == "$any" => true,
            (Value::String(exact), Some(got)) => exact == got,
            (Value::Object(bound), Some(got)) => {
                let number = got.parse::<f64>().ok();
                bound["min"]
                    .as_f64()
                    .is_none_or(|min| number.is_some_and(|n| n >= min))
            }
            _ => false,
        };
        if !fits {
            problems.push(format!("header {name}: expected {want}, got {got:?}"));
        }
    }
    problems
}

/// `needs` of a case: `video_encoder` is there when the codec is in the
/// cache, or may be downloaded (contracts.md §11.5, batch 24).
fn has(need: &str) -> bool {
    match need {
        "video_encoder" => {
            let forbidden = matches!(
                std::env::var("GUIRO_DOWNLOAD").as_deref(),
                Ok("0" | "false")
            );
            if !forbidden {
                return true;
            }
            let output = guiro()
                .args(["doctor", "--format", "json"])
                .stdin(Stdio::null())
                .output()
                .expect("guiro doctor");
            let doctor: Value = serde_json::from_slice(&output.stdout).unwrap_or(Value::Null);
            doctor["checks"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|check| check["name"] == "video_encoder" && check["status"] == "ok")
        }
        _ => false,
    }
}

fn check_process(check: &Value, port: u16, fixture: &Path) -> Vec<String> {
    let args: Vec<String> = check["args"]
        .as_array()
        .expect("args")
        .iter()
        .map(|arg| {
            arg.as_str()
                .expect("arg")
                .replace("{port}", &port.to_string())
                .replace("{fixture}", &fixture.display().to_string())
        })
        .collect();
    let output = guiro()
        .args(&args)
        .stdin(Stdio::null())
        .output()
        .expect("run guiro");
    let expect = &check["expect"];
    let mut problems = Vec::new();
    if output.status.code().map(i64::from) != expect["exit"].as_i64() {
        problems.push(format!(
            "exit: expected {}, got {:?}",
            expect["exit"],
            output.status.code()
        ));
    }
    if let Some(want) = expect.get("stderr_json") {
        let stderr = String::from_utf8_lossy(&output.stderr);
        match stderr
            .lines()
            .rfind(|line| !line.trim().is_empty())
            .map(serde_json::from_str::<Value>)
        {
            Some(Ok(got)) => mismatches(want, Some(&got), "$", &mut problems),
            _ => problems.push(format!("the last stderr line is not JSON: {stderr}")),
        }
    }
    problems
}

#[test]
fn the_suite_fixture_is_the_one_of_batch_01() {
    // Only in the source tree: a release archive has no `tests/`.
    if std::env::var_os("GUIRO_CONFORMANCE_DIR").is_some() {
        return;
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let read = |path: &str| {
        std::fs::read_to_string(root.join(path))
            .expect("fixture")
            .replace("\r\n", "\n")
    };
    assert_eq!(
        read("conformance/fixtures/sample-app.json"),
        read("tests/fixtures/sample-app.json"),
        "conformance/fixtures/sample-app.json drifted from tests/fixtures/sample-app.json"
    );
}

#[test]
fn guiro_serve_passes_the_conformance_suite() {
    let dir = suite_dir();
    let suite: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("cases.json")).expect("cases.json"))
            .expect("cases.json is JSON");
    let fixture = dir.join(suite["fixture"].as_str().expect("fixture"));
    let server = Server::start(&fixture);

    let health = server.send(&json!({ "method": "GET", "path": "/v1/health", "auth": false }));
    let health: Value = serde_json::from_slice(&health.body).expect("health is JSON");
    assert_eq!(health["protocol"], suite["protocol"]);

    let mut failures = Vec::new();
    let mut total = 0;
    for case in suite["cases"].as_array().expect("cases") {
        let needs = case["needs"].as_array().into_iter().flatten();
        if let Some(missing) = needs.filter_map(Value::as_str).find(|need| !has(need)) {
            eprintln!("skip  {} (needs {missing})", case["name"]);
            continue;
        }
        total += 1;
        let reset = server.send(&json!({ "method": "POST", "path": "/v1/fixture/reset" }));
        let mut problems = if reset.status == 200 {
            Vec::new()
        } else {
            vec![format!("reset answered {}", reset.status)]
        };
        for (index, step) in case["steps"].as_array().expect("steps").iter().enumerate() {
            if !problems.is_empty() {
                break;
            }
            problems = check_step(&server, step)
                .into_iter()
                .map(|problem| format!("step {}: {problem}", index + 1))
                .collect();
        }
        if !problems.is_empty() {
            failures.push(format!("{}\n  {}", case["name"], problems.join("\n  ")));
        }
    }
    for check in suite["processes"].as_array().into_iter().flatten() {
        total += 1;
        let problems = check_process(check, server.port, &fixture);
        if !problems.is_empty() {
            failures.push(format!("{}\n  {}", check["name"], problems.join("\n  ")));
        }
    }
    total += 1;
    let problems = server.stop();
    if !problems.is_empty() {
        failures.push(format!("shutdown\n  {}", problems.join("\n  ")));
    }
    assert!(
        failures.is_empty(),
        "{} of {total} failed:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
