//! The `vision` rung as a [`Provider`] (batch 07 tasks 3-4): applications
//! are the processes that own top-level windows, a window's children are what
//! its pixels show, and actions are OS input at an element's centre
//! (`via: input`).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use guiro_core::{
    Action, ActionKind, ActionOutcome, Bounds, Check, Error, Event, EventKind, Handle, Image, Node,
    Provider, Result, Role, Shot, Source, State, Via, label,
};

use crate::detect::{self, Element, Layout};
use crate::ocr::TextReader;

/// A top-level window the platform can capture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenWindow {
    /// Platform id (an X11 window id).
    pub id: u64,
    pub pid: u32,
    /// The application's name: `WM_CLASS`, else the process name.
    pub app: String,
    pub title: String,
    /// Where the window is on the screen.
    pub rect: Bounds,
}

/// What the platform gives the vision rung: windows, their pixels, input.
pub trait Screen: Send + Sync {
    /// Top-level windows, in the platform's order.
    ///
    /// # Errors
    /// `unsupported` where windows cannot be listed (a native Wayland session
    /// without X11).
    fn windows(&self) -> Result<Vec<ScreenWindow>>;

    /// The pixels of one window.
    ///
    /// # Errors
    /// `stale` when the window is gone, `unsupported` when it shows nothing
    /// (minimised).
    fn capture(&self, window: u64) -> Result<Image>;

    /// The pixels of one window as it draws them, and how many pixels of
    /// [`Screen::capture`] one of them takes: more than 1 for a window that
    /// draws at a lower DPI than its monitor's and is stretched on the
    /// screen. The text is read from these; small print stretched pixel by
    /// pixel reads worse.
    ///
    /// # Errors
    /// As [`Screen::capture`].
    fn capture_drawn(&self, window: u64) -> Result<(Image, f64)> {
        Ok((self.capture(window)?, 1.0))
    }

    /// Before a click on `node` at `at`: its window in front of whatever
    /// covers that point. The picture of a covered window shows the element
    /// all the same, and the click would go to the window above.
    ///
    /// # Errors
    /// `unsupported` when something still covers the point.
    fn in_front(&self, node: &Node, at: (i32, i32)) -> Result<()> {
        let _ = (node, at);
        Ok(())
    }

    /// OS input: a click at `at` (screen coordinates), keys and text into
    /// the window under `focus_at`.
    ///
    /// # Errors
    /// What the input path reports (§6).
    fn input(
        &self,
        action: &Action,
        at: Option<(i32, i32)>,
        focus_at: Option<(i32, i32)>,
    ) -> Result<()>;

    /// The input path, for `--dry-run`.
    fn input_name(&self) -> String {
        "OS input".to_owned()
    }
}

/// A picture read this recently is reused: `find` and the `perform` right
/// after it must not run OCR twice on the same pixels.
const FRESH: Duration = Duration::from_millis(1500);

struct Reading {
    at: Instant,
    window: ScreenWindow,
    layout: Arc<Layout>,
}

pub struct VisionProvider {
    screen: Box<dyn Screen>,
    reader: Box<dyn TextReader>,
    readings: Mutex<HashMap<u64, Reading>>,
}

/// What a key names.
#[derive(Debug, Clone, PartialEq)]
enum Key {
    App(u32),
    Window(u32, u64),
    Element(u32, u64, Role, Bounds),
}

impl Key {
    /// `v<pid>`, `v<pid>/w<id>`, `v<pid>/w<id>/<role>@x,y,w,h` (§8: vision
    /// is a window and a rectangle).
    fn text(&self) -> String {
        match self {
            Key::App(pid) => format!("v{pid}"),
            Key::Window(pid, id) => format!("v{pid}/w{id}"),
            Key::Element(pid, id, role, r) => {
                format!("v{pid}/w{id}/{role}@{},{},{},{}", r.x, r.y, r.w, r.h)
            }
        }
    }

    fn parse(text: &str) -> Option<Key> {
        let mut parts = text.splitn(3, '/');
        let pid = parts.next()?.strip_prefix('v')?.parse().ok()?;
        let Some(window) = parts.next() else {
            return Some(Key::App(pid));
        };
        let id = window.strip_prefix('w')?.parse().ok()?;
        let Some(element) = parts.next() else {
            return Some(Key::Window(pid, id));
        };
        let (role, rect) = element.split_once('@')?;
        let role: Role = role.parse().ok()?;
        let numbers: Vec<i32> = rect.split(',').filter_map(|n| n.parse().ok()).collect();
        let [x, y, w, h] = numbers[..] else {
            return None;
        };
        Some(Key::Element(pid, id, role, Bounds { x, y, w, h }))
    }
}

impl VisionProvider {
    #[must_use]
    pub fn new(screen: Box<dyn Screen>, reader: Box<dyn TextReader>) -> Self {
        Self {
            screen,
            reader,
            readings: Mutex::new(HashMap::new()),
        }
    }

    /// Does the platform show any window to read? (Whether this rung can
    /// stand in for a missing accessibility bus.)
    #[must_use]
    pub fn has_windows(&self) -> bool {
        self.windows().is_ok_and(|windows| !windows.is_empty())
    }

    /// Windows worth a map: GTK gives its 1x1 client-leader window a pid too.
    fn windows(&self) -> Result<Vec<ScreenWindow>> {
        Ok(self
            .screen
            .windows()?
            .into_iter()
            .filter(|window| window.rect.w > 10 && window.rect.h > 10)
            .collect())
    }

    fn window(&self, pid: u32, id: u64) -> Result<ScreenWindow> {
        self.windows()?
            .into_iter()
            .find(|window| window.pid == pid && window.id == id)
            .ok_or_else(|| Error::stale(format!("window {id:#x} of pid {pid} is gone")))
    }

    /// The map of a window: the last one if it is fresh, else a new reading.
    fn read(&self, pid: u32, id: u64) -> Result<(ScreenWindow, Arc<Layout>)> {
        if let Some(reading) = self.lock()?.get(&id)
            && reading.at.elapsed() < FRESH
        {
            return Ok((reading.window.clone(), reading.layout.clone()));
        }
        let window = self.window(pid, id)?;
        let (image, ratio) = self.screen.capture_drawn(id)?;
        let mut lines = self.reader.read(&image)?;
        let (rects, background) = detect::boxes(&image);
        let unread = detect::unread_boxes(&image, &rects, &lines);
        lines.extend(
            self.reader
                .read_regions(&image, &unread)?
                .into_iter()
                .flatten(),
        );
        let mut layout = detect::arrange(&rects, background, &lines);
        if ratio != 1.0 {
            let at = |v: i32| (f64::from(v) * ratio).round() as i32;
            for element in &mut layout.elements {
                let r = element.rect;
                element.rect = Bounds {
                    x: at(r.x),
                    y: at(r.y),
                    w: at(r.x + r.w) - at(r.x),
                    h: at(r.y + r.h) - at(r.y),
                };
            }
        }
        let layout = Arc::new(layout);
        self.lock()?.insert(
            id,
            Reading {
                at: Instant::now(),
                window: window.clone(),
                layout: layout.clone(),
            },
        );
        Ok((window, layout))
    }

    fn forget(&self, id: u64) {
        if let Ok(mut readings) = self.lock() {
            readings.remove(&id);
        }
    }

    fn lock(&self) -> Result<std::sync::MutexGuard<'_, HashMap<u64, Reading>>> {
        self.readings
            .lock()
            .map_err(|_| Error::internal("the vision cache lock is poisoned"))
    }

    fn key(handle: &Handle) -> Result<Key> {
        Key::parse(handle.key())
            .ok_or_else(|| Error::stale(format!("{handle:?} is not a vision element")))
    }

    fn app_node(pid: u32, windows: &[&ScreenWindow]) -> Node {
        let mut node = Node::new(Role::Application, Source::Vision);
        node.name = windows.first().map(|window| window.app.clone());
        node.description = windows
            .iter()
            .map(|window| window.title.clone())
            .find(|title| !title.is_empty());
        node.pid = Some(pid);
        node.confidence = Some(1.0);
        node.child_count = windows.len();
        node
    }

    fn window_node(window: &ScreenWindow, layout: Option<&Layout>) -> Node {
        let mut node = Node::new(Role::Window, Source::Vision);
        node.name = Some(window.title.clone()).filter(|title| !title.is_empty());
        node.app = Some(window.app.clone());
        node.pid = Some(window.pid);
        node.confidence = Some(1.0);
        node.bounds = Some(window.rect);
        node.window_bounds = Some(Bounds {
            x: 0,
            y: 0,
            w: window.rect.w,
            h: window.rect.h,
        });
        node.native_id = Some(format!("{:#x}", window.id));
        match layout {
            Some(layout) => {
                node.states = [State::Enabled, State::Visible, State::Showing].into();
                node.child_count = layout.roots.len();
            }
            // A window with no pixels to read (not shown) is listed with
            // `--all` only.
            None => node.states = [State::Enabled].into(),
        }
        node
    }

    fn element_node(window: &ScreenWindow, layout: &Layout, index: usize) -> Node {
        let element = &layout.elements[index];
        let mut node = Node::new(element.role, Source::Vision);
        node.native_role = Some(element.kind.to_owned());
        node.name = element.name.clone();
        node.value = element.value.clone();
        node.confidence = Some(element.confidence);
        node.app = Some(window.app.clone());
        node.pid = Some(window.pid);
        node.window_bounds = Some(element.rect);
        node.bounds = Some(Bounds {
            x: window.rect.x + element.rect.x,
            y: window.rect.y + element.rect.y,
            ..element.rect
        });
        node.states = [State::Enabled, State::Visible, State::Showing].into();
        node.actions = match element.role {
            Role::Edit => vec![ActionKind::Invoke, ActionKind::SetValue],
            Role::Group => Vec::new(),
            _ => vec![ActionKind::Invoke],
        };
        node.child_count = element.children.len();
        node
    }

    fn element_handle(window: &ScreenWindow, element: &Element) -> Handle {
        Handle::opaque(Key::Element(window.pid, window.id, element.role, element.rect).text())
    }

    /// The element a key names in a fresh enough reading: the same rectangle,
    /// or failing that (the window was read again and moved a pixel) the
    /// element of that role that overlaps it most.
    fn find_element(layout: &Layout, role: Role, rect: Bounds) -> Option<usize> {
        if let Some(exact) = layout
            .elements
            .iter()
            .position(|e| e.role == role && e.rect == rect)
        {
            return Some(exact);
        }
        layout
            .elements
            .iter()
            .enumerate()
            .filter(|(_, e)| e.role == role)
            .map(|(i, e)| (i, detect::iou(e.rect, rect)))
            .filter(|(_, iou)| *iou > 0.5)
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    }

    fn element(&self, handle: &Handle) -> Result<(ScreenWindow, Arc<Layout>, usize)> {
        let Key::Element(pid, id, role, rect) = Self::key(handle)? else {
            return Err(Error::usage(format!("{handle:?} is not an element")));
        };
        let (window, layout) = self.read(pid, id)?;
        let index = Self::find_element(&layout, role, rect).ok_or_else(|| {
            Error::stale(format!(
                "{} at {},{} is no longer in the window's pixels",
                role, rect.x, rect.y
            ))
        })?;
        Ok((window, layout, index))
    }

    /// Where a click on an element lands, on the screen.
    fn center(window: &ScreenWindow, element: &Element) -> (i32, i32) {
        (
            window.rect.x + element.rect.x + element.rect.w / 2,
            window.rect.y + element.rect.y + element.rect.h / 2,
        )
    }
}

impl Provider for VisionProvider {
    fn apps(&self) -> Result<Vec<(Handle, Node)>> {
        let windows = self.windows()?;
        let mut order: Vec<u32> = Vec::new();
        for window in &windows {
            if !order.contains(&window.pid) {
                order.push(window.pid);
            }
        }
        Ok(order
            .into_iter()
            .map(|pid| {
                let own: Vec<&ScreenWindow> = windows.iter().filter(|w| w.pid == pid).collect();
                (
                    Handle::opaque(Key::App(pid).text()),
                    Self::app_node(pid, &own),
                )
            })
            .collect())
    }

    fn children(&self, of: &Handle) -> Result<Vec<(Handle, Node)>> {
        match Self::key(of)? {
            Key::App(pid) => {
                let windows: Vec<ScreenWindow> = self
                    .windows()?
                    .into_iter()
                    .filter(|window| window.pid == pid)
                    .collect();
                let mut out = Vec::new();
                for window in windows {
                    // Reading a window here gives it its `child_count`; one
                    // that cannot be read stays in the list, hidden.
                    let layout = match self.read(pid, window.id) {
                        Ok((_, layout)) => Some(layout),
                        Err(err) if is_about_the_window(&err) => None,
                        Err(err) => return Err(err),
                    };
                    out.push((
                        Handle::opaque(Key::Window(pid, window.id).text()),
                        Self::window_node(&window, layout.as_deref()),
                    ));
                }
                Ok(out)
            }
            Key::Window(pid, id) => {
                let (window, layout) = self.read(pid, id)?;
                Ok(layout
                    .roots
                    .iter()
                    .map(|&i| {
                        (
                            Self::element_handle(&window, &layout.elements[i]),
                            Self::element_node(&window, &layout, i),
                        )
                    })
                    .collect())
            }
            Key::Element(..) => {
                let (window, layout, index) = self.element(of)?;
                Ok(layout.elements[index]
                    .children
                    .iter()
                    .map(|&i| {
                        (
                            Self::element_handle(&window, &layout.elements[i]),
                            Self::element_node(&window, &layout, i),
                        )
                    })
                    .collect())
            }
        }
    }

    fn node(&self, handle: &Handle) -> Result<Node> {
        match Self::key(handle)? {
            Key::App(pid) => {
                let windows = self.windows()?;
                let own: Vec<&ScreenWindow> = windows.iter().filter(|w| w.pid == pid).collect();
                if own.is_empty() {
                    return Err(Error::stale(format!("pid {pid} shows no window any more")));
                }
                Ok(Self::app_node(pid, &own))
            }
            Key::Window(pid, id) => {
                let (window, layout) = self.read(pid, id)?;
                Ok(Self::window_node(&window, Some(&layout)))
            }
            Key::Element(..) => {
                let (window, layout, index) = self.element(handle)?;
                Ok(Self::element_node(&window, &layout, index))
            }
        }
    }

    /// Hit-testing pixels would mean reading every window under the point;
    /// the other sources answer, vision is reached through its tree.
    fn at_point(&self, _x: i32, _y: i32) -> Result<Option<(Handle, Node)>> {
        Ok(None)
    }

    fn focused(&self) -> Result<Option<(Handle, Node)>> {
        Ok(None)
    }

    fn parent(&self, handle: &Handle) -> Result<Option<Handle>> {
        match Self::key(handle)? {
            Key::App(_) => Ok(None),
            Key::Window(pid, _) => Ok(Some(Handle::opaque(Key::App(pid).text()))),
            Key::Element(pid, id, ..) => {
                let (window, layout, index) = self.element(handle)?;
                Ok(Some(match layout.elements[index].parent {
                    Some(parent) => Self::element_handle(&window, &layout.elements[parent]),
                    None => Handle::opaque(Key::Window(pid, id).text()),
                }))
            }
        }
    }

    fn perform(&self, handle: &Handle, action: &Action) -> Result<ActionOutcome> {
        action.validate()?;
        // §4: the element is read again before anything is sent to it.
        let (window, layout, index) = self.element(handle)?;
        let element = &layout.elements[index];
        let target = Self::element_node(&window, &layout, index);
        if action.no_fallback {
            return Err(Error::unsupported(format!(
                "{} comes from pixels: it has no semantic action, only OS input",
                label(element.role, element.name.as_deref())
            ))
            .with_fix("drop --no-fallback: vision elements are clicked (`via: input`)"));
        }
        let at = Self::center(&window, element);
        let click = |kind: ActionKind| -> Result<()> {
            let mut click = Action::new(ActionKind::Click);
            if kind == ActionKind::Click {
                click.button = action.button;
                click.count = action.count;
            }
            // Pixels have no semantic action to offer instead.
            self.screen
                .in_front(&target, at)
                .map_err(|err| err.with_fix("close or move what covers it, then run again"))?;
            self.screen.input(&click, Some(at), None)
        };
        match action.kind {
            ActionKind::Invoke | ActionKind::Click => click(action.kind)?,
            ActionKind::SetValue => {
                click(ActionKind::Invoke)?;
                let mut all = Action::new(ActionKind::Key);
                all.chord = Some("ctrl+a".to_owned());
                self.screen.input(&all, None, Some(at))?;
                let mut text = Action::new(ActionKind::Type);
                text.text = action.value.clone();
                self.screen.input(&text, None, Some(at))?;
            }
            ActionKind::Type => {
                click(ActionKind::Invoke)?;
                self.screen.input(action, None, Some(at))?;
            }
            ActionKind::Key => self.screen.input(action, None, Some(at))?,
            other => {
                return Err(Error::unsupported(format!(
                    "`{other}` needs to know what the element is; pixels only say where it is"
                ))
                .with_fix("vision elements take invoke, set_value, click, type and key"));
            }
        }
        // What the window shows now is a new picture.
        self.forget(window.id);
        Ok(ActionOutcome {
            ok: true,
            action: action.kind,
            via: Via::Input,
            target,
        })
    }

    fn plan(&self, handle: &Handle, action: &Action) -> Result<String> {
        let (window, layout, index) = self.element(handle)?;
        let (x, y) = Self::center(&window, &layout.elements[index]);
        let input = self.screen.input_name();
        Ok(match action.kind {
            ActionKind::SetValue => format!(
                "click {x},{y} (the centre), ctrl+a, type {:?} through {input}",
                action.value.as_deref().unwrap_or_default()
            ),
            ActionKind::Type | ActionKind::Key => {
                format!(
                    "click {x},{y} (the centre), then `{}` through {input}",
                    action.kind
                )
            }
            _ => format!("click {x},{y} (the centre) through {input}"),
        })
    }

    fn subscribe(&self, _kinds: &[EventKind]) -> Result<()> {
        Err(Error::unsupported("pixels send no events"))
    }

    fn next_event(&self, _timeout: Duration) -> Result<Option<Event>> {
        Err(Error::unsupported("pixels send no events"))
    }

    fn pointer(&self) -> Result<(i32, i32)> {
        Err(Error::unsupported(
            "the vision rung does not track the pointer",
        ))
    }

    fn doctor(&self) -> Vec<Check> {
        Vec::new()
    }

    /// An element is cut out of a fresh picture of its window; applications
    /// and the screen are the platform's.
    fn screenshot(&self, shot: &Shot) -> Result<Image> {
        let Shot::Element(handle) = shot else {
            return Err(Error::unsupported(
                "the vision rung captures its own elements only",
            ));
        };
        match Self::key(handle)? {
            Key::App(pid) => {
                let window = self
                    .windows()?
                    .into_iter()
                    .filter(|window| window.pid == pid)
                    .max_by_key(|window| i64::from(window.rect.w) * i64::from(window.rect.h))
                    .ok_or_else(|| Error::stale(format!("pid {pid} shows no window any more")))?;
                self.screen.capture(window.id)
            }
            Key::Window(_, id) => self.screen.capture(id),
            Key::Element(_, id, _, rect) => self.screen.capture(id)?.crop(rect),
        }
    }
}

/// Errors that say «this window has no pixels now», not «vision is broken».
fn is_about_the_window(err: &Error) -> bool {
    matches!(
        err.code,
        guiro_core::ErrorCode::Stale | guiro_core::ErrorCode::Unsupported
    ) && !err.message.contains("OCR")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detect::TextLine;
    use crate::detect::tests::{b, dialog};
    use guiro_core::{Selector, find_one, read_tree, selector_for, tree_text};

    /// One window of pid 7 at 100,50 showing the test dialog.
    struct FakeScreen {
        sent: Arc<Mutex<Vec<String>>>,
        covered: bool,
    }

    impl Screen for FakeScreen {
        fn windows(&self) -> Result<Vec<ScreenWindow>> {
            Ok(vec![
                ScreenWindow {
                    id: 0x40,
                    pid: 7,
                    app: "dialog-app".to_owned(),
                    title: "A dialog".to_owned(),
                    rect: b(100, 50, 400, 300),
                },
                // The GTK client leader: skipped.
                ScreenWindow {
                    id: 0x41,
                    pid: 7,
                    app: "dialog-app".to_owned(),
                    title: String::new(),
                    rect: b(0, 0, 1, 1),
                },
            ])
        }

        fn capture(&self, window: u64) -> Result<Image> {
            assert_eq!(window, 0x40);
            Ok(dialog().0)
        }

        fn in_front(&self, _node: &Node, _at: (i32, i32)) -> Result<()> {
            if self.covered {
                return Err(Error::unsupported("another window covers it"));
            }
            Ok(())
        }

        fn input(
            &self,
            action: &Action,
            at: Option<(i32, i32)>,
            focus_at: Option<(i32, i32)>,
        ) -> Result<()> {
            let what = match action.kind {
                ActionKind::Click => format!("click {:?}", at.unwrap()),
                ActionKind::Key => format!("key {} {:?}", action.chord.clone().unwrap(), focus_at),
                ActionKind::Type => format!("type {}", action.text.clone().unwrap()),
                other => other.to_string(),
            };
            self.sent.lock().unwrap().push(what);
            Ok(())
        }
    }

    /// The text lines of the test dialog, as if OCR had read them.
    struct FakeReader;

    impl TextReader for FakeReader {
        fn read(&self, _image: &Image) -> Result<Vec<TextLine>> {
            Ok(dialog().1)
        }
    }

    fn provider() -> (VisionProvider, Arc<Mutex<Vec<String>>>) {
        provider_on(false)
    }

    fn provider_on(covered: bool) -> (VisionProvider, Arc<Mutex<Vec<String>>>) {
        let sent = Arc::new(Mutex::new(Vec::new()));
        let provider = VisionProvider::new(
            Box::new(FakeScreen {
                sent: sent.clone(),
                covered,
            }),
            Box::new(FakeReader),
        );
        (provider, sent)
    }

    #[test]
    fn the_tree_of_a_window_comes_from_its_pixels() {
        let (provider, _) = provider();
        let apps = provider.apps().unwrap();
        assert_eq!(apps.len(), 1);
        let (handle, app) = &apps[0];
        assert_eq!(app.name.as_deref(), Some("dialog-app"));
        assert_eq!(app.source, Source::Vision);
        let tree = read_tree(&provider, handle, app.clone(), &Default::default()).unwrap();
        let text = tree_text(&tree);
        assert!(text.contains("window \"A dialog\""), "{text}");
        assert!(text.contains("button \"OK\" (invoke)"), "{text}");
        assert!(text.contains("edit (invoke,set_value)"), "{text}");
        assert!(text.contains("text \"Second line\""), "{text}");
    }

    #[test]
    fn nothing_is_clicked_under_another_window() {
        let (provider, sent) = provider_on(true);
        let selector =
            Selector::parse(r#"application[name="dialog-app"] >> button[name="OK"]"#).unwrap();
        let ok = find_one(&provider, &selector).unwrap();
        for kind in [ActionKind::Click, ActionKind::Invoke] {
            let err = provider
                .perform(&ok.handle, &Action::new(kind))
                .unwrap_err();
            assert_eq!(err.code, guiro_core::ErrorCode::Unsupported);
        }
        assert!(sent.lock().unwrap().is_empty());
    }

    #[test]
    fn invoke_clicks_the_centre_on_the_screen() {
        let (provider, sent) = provider();
        let ok = find_one(
            &provider,
            &Selector::parse(r#"application[name="dialog-app"] >> button[name="OK"]"#).unwrap(),
        )
        .unwrap();
        // Window at 100,50; the button 21,21 78x28: centre 100+60, 50+35.
        assert_eq!(ok.node.bounds, Some(b(121, 71, 78, 28)));
        assert_eq!(ok.node.window_bounds, Some(b(21, 21, 78, 28)));
        let outcome = provider
            .perform(&ok.handle, &Action::new(ActionKind::Invoke))
            .unwrap();
        assert_eq!(outcome.via, Via::Input);
        assert_eq!(*sent.lock().unwrap(), ["click (160, 85)"]);
        assert!(
            provider
                .plan(&ok.handle, &Action::new(ActionKind::Invoke))
                .unwrap()
                .starts_with("click 160,85")
        );
        // The element is found again in a new reading.
        assert_eq!(
            provider.node(&ok.handle).unwrap().name.as_deref(),
            Some("OK")
        );
    }

    #[test]
    fn set_value_clicks_selects_all_and_types() {
        let (provider, sent) = provider();
        let edit = find_one(
            &provider,
            &Selector::parse(r#"application[pid="7"] >> edit"#).unwrap(),
        )
        .unwrap();
        let mut action = Action::new(ActionKind::SetValue);
        action.value = Some("42".to_owned());
        provider.perform(&edit.handle, &action).unwrap();
        assert_eq!(
            *sent.lock().unwrap(),
            ["click (220, 134)", "key ctrl+a Some((220, 134))", "type 42"]
        );
        let mut strict = Action::new(ActionKind::Invoke);
        strict.no_fallback = true;
        let err = provider.perform(&edit.handle, &strict).unwrap_err();
        assert_eq!(err.code, guiro_core::ErrorCode::Unsupported);
        let err = provider
            .perform(&edit.handle, &Action::new(ActionKind::Toggle))
            .unwrap_err();
        assert_eq!(err.code, guiro_core::ErrorCode::Unsupported);
    }

    #[test]
    fn selectors_and_parents_work_on_vision_keys() {
        let (provider, _) = provider();
        let line = find_one(
            &provider,
            &Selector::parse(r#"application[name="dialog-app"] >> text[name="Second line"]"#)
                .unwrap(),
        )
        .unwrap();
        let path = line.path_string();
        assert!(path.contains("group > text \"Second line\""), "{path}");
        let selector = selector_for(&provider, &line.handle, &line.node).unwrap();
        assert_eq!(
            selector,
            r#"application[name="dialog-app"] >> text[name="Second line"]"#
        );
        let image = provider.screenshot(&Shot::Element(line.handle)).unwrap();
        assert_eq!((image.width, image.height), (120, 14));
    }

    #[test]
    fn keys_round_trip() {
        for key in [
            Key::App(7),
            Key::Window(7, 0x40),
            Key::Element(7, 0x40, Role::Button, b(1, 2, 3, 4)),
        ] {
            assert_eq!(Key::parse(&key.text()), Some(key));
        }
        assert_eq!(Key::parse("f9/0/3"), None);
    }
}
