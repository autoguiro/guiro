//! One MCP session (contracts.md §7): the tools as plain synchronous calls on
//! a provider, and the table of refs `[eN]` that `snapshot` hands out (D7).
//!
//! Everything here is testable without a transport; `server.rs` only wraps
//! each call in `spawn_blocking` (D6).

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use guiro_core::marks;
use guiro_core::{
    Action, ActionKind, CheckStatus, Chord, Error, ErrorCode, Handle, Host, LaunchRequest,
    MAX_DEPTH, Node, Provider, Result, Role, Selector, Shot, Source, State, WaitOptions, find,
    find_one, is_app, label, node_details, node_line, parse_action, parse_source, selector_for,
    wait_for,
};
use rmcp::schemars::JsonSchema;
use serde::Deserialize;

/// Nodes a `snapshot` without `depth` reads before it stops (batch 08 task 4).
/// Provisional: 400 keeps the whole visible kesl-gui map (41 nodes) and a
/// typical dialog; the value is to be tuned on GNOME «Settings» on the VM.
pub const SNAPSHOT_BUDGET: usize = 400;

/// A tool's answer: text for the model and, for `vision` maps and
/// `screenshot`, the PNG it can look at itself (D11).
#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    pub text: String,
    pub png: Option<Vec<u8>>,
}

impl Reply {
    fn text(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            png: None,
        }
    }
}

// ---- arguments (§7) -------------------------------------------------------

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct SnapshotArgs {
    /// Application name (as `list_apps` shows it) or pid.
    #[serde(default)]
    pub app: Option<String>,
    /// Only the subtree(s) this selector matches, e.g. `window >> tab_panel`.
    #[serde(default)]
    pub selector: Option<String>,
    /// Levels below each root; without it a large tree is cut.
    #[serde(default)]
    pub depth: Option<usize>,
    /// Only nodes from this source: `a11y`, `probe`, `cdp` or `vision`.
    #[serde(default)]
    pub source: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct LaunchArgs {
    /// Program to start: a path or a name on `PATH`.
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    /// `auto` (default), `qt5`, `qt6` or `none`.
    #[serde(default)]
    pub probe: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct CloseArgs {
    /// The pid `launch` answered with.
    pub pid: u32,
    /// How long to wait for it to quit before it is killed. Default 5000.
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct ScreenshotArgs {
    /// Application name: its window.
    #[serde(default)]
    pub app: Option<String>,
    /// Element ref from the latest `snapshot`, e.g. `e12`.
    #[serde(default, rename = "ref")]
    pub target: Option<String>,
    /// Draw guiro's last action on it: a red circle where it clicked, a
    /// blue plaque with the keys it pressed. Default false: the screen as it is.
    #[serde(default)]
    pub marks: bool,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct StartRecordingArgs {
    /// Application name: record its window.
    #[serde(default)]
    pub app: Option<String>,
    /// Element ref from the latest `snapshot`: record that element.
    #[serde(default, rename = "ref")]
    pub target: Option<String>,
    /// Record the whole screen.
    #[serde(default)]
    pub screen: bool,
    /// Frames per second, 1–30. Default 10.
    #[serde(default)]
    pub fps: Option<u32>,
    /// Draw guiro's clicks and keys into the video. Default true.
    #[serde(default)]
    pub marks: Option<bool>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct StopRecordingArgs {
    /// The id `start_recording` returned, e.g. `r1`.
    pub id: String,
    /// Where to save the MP4: a new `.mp4` in the working directory, the temp
    /// directory or a `--out-dir`. Default: guiro's cache, `recordings/`.
    #[serde(default)]
    pub path: Option<String>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct ClickAtArgs {
    /// Application name: the point is inside its window.
    pub app: String,
    /// Pixels from the window's left edge.
    pub x: i32,
    /// Pixels from the window's top edge.
    pub y: i32,
    /// Also return the PNG of the action's window with the marks of this
    /// action (where it clicked, what it typed), after `settle_ms`.
    #[serde(default)]
    pub screenshot: bool,
    /// How long to let the application redraw before that PNG. Default 300.
    #[serde(default)]
    pub settle_ms: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct FindArgs {
    /// E.g. `application[name="gnome-calculator"] >> button[name="7"]`.
    pub selector: String,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct TargetArgs {
    /// Element ref from the latest `snapshot`, e.g. `e12`.
    #[serde(default, rename = "ref")]
    pub target: Option<String>,
    /// Selector matching exactly one element, instead of a ref.
    #[serde(default)]
    pub selector: Option<String>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct ActArgs {
    /// Element ref from the latest `snapshot`, e.g. `e12`.
    #[serde(default, rename = "ref")]
    pub target: Option<String>,
    /// Selector matching exactly one element, instead of a ref.
    #[serde(default)]
    pub selector: Option<String>,
    /// `invoke`, `focus`, `set_value`, `toggle`, `expand`, `collapse`,
    /// `select`, `scroll_into_view` or `click`.
    pub action: String,
    /// Text for `set_value`.
    #[serde(default)]
    pub value: Option<String>,
    /// Also return the PNG of the action's window with the marks of this
    /// action (where it clicked, what it typed), after `settle_ms`.
    #[serde(default)]
    pub screenshot: bool,
    /// How long to let the application redraw before that PNG. Default 300.
    #[serde(default)]
    pub settle_ms: Option<u64>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct TypeTextArgs {
    pub text: String,
    /// Element to type into; without it the text goes to the focused one.
    #[serde(default, rename = "ref")]
    pub target: Option<String>,
    /// Also return the PNG of the action's window with the marks of this
    /// action (where it clicked, what it typed), after `settle_ms`.
    #[serde(default)]
    pub screenshot: bool,
    /// How long to let the application redraw before that PNG. Default 300.
    #[serde(default)]
    pub settle_ms: Option<u64>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct PressKeyArgs {
    /// E.g. `enter`, `ctrl+s`, `alt+f4`.
    pub chord: String,
    /// Also return the PNG of the action's window with the marks of this
    /// action (where it clicked, what it typed), after `settle_ms`.
    #[serde(default)]
    pub screenshot: bool,
    /// How long to let the application redraw before that PNG. Default 300.
    #[serde(default)]
    pub settle_ms: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct WaitForArgs {
    pub selector: String,
    /// Wait until nothing matches.
    #[serde(default)]
    pub gone: bool,
    /// Default 5000.
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Default, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct DoctorArgs {
    /// Application name: which sources it has and how to enable the next.
    #[serde(default)]
    pub app: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(crate = "rmcp::schemars")]
pub struct RefArgs {
    /// Element ref from the latest `snapshot`, e.g. `e12`.
    #[serde(rename = "ref")]
    pub target: String,
}

// ---- refs (D7) ------------------------------------------------------------

/// `e1`, `e2`, … for the handles of this session. `snapshot` starts the table
/// over; `find`, `inspect` and `wait_for` add to it. Each ref remembers the
/// source of the `snapshot` that gave it (`None`: the default provider): a
/// handle is acted on by the provider that read it, since another one holds
/// no connection to its probe.
#[derive(Default)]
struct Refs {
    handles: Vec<(Handle, Option<Source>)>,
    by_key: HashMap<String, usize>,
}

impl Refs {
    fn clear(&mut self) {
        self.handles.clear();
        self.by_key.clear();
    }

    fn add(&mut self, handle: &Handle, source: Option<Source>) -> String {
        let index = *self
            .by_key
            .entry(handle.key().to_owned())
            .or_insert_with(|| {
                self.handles.push((handle.clone(), source));
                self.handles.len() - 1
            });
        format!("e{}", index + 1)
    }

    fn get(&self, text: &str) -> Result<(Handle, Option<Source>)> {
        let name = text.trim().trim_start_matches('[').trim_end_matches(']');
        let index = name
            .strip_prefix('e')
            .and_then(|digits| digits.parse::<usize>().ok())
            .ok_or_else(|| {
                Error::usage(format!("{text:?} is not a ref")).with_fix(
                    "a ref is the `eN` in front of a `snapshot` line, e.g. `e12`; \
                     to address by selector pass `selector` instead",
                )
            })?;
        index
            .checked_sub(1)
            .and_then(|index| self.handles.get(index))
            .cloned()
            .ok_or_else(|| {
                Error::stale(format!("{name} is not from the latest snapshot")).with_fix(
                    "refs live until the next `snapshot`: call `snapshot` and use a ref from it",
                )
            })
    }
}

// ---- the session ----------------------------------------------------------

pub struct Session {
    host: Box<dyn Host>,
    provider: Option<Arc<dyn Provider>>,
    /// `open_for` the source of the last `snapshot` that named one.
    sourced: Option<(Source, Arc<dyn Provider>)>,
    refs: Refs,
    budget: usize,
    /// The pids `launch` started and `close` has not stopped: the only ones
    /// `close` touches.
    launched: Vec<u32>,
    /// `start_recording` … `stop_recording` (batch 24): capture runs on its
    /// own thread, so the other tools go on meanwhile.
    recording: guiro_record::Slot,
    /// `--out-dir`: where `stop_recording` may write besides its defaults.
    out_dirs: Vec<std::path::PathBuf>,
}

impl Session {
    pub fn new(host: Box<dyn Host>) -> Self {
        Self {
            host,
            provider: None,
            sourced: None,
            refs: Refs::default(),
            budget: SNAPSHOT_BUDGET,
            launched: Vec::new(),
            recording: guiro_record::Slot::new(),
            out_dirs: Vec::new(),
        }
    }

    /// More directories `stop_recording` may write to (`--out-dir`).
    #[must_use]
    pub fn with_out_dirs(mut self, dirs: Vec<std::path::PathBuf>) -> Self {
        self.out_dirs = dirs;
        self
    }

    /// Nodes a `snapshot` without `depth` reads (task 4).
    #[must_use]
    pub fn with_budget(mut self, budget: usize) -> Self {
        self.budget = budget;
        self
    }

    /// Drops the provider and every handle the refs hold; the next tool
    /// opens the provider again.
    pub fn close(&mut self) {
        // A client gone with a recording running: the file is closed and
        // kept where `stop_recording` would have put it.
        if let Some((id, Ok(summary))) = self.recording.stop_all() {
            let to = guiro_record::recordings_dir().join(guiro_record::file_name(&id));
            if guiro_record::move_video(&summary.path, &to).is_ok() {
                eprintln!("guiro: recording {id} saved to {}", to.display());
            }
        }
        self.refs.clear();
        self.provider = None;
        self.sourced = None;
    }

    fn provider(&mut self) -> Result<Arc<dyn Provider>> {
        if let Some(provider) = &self.provider {
            return Ok(provider.clone());
        }
        let provider: Arc<dyn Provider> = Arc::from(self.host.open()?);
        self.provider = Some(provider.clone());
        Ok(provider)
    }

    fn provider_for(&mut self, source: Source) -> Result<Arc<dyn Provider>> {
        if let Some((cached, provider)) = &self.sourced
            && *cached == source
        {
            return Ok(provider.clone());
        }
        let provider: Arc<dyn Provider> = Arc::from(self.host.open_for(source)?);
        self.sourced = Some((source, provider.clone()));
        Ok(provider)
    }

    /// The provider a ref's handle came from (`Refs`).
    fn provider_of(&mut self, source: Option<Source>) -> Result<Arc<dyn Provider>> {
        match source {
            Some(source) => self.provider_for(source),
            None => self.provider(),
        }
    }

    /// Runs one tool and makes its error say how to recover (task 3): the
    /// model reads `fix` and corrects itself.
    pub fn call<T>(&mut self, tool: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        tool(self).map_err(with_recovery)
    }

    // -- list_apps -----------------------------------------------------------

    pub fn list_apps(&mut self) -> Result<Reply> {
        let provider = self.provider()?;
        let apps = provider.apps()?;
        if apps.is_empty() {
            return Err(
                Error::not_found("no applications are running").with_fix("start one with `launch`")
            );
        }
        let mut out = String::new();
        for (_, node) in &apps {
            out.push_str(&app_line(node));
            out.push('\n');
        }
        Ok(Reply::text(out))
    }

    // -- launch --------------------------------------------------------------

    pub fn launch(&mut self, args: &LaunchArgs) -> Result<Reply> {
        let mut command = vec![args.command.clone()];
        command.extend(args.args.iter().cloned());
        let mut request = LaunchRequest::new(command);
        if let Some(probe) = &args.probe {
            request.probe.clone_from(probe);
        }
        let mut launched = self.host.launch(&request)?;
        self.launched.push(launched.pid);
        let mut out = format!("launched {} (pid {})\n", args.command, launched.pid);
        if let Some(note) = &launched.note {
            out.push_str(&format!("note: {note}\n"));
        }
        if launched.app.is_none() {
            // Without a probe the answer used to come at once, before the
            // application was on the accessibility bus, and the `snapshot`
            // it suggests found nothing (gnome-calculator, debian stand,
            // Claude Code): wait for it like `POST /v1/launch` does.
            launched.app = self.app_of(launched.pid, request.timeout);
        }
        match &launched.app {
            Some(app) => {
                let name = app.name.as_deref().unwrap_or_default();
                out.push_str(&format!(
                    "app {:?} source {}: next `snapshot` with app={name:?}\n",
                    name, app.source
                ));
            }
            None => out.push_str(&format!(
                "no probe answered: `snapshot` with app=\"{}\" shows what its \
                 accessibility tree has\n",
                launched.pid
            )),
        }
        if let Some(log) = &launched.log {
            out.push_str(&format!("output: {log}\n"));
        }
        Ok(Reply::text(out))
    }

    /// The application node of `pid` once it is on the accessibility bus;
    /// `None` when it exits or does not show up within `timeout`.
    fn app_of(&mut self, pid: u32, timeout: Duration) -> Option<Node> {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            if !self.host.alive(pid) {
                return None;
            }
            if let Ok(provider) = self.provider()
                && let Ok(apps) = provider.apps()
                && let Some((_, node)) = apps.into_iter().find(|(_, node)| node.pid == Some(pid))
            {
                return Some(node);
            }
            if std::time::Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    // -- close ---------------------------------------------------------------

    /// §10.3 `close`, as `POST /v1/close` does it: only a pid this session
    /// launched; asked to quit, killed after the timeout.
    pub fn close_app(&mut self, args: &CloseArgs) -> Result<Reply> {
        let Some(index) = self.launched.iter().position(|pid| *pid == args.pid) else {
            return Err(Error::not_found(format!(
                "pid {} was not started by this server",
                args.pid
            ))
            .with_fix("`close` stops only applications started with `launch`"));
        };
        let timeout = guiro_core::timeout(args.timeout_ms, 5000)?;
        let killed = self.host.close(args.pid, timeout)?;
        self.launched.remove(index);
        Ok(Reply::text(if killed {
            format!(
                "closed pid {}: it did not quit in {} ms and was killed\n",
                args.pid,
                timeout.as_millis()
            )
        } else {
            format!("closed pid {}\n", args.pid)
        }))
    }

    // -- snapshot ------------------------------------------------------------

    pub fn snapshot(&mut self, args: &SnapshotArgs) -> Result<Reply> {
        let source = args.source.as_deref().map(parse_source).transpose()?;
        let provider = match source {
            Some(wanted) => self.provider_for(wanted)?,
            None => self.provider()?,
        };
        let mut roots = self.roots(&*provider, args.app.as_deref(), args.selector.as_deref())?;
        if let Some(wanted) = source {
            roots.retain(|(_, node)| node.source == wanted);
            if roots.is_empty() {
                return Err(Error::not_found(format!("no {wanted} tree here"))
                    .with_fix("`doctor` with `app` says which sources the application has"));
            }
        }

        let budget = if args.depth.is_some() {
            guiro_core::MAX_NODES
        } else {
            self.budget
        };
        let walk = Walk::read(&*provider, roots, args.depth, source, budget)?;

        // D7: a new snapshot starts the table over.
        self.refs.clear();
        let mut out = String::new();
        for &root in &walk.roots {
            walk.render(root, 0, &mut self.refs, source, &mut out);
        }
        if walk.truncated {
            out.push_str(&format!(
                "(cut at {budget} nodes: `…` marks what was not read. Pass `depth`, or a \
                 `selector` for one part, e.g. `window >> tab_panel`)\n"
            ));
        }
        for &root in &walk.roots {
            let node = &walk.items[root].node;
            if node.role == Role::Application && node.child_count == 0 {
                let name = node.name.as_deref().unwrap_or_default();
                out.push_str(&format!(
                    "({name:?} shows no tree: its toolkit has no accessibility bridge. \
                     Start it with `launch` (injects a probe), or call `doctor` with app={name:?})\n"
                ));
            }
        }

        // D11: a map read from pixels comes with the pixels.
        let mut png = None;
        if let Some(app) = walk.vision_app() {
            match provider.screenshot(&Shot::App(app.clone())) {
                Ok(image) => png = Some(image.to_png()?),
                Err(err) => out.push_str(&format!(
                    "(no image of {app:?}: {}: {})\n",
                    err.code, err.message
                )),
            }
        }
        Ok(Reply { text: out, png })
    }

    /// The nodes a snapshot starts from (the shared layer, batch 16).
    fn roots(
        &self,
        provider: &dyn Provider,
        app: Option<&str>,
        selector: Option<&str>,
    ) -> Result<Vec<(Handle, Node)>> {
        guiro_core::roots(provider, app, selector)
    }

    // -- find / inspect --------------------------------------------------------

    pub fn find(&mut self, args: &FindArgs) -> Result<Reply> {
        let provider = self.provider()?;
        let parsed = Selector::parse(&args.selector)?;
        let matches = find(&*provider, &parsed)?;
        if matches.is_empty() {
            return Err(Error::not_found(format!(
                "nothing matches {:?}",
                parsed.input
            )));
        }
        let mut out = String::new();
        for matched in &matches {
            let reference = self.refs.add(&matched.handle, None);
            out.push_str(&format!(
                "[{reference}] {}\n      in {}\n",
                node_line(&matched.node, 0),
                matched.path_string()
            ));
        }
        Ok(Reply::text(out))
    }

    pub fn inspect(&mut self, args: &TargetArgs) -> Result<Reply> {
        let (provider, handle, source) =
            self.target(args.target.as_deref(), args.selector.as_deref())?;
        let node = provider.node(&handle)?;
        let reference = self.refs.add(&handle, source);
        let mut out = format!("[{reference}] {}", node_details(&node));
        let address = selector_for(&*provider, &handle, &node)
            .unwrap_or_else(|err| format!("(none: {})", err.message));
        out.push_str(&format!("  {:<12} {address}\n", "selector"));
        Ok(Reply::text(out))
    }

    pub fn selector_for(&mut self, args: &RefArgs) -> Result<Reply> {
        let (handle, source) = self.refs.get(&args.target)?;
        let provider = self.provider_of(source)?;
        let node = provider.node(&handle)?;
        Ok(Reply::text(selector_for(&*provider, &handle, &node)?))
    }

    /// The one element a ref or a selector names, with the provider that
    /// reads it and the ref's source.
    fn target(
        &mut self,
        reference: Option<&str>,
        selector: Option<&str>,
    ) -> Result<(Arc<dyn Provider>, Handle, Option<Source>)> {
        match (reference, selector) {
            (Some(reference), None) => {
                let (handle, source) = self.refs.get(reference)?;
                Ok((self.provider_of(source)?, handle, source))
            }
            (None, Some(selector)) => {
                let provider = self.provider()?;
                let handle = find_one(&*provider, &Selector::parse(selector)?)?.handle;
                Ok((provider, handle, None))
            }
            _ => Err(Error::usage(
                "pass either `ref` or `selector` (one of them)",
            )),
        }
    }

    // -- actions ---------------------------------------------------------------

    pub fn act(&mut self, args: &ActArgs) -> Result<Reply> {
        let kind = parse_action(&args.action)?;
        match kind {
            ActionKind::Type => {
                return Err(Error::usage("typing is its own tool").with_fix("use `type_text`"));
            }
            ActionKind::Key => {
                return Err(Error::usage("keys are their own tool").with_fix("use `press_key`"));
            }
            _ => {}
        }
        let (provider, handle, source) =
            self.target(args.target.as_deref(), args.selector.as_deref())?;
        let action = Action {
            value: args.value.clone(),
            ..Action::new(kind)
        };
        let before = marks::position();
        let (reply, app) = self.perform(&*provider, &handle, source, &action)?;
        settle(
            reply,
            &*provider,
            app,
            before,
            args.screenshot,
            args.settle_ms,
        )
    }

    pub fn type_text(&mut self, args: &TypeTextArgs) -> Result<Reply> {
        let action = Action {
            text: Some(args.text.clone()),
            ..Action::new(ActionKind::Type)
        };
        let before = marks::position();
        let (reply, provider, app) = match &args.target {
            Some(reference) => {
                let (handle, source) = self.refs.get(reference)?;
                let provider = self.provider_of(source)?;
                let (reply, app) = self.perform(&*provider, &handle, source, &action)?;
                (reply, provider, app)
            }
            None => {
                let provider = self.provider()?;
                marks::input(&*provider, &action, None)?;
                let app = args.screenshot.then(|| focused_app(&*provider)).flatten();
                (
                    Reply::text("ok  type via input  ->  the focused element"),
                    provider,
                    app,
                )
            }
        };
        settle(
            reply,
            &*provider,
            app,
            before,
            args.screenshot,
            args.settle_ms,
        )
    }

    pub fn press_key(&mut self, args: &PressKeyArgs) -> Result<Reply> {
        Chord::parse(&args.chord)?;
        let provider = self.provider()?;
        let action = Action {
            chord: Some(args.chord.clone()),
            ..Action::new(ActionKind::Key)
        };
        let before = marks::position();
        marks::input(&*provider, &action, None)?;
        let app = args.screenshot.then(|| focused_app(&*provider)).flatten();
        let reply = Reply::text(format!("ok  key {} via input", args.chord));
        settle(
            reply,
            &*provider,
            app,
            before,
            args.screenshot,
            args.settle_ms,
        )
    }

    /// §7 `click_at`: `x`, `y` inside the application's window, so the model
    /// can click what it sees in a `vision` image.
    pub fn click_at(&mut self, args: &ClickAtArgs) -> Result<Reply> {
        let provider = self.provider()?;
        let (app, _) = provider
            .apps()?
            .into_iter()
            .find(|(_, node)| is_app(node, &args.app))
            .ok_or_else(|| {
                Error::not_found(format!("no application {:?}", args.app))
                    .with_fix("`list_apps` shows the running applications")
            })?;
        let window = provider
            .children(&app)?
            .into_iter()
            .map(|(_, node)| node)
            .filter(|node| matches!(node.role, Role::Window | Role::Dialog) && !node.is_hidden())
            .find_map(|node| node.bounds)
            .ok_or_else(|| {
                Error::unsupported(format!(
                    "the window of {:?} has no screen coordinates here",
                    args.app
                ))
                .with_fix(
                    "on Wayland the OS hides where windows are: address the element \
                     instead, `act` with a ref and action \"click\" or \"invoke\"",
                )
            })?;
        let at = (window.x + args.x, window.y + args.y);
        let action = Action::new(ActionKind::Click);
        let before = marks::position();
        marks::input(&*provider, &action, Some(at))?;
        let reply = Reply::text(format!(
            "ok  click via input  ->  {},{} in the window ({},{} on the screen)",
            args.x, args.y, at.0, at.1
        ));
        let app = Some(args.app.clone());
        settle(
            reply,
            &*provider,
            app,
            before,
            args.screenshot,
            args.settle_ms,
        )
    }

    fn perform(
        &mut self,
        provider: &dyn Provider,
        handle: &Handle,
        source: Option<Source>,
        action: &Action,
    ) -> Result<(Reply, Option<String>)> {
        let outcome = marks::perform(provider, handle, action)?;
        let reference = self.refs.add(handle, source);
        let reply = Reply::text(format!(
            "ok  {} via {}  ->  [{reference}] {}",
            outcome.action,
            outcome.via,
            node_line(&outcome.target, 0)
        ));
        Ok((reply, app_name(provider, &outcome.target)))
    }

    // -- wait / screenshot / doctor --------------------------------------------

    pub fn wait_for(&mut self, args: &WaitForArgs) -> Result<Reply> {
        let provider = self.provider()?;
        let parsed = Selector::parse(&args.selector)?;
        let options = WaitOptions {
            gone: args.gone,
            state: None,
            timeout: guiro_core::timeout(args.timeout_ms, 5000)?,
        };
        Ok(Reply::text(
            match wait_for(&*provider, &parsed, &options)? {
                Some((handle, node)) => {
                    format!("[{}] {}", self.refs.add(&handle, None), node_line(&node, 0))
                }
                None => "gone".to_owned(),
            },
        ))
    }

    pub fn screenshot(&mut self, args: &ScreenshotArgs) -> Result<Reply> {
        let (provider, shot) = match (&args.app, &args.target) {
            (Some(app), None) => (self.provider()?, Shot::App(app.clone())),
            (None, Some(reference)) => {
                let (handle, source) = self.refs.get(reference)?;
                (self.provider_of(source)?, Shot::Element(handle))
            }
            _ => return Err(Error::usage("pass either `app` or `ref` (one of them)")),
        };
        let drawn = if args.marks {
            let recent = marks::recent();
            marks::last_action(&recent).to_vec()
        } else {
            Vec::new()
        };
        let image = marks::screenshot(&*provider, &shot, &drawn)?;
        Ok(Reply {
            text: format!("{}x{} PNG", image.width, image.height),
            png: Some(image.to_png()?),
        })
    }

    // -- recording (batch 24) ---------------------------------------------------

    pub fn start_recording(&mut self, args: &StartRecordingArgs) -> Result<Reply> {
        let options = guiro_record::Options {
            fps: args.fps.unwrap_or(guiro_record::DEFAULT_FPS),
            marks: args.marks.unwrap_or(true),
            // A session left recording ends on its own after ten minutes.
            max: Some(Duration::from_secs(600)),
        };
        guiro_record::validate(&options)?;
        let (provider, shot) = match (&args.app, &args.target, args.screen) {
            (Some(app), None, false) => (self.provider()?, Shot::App(app.clone())),
            (None, Some(reference), false) => {
                let (handle, source) = self.refs.get(reference)?;
                (self.provider_of(source)?, Shot::Element(handle))
            }
            (None, None, true) => (self.provider()?, Shot::Screen),
            _ => {
                return Err(Error::usage("pass one of `app`, `ref` or `screen: true`"));
            }
        };
        let out = guiro_record::working_file()?;
        let (id, started) = self.recording.start(provider, shot, out, options)?;
        Ok(Reply::text(format!(
            "recording {id}: {}x{} at {} fps (at most 10 min); stop it with \
             `stop_recording` id=\"{id}\"",
            started.width, started.height, started.fps
        )))
    }

    pub fn stop_recording(&mut self, args: &StopRecordingArgs) -> Result<Reply> {
        // A path that is refused leaves the recording running: the client can
        // stop it again with another one.
        let reserved = match &args.path {
            Some(path) => Some(guiro_record::reserve(
                std::path::Path::new(path),
                &self.out_dirs,
            )?),
            None => None,
        };
        let stopped = self.recording.stop(&args.id).and_then(|summary| {
            let to = reserved.clone().unwrap_or_else(|| {
                guiro_record::recordings_dir().join(guiro_record::file_name(&args.id))
            });
            match guiro_record::move_video(&summary.path, &to) {
                Ok(()) => Ok((summary, to)),
                Err(err) => {
                    let _ = std::fs::remove_file(&summary.path);
                    Err(err)
                }
            }
        });
        if stopped.is_err()
            && let Some(reserved) = &reserved
        {
            let _ = std::fs::remove_file(reserved);
        }
        let (summary, to) = stopped?;
        #[allow(clippy::cast_precision_loss)]
        let seconds = summary.duration_ms as f64 / 1000.0;
        let mut text = format!(
            "{}\n{} frames, {seconds:.1} s, {}x{}{}{}",
            to.display(),
            summary.frames,
            summary.width,
            summary.height,
            if summary.dropped > 0 {
                format!(", {} dropped", summary.dropped)
            } else {
                String::new()
            },
            if summary.truncated {
                ", stopped at the 10 min limit"
            } else {
                ""
            },
        );
        // MCP carries no video: the last frame is the model's look at it.
        let png = match guiro_record::frame_at(&to, summary.duration_ms.saturating_sub(1))
            .and_then(|image| image.to_png())
        {
            Ok(png) => {
                text.push_str("\nthe last frame:");
                Some(png)
            }
            Err(err) => {
                text.push_str(&format!("\n(no last frame: {})", err.message));
                None
            }
        };
        Ok(Reply { text, png })
    }

    pub fn doctor(&mut self, args: &DoctorArgs) -> Result<Reply> {
        let mut out = String::new();
        for check in self.host.doctor(args.app.as_deref()) {
            let status = match check.status {
                CheckStatus::Ok => "ok",
                CheckStatus::Warning => "warning",
                CheckStatus::Missing => "missing",
            };
            out.push_str(&format!(
                "{status:<8}{:<23} {}\n",
                check.name,
                check.detail.as_deref().unwrap_or("")
            ));
            if let Some(fix) = &check.fix {
                out.push_str(&format!("  fix: {fix}\n"));
            }
        }
        Ok(Reply::text(out))
    }
}

// ---- the snapshot walk ------------------------------------------------------

struct Item {
    handle: Handle,
    node: Node,
    children: Vec<usize>,
    /// Its children were not read because the budget ran out.
    cut: bool,
}

/// The nodes of a snapshot, read breadth first: when the budget runs out the
/// upper levels are complete and only the deepest are missing, which is the
/// part of the map a model can ask for next.
struct Walk {
    items: Vec<Item>,
    roots: Vec<usize>,
    truncated: bool,
}

impl Walk {
    fn read(
        provider: &dyn Provider,
        roots: Vec<(Handle, Node)>,
        depth: Option<usize>,
        source: Option<Source>,
        budget: usize,
    ) -> Result<Self> {
        let several = roots.len() > 1;
        let mut walk = Walk {
            items: Vec::new(),
            roots: Vec::new(),
            truncated: false,
        };
        let mut queue = VecDeque::new();
        for (handle, node) in roots {
            walk.roots.push(walk.items.len());
            queue.push_back((walk.items.len(), 0));
            walk.items.push(Item {
                handle,
                node,
                children: Vec::new(),
                cut: false,
            });
        }
        while let Some((index, level)) = queue.pop_front() {
            if level >= depth.unwrap_or(MAX_DEPTH).min(MAX_DEPTH)
                || walk.items[index].node.child_count == 0
            {
                continue;
            }
            if walk.items.len() >= budget {
                walk.items[index].cut = true;
                walk.truncated = true;
                continue;
            }
            let children = match provider.children(&walk.items[index].handle) {
                Ok(children) => children,
                // One application that refuses to be read (UIPI on Windows)
                // must not fail the whole desktop: it is listed without a
                // subtree, as `tree` does.
                Err(err) if several && err.code == ErrorCode::PermissionDenied => continue,
                Err(err) => return Err(err),
            };
            for (handle, node) in children {
                if node.is_hidden() || source.is_some_and(|want| want != node.source) {
                    continue;
                }
                let child = walk.items.len();
                walk.items[index].children.push(child);
                queue.push_back((child, level + 1));
                walk.items.push(Item {
                    handle,
                    node,
                    children: Vec::new(),
                    cut: false,
                });
            }
        }
        Ok(walk)
    }

    fn render(
        &self,
        index: usize,
        indent: usize,
        refs: &mut Refs,
        source: Option<Source>,
        out: &mut String,
    ) {
        let item = &self.items[index];
        out.push_str(&"  ".repeat(indent));
        out.push_str(&format!(
            "[{}] {}",
            refs.add(&item.handle, source),
            node_line(&item.node, 0)
        ));
        if item.cut {
            out.push_str(&format!(" … {} children", item.node.child_count));
        }
        out.push('\n');
        for &child in &item.children {
            self.render(child, indent + 1, refs, source, out);
        }
    }

    /// The application whose map came from pixels, if any.
    fn vision_app(&self) -> Option<String> {
        self.items
            .iter()
            .find(|item| item.node.source == Source::Vision)
            .and_then(|item| item.node.app.clone().or_else(|| item.node.name.clone()))
    }
}

// ---- helpers ------------------------------------------------------------------

/// How long an action's screenshot waits for the application to redraw
/// (§7 `settle_ms`).
pub const SETTLE_MS: u64 = 300;
const MAX_SETTLE_MS: u64 = 60_000;

/// Task 6 of batch 22: after an action with `screenshot: true`, wait
/// `settle_ms` and add the PNG of the action's window with the marks the
/// action left (those recorded since `before`). An application whose window
/// cannot be taken leaves the text saying why; the action itself succeeded.
fn settle(
    mut reply: Reply,
    provider: &dyn Provider,
    app: Option<String>,
    before: u64,
    wanted: bool,
    settle_ms: Option<u64>,
) -> Result<Reply> {
    if !wanted {
        return Ok(reply);
    }
    let Some(app) = app else {
        reply
            .text
            .push_str("\n(no screenshot: which window got the action is not known)");
        return Ok(reply);
    };
    // The action is done: too long a wait is cut, not an error.
    std::thread::sleep(Duration::from_millis(
        settle_ms.unwrap_or(SETTLE_MS).min(MAX_SETTLE_MS),
    ));
    let drawn = marks::since(before);
    match marks::screenshot(provider, &Shot::App(app.clone()), &drawn) {
        Ok(image) => {
            reply.text.push_str(&format!(
                "\n{}x{} PNG of {app:?} with the marks of this action",
                image.width, image.height
            ));
            reply.png = Some(image.to_png()?);
        }
        Err(err) => reply.text.push_str(&format!(
            "\n(no screenshot of {app:?}: {}: {})",
            err.code, err.message
        )),
    }
    Ok(reply)
}

/// The application a node belongs to, by the name `Shot::App` takes: the
/// application node with its pid, else the node's `app`.
fn app_name(provider: &dyn Provider, node: &Node) -> Option<String> {
    node.pid
        .and_then(|pid| {
            provider
                .apps()
                .ok()?
                .into_iter()
                .find(|(_, app)| app.pid == Some(pid))
                .and_then(|(_, app)| app.name)
        })
        .or_else(|| node.app.clone())
}

/// The application of the focused element: where typed keys went.
fn focused_app(provider: &dyn Provider) -> Option<String> {
    let (_, node) = provider.focused().ok().flatten()?;
    app_name(provider, &node)
}

/// Task 3: an error tells the model how to get unstuck.
fn with_recovery(err: Error) -> Error {
    if err.fix.is_some() {
        return err;
    }
    let fix = match err.code {
        ErrorCode::Stale => {
            "the element is gone or the window changed: call `snapshot` again and use a fresh ref"
        }
        ErrorCode::NotFound => {
            "compare the selector with `snapshot`; `[name~=\"part\"]` matches a substring"
        }
        ErrorCode::Ambiguous => {
            "narrow the selector (a parent, `#id` as `[id=\"…\"]`, `:nth(N)`) or use a ref"
        }
        ErrorCode::Usage => "check the arguments against the tool's description",
        _ => return err,
    };
    err.with_fix(fix)
}

fn app_line(node: &Node) -> String {
    let mut line = match node.name.as_deref().filter(|name| !name.is_empty()) {
        Some(name) => format!("{name:?}"),
        None => label(node.role, None),
    };
    // Windows names an application by its executable and puts the title of
    // its first window in `description` (batch 11).
    if let Some(title) = node
        .description
        .as_deref()
        .filter(|title| Some(*title) != node.name.as_deref())
    {
        line.push_str(&format!(" {title:?}"));
    }
    if let Some(pid) = node.pid {
        line.push_str(&format!(" pid {pid}"));
    }
    line.push_str(&format!(" source {}", node.source));
    if node.child_count == 0 {
        line.push_str(" — no tree: `launch` it with a probe");
    }
    if node.has_state(State::Focused) {
        line.push_str(" [focused]");
    }
    line
}
