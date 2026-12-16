//! The `a11y` provider on Windows: UI Automation behind the synchronous
//! `Provider` seam (§8).

use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use guiro_core::{
    Action, ActionKind, ActionOutcome, Bounds, Check, Chord, Error, ErrorCode, Event, EventKind,
    FrameSource, Handle, Image, Node, Provider, Result, Shot, State, Via, label,
};
use windows::Win32::Foundation::POINT;

use crate::com::{ComThread, com_error};
use crate::events::Raw;
use crate::uia::{Elem, Uia};
use crate::{act, capture, input, process, stream};

/// Applications are processes with top-level windows (`app:<pid>`); their
/// children are those windows, and below them every element is addressed by
/// its UIA RuntimeId (`uia:<ids>`).
pub struct UiaProvider {
    com: ComThread<Uia>,
    events: Mutex<Receiver<Raw>>,
    /// The element `watch --focus` last reported: one move, one line (§5).
    last_focus: Mutex<Option<Handle>>,
}

impl UiaProvider {
    /// Starts the COM thread with a `CUIAutomation8` client. `raw_view` walks
    /// the RawView (`tree --all`), otherwise the ControlView.
    ///
    /// # Errors
    /// `internal` when COM or UI Automation cannot be started.
    pub fn connect(raw_view: bool) -> Result<Self> {
        process::declare_dpi_awareness();
        let (tx, rx) = mpsc::channel();
        let com = ComThread::start(
            "guiro-uia",
            move || Uia::new(raw_view, tx),
            |uia: &Uia| {
                // SAFETY: on the COM thread, outside every handler.
                let _ = unsafe { uia.automation.RemoveAllEventHandlers() };
            },
        )?;
        Ok(Self {
            com,
            events: Mutex::new(rx),
            last_focus: Mutex::new(None),
        })
    }

    #[must_use]
    pub fn doctor_checks(&self) -> Vec<Check> {
        crate::doctor::checks(None)
    }

    /// pid of `of` when it is an application handle (`app:<pid>`).
    fn app_pid(of: &Handle) -> Option<u32> {
        of.key().strip_prefix("app:")?.parse().ok()
    }

    fn elem(handle: &Handle) -> Result<Elem> {
        handle
            .data::<Elem>()
            .cloned()
            .ok_or_else(|| Error::stale(format!("{handle:?} is not a UIA element")))
    }

    /// The `HWND` of the first window of the application named `name` (or
    /// with that pid): what `screenshot --app` captures.
    fn window_of(&self, name: &str) -> Result<u64> {
        let wanted = name.to_lowercase();
        let pids: Vec<u32> = self
            .apps()?
            .into_iter()
            .filter(|(_, app)| {
                app.name
                    .as_deref()
                    .is_some_and(|have| have.to_lowercase() == wanted)
                    || app.pid.is_some_and(|pid| pid.to_string() == wanted)
            })
            .filter_map(|(_, app)| app.pid)
            .collect();
        capture::top_windows()
            .iter()
            .find(|window| pids.contains(&window.pid) || window.app.to_lowercase() == wanted)
            .map(|window| window.id)
            .ok_or_else(|| {
                Error::not_found(format!("no application or window named {name:?}")).with_fix(
                    "`guiro apps` lists the applications; a minimised window shows nothing \
                     to capture",
                )
            })
    }

    /// The window an element is in, and the element's place in that
    /// window's picture.
    fn element_in_window(&self, handle: &Handle) -> Result<(u64, Bounds)> {
        let node = self.node(handle)?;
        let what = label(node.role, node.name.as_deref());
        let bounds = node
            .bounds
            .ok_or_else(|| Error::unsupported(format!("{what} has no place on the screen")))?;
        let elem = Self::elem(handle)?;
        let hwnd = self.com.run(move |uia| {
            Ok(uia
                .root_window(elem.element.get())?
                .map(|hwnd| hwnd.0 as u64))
        })?;
        let Some(id) = hwnd else {
            return Err(Error::unsupported(format!(
                "{what} is not inside a window that could be captured"
            )));
        };
        let frame = capture::frame(windows::Win32::Foundation::HWND(id as *mut _))
            .ok_or_else(|| Error::stale(format!("the window of {what} is gone")))?;
        Ok((
            id,
            Bounds {
                x: bounds.x - frame.x,
                y: bounds.y - frame.y,
                ..bounds
            },
        ))
    }
}

fn app_handle(pid: u32) -> Handle {
    Handle::opaque(format!("app:{pid}"))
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

/// How long an action's effect may take to show in the tree: UIA reports a
/// state the application updates on its own message loop.
const SETTLE: Duration = Duration::from_millis(1500);

impl UiaProvider {
    /// Re-reads the element until the action's effect shows (or [`SETTLE`]
    /// passes, then the effect that did not happen is the error).
    fn settle(&self, handle: &Handle, action: &Action, before: &Node) -> Result<Node> {
        let deadline = Instant::now() + SETTLE;
        loop {
            let after = match self.node(handle) {
                Ok(after) => after,
                // A menu item that closed its menu, a button that closed its
                // dialog: the action was done, there is nothing to read back.
                Err(err) if err.code == ErrorCode::Stale => return Ok(before.clone()),
                Err(err) => return Err(err),
            };
            match act::unmet(action, before, &after) {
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
            self.focus_for_input(handle, &node)?;
            input::send(action, None, None)?;
        }
        self.outcome(handle, action.kind, Via::Input, &node)
    }

    /// The keyboard goes where the focus is: `SetFocus` first (UIA brings
    /// the window forward with it); an element that refuses it gets a click
    /// at its centre.
    fn focus_for_input(&self, handle: &Handle, node: &Node) -> Result<()> {
        if node.has_state(State::Focused) {
            if let Ok((x, y)) = center(node) {
                input::activate_at(x, y);
            }
            return Ok(());
        }
        let focus = Action::new(ActionKind::Focus);
        if node.actions.contains(&ActionKind::Focus)
            && let Ok(outcome) = self.perform(handle, &focus)
            && outcome.target.has_state(State::Focused)
        {
            return Ok(());
        }
        self.click_node(node, &Action::new(ActionKind::Click))
    }

    /// Input in place of a missing semantic action (§4 `via: input`).
    fn fallback(&self, handle: &Handle, action: &Action) -> Result<ActionOutcome> {
        let node = self.node(handle)?;
        if !node.is_enabled() {
            return Err(Error::disabled(&node, &action.kind.to_string()));
        }
        self.click_node(&node, &Action::new(ActionKind::Click))?;
        if action.kind == ActionKind::SetValue {
            // A password field does not show what it holds: nothing to compare,
            // and an error would repeat the password.
            let secret = node.has_state(State::Protected);
            let value = action.value.as_deref().unwrap_or_default();
            input::press(&Chord::parse("ctrl+a")?)?;
            input::type_text(value)?;
            // The application applies the keys on its own message loop.
            let deadline = Instant::now() + SETTLE;
            loop {
                let after = self.node(handle)?;
                if secret || act::same_value(after.value.as_deref().unwrap_or_default(), value) {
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
            // The click closed what it was on (a menu item, a dialog button):
            // that is its effect, and the element as it was is all there is.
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

impl Provider for UiaProvider {
    fn apps(&self) -> Result<Vec<(Handle, Node)>> {
        self.com.run(|uia| {
            Ok(uia
                .apps()?
                .into_iter()
                .map(|(pid, node)| (app_handle(pid), node))
                .collect())
        })
    }

    fn children(&self, of: &Handle) -> Result<Vec<(Handle, Node)>> {
        if of == &Handle::ROOT {
            return self.apps();
        }
        if let Some(pid) = Self::app_pid(of) {
            return self.com.run(move |uia| {
                uia.check_readable(pid)?;
                let mut out = Vec::new();
                for window in uia.top_level()? {
                    if window.app_pid != pid {
                        continue;
                    }
                    match uia.entry(window.element) {
                        Ok(pair) => out.push(pair),
                        Err(err) if err.code == ErrorCode::Stale => {}
                        Err(err) => return Err(err),
                    }
                }
                Ok(out)
            });
        }
        let elem = Self::elem(of)?;
        self.com.run(move |uia| {
            if let Some(pid) = elem.pid {
                uia.check_readable(pid)?;
            }
            uia.children(elem.element.get())
        })
    }

    fn node(&self, handle: &Handle) -> Result<Node> {
        if let Some(pid) = Self::app_pid(handle) {
            return self.com.run(move |uia| {
                uia.apps()?
                    .into_iter()
                    .find(|(app, _)| *app == pid)
                    .map(|(_, node)| node)
                    .ok_or_else(|| {
                        Error::stale(format!("application {pid} has no windows any more"))
                    })
            });
        }
        let elem = Self::elem(handle)?;
        self.com
            .run(move |uia| uia.refresh(elem.element.get()).map(|(_, node)| node))
    }

    fn at_point(&self, x: i32, y: i32) -> Result<Option<(Handle, Node)>> {
        self.com.run(move |uia| {
            // SAFETY: UIA call on the COM thread.
            let element = unsafe { uia.automation.ElementFromPoint(POINT { x, y }) }
                .map_err(|err| com_error("hit-testing the screen", &err))?;
            uia.refresh(&element).map(Some)
        })
    }

    fn focused(&self) -> Result<Option<(Handle, Node)>> {
        self.com.run(|uia| {
            // SAFETY: UIA call on the COM thread.
            let element = unsafe { uia.automation.GetFocusedElement() }
                .map_err(|err| com_error("reading the focused element", &err))?;
            uia.refresh(&element).map(Some)
        })
    }

    fn parent(&self, handle: &Handle) -> Result<Option<Handle>> {
        if handle == &Handle::ROOT || Self::app_pid(handle).is_some() {
            return Ok(None);
        }
        let elem = Self::elem(handle)?;
        self.com.run(move |uia| {
            let element = &elem.element.get();
            match uia.parent(element)? {
                Some(parent) => {
                    let props = uia.props(&parent)?;
                    Ok(Some(uia.handle(parent, &props)))
                }
                // A top-level window: its parent is its application.
                None => Ok(Some(app_handle(uia.app_of_window(element)?))),
            }
        })
    }

    fn perform(&self, handle: &Handle, action: &Action) -> Result<ActionOutcome> {
        action.validate()?;
        if action.kind.is_input() {
            return self.input_on(handle, action);
        }
        let elem = Self::elem(handle)?;
        let request = action.clone();
        let prepared = self
            .com
            .run(move |uia| act::prepare(uia, elem.element.get(), &request));
        let (before, pending) = match prepared {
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
        match act::execute(pending) {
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
                    "SetFocus (else a click), then {backend}: type {:?}",
                    action.text.as_deref().unwrap_or_default()
                ),
                _ => format!(
                    "SetFocus (else a click), then {backend}: key {}",
                    action.chord.as_deref().unwrap_or_default()
                ),
            });
        }
        let elem = Self::elem(handle)?;
        let request = action.clone();
        let planned = self.com.run(move |uia| {
            act::prepare(uia, elem.element.get(), &request).map(|(_, call)| call.0.describe())
        });
        match planned {
            Err(err) if falls_back(&err, action) => {
                let Some((x, y)) = self.node(handle).ok().and_then(|n| center(&n).ok()) else {
                    return Err(err);
                };
                let then = match action.kind {
                    ActionKind::SetValue => format!(
                        ", ctrl+a, type {:?}",
                        action.value.as_deref().unwrap_or_default()
                    ),
                    _ => String::new(),
                };
                Ok(format!(
                    "no semantic action ({}); fallback {backend}: click at {x},{y}{then}",
                    err.message
                ))
            }
            other => other,
        }
    }

    fn input(&self, action: &Action, at: Option<(i32, i32)>) -> Result<()> {
        input::send(action, at, None)
    }

    fn click_node(&self, node: &Node, action: &Action) -> Result<()> {
        let (x, y) = center(node)?;
        input::in_front(node, x, y)?;
        input::send(action, Some((x, y)), None)
    }

    fn screenshot(&self, shot: &Shot) -> Result<Image> {
        match shot {
            Shot::Screen => capture::capture_screen(),
            Shot::App(name) => capture::capture_window(self.window_of(name)?),
            Shot::Element(handle) => {
                let (id, crop) = self.element_in_window(handle)?;
                capture::capture_window(id)?.crop(crop)
            }
        }
    }

    /// The shot and the screen position of its top-left pixel: the window's
    /// visible frame (plus the element's place in it) or the virtual screen's
    /// corner. Marks (§12) are placed by it, not by the UIA rectangle of the
    /// window, which is not the frame that was printed.
    fn screenshot_at(&self, shot: &Shot) -> Result<(Image, Option<(i32, i32)>)> {
        let origin_of = |id: u64, crop: Option<Bounds>| {
            capture::frame(windows::Win32::Foundation::HWND(id as *mut _)).map(|frame| {
                let (dx, dy) = crop.map_or((0, 0), |crop| (crop.x, crop.y));
                (frame.x + dx, frame.y + dy)
            })
        };
        match shot {
            Shot::Screen => Ok((capture::capture_screen()?, Some(capture::screen_origin()))),
            Shot::App(name) => {
                let id = self.window_of(name)?;
                let origin = origin_of(id, None);
                Ok((capture::capture_window(id)?, origin))
            }
            Shot::Element(handle) => {
                let (id, crop) = self.element_in_window(handle)?;
                let origin = origin_of(id, Some(crop));
                Ok((capture::capture_window(id)?.crop(crop)?, origin))
            }
        }
    }

    /// Batch 26: `Windows.Graphics.Capture` streams the window or the
    /// monitor; where it cannot (old Windows, several monitors, a window it
    /// gives nothing for, `GUIRO_FRAMES=poll`), the recording polls
    /// `screenshot`.
    fn frames(&self, shot: &Shot, fps: u32) -> Result<Option<Box<dyn FrameSource + '_>>> {
        if std::env::var("GUIRO_FRAMES").is_ok_and(|value| value == "poll") {
            return Ok(None);
        }
        let target = match shot {
            Shot::Screen => match stream::single_monitor() {
                Some(target) => target,
                None => return Ok(None),
            },
            Shot::App(name) => stream::Target::Window {
                id: self.window_of(name)?,
                crop: None,
            },
            Shot::Element(handle) => {
                let (id, crop) = self.element_in_window(handle)?;
                stream::Target::Window {
                    id,
                    crop: Some(crop),
                }
            }
        };
        Ok(stream::open(target, fps)
            .ok()
            .map(|stream| Box::new(stream) as Box<dyn FrameSource>))
    }

    fn subscribe(&self, kinds: &[EventKind]) -> Result<()> {
        let kinds = kinds.to_vec();
        self.com.run(move |uia| uia.subscribe(&kinds))
    }

    fn next_event(&self, timeout: Duration) -> Result<Option<Event>> {
        let deadline = Instant::now() + timeout;
        let events = self
            .events
            .lock()
            .map_err(|_| Error::internal("the event queue is poisoned"))?;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let raw = match events.recv_timeout(left) {
                Ok(raw) => raw,
                Err(RecvTimeoutError::Timeout) => return Ok(None),
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(Error::internal("the UIA event source is gone"));
                }
            };
            let element = raw.element.clone();
            // The element may be gone by now (a closed menu): skip it.
            let (handle, node) = match self.com.run(move |uia| uia.refresh(element.get())) {
                Ok(pair) => pair,
                Err(err) if err.code == ErrorCode::Stale => continue,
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
        process::cursor().map_err(|err| com_error("reading the pointer position", &err))
    }

    fn doctor(&self) -> Vec<Check> {
        self.doctor_checks()
    }
}
