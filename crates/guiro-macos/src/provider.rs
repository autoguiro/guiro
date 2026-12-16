//! The `a11y` provider on macOS: the Accessibility API (AX) behind the
//! synchronous `Provider` seam (§8).

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use guiro_core::{
    Action, ActionKind, ActionOutcome, Bounds, Check, Chord, Error, ErrorCode, Event, EventKind,
    FrameSource, Handle, Image, MouseButton, Node, Provider, Result, Role, Shot, Source, State,
    Via, label,
};

use crate::apps::{self, Running};
use crate::ax::{self, Ax, Elem};
use crate::events::Events;
use crate::{act, capture, input, map, stream};

/// Applications are regular processes (`app:<pid>`); their children are what
/// `AXChildren` of the application element lists (windows, the menu bar),
/// and below them every element is keyed `ax:<pid>:<CFHash>`.
pub struct AxProvider {
    system: Ax,
    /// pid → application name, for the `app` of nodes reached without `apps`
    /// (hit-test, focus, events).
    names: Mutex<HashMap<u32, Arc<str>>>,
    /// Chromium applications whose tree was already switched on.
    switched_on: Mutex<HashSet<u32>>,
    events: Mutex<Option<Events>>,
    /// The element `watch --focus` last reported: one move, one line (§5).
    last_focus: Mutex<Option<Handle>>,
}

impl AxProvider {
    /// Checks the Accessibility permission and sets the messaging timeout.
    ///
    /// # Errors
    /// `permission_denied` (with the way to grant it) when macOS has not
    /// given this process Accessibility: no AX call would answer.
    pub fn connect() -> Result<Self> {
        if !ax::trusted() {
            return Err(ax::permission_denied());
        }
        let system = ax::system_wide();
        ax::set_timeout(&system);
        Ok(Self {
            system,
            names: Mutex::new(HashMap::new()),
            switched_on: Mutex::new(HashSet::new()),
            events: Mutex::new(None),
            last_focus: Mutex::new(None),
        })
    }

    fn app_pid(of: &Handle) -> Option<u32> {
        of.key().strip_prefix("app:")?.parse().ok()
    }

    fn elem(handle: &Handle) -> Result<Elem> {
        handle
            .data::<Elem>()
            .cloned()
            .ok_or_else(|| Error::stale(format!("{handle:?} is not an AX element")))
    }

    fn remember(&self, app: &Running) -> Arc<str> {
        let name: Arc<str> = Arc::from(app.name.as_str());
        if let Ok(mut names) = self.names.lock() {
            names.insert(app.pid, name.clone());
        }
        name
    }

    /// The application name of `pid`, from the last `apps` or asked anew.
    fn app_name(&self, pid: u32) -> Arc<str> {
        if let Some(name) = self.names.lock().ok().and_then(|n| n.get(&pid).cloned()) {
            return name;
        }
        match apps::by_pid(pid) {
            Some(app) => self.remember(&app),
            None => Arc::from(format!("pid {pid}").as_str()),
        }
    }

    /// Chromium and Electron build their tree only for an assistive client
    /// that says so: `AXManualAccessibility` (Electron) on every application
    /// — others answer "unsupported" — and `AXEnhancedUserInterface` on
    /// Chromium bundles only, since it slows window animations elsewhere.
    fn switch_on(&self, app: &Running, element: &Ax) {
        let Ok(mut done) = self.switched_on.lock() else {
            return;
        };
        if !done.insert(app.pid) {
            return;
        }
        let _ = ax::set_true(element, "AXManualAccessibility");
        if apps::is_chromium(app) {
            let _ = ax::set_true(element, "AXEnhancedUserInterface");
        }
    }

    fn app_entry(&self, app: &Running) -> (Handle, Node) {
        let element = ax::application(app.pid);
        self.switch_on(app, &element);
        let name = self.remember(app);
        // A hung or exiting application answers nothing: it is listed, empty.
        let children = ax::elements(&element, "AXChildren")
            .unwrap_or_default()
            .iter()
            .filter(|child| !ax::same(child, &element))
            .count();
        let mut node = Node::new(Role::Application, Source::A11y);
        node.name = Some(app.name.clone());
        node.description.clone_from(&app.bundle_id);
        node.native_role = Some("AXApplication".to_owned());
        node.app = Some(app.name.clone());
        node.pid = Some(app.pid);
        node.states = [State::Enabled, State::Visible, State::Showing]
            .into_iter()
            .collect();
        node.child_count = children;
        let elem = Elem {
            ax: element,
            pid: app.pid,
            app: name,
        };
        (app_handle(app.pid, elem), node)
    }

    /// Reads one element into a handle and a node.
    fn entry(&self, ax: Ax, pid: u32) -> Result<(Handle, Node)> {
        let focus = app_focus(pid);
        self.entry_with(ax, pid, focus.as_ref())
    }

    /// As `entry`, with the application's focused element already read (one
    /// read per level of the tree, not per node).
    fn entry_with(&self, ax: Ax, pid: u32, focus: Option<&Ax>) -> Result<(Handle, Node)> {
        let app = self.app_name(pid);
        let attrs = ax::read(&ax)?;
        // An application reached by hit-test, focus or an event is shown as
        // the application node (`app:<pid>`), so its selector starts there.
        if attrs.role.as_deref() == Some("AXApplication") && ax::same(&ax, &ax::application(pid)) {
            let running = apps::by_pid(pid).unwrap_or(Running {
                pid,
                name: app.to_string(),
                bundle_id: None,
                bundle: None,
            });
            return Ok(self.app_entry(&running));
        }
        let mut node = map::node(&attrs, Some(app.to_string()), Some(pid));
        if node.name.is_none() && matches!(node.role, Role::Row | Role::TreeItem) {
            node.name = map::row_name(&row_texts(&ax));
        }
        keep_real_focus(&mut node, &ax, focus);
        let elem = Elem { ax, pid, app };
        Ok((Handle::with_data(elem.key(), Arc::new(elem)), node))
    }

    /// An element whose pid is not known yet (hit-test, focus, events).
    fn entry_of(&self, ax: Ax) -> Result<(Handle, Node)> {
        let pid = ax::pid(&ax).map_err(|err| ax::ax_error("reading the element's process", err))?;
        self.entry(ax, pid)
    }

    fn children_of(&self, elem: &Elem, top: bool) -> Result<Vec<(Handle, Node)>> {
        let children = match ax::elements(&elem.ax, "AXChildren") {
            Ok(children) => children,
            // An application that does not answer is shown without a tree.
            Err(err) if top && err == objc2_application_services::AXError::CannotComplete => {
                return Ok(Vec::new());
            }
            // An element that cannot list its children (kAXErrorFailure: a
            // menu item of TextEdit's menu bar, macOS 26) has none to show;
            // failing would break every walk past it (`inspect`, `find`).
            Err(err) if err == objc2_application_services::AXError::Failure => {
                return Ok(Vec::new());
            }
            Err(err) => return Err(ax::ax_error("reading children", err)),
        };
        let focus = app_focus(elem.pid);
        let mut out = Vec::with_capacity(children.len());
        // An application without windows lists itself among its children
        // (TextEdit, Finder; macOS 26): that is not a child.
        for child in children
            .into_iter()
            .filter(|child| !ax::same(child, &elem.ax))
        {
            match self.entry_with(child, elem.pid, focus.as_ref()) {
                Ok(pair) => out.push(pair),
                // Closed between the two reads (a menu, a tooltip).
                Err(err) if err.code == ErrorCode::Stale => {}
                Err(err) => return Err(err),
            }
        }
        Ok(out)
    }
}

/// The static texts of a row's cells, in order: at most four cells, one
/// level down each (a row of a table or an outline).
fn row_texts(row: &Ax) -> Vec<Option<String>> {
    let text_of = |ax: &Ax| -> Option<Option<String>> {
        let attrs = ax::read(ax).ok()?;
        if attrs.role.as_deref() != Some("AXStaticText") {
            return None;
        }
        Some(match attrs.value {
            Some(map::Value::Text(text)) => Some(text),
            _ => attrs.title,
        })
    };
    let mut out = Vec::new();
    for cell in ax::elements(row, "AXChildren")
        .unwrap_or_default()
        .iter()
        .take(4)
    {
        if let Some(text) = text_of(cell) {
            out.push(text);
            continue;
        }
        for inner in ax::elements(cell, "AXChildren")
            .unwrap_or_default()
            .iter()
            .take(4)
        {
            if let Some(text) = text_of(inner) {
                out.push(text);
            }
        }
    }
    out
}

/// The element of `pid` that has its keyboard focus, if it says.
fn app_focus(pid: u32) -> Option<Ax> {
    ax::element(&ax::application(pid), "AXFocusedUIElement")
        .ok()
        .flatten()
}

/// The focused element of the application with `AXFrontmost`.
fn frontmost_focus() -> Option<Ax> {
    apps::running().iter().find_map(|app| {
        let element = ax::application(app.pid);
        if !ax::is_frontmost(&element) {
            return None;
        }
        ax::element(&element, "AXFocusedUIElement")
            .ok()
            .flatten()
            .or_else(|| ax::element(&element, "AXFocusedWindow").ok().flatten())
    })
}

/// `AXFocused` is true on more than the focused element in some applications
/// (every sidebar cell of Finder, macOS 26): below the window level only the
/// application's `AXFocusedUIElement` keeps `focused`. A window keeps its own
/// `AXFocused` (the key window).
fn keep_real_focus(node: &mut Node, ax: &Ax, focus: Option<&Ax>) {
    if matches!(node.role, Role::Window | Role::Dialog) || !node.has_state(State::Focused) {
        return;
    }
    if !focus.is_some_and(|focus| ax::same(ax, focus)) {
        node.states.remove(&State::Focused);
    }
}

fn app_handle(pid: u32, elem: Elem) -> Handle {
    Handle::with_data(format!("app:{pid}"), Arc::new(elem))
}

/// §4: only `invoke` and `set_value` have an input path, only when the
/// element offered no semantic one, and never under `--no-fallback`.
fn falls_back(err: &Error, action: &Action) -> bool {
    err.code == ErrorCode::Unsupported
        && !action.no_fallback
        && matches!(action.kind, ActionKind::Invoke | ActionKind::SetValue)
}

/// The centre of an element on the screen, where a click lands.
fn center(node: &Node) -> Result<(i32, i32)> {
    let bounds = node.bounds.filter(|b| b.w > 0 && b.h > 0).ok_or_else(|| {
        Error::unsupported(format!(
            "{} has no place on the screen, so it cannot be clicked",
            label(node.role, node.name.as_deref())
        ))
        .with_fix("scroll it into view first (`guiro do scroll_into_view`)")
    })?;
    Ok((bounds.x + bounds.w / 2, bounds.y + bounds.h / 2))
}

/// How long an action's effect may take to show in the tree: the
/// application updates its accessibility on its own run loop.
const SETTLE: Duration = Duration::from_millis(1500);

impl AxProvider {
    /// Re-reads the element until the action's effect shows (or [`SETTLE`]
    /// passes, then the effect that did not happen is the error). An element
    /// that never said it could expand (a menu bar item) is not held to
    /// `expanded`.
    fn settle(&self, handle: &Handle, action: &Action, before: &Node) -> Result<Node> {
        let deadline = Instant::now() + SETTLE;
        let checks_expansion = before.has_state(State::Expandable);
        loop {
            let after = match self.node(handle) {
                Ok(after) => after,
                // A menu item that closed its menu, a button that closed its
                // window: the action was done, there is nothing to read back.
                Err(err) if err.code == ErrorCode::Stale => return Ok(before.clone()),
                Err(err) => return Err(err),
            };
            let unmet = match action.kind {
                ActionKind::Expand | ActionKind::Collapse if !checks_expansion => None,
                _ => guiro_core::unmet_effect(action, before, &after),
            };
            match unmet {
                None => return Ok(after),
                Some(err) if Instant::now() >= deadline => return Err(err),
                Some(_) => std::thread::sleep(Duration::from_millis(50)),
            }
        }
    }

    /// `click`, `type`, `key` aimed at an element: re-read it (§4), then
    /// input at its centre, or into it once it has the focus.
    fn input_on(&self, handle: &Handle, action: &Action) -> Result<ActionOutcome> {
        let node = self.node(handle)?;
        if !node.is_enabled() {
            return Err(Error::disabled(&node, &action.kind.to_string()));
        }
        if action.kind == ActionKind::Click {
            self.click_node(&node, action)?;
        } else {
            // A typo in the chord must not move the focus first.
            if action.kind == ActionKind::Key {
                Chord::parse(action.chord.as_deref().unwrap_or_default())?;
            }
            input::check()?;
            self.focus_for_input(handle, &node)?;
            input::require_front(Self::elem(handle)?.pid)?;
            input::send(action, None, None)?;
        }
        self.outcome(handle, action.kind, Via::Input, &node)
    }

    /// The keyboard goes where the focus is: the application forward and
    /// `AXFocused` first; an element that refuses it gets a click at its
    /// centre.
    fn focus_for_input(&self, handle: &Handle, node: &Node) -> Result<()> {
        let elem = Self::elem(handle)?;
        let window = ax::element(&elem.ax, "AXWindow").ok().flatten();
        input::activate(elem.pid, window.as_ref());
        if node.has_state(State::Focused) {
            return Ok(());
        }
        if ax::settable(&elem.ax, "AXFocused")
            && ax::set_bool(&elem.ax, "AXFocused", true)
                == objc2_application_services::AXError::Success
        {
            std::thread::sleep(Duration::from_millis(50));
            if self.node(handle).is_ok_and(|n| n.has_state(State::Focused)) {
                return Ok(());
            }
        }
        self.click_node(node, &Action::new(ActionKind::Click))
    }

    /// Input in place of a missing semantic action (§4 `via: input`): a click
    /// at the centre; for `set_value` then cmd+a and the text.
    fn fallback(&self, handle: &Handle, action: &Action) -> Result<ActionOutcome> {
        let node = self.node(handle)?;
        if !node.is_enabled() {
            return Err(Error::disabled(&node, &action.kind.to_string()));
        }
        let (x, y) = center(&node)?;
        input::check()?;
        if let Ok(elem) = Self::elem(handle) {
            let window = ax::element(&elem.ax, "AXWindow").ok().flatten();
            input::activate(elem.pid, window.as_ref());
        }
        input::in_front(&node, x, y)?;
        input::click(x, y, MouseButton::Left, 1)?;
        if action.kind == ActionKind::SetValue {
            // A password field does not show what it holds: nothing to compare,
            // and an error would repeat the password.
            let secret = node.has_state(State::Protected);
            let value = action.value.as_deref().unwrap_or_default();
            if let Ok(elem) = Self::elem(handle) {
                input::require_front(elem.pid)?;
            }
            input::press(&Chord::parse("cmd+a")?)?;
            input::type_text(value)?;
            let deadline = Instant::now() + SETTLE;
            loop {
                let after = self.node(handle)?;
                if secret
                    || guiro_core::same_value(after.value.as_deref().unwrap_or_default(), value)
                {
                    break;
                }
                if Instant::now() >= deadline {
                    return Err(Error::internal(format!(
                        "`set_value` by input left {} at {:?}, not {value:?}",
                        label(after.role, after.name.as_deref()),
                        after.value.unwrap_or_default()
                    )));
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        self.outcome(handle, action.kind, Via::Input, &node)
    }

    fn outcome(
        &self,
        handle: &Handle,
        kind: ActionKind,
        via: Via,
        before: &Node,
    ) -> Result<ActionOutcome> {
        // Let the application handle the events before reading it back.
        std::thread::sleep(Duration::from_millis(100));
        let target = match self.node(handle) {
            Ok(node) => node,
            Err(err) if err.code == ErrorCode::Stale => before.clone(),
            Err(err) => return Err(err),
        };
        Ok(ActionOutcome {
            ok: true,
            action: kind,
            via,
            target,
        })
    }
}

/// The front window of the application `name` (its name, pid or bundle id).
fn app_window(name: &str) -> Result<capture::TopWindow> {
    let wanted = name.to_lowercase();
    let pids: Vec<u32> = apps::running()
        .into_iter()
        .filter(|app| {
            app.name.to_lowercase() == wanted
                || app.pid.to_string() == wanted
                || app.bundle_id.as_deref().map(str::to_lowercase) == Some(wanted.clone())
        })
        .map(|app| app.pid)
        .collect();
    capture::top_windows()
        .into_iter()
        .find(|window| pids.contains(&window.pid) || window.app.to_lowercase() == wanted)
        .ok_or_else(|| {
            Error::not_found(format!("no application or window named {name:?}")).with_fix(
                "`guiro apps` lists the applications; a minimised or hidden \
                 window shows nothing to capture",
            )
        })
}

impl AxProvider {
    /// The window an element is in and where it is inside it, in points.
    fn element_window(&self, handle: &Handle) -> Result<(capture::TopWindow, Bounds)> {
        let node = self.node(handle)?;
        let what = label(node.role, node.name.as_deref());
        let bounds = node
            .bounds
            .filter(|b| b.w > 0 && b.h > 0)
            .ok_or_else(|| Error::unsupported(format!("{what} has no place on the screen")))?;
        let pid = node.pid.unwrap_or_default();
        let window = capture::window_at(pid, bounds.x + bounds.w / 2, bounds.y + bounds.h / 2)
            .ok_or_else(|| {
                Error::unsupported(format!(
                    "{what} is not inside a window on screen that could be captured"
                ))
            })?;
        let crop = Bounds {
            x: bounds.x - window.rect.x,
            y: bounds.y - window.rect.y,
            ..bounds
        };
        Ok((window, crop))
    }
}

impl Provider for AxProvider {
    fn apps(&self) -> Result<Vec<(Handle, Node)>> {
        Ok(apps::running()
            .iter()
            .map(|app| self.app_entry(app))
            .collect())
    }

    fn children(&self, of: &Handle) -> Result<Vec<(Handle, Node)>> {
        if of == &Handle::ROOT {
            return self.apps();
        }
        let top = Self::app_pid(of).is_some();
        let elem = Self::elem(of)?;
        self.children_of(&elem, top)
    }

    fn node(&self, handle: &Handle) -> Result<Node> {
        if let Some(pid) = Self::app_pid(handle) {
            return apps::running()
                .iter()
                .find(|app| app.pid == pid)
                .map(|app| self.app_entry(app).1)
                .ok_or_else(|| Error::stale(format!("application {pid} is not running any more")));
        }
        let elem = Self::elem(handle)?;
        let attrs = ax::read(&elem.ax)?;
        let mut node = map::node(&attrs, Some(elem.app.to_string()), Some(elem.pid));
        if node.name.is_none() && matches!(node.role, Role::Row | Role::TreeItem) {
            node.name = map::row_name(&row_texts(&elem.ax));
        }
        keep_real_focus(&mut node, &elem.ax, app_focus(elem.pid).as_ref());
        Ok(node)
    }

    fn at_point(&self, x: i32, y: i32) -> Result<Option<(Handle, Node)>> {
        match ax::at_position(&self.system, x, y) {
            Ok(Some(ax)) => self.entry_of(ax).map(Some),
            Ok(None) => Ok(None),
            Err(err) => Err(ax::ax_error("hit-testing the screen", err)),
        }
    }

    fn focused(&self) -> Result<Option<(Handle, Node)>> {
        let element = match ax::element(&self.system, "AXFocusedUIElement") {
            Ok(Some(element)) => Some(element),
            // The system-wide element does not answer an SSH session
            // (kAXErrorCannotComplete, measured on macOS 26): ask the
            // frontmost application instead.
            Ok(None) => frontmost_focus(),
            Err(err) if err == objc2_application_services::AXError::CannotComplete => {
                frontmost_focus()
            }
            Err(err) => return Err(ax::ax_error("reading the focused element", err)),
        };
        match element {
            Some(ax) => self.entry_of(ax).map(Some),
            None => Ok(None),
        }
    }

    fn parent(&self, handle: &Handle) -> Result<Option<Handle>> {
        if handle == &Handle::ROOT || Self::app_pid(handle).is_some() {
            return Ok(None);
        }
        let elem = Self::elem(handle)?;
        let parent = ax::element(&elem.ax, "AXParent")
            .map_err(|err| ax::ax_error("reading the parent", err))?;
        let Some(parent) = parent else {
            // A window without a parent belongs to its application.
            return Ok(Some(app_handle(
                elem.pid,
                Elem {
                    ax: ax::application(elem.pid),
                    ..elem
                },
            )));
        };
        let role = ax::attribute(&parent, "AXRole")
            .ok()
            .flatten()
            .and_then(|v| {
                v.downcast_ref::<objc2_core_foundation::CFString>()
                    .map(ToString::to_string)
            });
        if role.as_deref() == Some("AXApplication") {
            // The application element `AXParent` gives answers no
            // `AXChildren` in TextEdit and Finder (kAXErrorFailure, macOS 26):
            // the one made from the pid does.
            return Ok(Some(app_handle(
                elem.pid,
                Elem {
                    ax: ax::application(elem.pid),
                    ..elem
                },
            )));
        }
        let parent = Elem { ax: parent, ..elem };
        Ok(Some(Handle::with_data(parent.key(), Arc::new(parent))))
    }

    fn perform(&self, handle: &Handle, action: &Action) -> Result<ActionOutcome> {
        action.validate()?;
        if action.kind.is_input() {
            return self.input_on(handle, action);
        }
        let elem = Self::elem(handle)?;
        let (before, call) = match act::prepare(&elem, action) {
            Ok(prepared) => prepared,
            Err(err) if falls_back(&err, action) => {
                return match self.fallback(handle, action) {
                    Ok(outcome) => Ok(outcome),
                    // No coordinates either: the semantic reason is the one to tell.
                    Err(fallback) if fallback.code == ErrorCode::Unsupported => Err(err),
                    Err(fallback) => Err(fallback),
                };
            }
            Err(err) => return Err(err),
        };
        match act::execute(&elem, &call) {
            Ok(()) => {}
            Err(err) if falls_back(&err, action) => return self.fallback(handle, action),
            Err(err) => return Err(err),
        }
        let target = self.settle(handle, action, &before)?;
        Ok(ActionOutcome {
            ok: true,
            action: action.kind,
            via: Via::Semantic,
            target,
        })
    }

    fn plan(&self, handle: &Handle, action: &Action) -> Result<String> {
        action.validate()?;
        let backend = input::BACKEND;
        if action.kind.is_input() {
            let node = self.node(handle)?;
            return Ok(match action.kind {
                ActionKind::Click => {
                    let (x, y) = center(&node)?;
                    format!("{backend}: click at {x},{y}")
                }
                ActionKind::Type => format!(
                    "focus (else a click), then {backend}: type {:?}",
                    action.text.as_deref().unwrap_or_default()
                ),
                _ => format!(
                    "focus (else a click), then {backend}: key {}",
                    action.chord.as_deref().unwrap_or_default()
                ),
            });
        }
        let elem = Self::elem(handle)?;
        match act::prepare(&elem, action) {
            Ok((_, call)) => Ok(call.describe()),
            Err(err) if falls_back(&err, action) => {
                let Some((x, y)) = self.node(handle).ok().and_then(|n| center(&n).ok()) else {
                    return Err(err);
                };
                let then = match action.kind {
                    ActionKind::SetValue => format!(
                        ", cmd+a, type {:?}",
                        action.value.as_deref().unwrap_or_default()
                    ),
                    _ => String::new(),
                };
                Ok(format!(
                    "no semantic action ({}); fallback {backend}: click at {x},{y}{then}",
                    err.message
                ))
            }
            Err(err) => Err(err),
        }
    }

    fn input(&self, action: &Action, at: Option<(i32, i32)>) -> Result<()> {
        input::send(action, at, None)
    }

    fn click_node(&self, node: &Node, action: &Action) -> Result<()> {
        let (x, y) = center(node)?;
        input::check()?;
        input::in_front(node, x, y)?;
        input::send(action, Some((x, y)), None)
    }

    fn screenshot(&self, shot: &Shot) -> Result<Image> {
        self.screenshot_at(shot).map(|(image, _)| image)
    }

    /// The picture and where its top-left pixel is on the screen: the window
    /// the capture was taken of (plus the element's place in it), so marks
    /// are placed by that window and not by a second look at the tree, which
    /// finds another window once a pop-up of the application is open
    /// (batch 27: the AutoFill menu under a password field).
    fn screenshot_at(&self, shot: &Shot) -> Result<(Image, Option<(i32, i32)>)> {
        match shot {
            Shot::Screen => Ok((capture::capture_screen()?, None)),
            Shot::App(name) => {
                let window = app_window(name)?;
                let image = capture::capture_window(window.id)?;
                Ok((image, Some((window.rect.x, window.rect.y))))
            }
            Shot::Element(handle) => {
                let (window, crop) = self.element_window(handle)?;
                let image = capture::capture_window(window.id)?.crop(crop)?;
                Ok((
                    image,
                    Some((window.rect.x + crop.x, window.rect.y + crop.y)),
                ))
            }
        }
    }

    /// Batch 27: ScreenCaptureKit's `SCStream` pushes the screen or the
    /// window as it changes, but only when asked for (`GUIRO_FRAMES=stream`):
    /// it has not run on a Mac with a GPU, and a Mac without Metal aborted
    /// its window server on the one stream tried, so by default the recording polls
    /// `screenshot` (4.7 fps of 10 on the test VM, `streams` below). A
    /// missing Screen Recording permission is an error either way.
    fn frames(&self, shot: &Shot, fps: u32) -> Result<Option<Box<dyn FrameSource + '_>>> {
        if std::env::var("GUIRO_FRAMES").as_deref() != Ok("stream") {
            return Ok(None);
        }
        let target = match shot {
            Shot::Screen => stream::Target::Screen,
            Shot::App(name) => stream::Target::Window {
                id: app_window(name)?.id,
                crop: None,
            },
            Shot::Element(handle) => {
                let (window, crop) = self.element_window(handle)?;
                stream::Target::Window {
                    id: window.id,
                    crop: Some(crop),
                }
            }
        };
        match stream::open(target, fps) {
            Ok(stream) => Ok(Some(Box::new(stream))),
            Err(err) if err.code == ErrorCode::PermissionDenied => Err(err),
            Err(_) => Ok(None),
        }
    }

    fn subscribe(&self, kinds: &[EventKind]) -> Result<()> {
        let mut events = self
            .events
            .lock()
            .map_err(|_| Error::internal("the event source is poisoned"))?;
        events.get_or_insert_with(Events::start).add(kinds)
    }

    fn next_event(&self, timeout: Duration) -> Result<Option<Event>> {
        let deadline = Instant::now() + timeout;
        let events = self
            .events
            .lock()
            .map_err(|_| Error::internal("the event source is poisoned"))?;
        let Some(events) = events.as_ref() else {
            std::thread::sleep(timeout);
            return Ok(None);
        };
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let raw = match events.recv_timeout(left) {
                Ok(raw) => raw,
                Err(RecvTimeoutError::Timeout) => return Ok(None),
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(Error::internal("the AX event thread is gone"));
                }
            };
            // The element may be gone by now (a closed menu): skip it.
            let (handle, node) = match self.entry(raw.ax, raw.pid) {
                Ok(pair) => pair,
                Err(err) if err.code == ErrorCode::Stale || err.code == ErrorCode::Internal => {
                    continue;
                }
                Err(err) => return Err(err),
            };
            if raw.kind == EventKind::Focus {
                let mut last = self
                    .last_focus
                    .lock()
                    .map_err(|_| Error::internal("the focus memory is poisoned"))?;
                if last.as_ref() == Some(&handle) {
                    continue;
                }
                *last = Some(handle.clone());
            }
            return Ok(Some(Event {
                kind: raw.kind,
                detail: raw.detail,
                handle,
                node,
            }));
        }
    }

    fn pointer(&self) -> Result<(i32, i32)> {
        ax::pointer()
    }

    fn doctor(&self) -> Vec<Check> {
        crate::doctor::checks(None)
    }
}
