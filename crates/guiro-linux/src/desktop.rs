//! OS input and pixels, which need no accessibility bus (batch 06): the
//! `via: input` rung of the action ladder and `screenshot`.
//!
//! Input backend by session type (task 1, 4): X11 → XTest; Wayland → the
//! RemoteDesktop portal. A Wayland desktop without that portal (WSLg/Weston)
//! falls back to XTest through XWayland, which reaches X11 clients wherever
//! the compositor does not route XTest into the portal itself (GNOME does,
//! batch 00; WSLg does not, batch 06).

use std::time::Duration;

use guiro_core::{
    Action, ActionKind, Bounds, Check, CheckStatus, Chord, Error, ErrorCode, Event, EventKind,
    Frame, FrameSource, Handle, Image, MouseButton, Node, Provider, Result, Shot, Ticker, marks,
};

use crate::bus::Session;
use crate::capture::{self, X11Capture};
use crate::pipewire::Live;
use crate::portal::{self, Portal, Stream};
use crate::xtest::XTest;

pub(crate) enum Input {
    X(Box<XTest>),
    Portal(Box<Portal>),
}

impl Input {
    /// Opens the backend of this session. On Wayland this may show the
    /// portal's consent dialog (once; the token answers afterwards).
    pub(crate) fn open() -> Result<Self> {
        match Session::detect() {
            Session::X11 => XTest::connect().map(|x11| Self::X(Box::new(x11))),
            Session::Wayland | Session::Unknown => match Portal::open() {
                Ok(portal) => Ok(Self::Portal(Box::new(portal))),
                Err(err) if err.code == ErrorCode::Unsupported => XTest::connect()
                    .map(|x11| Self::X(Box::new(x11)))
                    .map_err(|_| err),
                Err(err) => Err(err),
            },
        }
    }

    pub(crate) fn click(&self, x: i32, y: i32, button: MouseButton, count: u32) -> Result<()> {
        match self {
            Self::X(x11) => x11.click(x, y, button, count),
            Self::Portal(portal) => portal.click(x, y, button, count),
        }
    }

    pub(crate) fn chord(&self, chord: &Chord) -> Result<()> {
        match self {
            Self::X(x11) => x11.chord(chord),
            Self::Portal(portal) => portal.chord(chord),
        }
    }

    /// Activates the window under `x,y` before keys are sent to it (X11;
    /// the portal sends to whatever the compositor focused).
    pub(crate) fn activate_at(&self, x: i32, y: i32) {
        if let Self::X(x11) = self {
            x11.activate_at(x, y);
        }
    }

    pub(crate) fn type_text(&self, text: &str) -> Result<()> {
        match self {
            Self::X(x11) => x11.type_text(text),
            Self::Portal(portal) => {
                crate::xtest::check_layout(text)?;
                portal.type_text(text)
            }
        }
    }
}

/// What `--dry-run` names as the input path, without opening it (opening
/// the portal could show a dialog).
pub(crate) fn backend_name() -> &'static str {
    match Session::detect() {
        Session::X11 => "XTest",
        Session::Wayland | Session::Unknown => {
            "the RemoteDesktop portal (XTest through XWayland where there is none)"
        }
    }
}

/// `click --at`, `type`, `key` without an element (§4, §8 `input`).
pub(crate) fn input(action: &Action, at: Option<(i32, i32)>) -> Result<()> {
    input_into(action, at, None)
}

/// [`input`]; keys go to the window under `window_at` first, when given
/// (`type --into`, `key` on an element).
pub(crate) fn input_into(
    action: &Action,
    at: Option<(i32, i32)>,
    window_at: Option<(i32, i32)>,
) -> Result<()> {
    action.validate()?;
    // Parse before anything opens: a typo must not raise a portal dialog.
    let chord = match action.kind {
        ActionKind::Key => Some(Chord::parse(action.chord.as_deref().unwrap_or_default())?),
        ActionKind::Click if at.is_none() => {
            return Err(Error::usage("`click` needs a position or an element"));
        }
        ActionKind::Click | ActionKind::Type => None,
        other => {
            return Err(Error::usage(format!(
                "`{other}` is a semantic action, not OS input"
            )));
        }
    };
    let backend = Input::open()?;
    if let Some((x, y)) = window_at {
        backend.activate_at(x, y);
    }
    match (action.kind, at, chord) {
        (ActionKind::Click, Some((x, y)), _) => backend.click(x, y, action.button, action.count),
        (ActionKind::Key, _, Some(chord)) => backend.chord(&chord),
        _ => backend.type_text(action.text.as_deref().unwrap_or_default()),
    }
}

/// The centre of an element on the screen, where a click lands.
pub(crate) fn center(node: &Node) -> Result<(i32, i32)> {
    let bounds = node.bounds.filter(|b| b.w > 0 && b.h > 0).ok_or_else(|| {
        Error::unsupported(format!(
            "{} has no screen coordinates, so it cannot be clicked",
            guiro_core::label(node.role, node.name.as_deref())
        ))
        .with_fix(
            "a native Wayland window is never told where it is (§1): use the semantic \
             actions (`guiro do invoke`, `do set_value`), or run the application under \
             XWayland (GDK_BACKEND=x11, QT_QPA_PLATFORM=xcb)",
        )
    })?;
    Ok((bounds.x + bounds.w / 2, bounds.y + bounds.h / 2))
}

/// Before input lands on `node` at `x,y`: its window in front of whatever
/// covers that point (`x11::raise_at`), else an error — the input would go to
/// the window above and still look done.
pub(crate) fn in_front(node: &Node, x: i32, y: i32) -> Result<()> {
    let Some(pid) = node.pid else {
        return Ok(());
    };
    if crate::x11::raise_at(pid, x, y, Session::detect() == Session::X11) == Some(false) {
        return Err(Error::unsupported(format!(
            "{} is not in front at {x},{y}: another window covers it, and input there \
             would go to that window",
            guiro_core::label(node.role, node.name.as_deref())
        ))
        .with_fix(
            "close or move what covers it (answer a dialog of the application first), then \
             run again; a semantic action (`guiro do invoke`, `do set_value`) needs no free \
             point",
        ));
    }
    Ok(())
}

/// `Provider::click_node`: a click on an element the Qt probe found.
pub(crate) fn click_node(node: &Node, action: &Action) -> Result<()> {
    let (x, y) = center(node)?;
    in_front(node, x, y)?;
    input(action, Some((x, y)))
}

/// `screenshot` for the processes `pids` (an application) or one element of
/// them (`rect` in screen coordinates, else `window_rect` in its window),
/// with the screen position of the picture's top-left pixel (batch 22).
pub(crate) fn shoot_pids(
    pids: &[u32],
    rect: Option<Bounds>,
    window_rect: Option<Bounds>,
    what: &str,
) -> Result<(Image, Option<(i32, i32)>)> {
    let x11 = X11Capture::connect()?;
    let windows = x11.windows();
    let window = match rect {
        Some(rect) => capture::window_with(&windows, pids, rect),
        None => capture::main_window(&windows, pids),
    };
    let Some(window) = window else {
        return Err(
            Error::unsupported(format!("{what} has no X11 window to capture")).with_fix(
                "windows of native Wayland clients have no position to cut out of the screen: \
             run the application under XWayland (GDK_BACKEND=x11, QT_QPA_PLATFORM=xcb), or \
             capture everything with `guiro screenshot --screen`",
            ),
        );
    };
    let image = x11.window(window.id)?;
    match (rect, window_rect) {
        (Some(rect), _) => Ok((
            image.crop(Bounds {
                x: rect.x - window.rect.x,
                y: rect.y - window.rect.y,
                ..rect
            })?,
            Some((rect.x.max(window.rect.x), rect.y.max(window.rect.y))),
        )),
        // Window coordinates count from the content, inside the shadow a
        // client-side decorated window (GTK) draws around it.
        (None, Some(inner)) => {
            let [left, _, top, _] = x11.frame_extents(window.id);
            let x = (inner.x + left).max(0);
            let y = (inner.y + top).max(0);
            Ok((
                image.crop(Bounds {
                    x: inner.x + left,
                    y: inner.y + top,
                    ..inner
                })?,
                Some((window.rect.x + x, window.rect.y + y)),
            ))
        }
        (None, None) => Ok((image, Some((window.rect.x, window.rect.y)))),
    }
}

/// `screenshot --app NAME` for a name that only X11 knows (a window without
/// an accessibility tree, like kesl-gui: batch 00).
pub(crate) fn x11_pids_named(name: &str) -> Vec<u32> {
    X11Capture::connect()
        .map(|x11| capture::pids_named(&x11.windows(), name))
        .unwrap_or_default()
}

/// `screenshot --screen`: the root window on X11, the portal's monitor on
/// Wayland, with the screen position of its top-left pixel.
pub(crate) fn shoot_screen() -> Result<(Image, Option<(i32, i32)>)> {
    match Session::detect() {
        Session::X11 => Ok((X11Capture::connect()?.screen()?, Some((0, 0)))),
        Session::Wayland | Session::Unknown => {
            let (monitor, image) = Portal::open()?.frame()?;
            Ok((image, Some((monitor.x, monitor.y))))
        }
    }
}

/// `Provider::frames`: only the Wayland screen has a stream of its own
/// (batch 25). Each `screenshot --screen` there is a portal session, so a
/// recording that polled it would open ten a second; it keeps one session
/// and one PipeWire stream instead. Windows and X11 screens are polled
/// (measured: 10 fps kept, `act` 15 ms slower).
pub(crate) fn frames(shot: &Shot, fps: u32) -> Result<Option<Box<dyn FrameSource>>> {
    if !matches!(shot, Shot::Screen) || Session::detect() == Session::X11 {
        return Ok(None);
    }
    let portal = Portal::open()?;
    let (monitor, live) = portal.live()?;
    Ok(Some(Box::new(ScreenStream {
        live,
        _portal: portal,
        monitor,
        ticker: Ticker::new(fps),
    })))
}

struct ScreenStream {
    // Declared first: the stream ends before the session it belongs to.
    live: Live,
    _portal: Portal,
    monitor: Stream,
    ticker: Ticker,
}

impl FrameSource for ScreenStream {
    fn next_frame(&mut self) -> Result<Frame> {
        self.ticker.wait();
        let image = self.live.frame(Duration::from_secs(5))?;
        Ok(Frame {
            image: portal::logical(self.monitor, image)?,
            // Nothing newer came: this is what the screen shows now.
            t: marks::now_ms(),
            origin: Some((self.monitor.x, self.monitor.y)),
        })
    }
}

/// The provider `guiro` runs with when the accessibility bus cannot be
/// reached: input and capture still work (kesl-gui has no tree at all), and
/// every question about the tree answers with the reason the bus is missing.
pub struct Desktop {
    why: Error,
}

impl Desktop {
    #[must_use]
    pub fn new(why: Error) -> Self {
        Self { why }
    }

    fn no_tree<T>(&self) -> Result<T> {
        Err(self.why.clone())
    }
}

impl Provider for Desktop {
    fn apps(&self) -> Result<Vec<(Handle, Node)>> {
        self.no_tree()
    }
    fn children(&self, _of: &Handle) -> Result<Vec<(Handle, Node)>> {
        self.no_tree()
    }
    fn node(&self, _handle: &Handle) -> Result<Node> {
        self.no_tree()
    }
    fn at_point(&self, _x: i32, _y: i32) -> Result<Option<(Handle, Node)>> {
        self.no_tree()
    }
    fn focused(&self) -> Result<Option<(Handle, Node)>> {
        self.no_tree()
    }
    fn parent(&self, _handle: &Handle) -> Result<Option<Handle>> {
        self.no_tree()
    }
    fn perform(&self, _handle: &Handle, _action: &Action) -> Result<guiro_core::ActionOutcome> {
        self.no_tree()
    }
    fn subscribe(&self, _kinds: &[EventKind]) -> Result<()> {
        self.no_tree()
    }
    fn next_event(&self, _timeout: Duration) -> Result<Option<Event>> {
        self.no_tree()
    }
    fn pointer(&self) -> Result<(i32, i32)> {
        crate::x11::pointer().ok_or_else(|| self.why.clone())
    }
    fn doctor(&self) -> Vec<Check> {
        crate::doctor::checks(None)
    }
    fn input(&self, action: &Action, at: Option<(i32, i32)>) -> Result<()> {
        input(action, at)
    }
    fn click_node(&self, node: &Node, action: &Action) -> Result<()> {
        click_node(node, action)
    }
    fn screenshot(&self, shot: &Shot) -> Result<Image> {
        self.screenshot_at(shot).map(|(image, _)| image)
    }
    fn frames(&self, shot: &Shot, fps: u32) -> Result<Option<Box<dyn FrameSource + '_>>> {
        Ok(frames(shot, fps)?.map(|source| source as Box<dyn FrameSource + '_>))
    }
    fn screenshot_at(&self, shot: &Shot) -> Result<(Image, Option<(i32, i32)>)> {
        match shot {
            Shot::Screen => shoot_screen(),
            Shot::App(name) => {
                let pids = x11_pids_named(name);
                if pids.is_empty() {
                    return Err(Error::not_found(format!("no window of an application named {name:?}"))
                        .with_fix(format!("the accessibility bus is not reachable ({}), so only X11 window classes, titles and process names are searched", self.why.message)));
                }
                shoot_pids(&pids, None, None, name)
            }
            Shot::Element(_) => self.no_tree(),
        }
    }
}

fn check(name: &str, status: CheckStatus, detail: String, fix: Option<&str>) -> Check {
    Check {
        name: name.to_owned(),
        status,
        detail: Some(detail),
        fix: fix.map(str::to_owned),
    }
}

/// `doctor` (task 6): the input path, whether consent is remembered, and
/// what can capture pixels. Nothing here opens a portal session, so no
/// dialog appears.
pub(crate) fn checks() -> Vec<Check> {
    let mut out = Vec::new();
    let xtest = XTest::connect();
    match Session::detect() {
        Session::X11 => out.push(match &xtest {
            Ok(_) => check(
                "input",
                CheckStatus::Ok,
                "XTest on the X server".to_owned(),
                None,
            ),
            Err(err) => check(
                "input",
                CheckStatus::Missing,
                err.message.clone(),
                err.fix.as_deref(),
            ),
        }),
        Session::Wayland | Session::Unknown => {
            out.push(match crate::portal::probe() {
                Ok(version) if version >= 2 => check(
                    "input",
                    CheckStatus::Ok,
                    format!(
                        "RemoteDesktop portal, version {version} (it remembers consent with \
                         a restore token)"
                    ),
                    None,
                ),
                Ok(version) => check(
                    "input",
                    CheckStatus::Warning,
                    format!(
                        "RemoteDesktop portal, version {version}: it cannot remember consent, \
                         the dialog appears on every run"
                    ),
                    Some("xdg-desktop-portal 1.17 or newer remembers the answer"),
                ),
                Err(err) if xtest.is_ok() => check(
                    "input",
                    CheckStatus::Warning,
                    format!(
                        "no RemoteDesktop portal ({}); XTest through XWayland reaches X11 \
                         clients only, and only where the compositor lets it through",
                        err.message
                    ),
                    err.fix.as_deref(),
                ),
                Err(err) => check(
                    "input",
                    CheckStatus::Missing,
                    err.message.clone(),
                    err.fix.as_deref(),
                ),
            });
            let path = crate::portal::token_path()
                .map_or_else(|| "(no HOME)".to_owned(), |p| p.display().to_string());
            let own = crate::portal::token_path()
                .and_then(|p| std::fs::read_to_string(p).ok())
                .is_some_and(|text| !text.trim().is_empty());
            out.push(if own {
                // Whether the portal still accepts it is only known when a
                // session starts, and starting one could show the dialog.
                check(
                    "portal_token",
                    CheckStatus::Ok,
                    format!(
                        "saved in {path}; the portal asks again only if it no longer \
                         accepts the token"
                    ),
                    None,
                )
            } else if crate::portal::read_token().is_some() {
                let shared = crate::portal::shared_token_path()
                    .map_or_else(String::new, |p| p.display().to_string());
                check(
                    "portal_token",
                    CheckStatus::Warning,
                    format!(
                        "none for this desktop in {path}, only the shared {shared} of guiro \
                         0.2.2 and older: if another desktop wrote it, the first input or \
                         capture asks in a dialog"
                    ),
                    None,
                )
            } else {
                check(
                    "portal_token",
                    CheckStatus::Warning,
                    format!("none yet in {path}: the first input or capture asks in a dialog"),
                    None,
                )
            });
        }
    }
    out.push(match X11Capture::connect() {
        Ok(_) => check(
            "capture_x11",
            CheckStatus::Ok,
            "GetImage of X11 and XWayland windows".to_owned(),
            None,
        ),
        Err(err) => check(
            "capture_x11",
            CheckStatus::Warning,
            err.message,
            err.fix.as_deref(),
        ),
    });
    if Session::detect() != Session::X11 {
        out.push(
            match (crate::pipewire::available(), portal::screencast_probe()) {
                (Ok(()), Ok(())) => check(
                    "capture_screen",
                    CheckStatus::Ok,
                    "the ScreenCast portal shares monitors and libpipewire loads: `screenshot \
                 --screen` and `record --screen` work (consent: see portal_token)"
                        .to_owned(),
                    None,
                ),
                (Err(message), _) => check(
                    "capture_screen",
                    CheckStatus::Warning,
                    message,
                    Some("install libpipewire-0.3-0 for `screenshot --screen` on Wayland"),
                ),
                (Ok(()), Err(err)) => check(
                    "capture_screen",
                    CheckStatus::Warning,
                    err.message,
                    err.fix.as_deref(),
                ),
            },
        );
    }
    out
}
