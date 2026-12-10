//! `watch` on macOS: one `AXObserver` per application on a thread of its own
//! that runs a CFRunLoop (AX delivers notifications only through a run loop).
//!
//! The thread re-reads the running applications once a second, so an
//! application started after `subscribe` is observed too. It ends when the
//! provider (the command sender) is dropped.

use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::time::{Duration, Instant};

use hangui_core::{Error, EventKind, Result};
use objc2_application_services::{AXError, AXObserver, AXUIElement};
use objc2_core_foundation::{CFRetained, CFRunLoop, CFString, kCFRunLoopDefaultMode};

use crate::apps;
use crate::ax::{self, Ax};

/// One notification, before the provider reads the element.
pub(crate) struct Raw {
    pub kind: EventKind,
    pub detail: Option<String>,
    pub ax: Ax,
    pub pid: u32,
}

pub(crate) struct Events {
    commands: Sender<Vec<EventKind>>,
    raw: Receiver<Raw>,
}

impl Events {
    pub(crate) fn start() -> Self {
        let (commands, command_rx) = mpsc::channel();
        let (raw_tx, raw) = mpsc::channel();
        // A thread that cannot start drops `raw_tx`: `recv_timeout` then
        // reports the source as gone.
        let _ = std::thread::Builder::new()
            .name("hangui-ax-events".to_owned())
            .spawn(move || run(&command_rx, raw_tx));
        Self { commands, raw }
    }

    pub(crate) fn add(&self, kinds: &[EventKind]) -> Result<()> {
        self.commands
            .send(kinds.to_vec())
            .map_err(|_| Error::internal("the AX event thread is gone"))
    }

    pub(crate) fn recv_timeout(
        &self,
        timeout: Duration,
    ) -> std::result::Result<Raw, RecvTimeoutError> {
        self.raw.recv_timeout(timeout)
    }
}

/// Notifications per event kind (`AXNotificationConstants.h`), registered on
/// the application element: it reports them for all its descendants.
fn notifications(kind: EventKind) -> &'static [&'static str] {
    match kind {
        EventKind::Focus => &["AXFocusedUIElementChanged", "AXApplicationActivated"],
        EventKind::Name => &["AXTitleChanged"],
        EventKind::State => &[
            "AXValueChanged",
            "AXSelectedChildrenChanged",
            "AXRowExpanded",
            "AXRowCollapsed",
            "AXWindowMiniaturized",
            "AXWindowDeminiaturized",
        ],
        EventKind::Children => &["AXCreated", "AXUIElementDestroyed", "AXRowCountChanged"],
    }
}

fn kind_of(notification: &str) -> Option<EventKind> {
    [
        EventKind::Focus,
        EventKind::Name,
        EventKind::State,
        EventKind::Children,
    ]
    .into_iter()
    .find(|kind| notifications(*kind).contains(&notification))
}

/// What the callback needs; lives as long as the thread.
struct Context {
    raw: Sender<Raw>,
}

struct Observed {
    observer: CFRetained<AXObserver>,
}

unsafe extern "C-unwind" fn callback(
    _observer: NonNull<AXObserver>,
    element: NonNull<AXUIElement>,
    notification: NonNull<CFString>,
    refcon: *mut c_void,
) {
    // SAFETY: `refcon` is the `Context` `run` keeps alive while observers
    // exist; `element` and `notification` are valid for the call.
    let (context, element, notification) = unsafe {
        (
            &*refcon.cast::<Context>(),
            Ax(CFRetained::retain(element)),
            notification.as_ref().to_string(),
        )
    };
    let Some(kind) = kind_of(&notification) else {
        return;
    };
    // An activated application reports itself: focus is its focused element.
    let element = if notification == "AXApplicationActivated" {
        match ax::element(&element, "AXFocusedUIElement") {
            Ok(Some(focused)) => focused,
            _ => return,
        }
    } else {
        element
    };
    let Ok(pid) = ax::pid(&element) else {
        return;
    };
    let _ = context.raw.send(Raw {
        kind,
        detail: Some(notification),
        ax: element,
        pid,
    });
}

fn observe(pid: u32, kinds: &[EventKind], context: *mut Context) -> Option<Observed> {
    let mut out: *mut AXObserver = std::ptr::null_mut();
    #[allow(clippy::cast_possible_wrap)]
    // SAFETY: `callback` matches `AXObserverCallback`; `out` is a valid
    // out-pointer that receives a +1 reference.
    let err =
        unsafe { AXObserver::create(pid as libc::pid_t, Some(callback), NonNull::from(&mut out)) };
    if err != AXError::Success {
        return None;
    }
    // SAFETY: a +1 reference from a Create function.
    let observer = unsafe { CFRetained::from_raw(NonNull::new(out)?) };
    let app = ax::application(pid);
    for kind in kinds {
        for name in notifications(*kind) {
            let name = CFString::from_str(name);
            // SAFETY: valid observer and element; `context` outlives the
            // observer (see `run`).
            let _ = unsafe { observer.add_notification(&app.0, &name, context.cast()) };
        }
    }
    // SAFETY: the source of a valid observer.
    let source = unsafe { observer.run_loop_source() };
    if let Some(run_loop) = CFRunLoop::current() {
        // SAFETY: reading an immutable CF constant.
        run_loop.add_source(Some(&source), unsafe { kCFRunLoopDefaultMode });
    }
    Some(Observed { observer })
}

fn forget(observed: &Observed) {
    // SAFETY: the source of a valid observer; reading a CF constant.
    let source = unsafe { observed.observer.run_loop_source() };
    if let Some(run_loop) = CFRunLoop::current() {
        run_loop.remove_source(Some(&source), unsafe { kCFRunLoopDefaultMode });
    }
}

fn run(commands: &Receiver<Vec<EventKind>>, raw: Sender<Raw>) {
    let context = Box::into_raw(Box::new(Context { raw }));
    let mut kinds: Vec<EventKind> = Vec::new();
    let mut observed: HashMap<u32, Observed> = HashMap::new();
    let mut rescan = Instant::now();
    'outer: loop {
        loop {
            match commands.try_recv() {
                Ok(more) => {
                    let before = kinds.len();
                    for kind in more {
                        if !kinds.contains(&kind) {
                            kinds.push(kind);
                        }
                    }
                    if kinds.len() != before {
                        // Registered anew with every kind at the next scan.
                        observed.values().for_each(forget);
                        observed.clear();
                        rescan = Instant::now();
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => break 'outer,
            }
        }
        if Instant::now() >= rescan {
            let running: Vec<u32> = apps::running().iter().map(|app| app.pid).collect();
            observed.retain(|pid, entry| {
                let keep = running.contains(pid);
                if !keep {
                    forget(entry);
                }
                keep
            });
            for pid in running {
                if !observed.contains_key(&pid)
                    && let Some(entry) = observe(pid, &kinds, context)
                {
                    observed.insert(pid, entry);
                }
            }
            rescan = Instant::now() + Duration::from_secs(1);
        }
        // SAFETY: reading an immutable CF constant.
        let _ = CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, 0.2, false);
    }
    observed.values().for_each(forget);
    drop(observed);
    // SAFETY: no observer refers to the context any more.
    drop(unsafe { Box::from_raw(context) });
}
