//! The `a11y` provider on Windows: UI Automation behind the synchronous
//! `Provider` seam (§8).

use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use hangui_core::{
    Action, ActionOutcome, Check, Error, ErrorCode, Event, EventKind, Handle, Node, Provider,
    Result,
};
use windows::Win32::Foundation::POINT;

use crate::com::{ComThread, com_error};
use crate::events::Raw;
use crate::process;
use crate::uia::{Elem, Uia};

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
            "hangui-uia",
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
}

fn app_handle(pid: u32) -> Handle {
    Handle::opaque(format!("app:{pid}"))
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

    fn perform(&self, _handle: &Handle, action: &Action) -> Result<ActionOutcome> {
        Err(Error::unsupported(format!(
            "`{}` on Windows arrives with batch 12; this build reads the tree only",
            action.kind
        )))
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
