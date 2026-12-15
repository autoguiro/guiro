//! The endpoints of §10.3 as plain synchronous calls on a provider. Bodies
//! are the CLI's `--format json` (§1, §4, §6). Everything here is testable
//! without a socket; `server.rs` adds HTTP, the token and the runtime.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use guiro_core::{
    Action, Chord, ErrorCode, FixtureProvider, Handle, Host, LaunchRequest, MouseButton, Node,
    Provider, Result, Selector, Shot, TreeOptions, WaitOptions, auto_wait, find_some, one,
    parse_action, parse_source, parse_state, printable, read_tree, roots, selector_report, timeout,
    tree_text, wait_for,
};
use guiro_core::{ActionKind, Error};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

/// What an endpoint answers.
#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    Json(Value),
    Png(Vec<u8>),
    /// `record/stop`: the MP4 and what the `X-Guiro-*` headers say of it.
    Video(Video),
}

/// A finished recording as `record/stop` sends it (§10.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Video {
    pub bytes: Vec<u8>,
    pub frames: u64,
    pub dropped: u64,
    pub duration_ms: u64,
    /// `max_seconds` ended it before `stop`.
    pub truncated: bool,
}

/// The applications one server started. Shared with whoever stops the
/// server: a request that hangs holds the service, and they must still close.
#[derive(Clone, Default)]
pub struct Apps(Arc<Mutex<Vec<u32>>>);

impl Apps {
    fn list(&self) -> MutexGuard<'_, Vec<u32>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Closes every one of them.
    pub fn close(&self, host: &dyn Host) {
        let pids = std::mem::take(&mut *self.list());
        for pid in pids {
            if let Err(err) = host.close(pid, Duration::from_millis(5000)) {
                eprintln!("guiro: cannot close pid {pid}: {err}");
            }
        }
    }
}

/// What a read-only server does not do: whatever changes an application,
/// starts or ends one, or writes a file.
const CHANGES: &[&str] = &[
    "/v1/launch",
    "/v1/close",
    "/v1/act",
    "/v1/record/start",
    "/v1/record/stop",
    "/v1/fixture/reset",
];

/// The longest recording a client may ask for (its file is the client's to
/// fetch; nobody may be there any more).
const MAX_RECORDING_SECONDS: f64 = 3600.0;

/// The state behind the endpoints: the provider, opened at the first request
/// that needs one, and the applications this server started (task 5).
pub struct Service {
    host: Arc<dyn Host>,
    fixture: Option<PathBuf>,
    /// Answer only what looks (`serve --read-only`).
    read_only: bool,
    provider: Option<Arc<dyn Provider>>,
    /// The provider of the last request that named a `source`, kept for the
    /// next one that names the same.
    sourced: Option<(guiro_core::Source, Arc<dyn Provider>)>,
    launched: Apps,
    /// The one recording of this server (batch 24); it captures on its own
    /// thread, outside the request lock.
    recording: guiro_record::Slot,
    /// `--out-dir`: where `record/stop` may write besides its defaults.
    out_dirs: Vec<PathBuf>,
}

impl Service {
    /// `fixture`: answer from this recorded tree instead of the OS (task 9).
    pub fn new(host: Arc<dyn Host>, fixture: Option<PathBuf>) -> Self {
        Self {
            host,
            fixture,
            read_only: false,
            provider: None,
            sourced: None,
            launched: Apps::default(),
            recording: guiro_record::Slot::new(),
            out_dirs: Vec::new(),
        }
    }

    /// More directories `out` of `record/stop` may name (`--out-dir`).
    #[must_use]
    pub fn with_out_dirs(mut self, dirs: Vec<PathBuf>) -> Self {
        self.out_dirs = dirs;
        self
    }

    #[must_use]
    pub fn is_fixture(&self) -> bool {
        self.fixture.is_some()
    }

    /// Refuse every request that would change something (`--read-only`).
    #[must_use]
    pub fn read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }

    /// The applications this server started (§10.1 stop without
    /// `--keep-apps` closes them).
    #[must_use]
    pub fn launched(&self) -> Apps {
        self.launched.clone()
    }

    /// Ends the recording, then drops the provider: a provider may own a tokio
    /// runtime of its own (D6), so this runs outside the server's runtime.
    pub fn close(&mut self) {
        // A recording still running: its file is closed, and — with no
        // `out` given yet — removed (batch 24 task 2).
        if let Some((id, stopped)) = self.recording.stop_all() {
            match stopped {
                Ok(summary) => {
                    let _ = std::fs::remove_file(&summary.path);
                    eprintln!("guiro: recording {id} stopped with the server");
                }
                Err(err) => eprintln!("guiro: recording {id} failed: {err}"),
            }
        }
        self.provider = None;
        self.sourced = None;
    }

    fn provider(&mut self) -> Result<Arc<dyn Provider>> {
        if let Some(provider) = &self.provider {
            return Ok(provider.clone());
        }
        let provider: Arc<dyn Provider> = match &self.fixture {
            Some(path) => Arc::new(FixtureProvider::from_file(path)?),
            None => Arc::from(self.host.open()?),
        };
        self.provider = Some(provider.clone());
        Ok(provider)
    }

    /// The provider for a request's `source?`: an application that several
    /// sources know shows that source's tree (`probe` on Windows, where UIA
    /// lists every application with a tree; contracts §8). A fixture has one
    /// source and answers as it is.
    fn provider_of(&mut self, source: Option<&str>) -> Result<Arc<dyn Provider>> {
        let Some(source) = source.map(parse_source).transpose()? else {
            return self.provider();
        };
        if self.fixture.is_some() {
            return self.provider();
        }
        if let Some((cached, provider)) = &self.sourced
            && *cached == source
        {
            return Ok(provider.clone());
        }
        let provider: Arc<dyn Provider> = Arc::from(self.host.open_for(source)?);
        self.sourced = Some((source, provider.clone()));
        Ok(provider)
    }

    /// One request: `method` and `path` as the client sent them, `query` for
    /// `GET`, `body` the parsed JSON (`{}` when there was none).
    pub fn dispatch(
        &mut self,
        method: &str,
        path: &str,
        query: &BTreeMap<String, String>,
        body: Value,
    ) -> Result<Reply> {
        let post = |name: &str| -> Result<()> {
            if method == "POST" {
                Ok(())
            } else {
                Err(Error::usage(format!("{name} is `POST`, not `{method}`")))
            }
        };
        let get = |name: &str| -> Result<()> {
            if method == "GET" {
                Ok(())
            } else {
                Err(Error::usage(format!("{name} is `GET`, not `{method}`")))
            }
        };
        if self.read_only && CHANGES.contains(&path) {
            return Err(Error::new(
                ErrorCode::Forbidden,
                format!("this server is read-only, it does not {path}"),
            )
            .with_fix(
                "only whoever runs it can change that: `--read-only`, or `read_only` in \
                 the config",
            ));
        }
        match path {
            "/v1/doctor" => {
                get(path)?;
                self.doctor(query.get("app").map(String::as_str))
            }
            "/v1/apps" => {
                get(path)?;
                self.apps()
            }
            "/v1/launch" => {
                post(path)?;
                self.launch(parse(body)?)
            }
            "/v1/close" => {
                post(path)?;
                self.close_app(parse(body)?)
            }
            "/v1/tree" => {
                post(path)?;
                self.tree(parse(body)?)
            }
            "/v1/find" => {
                post(path)?;
                self.find(parse(body)?)
            }
            "/v1/inspect" => {
                post(path)?;
                self.inspect(parse(body)?)
            }
            "/v1/act" => {
                post(path)?;
                self.act(parse(body)?)
            }
            "/v1/wait" => {
                post(path)?;
                self.wait(parse(body)?)
            }
            "/v1/screenshot" => {
                post(path)?;
                self.screenshot(parse(body)?)
            }
            "/v1/selector" => {
                post(path)?;
                self.selector(parse(body)?)
            }
            "/v1/record/start" => {
                post(path)?;
                self.record_start(parse(body)?)
            }
            "/v1/record/stop" => {
                post(path)?;
                self.record_stop(parse(body)?)
            }
            "/v1/fixture/reset" => {
                post(path)?;
                self.reset()
            }
            _ => Err(Error::not_found(format!("no endpoint {method} {path}"))
                .with_fix("the endpoints are listed in contracts.md §10.3")),
        }
    }

    // -- doctor / apps -------------------------------------------------------

    fn doctor(&mut self, app: Option<&str>) -> Result<Reply> {
        let checks = if self.is_fixture() {
            self.provider()?.doctor()
        } else {
            self.host.doctor(app)
        };
        Ok(Reply::Json(json!({ "checks": checks })))
    }

    fn apps(&mut self) -> Result<Reply> {
        let provider = self.provider()?;
        let apps: Vec<Value> = provider
            .apps()?
            .iter()
            .map(|(_, node)| with_sources(node))
            .collect::<Result<_>>()?;
        Ok(Reply::Json(json!({ "apps": apps })))
    }

    // -- launch / close --------------------------------------------------------

    fn launch(&mut self, request: LaunchBody) -> Result<Reply> {
        if self.is_fixture() {
            return Err(Error::unsupported("a fixture server starts no processes")
                .with_fix("run `guiro serve` without `--fixture` to launch applications"));
        }
        let mut command = vec![request.command];
        command.extend(request.args);
        let timeout = timeout(request.timeout_ms, 10_000)?;
        let launch = LaunchRequest {
            command,
            probe: request.probe.unwrap_or_else(|| "auto".to_owned()),
            env: request.env.into_iter().collect(),
            cwd: request.cwd.map(PathBuf::from),
            timeout,
            cdp: request.cdp,
        };
        let launched = self.host.launch(&launch)?;
        let pid = launched.pid;
        self.launched.list().push(pid);
        if let Some(note) = &launched.note {
            eprintln!("guiro: {}", printable(note));
        }

        // §10.3: the answer comes once the application has a window, so the
        // next request finds it.
        let app = match launched.app {
            Some(app) => app,
            None => {
                let provider = self.provider()?;
                let host = &self.host;
                let log = launched.log.clone();
                auto_wait(
                    &format!("a window of pid {pid}"),
                    timeout.max(Duration::from_millis(100)),
                    || {
                        if !host.alive(pid) {
                            return Err(Error::internal(format!(
                                "pid {pid} exited before it showed a window{}",
                                log.as_deref()
                                    .map(|log| format!("; its output: {log}"))
                                    .unwrap_or_default()
                            ))
                            .with_fix(
                                "a launcher that hands over to another process exits at once: \
                                 find the application with `GET /v1/apps` instead",
                            ));
                        }
                        provider
                            .apps()?
                            .into_iter()
                            .map(|(_, node)| node)
                            .find(|node| node.pid == Some(pid))
                            .ok_or_else(|| {
                                Error::not_found(format!("no application with pid {pid} yet"))
                                    .with_fix(
                                        "a toolkit without an accessibility bridge shows no \
                                         tree: launch it with a probe, see `GET /v1/doctor`",
                                    )
                            })
                    },
                )?
            }
        };
        Ok(Reply::Json(json!({
            "pid": pid,
            "app": app,
            "sources": [app.source],
            "log": launched.log,
        })))
    }

    fn close_app(&mut self, request: CloseBody) -> Result<Reply> {
        if !self.launched.list().contains(&request.pid) {
            return Err(Error::not_found(format!(
                "pid {} was not started by this server",
                request.pid
            ))
            .with_fix("`close` stops only applications started with `POST /v1/launch`"));
        }
        let killed = self
            .host
            .close(request.pid, timeout(request.timeout_ms, 5000)?)?;
        self.launched.list().retain(|pid| *pid != request.pid);
        Ok(Reply::Json(json!({ "ok": true, "killed": killed })))
    }

    // -- tree / find / inspect ----------------------------------------------------

    fn tree(&mut self, request: TreeBody) -> Result<Reply> {
        let provider = self.provider_of(request.source.as_deref())?;
        let source = request.source.as_deref().map(parse_source).transpose()?;
        let options = TreeOptions {
            depth: request.depth,
            all: request.all,
            source,
        };
        let mut starts = roots(&*provider, None, request.selector.as_deref())?;
        if let Some(wanted) = source {
            starts.retain(|(_, node)| node.source == wanted);
            if starts.is_empty() {
                return Err(Error::not_found(format!("no {wanted} tree here"))
                    .with_fix("`GET /v1/doctor` says which sources are available"));
            }
        }
        let mut trees = Vec::with_capacity(starts.len());
        for (handle, node) in starts {
            match read_tree(&*provider, &handle, node.clone(), &options) {
                Ok(tree) => trees.push(tree),
                // As `guiro tree`: one application that refuses to be read
                // does not fail the whole desktop.
                Err(err)
                    if request.selector.is_none() && err.code == ErrorCode::PermissionDenied =>
                {
                    trees.push(node);
                }
                Err(err) => return Err(err),
            }
        }
        Ok(Reply::Json(match request.format.as_deref() {
            None | Some("json") if trees.len() == 1 => json!(&trees[0]),
            None | Some("json") => json!(&trees),
            Some("text") => json!({ "text": trees.iter().map(tree_text).collect::<String>() }),
            Some(other) => {
                return Err(
                    Error::usage(format!("unknown format {other:?}")).with_fix("`json` or `text`")
                );
            }
        }))
    }

    fn find(&mut self, request: FindBody) -> Result<Reply> {
        let provider = self.provider_of(request.source.as_deref())?;
        let selector = only_from(
            Selector::parse(&request.selector)?,
            request.source.as_deref(),
        )?;
        let matches = auto_wait(
            &format!("a match of `{}`", selector.input),
            timeout(request.timeout_ms, 0)?,
            || find_some(&*provider, &selector),
        )?;
        let nodes: Vec<&Node> = matches.iter().map(|matched| &matched.node).collect();
        Ok(Reply::Json(json!({ "nodes": nodes })))
    }

    fn inspect(&mut self, request: TargetBody) -> Result<Reply> {
        let provider = self.provider_of(request.source.as_deref())?;
        let timeout = timeout(request.timeout_ms, 5000)?;
        let (_, node) = target(&*provider, &request, timeout)?;
        Ok(Reply::Json(json!(node)))
    }

    fn selector(&mut self, request: TargetBody) -> Result<Reply> {
        let provider = self.provider_of(request.source.as_deref())?;
        let timeout = timeout(request.timeout_ms, 0)?;
        let (handle, node) = target(&*provider, &request, timeout)?;
        Ok(Reply::Json(json!(selector_report(
            &*provider, &handle, &node
        )?)))
    }

    // -- act / wait / screenshot ------------------------------------------------

    fn act(&mut self, request: ActBody) -> Result<Reply> {
        let kind = parse_action(&request.action)?;
        let action = Action {
            value: request.value,
            text: request.text,
            chord: request.chord,
            button: request.button.unwrap_or_default(),
            count: request.count.unwrap_or(1),
            no_fallback: request.no_fallback,
            ..Action::new(kind)
        };
        action.validate()?;
        if let Some(chord) = &action.chord {
            Chord::parse(chord)?;
        }
        let provider = self.provider_of(request.source.as_deref())?;
        let input_only = |at: Option<(i32, i32)>| -> Result<Reply> {
            guiro_core::marks::input(&*provider, &action, at)?;
            Ok(Reply::Json(json!({
                "ok": true,
                "action": action.kind,
                "via": "input",
            })))
        };
        match (request.selector.as_deref(), request.at) {
            (Some(text), None) => {
                let selector = only_from(Selector::parse(text)?, request.source.as_deref())?;
                let name = action.kind.to_string();
                let (handle, _) = auto_wait(
                    &format!("one visible, enabled match of `{}`", selector.input),
                    timeout(request.timeout_ms, 5000)?,
                    || one(&*provider, &selector, true, &name),
                )?;
                Ok(Reply::Json(json!(guiro_core::marks::perform(
                    &*provider, &handle, &action
                )?)))
            }
            (None, Some(point)) if action.kind == ActionKind::Click => {
                input_only(Some((point.x, point.y)))
            }
            (None, None) if action.kind.is_input() && action.kind != ActionKind::Click => {
                input_only(None)
            }
            (Some(_), Some(_)) => Err(Error::usage("pass `selector` or `at`, not both")),
            (None, Some(_)) => Err(Error::usage(format!(
                "`at` is for `click`; `{}` needs a `selector`",
                action.kind
            ))),
            (None, None) => Err(Error::usage(format!(
                "`{}` needs a `selector`{}",
                action.kind,
                if action.kind == ActionKind::Click {
                    " or `at`"
                } else {
                    ""
                }
            ))),
        }
    }

    fn wait(&mut self, request: WaitBody) -> Result<Reply> {
        let provider = self.provider_of(request.source.as_deref())?;
        let selector = only_from(
            Selector::parse(&request.selector)?,
            request.source.as_deref(),
        )?;
        let options = WaitOptions {
            gone: request.gone,
            state: request.state.as_deref().map(parse_state).transpose()?,
            timeout: timeout(request.timeout_ms, 5000)?,
        };
        Ok(Reply::Json(
            match wait_for(&*provider, &selector, &options)? {
                Some((_, node)) => json!(node),
                None => json!({ "gone": true }),
            },
        ))
    }

    fn screenshot(&mut self, request: ScreenshotBody) -> Result<Reply> {
        let provider = self.provider()?;
        let shot = shot_of(
            &*provider,
            request.selector.as_deref(),
            request.app,
            request.screen,
            request.timeout_ms,
            "screenshot",
        )?;
        let marks = if request.marks {
            let recent = guiro_core::marks::recent();
            guiro_core::marks::last_action(&recent).to_vec()
        } else {
            Vec::new()
        };
        Ok(Reply::Png(
            guiro_core::marks::screenshot(&*provider, &shot, &marks)?.to_png()?,
        ))
    }

    // -- record/start, record/stop (batch 24) ------------------------------------

    fn record_start(&mut self, request: RecordStartBody) -> Result<Reply> {
        let options = guiro_record::Options {
            fps: request.fps.unwrap_or(guiro_record::DEFAULT_FPS),
            marks: request.marks.unwrap_or(true),
            max: Some(max_recording(request.max_seconds)?),
        };
        guiro_record::validate(&options)?;
        let provider = self.provider()?;
        let shot = shot_of(
            &*provider,
            request.selector.as_deref(),
            request.app,
            request.screen,
            request.timeout_ms,
            "record/start",
        )?;
        // The server's own file until `stop` says where it goes.
        let next = guiro_record::working_file()?;
        let (id, started) = self.recording.start(provider, shot, next, options)?;
        Ok(Reply::Json(json!({
            "id": id,
            "width": started.width,
            "height": started.height,
            "fps": started.fps,
        })))
    }

    fn record_stop(&mut self, request: RecordStopBody) -> Result<Reply> {
        // Refused before the recording ends: the client can stop it again.
        let out = match &request.out {
            Some(out) => Some(guiro_record::reserve(out, &self.out_dirs)?),
            None => None,
        };
        let video = self.finish(&request.id, out.as_deref());
        if video.is_err()
            && let Some(out) = &out
        {
            let _ = std::fs::remove_file(out);
        }
        video.map(Reply::Video)
    }

    fn finish(&mut self, id: &str, out: Option<&std::path::Path>) -> Result<Video> {
        let summary = self.recording.stop(id)?;
        let bytes = std::fs::read(&summary.path).map_err(|err| {
            Error::internal(format!("cannot read {}: {err}", summary.path.display()))
        });
        let kept = match (&bytes, out) {
            (Ok(_), Some(out)) => guiro_record::move_video(&summary.path, out),
            _ => Ok(()),
        };
        if bytes.is_err() || out.is_none() || kept.is_err() {
            let _ = std::fs::remove_file(&summary.path);
        }
        kept?;
        Ok(Video {
            bytes: bytes?,
            frames: summary.frames,
            dropped: summary.dropped,
            duration_ms: summary.duration_ms,
            truncated: summary.truncated,
        })
    }

    fn reset(&mut self) -> Result<Reply> {
        let Some(path) = &self.fixture else {
            return Err(Error::unsupported(
                "`fixture/reset` needs a server started with `--fixture`",
            )
            .with_fix("guiro serve --port 0 --fixture <file.json>"));
        };
        // Loaded before the old one is dropped: a broken file keeps the
        // server on the tree it had.
        let fresh: Arc<dyn Provider> = Arc::new(FixtureProvider::from_file(path)?);
        self.recording.reset();
        self.provider = Some(fresh);
        Ok(Reply::Json(json!({ "ok": true })))
    }
}

/// `max_seconds`, 600 by default.
fn max_recording(seconds: Option<f64>) -> Result<Duration> {
    let seconds = seconds.unwrap_or(600.0);
    if !(0.0..=MAX_RECORDING_SECONDS).contains(&seconds) {
        return Err(Error::usage(format!(
            "`max_seconds` is above 0 and at most {MAX_RECORDING_SECONDS}, not {seconds:?}"
        )));
    }
    Ok(Duration::from_secs_f64(seconds))
}

/// What `screenshot` and `record/start` capture: one of `selector` (waiting
/// for exactly one match, §10.4), `app`, `screen: true`.
fn shot_of(
    provider: &dyn Provider,
    selector: Option<&str>,
    app: Option<String>,
    screen: bool,
    timeout_ms: Option<u64>,
    name: &str,
) -> Result<Shot> {
    match (selector, app, screen) {
        (Some(text), None, false) => {
            let selector = Selector::parse(text)?;
            let (handle, _) = auto_wait(
                &format!("one match of `{}`", selector.input),
                timeout(timeout_ms, 5000)?,
                || one(provider, &selector, false, name),
            )?;
            Ok(Shot::Element(handle))
        }
        (None, Some(app), false) => Ok(Shot::App(app)),
        (None, None, true) => Ok(Shot::Screen),
        _ => Err(Error::usage(format!(
            "`{name}` needs one of: `selector`, `app`, `screen: true`"
        ))),
    }
}

/// `selector` matching only `source`'s nodes when the request names one.
fn only_from(selector: Selector, source: Option<&str>) -> Result<Selector> {
    Ok(match source.map(parse_source).transpose()? {
        Some(source) => selector.only_from(source),
        None => selector,
    })
}

/// §10.3 `apps`: each application with the sources its map comes from.
fn with_sources(node: &Node) -> Result<Value> {
    let mut value = serde_json::to_value(node)?;
    if let Value::Object(map) = &mut value {
        map.insert("sources".to_owned(), json!([node.source]));
    }
    Ok(value)
}

/// The element `inspect` and `selector` are about: a point, the focus, or the
/// one match of a selector (auto-waited, §10.4).
fn target(
    provider: &dyn Provider,
    request: &TargetBody,
    timeout: Duration,
) -> Result<(Handle, Node)> {
    match (&request.selector, request.at, request.focused) {
        (Some(text), None, false) => {
            let selector = only_from(Selector::parse(text)?, request.source.as_deref())?;
            auto_wait(
                &format!("one match of `{}`", selector.input),
                timeout,
                || one(provider, &selector, false, "inspect"),
            )
        }
        (None, Some(point), false) => provider
            .at_point(point.x, point.y)?
            .ok_or_else(|| Error::not_found(format!("no element at {},{}", point.x, point.y))),
        (None, None, true) => provider
            .focused()?
            .ok_or_else(|| Error::not_found("no element has the keyboard focus")),
        _ => Err(Error::usage(
            "pass exactly one of: `selector`, `at: {x, y}`, `focused: true`",
        )),
    }
}

/// A request body, or `usage` saying which field is wrong.
fn parse<T: DeserializeOwned>(body: Value) -> Result<T> {
    serde_json::from_value(body).map_err(|err| {
        Error::usage(format!("bad request body: {err}"))
            .with_fix("the fields of each endpoint are in contracts.md §10.3")
    })
}

// ---- request bodies (§10.3) -----------------------------------------------------
// Unknown fields are ignored: a newer client may send what this server does
// not know yet without breaking it (§11.5, `protocol`).

#[derive(Debug, Clone, Copy, Deserialize)]
struct Point {
    x: i32,
    y: i32,
}

#[derive(Debug, Deserialize)]
struct LaunchBody {
    command: String,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    env: BTreeMap<String, String>,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    probe: Option<String>,
    #[serde(default)]
    cdp: bool,
    #[serde(default)]
    timeout_ms: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct CloseBody {
    pid: u32,
    #[serde(default)]
    timeout_ms: Option<u64>,
}

#[derive(Debug, Default, Deserialize)]
struct TreeBody {
    #[serde(default)]
    selector: Option<String>,
    #[serde(default)]
    depth: Option<usize>,
    #[serde(default)]
    all: bool,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    format: Option<String>,
}

#[derive(Debug, Deserialize)]
struct FindBody {
    selector: String,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    timeout_ms: Option<u64>,
}

#[derive(Debug, Default, Deserialize)]
struct TargetBody {
    #[serde(default)]
    selector: Option<String>,
    #[serde(default)]
    at: Option<Point>,
    #[serde(default)]
    focused: bool,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    timeout_ms: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct ActBody {
    action: String,
    #[serde(default)]
    selector: Option<String>,
    #[serde(default)]
    at: Option<Point>,
    #[serde(default)]
    value: Option<String>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    chord: Option<String>,
    #[serde(default)]
    button: Option<MouseButton>,
    #[serde(default)]
    count: Option<u32>,
    #[serde(default)]
    no_fallback: bool,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    timeout_ms: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct WaitBody {
    selector: String,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    gone: bool,
    #[serde(default)]
    state: Option<String>,
    #[serde(default)]
    timeout_ms: Option<u64>,
}

#[derive(Debug, Default, Deserialize)]
struct RecordStartBody {
    #[serde(default)]
    selector: Option<String>,
    #[serde(default)]
    app: Option<String>,
    #[serde(default)]
    screen: bool,
    #[serde(default)]
    fps: Option<u32>,
    #[serde(default)]
    marks: Option<bool>,
    #[serde(default)]
    max_seconds: Option<f64>,
    #[serde(default)]
    timeout_ms: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct RecordStopBody {
    id: String,
    #[serde(default)]
    out: Option<PathBuf>,
}

#[derive(Debug, Default, Deserialize)]
struct ScreenshotBody {
    #[serde(default)]
    selector: Option<String>,
    #[serde(default)]
    app: Option<String>,
    #[serde(default)]
    screen: bool,
    #[serde(default)]
    timeout_ms: Option<u64>,
    /// Draw the marks of guiro's last action (§12); off by default, the
    /// picture stays the truth of the screen.
    #[serde(default)]
    marks: bool,
}
