//! `ProbeProvider`: the `Provider` of §8 over probe connections (§9).
//!
//! A probe answers `tree` with the whole application at once, so the provider
//! keeps one snapshot per application: `apps`, `node`, `at_point`, `focused`
//! and every event poll take a fresh one, and `children`/`parent` walk the
//! last one — `tree` and `find` read an application with one request.

use std::collections::{BTreeMap, HashMap};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use guiro_core::{
    Action, ActionKind, ActionOutcome, Check, CheckStatus, Error, Event, EventKind, Handle, Node,
    Provider, Result, Role, Source, State, Via,
};
use serde_json::{Map, Value};

use crate::map::{Origin, item_node, window_node};
use crate::protocol::{
    Hello, Item, Transport, TreeReply, hello_request, parse_done, parse_reply, tree_request,
};

/// How long an action has to show in the tree. The probe runs it from the
/// event loop right after its reply; `QAbstractButton::animateClick` (the
/// accessible press of a widget button) takes another 100 ms.
const SETTLE: Duration = Duration::from_millis(150);
/// How often `watch --focus` reads the tree: §9 has no focus events.
const FOCUS_POLL: Duration = Duration::from_millis(150);

/// Where probe sockets come from: a directory on Linux, nothing in tests.
pub trait Connector: Send + Sync {
    /// Pids that have a probe socket now.
    fn pids(&self) -> Vec<u32>;
    fn connect(&self, pid: u32) -> Result<Box<dyn Transport>>;
}

pub struct ProbeProvider {
    connector: Option<Box<dyn Connector>>,
    state: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    sessions: BTreeMap<u32, Session>,
    focus_subscribed: bool,
    last_focus: Option<String>,
}

struct Session {
    transport: Box<dyn Transport>,
    hello: Hello,
    snapshot: Option<Snapshot>,
}

struct Snapshot {
    app: Node,
    windows: Vec<String>,
    entries: HashMap<String, Entry>,
}

struct Entry {
    node: Node,
    parent: Option<String>,
    children: Vec<String>,
    /// Stacking order among siblings (`QQuickItem::z`), for hit-testing.
    z: f64,
    hints: Hints,
}

/// What `plan` needs to name the call `perform` will make.
#[derive(Default, Clone)]
struct Hints {
    window: bool,
    acc_actions: Vec<String>,
    methods: Vec<String>,
    writable: Vec<String>,
}

fn app_key(pid: u32) -> String {
    format!("probe:{pid}")
}

fn node_key(pid: u32, id: &str) -> String {
    format!("probe:{pid}:{id}")
}

/// `probe:<pid>` → (pid, None); `probe:<pid>:<id>` → (pid, Some(id)).
fn parse_key(key: &str) -> Option<(u32, Option<&str>)> {
    let rest = key.strip_prefix("probe:")?;
    match rest.split_once(':') {
        Some((pid, id)) => Some((pid.parse().ok()?, Some(id))),
        None => Some((rest.parse().ok()?, None)),
    }
}

fn stale(key: &str) -> Error {
    Error::stale(format!("{key} is gone")).with_fix("read the tree again: `guiro tree`")
}

impl ProbeProvider {
    /// A provider over the probes `connector` finds, looked for again on
    /// every `apps` call.
    pub fn with_connector(connector: Box<dyn Connector>) -> Self {
        Self {
            connector: Some(connector),
            state: Mutex::new(Inner::default()),
        }
    }

    /// A provider over connections that are already open (tests, replays).
    pub fn from_transports(transports: Vec<Box<dyn Transport>>) -> Result<Self> {
        let mut inner = Inner::default();
        for mut transport in transports {
            let hello: Hello = parse_reply(&transport.request(&hello_request())?)?;
            inner.sessions.insert(
                hello.pid,
                Session {
                    transport,
                    hello,
                    snapshot: None,
                },
            );
        }
        Ok(Self {
            connector: None,
            state: Mutex::new(inner),
        })
    }

    /// Probes on this machine: the sockets of §9 in `$XDG_RUNTIME_DIR/guiro`.
    #[cfg(unix)]
    #[must_use]
    pub fn connect() -> Self {
        Self::with_connector(Box::new(crate::socket::SocketConnector))
    }

    /// Probes on this machine: the named pipes of §9 (batch 12).
    #[cfg(target_os = "windows")]
    #[must_use]
    pub fn connect() -> Self {
        Self::with_connector(Box::new(crate::pipe::PipeConnector))
    }

    /// Whether any application answers through a probe now.
    pub fn has_apps(&self) -> bool {
        self.discover();
        !self.lock().sessions.is_empty()
    }

    /// The `hello` of every connected probe.
    pub fn hellos(&self) -> Vec<Hello> {
        self.discover();
        self.lock()
            .sessions
            .values()
            .map(|session| session.hello.clone())
            .collect()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        // A panic while the lock was held leaves plain data behind; the next
        // call reads the tree again anyway.
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn discover(&self) {
        let Some(connector) = &self.connector else {
            return;
        };
        let known: Vec<u32> = self.lock().sessions.keys().copied().collect();
        for pid in connector.pids() {
            if known.contains(&pid) {
                continue;
            }
            let Ok(mut transport) = connector.connect(pid) else {
                continue;
            };
            let Ok(hello) = transport
                .request(&hello_request())
                .and_then(|line| parse_reply::<Hello>(&line))
            else {
                continue;
            };
            // The map would show the application under a pid it only claims.
            if hello.pid != pid {
                continue;
            }
            self.lock().sessions.insert(
                pid,
                Session {
                    transport,
                    hello,
                    snapshot: None,
                },
            );
        }
    }

    /// A fresh snapshot of every application; ones that stopped answering
    /// are dropped (their process is gone).
    fn refresh_all(&self) {
        self.discover();
        let mut inner = self.lock();
        let pids: Vec<u32> = inner.sessions.keys().copied().collect();
        for pid in pids {
            if refresh(&mut inner, pid).is_err() {
                inner.sessions.remove(&pid);
            }
        }
    }

    fn with_snapshot<T>(
        &self,
        pid: u32,
        fresh: bool,
        f: impl FnOnce(&Snapshot) -> Result<T>,
    ) -> Result<T> {
        let mut inner = self.lock();
        let needs = fresh
            || inner
                .sessions
                .get(&pid)
                .is_some_and(|session| session.snapshot.is_none());
        if needs && let Err(err) = refresh(&mut inner, pid) {
            if err.code != guiro_core::ErrorCode::Stale {
                inner.sessions.remove(&pid);
            }
            return Err(stale(&app_key(pid)).with_cause(err));
        }
        let snapshot = inner
            .sessions
            .get(&pid)
            .and_then(|session| session.snapshot.as_ref())
            .ok_or_else(|| stale(&app_key(pid)))?;
        f(snapshot)
    }

    fn entry_of<T>(
        &self,
        handle: &Handle,
        fresh: bool,
        f: impl FnOnce(&Snapshot, &Entry) -> T,
    ) -> Result<T> {
        let key = handle.key();
        let (pid, _) = parse_key(key).ok_or_else(|| stale(key))?;
        self.with_snapshot(pid, fresh, |snapshot| {
            let entry = snapshot.entries.get(key).ok_or_else(|| stale(key))?;
            Ok(f(snapshot, entry))
        })
    }

    fn send(&self, pid: u32, request: &str) -> Result<String> {
        let mut inner = self.lock();
        let session = inner
            .sessions
            .get_mut(&pid)
            .ok_or_else(|| stale(&app_key(pid)))?;
        session.transport.request(request)
    }

    fn focused_key(&self) -> Option<(String, Node)> {
        self.refresh_all();
        let inner = self.lock();
        let mut window = None;
        for session in inner.sessions.values() {
            let Some(snapshot) = &session.snapshot else {
                continue;
            };
            for (key, entry) in &snapshot.entries {
                if !entry.node.has_state(State::Focused) {
                    continue;
                }
                if entry.hints.window {
                    window = Some((key.clone(), entry.node.clone()));
                } else {
                    return Some((key.clone(), entry.node.clone()));
                }
            }
        }
        window
    }
}

fn refresh(inner: &mut Inner, pid: u32) -> Result<()> {
    let session = inner
        .sessions
        .get_mut(&pid)
        .ok_or_else(|| stale(&app_key(pid)))?;
    let line = session.transport.request(&tree_request())?;
    let tree: TreeReply = parse_reply(&line)?;
    session.snapshot = Some(snapshot(&session.hello, tree));
    Ok(())
}

fn snapshot(hello: &Hello, tree: TreeReply) -> Snapshot {
    let pid = hello.pid;
    let app = if tree.app.is_empty() {
        hello.app.clone()
    } else {
        tree.app.clone()
    };
    let platform = tree.platform.as_deref().or(hello.platform.as_deref());
    // Window positions are global on X11, Windows and macOS (§1: the client area in
    // screen pixels, which a Qt without high-DPI scaling reports as they are; in
    // points on macOS, the units of AX and of the pointer there);
    // `wayland` gives none.
    let global = platform.is_none_or(|name| matches!(name, "xcb" | "windows" | "cocoa"));

    let mut app_node = Node::new(Role::Application, Source::Probe);
    app_node.name = Some(app.clone()).filter(|name| !name.is_empty());
    app_node.app = app_node.name.clone();
    app_node.pid = Some(pid);
    app_node.class = Some(format!("{} {}", hello.toolkit, hello.version));
    app_node
        .states
        .extend([State::Enabled, State::Visible, State::Showing]);
    app_node.child_count = tree.windows.len();

    let mut entries = HashMap::new();
    let mut windows = Vec::new();
    let app_id = app_key(pid);
    for window in &tree.windows {
        let key = node_key(pid, &window.id);
        let origin = Origin::of(window, global);
        let mut children = Vec::new();
        if let Some(root) = &window.root {
            for item in &root.children {
                children.push(add_item(
                    &mut entries,
                    item,
                    &key,
                    &origin,
                    (&app, pid),
                    None,
                ));
            }
        }
        entries.insert(
            key.clone(),
            Entry {
                node: window_node(window, global, &app, pid),
                parent: Some(app_id.clone()),
                children,
                z: 0.0,
                hints: Hints {
                    window: true,
                    ..Hints::default()
                },
            },
        );
        windows.push(key);
    }
    Snapshot {
        app: app_node,
        windows,
        entries,
    }
}

/// Roles whose text children only draw their label (a QML button is a
/// rectangle with a `Text` in it).
fn labelled(role: Role) -> bool {
    matches!(
        role,
        Role::Button
            | Role::ToggleButton
            | Role::CheckBox
            | Role::RadioButton
            | Role::Tab
            | Role::MenuItem
            | Role::Link
    )
}

/// Adds `item` and its subtree. `label` is the name of the nearest button
/// above: a text inside it that says the same is the button's own label, and
/// keeps no name of its own, so `*[name="View"]` means the button (as in
/// AT-SPI, where a button's label is not a child).
fn add_item(
    entries: &mut HashMap<String, Entry>,
    item: &Item,
    parent: &str,
    origin: &Origin,
    (app, pid): (&str, u32),
    label: Option<&str>,
) -> String {
    let key = node_key(pid, &item.id);
    let mut node = item_node(item, origin, app, pid);
    if node.role == Role::Text && node.name.is_some() && node.name.as_deref() == label {
        node.name = None;
    }
    let inner_label = if labelled(node.role) {
        node.name.clone()
    } else {
        label.map(str::to_owned)
    };
    let children = item
        .children
        .iter()
        .map(|child| {
            add_item(
                entries,
                child,
                &key,
                origin,
                (app, pid),
                inner_label.as_deref(),
            )
        })
        .collect();
    entries.insert(
        key.clone(),
        Entry {
            node,
            parent: Some(parent.to_owned()),
            children,
            z: item.z,
            hints: Hints {
                window: false,
                acc_actions: item
                    .acc
                    .as_ref()
                    .map(|acc| acc.actions.clone())
                    .unwrap_or_default(),
                methods: item.methods.clone(),
                writable: item.writable.clone(),
            },
        },
    );
    key
}

fn contains(node: &Node, x: i32, y: i32) -> bool {
    node.bounds
        .is_some_and(|b| x >= b.x && y >= b.y && x < b.x + b.w && y < b.y + b.h)
}

/// The deepest visible element under the point, stopping at a button-like
/// element (its icon and label are part of it). Siblings are tried in the
/// reverse of Qt Quick's paint order (by `z`, then later first), so the one
/// drawn on top wins. A decoration on top (a nameless, actionless leaf pane:
/// a window frame, a shade) takes no input in Qt and is passed through when
/// something below it is under the point.
fn descend(snapshot: &Snapshot, key: &str, x: i32, y: i32) -> String {
    hit(snapshot, key, x, y).0
}

/// [`descend`] with whether the element found is a decoration.
fn hit(snapshot: &Snapshot, key: &str, x: i32, y: i32) -> (String, bool) {
    let Some(entry) = snapshot.entries.get(key) else {
        return (key.to_owned(), false);
    };
    // A button's icon and label only draw it: the button is what is there.
    if matches!(
        entry.node.role,
        Role::Button
            | Role::ToggleButton
            | Role::CheckBox
            | Role::RadioButton
            | Role::MenuItem
            | Role::Link
    ) {
        return (key.to_owned(), false);
    }
    let mut order: Vec<(usize, &String)> = entry.children.iter().enumerate().collect();
    let z = |child: &String| snapshot.entries.get(child).map_or(0.0, |found| found.z);
    order.sort_by(|(a_index, a), (b_index, b)| z(b).total_cmp(&z(a)).then(b_index.cmp(a_index)));
    for (_, child) in order {
        if let Some(found) = snapshot.entries.get(child)
            && !found.node.is_hidden()
            && contains(&found.node, x, y)
        {
            let below = hit(snapshot, child, x, y);
            if !below.1 {
                return below;
            }
        }
    }
    // Nothing but decorations below: this element is the one under the point.
    let decoration = entry.children.is_empty()
        && entry.node.role == Role::Pane
        && entry.node.name.is_none()
        && entry.node.actions.is_empty();
    (key.to_owned(), decoration)
}

fn has(list: &[String], name: &str) -> bool {
    list.iter().any(|item| item == name)
}

fn plan_text(hints: &Hints, action: &Action) -> String {
    let press = has(&hints.acc_actions, "Press");
    match action.kind {
        ActionKind::Invoke if press => "QAccessibleActionInterface::doAction(\"Press\")".into(),
        ActionKind::Invoke if has(&hints.methods, "click") => {
            "QMetaObject::invokeMethod(\"click\")".into()
        }
        ActionKind::Invoke if has(&hints.methods, "clicked") => "emit clicked()".into(),
        ActionKind::Invoke | ActionKind::Toggle
            if action.no_fallback
                && !(action.kind == ActionKind::Toggle
                    && (has(&hints.acc_actions, "Toggle")
                        || has(&hints.methods, "toggle")
                        || has(&hints.writable, "checked"))) =>
        {
            "nothing semantic: --no-fallback refuses the synthetic click".into()
        }
        ActionKind::Invoke => "QMouseEvent press/release in the middle (in_process)".into(),
        ActionKind::Focus if has(&hints.acc_actions, "SetFocus") => {
            "QAccessibleActionInterface::doAction(\"SetFocus\")".into()
        }
        ActionKind::Focus if hints.window => "QWindow::requestActivate()".into(),
        ActionKind::Focus => "QWidget::setFocus() / QQuickItem::forceActiveFocus()".into(),
        ActionKind::SetValue if has(&hints.writable, "text") => format!(
            "setProperty(\"text\", {:?})",
            action.value.as_deref().unwrap_or("")
        ),
        ActionKind::SetValue => format!(
            "setProperty(\"value\", {:?})",
            action.value.as_deref().unwrap_or("")
        ),
        ActionKind::Toggle if has(&hints.acc_actions, "Toggle") => {
            "QAccessibleActionInterface::doAction(\"Toggle\")".into()
        }
        ActionKind::Toggle if has(&hints.methods, "toggle") => {
            "QMetaObject::invokeMethod(\"toggle\")".into()
        }
        ActionKind::Toggle if has(&hints.writable, "checked") => {
            "setProperty(\"checked\", !checked)".into()
        }
        ActionKind::Toggle => "QMouseEvent press/release in the middle (in_process)".into(),
        ActionKind::Type => "QKeyEvent press/release per character (in_process)".into(),
        ActionKind::Key => format!(
            "QKeyEvent {} (in_process)",
            action.chord.as_deref().unwrap_or("")
        ),
        other => format!("`{other}`: the probe cannot do it"),
    }
}

fn request_for(id: &str, action: &Action) -> Result<String> {
    let mut body = Map::new();
    match action.kind {
        ActionKind::Invoke | ActionKind::Focus | ActionKind::SetValue | ActionKind::Toggle => {
            body.insert("cmd".into(), "act".into());
            body.insert("id".into(), id.into());
            body.insert("action".into(), action.kind.to_string().into());
            if let Some(value) = &action.value {
                body.insert("value".into(), value.clone().into());
            }
            if action.no_fallback {
                body.insert("no_fallback".into(), true.into());
            }
        }
        ActionKind::Type => {
            body.insert("cmd".into(), "type".into());
            body.insert("id".into(), id.into());
            body.insert(
                "text".into(),
                action.text.clone().unwrap_or_default().into(),
            );
        }
        ActionKind::Key => {
            body.insert("cmd".into(), "key".into());
            body.insert("id".into(), id.into());
            body.insert(
                "chord".into(),
                action.chord.clone().unwrap_or_default().into(),
            );
        }
        other => {
            return Err(Error::unsupported(format!(
                "the Qt probe has no `{other}`; it does invoke, focus, set_value, toggle, type \
                 and key"
            )));
        }
    }
    Ok(Value::Object(body).to_string())
}

impl Provider for ProbeProvider {
    fn apps(&self) -> Result<Vec<(Handle, Node)>> {
        self.refresh_all();
        let inner = self.lock();
        Ok(inner
            .sessions
            .iter()
            .filter_map(|(pid, session)| {
                let snapshot = session.snapshot.as_ref()?;
                Some((Handle::opaque(app_key(*pid)), snapshot.app.clone()))
            })
            .collect())
    }

    fn children(&self, of: &Handle) -> Result<Vec<(Handle, Node)>> {
        if of.key().is_empty() {
            return self.apps();
        }
        let key = of.key();
        let (pid, id) = parse_key(key).ok_or_else(|| stale(key))?;
        self.with_snapshot(pid, false, |snapshot| {
            let keys = match id {
                None => &snapshot.windows,
                Some(_) => {
                    &snapshot
                        .entries
                        .get(key)
                        .ok_or_else(|| stale(key))?
                        .children
                }
            };
            Ok(keys
                .iter()
                .filter_map(|child| {
                    let entry = snapshot.entries.get(child)?;
                    Some((Handle::opaque(child.clone()), entry.node.clone()))
                })
                .collect())
        })
    }

    fn node(&self, handle: &Handle) -> Result<Node> {
        let key = handle.key();
        match parse_key(key) {
            Some((pid, None)) => self.with_snapshot(pid, true, |snapshot| Ok(snapshot.app.clone())),
            Some(_) => self.entry_of(handle, true, |_, entry| entry.node.clone()),
            None => Err(stale(key)),
        }
    }

    fn at_point(&self, x: i32, y: i32) -> Result<Option<(Handle, Node)>> {
        self.refresh_all();
        let inner = self.lock();
        let mut global = inner.sessions.is_empty();
        for session in inner.sessions.values() {
            let Some(snapshot) = &session.snapshot else {
                continue;
            };
            // The active window first: it is the one on top.
            let mut windows: Vec<&String> = snapshot.windows.iter().collect();
            windows.sort_by_key(|key| {
                u8::from(
                    !snapshot
                        .entries
                        .get(*key)
                        .is_some_and(|entry| entry.node.has_state(State::Focused)),
                )
            });
            for key in windows {
                let Some(entry) = snapshot.entries.get(key) else {
                    continue;
                };
                global |= entry.node.bounds.is_some();
                if entry.node.is_hidden() || !contains(&entry.node, x, y) {
                    continue;
                }
                let found = descend(snapshot, key, x, y);
                let node = snapshot.entries.get(&found).map(|entry| entry.node.clone());
                return Ok(node.map(|node| (Handle::opaque(found), node)));
            }
        }
        if global {
            Ok(None)
        } else {
            Err(Error::unsupported(
                "the probe's windows have no screen coordinates (Qt on Wayland)",
            )
            .with_fix(
                "use `guiro inspect --focused`, or start the application with QT_QPA_PLATFORM=xcb",
            ))
        }
    }

    fn focused(&self) -> Result<Option<(Handle, Node)>> {
        Ok(self
            .focused_key()
            .map(|(key, node)| (Handle::opaque(key), node)))
    }

    fn parent(&self, handle: &Handle) -> Result<Option<Handle>> {
        let key = handle.key();
        match parse_key(key) {
            Some((_, None)) => Ok(None),
            Some(_) => self.entry_of(handle, false, |_, entry| {
                entry.parent.clone().map(Handle::opaque)
            }),
            None => Err(stale(key)),
        }
    }

    fn perform(&self, handle: &Handle, action: &Action) -> Result<ActionOutcome> {
        action.validate()?;
        let key = handle.key();
        let (pid, id) = match parse_key(key) {
            Some((pid, Some(id))) => (pid, id.to_owned()),
            _ => {
                return Err(Error::unsupported(
                    "an application has no action of its own: pick one of its elements",
                ));
            }
        };
        let request = request_for(&id, action)?;
        // §4: read again before acting; no `enabled` → `disabled`.
        let before = self.node(handle)?;
        if !before.is_enabled() {
            return Err(Error::disabled(&before, &action.kind.to_string()));
        }
        let via = parse_done(&self.send(pid, &request)?)?;
        if action.no_fallback && via != Via::Semantic {
            return Err(Error::internal(format!(
                "the probe answered via {via} to a --no-fallback request"
            )));
        }
        std::thread::sleep(SETTLE);
        // The element may be gone after its own action (a dialog's OK): the
        // state before is the best there is.
        let target = self.node(handle).unwrap_or(before);
        Ok(ActionOutcome {
            ok: true,
            action: action.kind,
            via,
            target,
        })
    }

    fn plan(&self, handle: &Handle, action: &Action) -> Result<String> {
        let key = handle.key();
        let Some((pid, Some(id))) = parse_key(key) else {
            return Err(Error::unsupported(
                "an application has no action of its own: pick one of its elements",
            ));
        };
        let request = request_for(id, action)?;
        let hints = self.entry_of(handle, false, |_, entry| entry.hints.clone())?;
        Ok(format!(
            "{}  (probe in pid {pid}: {request})",
            plan_text(&hints, action)
        ))
    }

    fn subscribe(&self, kinds: &[EventKind]) -> Result<()> {
        if kinds.contains(&EventKind::Focus) {
            let current = self.focused_key().map(|(key, _)| key);
            let mut inner = self.lock();
            inner.focus_subscribed = true;
            inner.last_focus = current;
        }
        Ok(())
    }

    fn next_event(&self, timeout: Duration) -> Result<Option<Event>> {
        let deadline = Instant::now() + timeout;
        if !self.lock().focus_subscribed {
            std::thread::sleep(timeout);
            return Ok(None);
        }
        loop {
            let current = self.focused_key();
            {
                let mut inner = self.lock();
                let key = current.as_ref().map(|(key, _)| key.clone());
                if key != inner.last_focus {
                    inner.last_focus = key;
                    if let Some((key, node)) = current {
                        return Ok(Some(Event {
                            kind: EventKind::Focus,
                            detail: None,
                            handle: Handle::opaque(key),
                            node,
                        }));
                    }
                }
            }
            let now = Instant::now();
            if now >= deadline {
                return Ok(None);
            }
            std::thread::sleep(FOCUS_POLL.min(deadline - now));
        }
    }

    fn pointer(&self) -> Result<(i32, i32)> {
        Err(Error::unsupported(
            "the probe does not report the pointer; the a11y rung (X11) does",
        ))
    }

    fn doctor(&self) -> Vec<Check> {
        let hellos = self.hellos();
        if hellos.is_empty() {
            return vec![Check {
                name: "probes".to_owned(),
                status: CheckStatus::Ok,
                detail: Some(
                    "no application runs with a probe; start one with `guiro launch -- <cmd>`"
                        .to_owned(),
                ),
                fix: None,
            }];
        }
        hellos
            .into_iter()
            .map(|hello| Check {
                name: format!("probe:{}", hello.app),
                status: CheckStatus::Ok,
                detail: Some(format!(
                    "{} {} in pid {}{}",
                    hello.toolkit,
                    hello.version,
                    hello.pid,
                    hello
                        .platform
                        .map(|platform| format!(", platform {platform}"))
                        .unwrap_or_default()
                )),
                fix: None,
            })
            .collect()
    }
}
