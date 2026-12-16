//! The `a11y` provider: AT-SPI behind the synchronous `Provider` seam (D6).

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use atspi::proxy::accessible::ObjectRefExt;
use atspi::{AtspiError, CoordType, ObjectRefOwned};
use guiro_core::{
    Action, ActionKind, ActionOutcome, Check, Chord, Error, ErrorCode, Event, EventKind,
    FrameSource, Handle, Image, MouseButton, Node, Provider, Result, Role, Shot, State, Via, label,
};
use tokio::task::JoinSet;

use crate::act;
use crate::bus::{Bus, zbus_error};
use crate::desktop::{self, Input};
use crate::node::{self, AppInfo, Obj};
use crate::pages::Above;

type Read = (usize, Result<(Handle, Node)>);

/// AT-SPI provider: applications are the children of the registry root, and
/// every element is addressed by bus name + object path (§8).
pub struct AtSpiProvider {
    bus: Arc<Bus>,
    /// The element `watch --focus` last reported: a toolkit that announces one
    /// move twice must not print two lines (§5).
    last_focus: Mutex<Option<Handle>>,
}

impl AtSpiProvider {
    /// # Errors
    /// `permission_denied` when the session bus or the accessibility bus is
    /// not reachable (§6, with a `fix`).
    pub fn connect() -> Result<Self> {
        Ok(Self {
            bus: Bus::connect()?,
            last_focus: Mutex::new(None),
        })
    }

    /// Shares an already open bus with `doctor`, which reports on the same
    /// connection it checked.
    pub(crate) fn from_bus(bus: Arc<Bus>) -> Self {
        Self {
            bus,
            last_focus: Mutex::new(None),
        }
    }

    #[must_use]
    pub fn doctor_checks(&self) -> Vec<Check> {
        crate::doctor::checks(None)
    }

    /// Reads a batch of elements concurrently, in the order they were given;
    /// which failures drop an element and which fail the batch — [`in_order`].
    async fn read_all(
        bus: Arc<Bus>,
        objects: Vec<(ObjectRefOwned, Option<Arc<AppInfo>>)>,
        above: Option<Above>,
    ) -> Result<Vec<(Handle, Node)>> {
        let mut set: JoinSet<Read> = JoinSet::new();
        for (index, (object, app)) in objects.into_iter().enumerate() {
            let bus = bus.clone();
            set.spawn(async move {
                let Some(obj) = Obj::new(object, app).map(|obj| obj.with_above(above)) else {
                    return (index, Err(Error::stale("null object reference")));
                };
                let handle = obj.handle();
                let read = node::read(bus.connection().connection(), &obj, bus.session());
                let result = match tokio::time::timeout(ELEMENT_READ, read).await {
                    Ok(result) => result.map(|node| (handle, node)),
                    // An element that does not answer is left out like one
                    // that vanished, instead of hanging the whole walk.
                    Err(_) => Err(Error::stale(format!(
                        "the element did not answer in {} s",
                        ELEMENT_READ.as_secs()
                    ))),
                };
                (index, result)
            });
        }
        collect(set).await
    }
}

/// Waits for every read of a batch. A task that panicked is an error, not a
/// missing element.
/// The longest one element may take to be read, all its properties
/// together; see `node::OPTIONAL_CALL` for why there is a limit at all.
const ELEMENT_READ: Duration = Duration::from_secs(5);

async fn collect(mut set: JoinSet<Read>) -> Result<Vec<(Handle, Node)>> {
    let mut reads = Vec::with_capacity(set.len());
    while let Some(joined) = set.join_next().await {
        reads.push(joined.map_err(|err| Error::internal(format!("reading an element: {err}")))?);
    }
    in_order(reads)
}

/// Puts the reads back in the order the elements were given in.
///
/// An element that is gone (`stale`: the application closed or the element
/// was destroyed mid-walk) or that does not speak the accessibility interface
/// (`unsupported`) is left out: one dead node must not lose the whole tree
/// (batch 02 task 6). Any other failure goes to the caller — a list with a
/// hole in it would shift every `:nth` after the hole without a word.
fn in_order(reads: Vec<Read>) -> Result<Vec<(Handle, Node)>> {
    let mut slots: Vec<Option<(Handle, Node)>> = vec![None; reads.len()];
    for (index, result) in reads {
        match result {
            Ok(pair) => slots[index] = Some(pair),
            Err(err) if matches!(err.code, ErrorCode::Stale | ErrorCode::Unsupported) => {}
            Err(err) => return Err(err),
        }
    }
    Ok(slots.into_iter().flatten().collect())
}

impl Provider for AtSpiProvider {
    fn apps(&self) -> Result<Vec<(Handle, Node)>> {
        let bus = self.bus.clone();
        self.bus.block_on(async move {
            let root = bus
                .connection()
                .root_accessible_on_registry()
                .await
                .map_err(|err| zbus_error("the accessibility registry", into_zbus(err)))?;
            let applications = root
                .get_children()
                .await
                .map_err(|err| zbus_error("the list of applications", err))?;

            let mut set: JoinSet<Read> = JoinSet::new();
            for (index, object) in applications.into_iter().enumerate() {
                let bus = bus.clone();
                set.spawn(async move {
                    let Some(obj) = Obj::new(object, None) else {
                        return (index, Err(Error::stale("null object reference")));
                    };
                    (index, node::read_app(&bus, obj).await)
                });
            }
            collect(set).await
        })
    }

    fn children(&self, of: &Handle) -> Result<Vec<(Handle, Node)>> {
        if of == &Handle::ROOT {
            return self.apps();
        }
        let parent = node::obj_of(of)?;
        let bus = self.bus.clone();
        self.bus.block_on(async move {
            let (children, app, above) = {
                let accessible = parent
                    .object
                    .as_accessible_proxy(bus.connection().connection())
                    .await
                    .map_err(|err| zbus_error("the element", into_zbus(err)))?;
                let children = match accessible.get_children().await {
                    Ok(children) => children,
                    // One child with a well-known bus name makes the typed
                    // reply fail as a whole: read it raw instead.
                    Err(first) => node::children_raw(bus.connection().connection(), &parent.object)
                        .await
                        .map_err(|_| zbus_error("the children of the element", first))?,
                };
                // Descendants inherit `app`/`pid`; a handle that arrived
                // without one (hit-test, focus) asks the element instead.
                let app = match &parent.app {
                    Some(app) => Some(app.clone()),
                    None => Some(Arc::new(
                        node::app_info(&bus, &accessible, &parent.object).await,
                    )),
                };
                // GTK4 counts the offset of a stack page's widget twice: the
                // children learn from their parent where they are not.
                let above = node::below(
                    bus.connection().connection(),
                    &Obj {
                        app: app.clone(),
                        ..parent.clone()
                    },
                )
                .await;
                (children, app, above)
            };
            Self::read_all(
                bus,
                children
                    .into_iter()
                    .map(|child| (child, app.clone()))
                    .collect(),
                above,
            )
            .await
        })
    }

    fn node(&self, handle: &Handle) -> Result<Node> {
        let obj = node::obj_of(handle)?;
        let bus = self.bus.clone();
        self.bus.block_on(async move {
            node::read(bus.connection().connection(), &obj, bus.session()).await
        })
    }

    fn at_point(&self, x: i32, y: i32) -> Result<Option<(Handle, Node)>> {
        // §1: a window that has no screen coordinates cannot contain a
        // screen point, so on Wayland nothing is found — say so instead.
        let mut found_window = false;
        let mut under = Vec::new();
        for (app, app_node) in self.apps()? {
            for (window, node) in self.children(&app)? {
                if !contains(&node, x, y) {
                    found_window |= node.bounds.is_some();
                    continue;
                }
                under.push((app_node.pid, (window, node)));
            }
        }
        // Several windows contain the point: the highest one on screen is
        // the one the person sees. Without the stacking order, the first.
        let heights = if under.len() > 1 {
            crate::x11::stacking_at(x, y)
        } else {
            None
        };
        if let Some((window, node)) = topmost(under, heights.as_ref()) {
            return self.descend(node::obj_of(&window)?, node, x, y).map(Some);
        }
        if !found_window {
            return Err(Error::unsupported(
                "no application reports screen coordinates, so nothing can be found by position",
            )
            .with_fix(
                "use `guiro inspect --focused` or `guiro watch --focus`; `--at X,Y` works \
                 for X11 clients (on X11, or through XWayland on a Wayland session)",
            ));
        }
        Ok(None)
    }

    fn focused(&self) -> Result<Option<(Handle, Node)>> {
        // The application of the active X11 window first: that is where the
        // focus is, and a search over the whole desktop is slow.
        let mut apps = self.apps()?;
        if let Some(pid) = crate::x11::active_window_pid() {
            apps.sort_by_key(|(_, node)| u8::from(node.pid != Some(pid)));
        }
        if let Some(found) = apps.iter().find(|(_, node)| node.has_state(State::Focused)) {
            return Ok(Some(found.clone()));
        }
        // One application at a time, the active one first: a breadth-first
        // walk over all of them at once found the Cinnamon stage, a `window`
        // that always says `focused`, before the focused check box eight
        // levels down in the active window (Debian 13 stand). A focused
        // window is only the answer when no application has anything better.
        let mut fallback = None;
        let mut seen = 0;
        for (app, _) in apps {
            let mut queue: VecDeque<Handle> = VecDeque::from([app]);
            'app: while let Some(handle) = queue.pop_front() {
                if seen > FOCUS_SEARCH_LIMIT {
                    return Ok(fallback);
                }
                for (child, node) in self.children(&handle)? {
                    seen += 1;
                    if node.has_state(State::Focused) {
                        if !is_window(node.role) {
                            return Ok(Some((child, node)));
                        }
                        fallback.get_or_insert((child, node));
                        break 'app;
                    }
                    queue.push_back(child);
                }
            }
        }
        Ok(fallback)
    }

    /// The parent of an element. An application's parent is the desktop,
    /// which is not part of any tree: `None` (§8).
    fn parent(&self, handle: &Handle) -> Result<Option<Handle>> {
        let obj = node::obj_of(handle)?;
        // An application's own object has the same path as the registry's
        // desktop (on its own bus name), so the parent's path cannot tell
        // them apart: a window's parent at `…/root` is its application.
        if obj.object.path_as_str() == node::DESKTOP_ROOT {
            return Ok(None);
        }
        let bus = self.bus.clone();
        self.bus.block_on(async move {
            let conn = bus.connection().connection();
            let accessible = obj
                .object
                .as_accessible_proxy(conn)
                .await
                .map_err(|err| zbus_error("the element", into_zbus(err)))?;
            let parent = accessible
                .parent()
                .await
                .map_err(|err| zbus_error("the parent of the element", err))?;
            if parent.is_null() {
                return Ok(None);
            }
            let app = match &obj.app {
                Some(app) => Some(app.clone()),
                None => Some(Arc::new(
                    node::app_info(&bus, &accessible, &obj.object).await,
                )),
            };
            let Some(parent) = Obj::new(parent, app) else {
                return Ok(None);
            };
            Ok(Some(parent.handle()))
        })
    }

    /// §4 ladder: semantic first; `invoke` and `set_value` of an element
    /// that has no such action fall back to input at its centre (`via:
    /// input`) unless `no_fallback`. `click`/`type`/`key` are input.
    fn perform(&self, handle: &Handle, action: &Action) -> Result<ActionOutcome> {
        action.validate()?;
        if action.kind.is_input() {
            return self.input_on(handle, action);
        }
        let obj = node::obj_of(handle)?;
        let bus = self.bus.clone();
        let semantic = self
            .bus
            .block_on(async move { act::perform(&bus, &obj, action).await });
        match semantic {
            Err(err) if falls_back(&err, action) => match self.fallback(handle, action) {
                Ok(outcome) => Ok(outcome),
                // No coordinates either: the semantic reason is the one to tell.
                Err(fallback) if fallback.code == ErrorCode::Unsupported => Err(err),
                Err(fallback) => Err(fallback),
            },
            other => other,
        }
    }

    fn plan(&self, handle: &Handle, action: &Action) -> Result<String> {
        action.validate()?;
        let backend = desktop::backend_name();
        if action.kind.is_input() {
            let node = self.node(handle)?;
            return Ok(match action.kind {
                ActionKind::Click => {
                    let (x, y) = desktop::center(&node)?;
                    format!("{backend}: click at {x},{y}")
                }
                ActionKind::Type => format!(
                    "Component.GrabFocus (else a click), then {backend}: type {:?}",
                    action.text.as_deref().unwrap_or_default()
                ),
                _ => format!(
                    "Component.GrabFocus (else a click), then {backend}: key {}",
                    action.chord.as_deref().unwrap_or_default()
                ),
            });
        }
        let obj = node::obj_of(handle)?;
        let bus = self.bus.clone();
        let semantic = self
            .bus
            .block_on(async move { act::plan(&bus, &obj, action).await });
        match semantic {
            Err(err) if falls_back(&err, action) => {
                let Some((x, y)) = self
                    .node(handle)
                    .ok()
                    .and_then(|n| desktop::center(&n).ok())
                else {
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

    fn subscribe(&self, kinds: &[EventKind]) -> Result<()> {
        let bus = self.bus.clone();
        self.bus
            .block_on(async move { bus.events.start(bus.connection(), kinds).await })
    }

    fn next_event(&self, timeout: Duration) -> Result<Option<Event>> {
        // One line per change (§5 `watch`): toolkits report a focus move as
        // several signals — the new element gaining focus, the old one losing
        // it, and sometimes both twice — so the noise is dropped here.
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(None);
            }
            let Some(event) = self.one_event(left)? else {
                return Ok(None);
            };
            if event.kind != EventKind::Focus {
                return Ok(Some(event));
            }
            if !event.node.has_state(State::Focused) {
                continue; // the element that lost the focus
            }
            let mut last = self
                .last_focus
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if last.as_ref() == Some(&event.handle) {
                continue; // the same element, reported twice
            }
            *last = Some(event.handle.clone());
            return Ok(Some(event));
        }
    }

    fn pointer(&self) -> Result<(i32, i32)> {
        crate::x11::pointer().ok_or_else(|| {
            Error::unsupported("this session does not report where the pointer is").with_fix(
                "on Wayland the compositor keeps the position to itself: use \
                 `guiro inspect --focused` or `guiro watch --focus`",
            )
        })
    }

    fn doctor(&self) -> Vec<Check> {
        self.doctor_checks()
    }

    fn input(&self, action: &Action, at: Option<(i32, i32)>) -> Result<()> {
        desktop::input(action, at)
    }

    fn click_node(&self, node: &Node, action: &Action) -> Result<()> {
        desktop::click_node(node, action)
    }

    fn screenshot(&self, shot: &Shot) -> Result<Image> {
        self.screenshot_at(shot).map(|(image, _)| image)
    }

    fn frames(&self, shot: &Shot, fps: u32) -> Result<Option<Box<dyn FrameSource + '_>>> {
        Ok(desktop::frames(shot, fps)?.map(|source| source as Box<dyn FrameSource + '_>))
    }

    fn screenshot_at(&self, shot: &Shot) -> Result<(Image, Option<(i32, i32)>)> {
        match shot {
            Shot::Screen => desktop::shoot_screen(),
            Shot::App(name) => {
                let mut pids: Vec<u32> = self
                    .apps()?
                    .into_iter()
                    .filter(|(_, app)| {
                        app.name
                            .as_deref()
                            .is_some_and(|have| have.eq_ignore_ascii_case(name))
                    })
                    .filter_map(|(_, app)| app.pid)
                    .collect();
                pids.extend(desktop::x11_pids_named(name));
                pids.sort_unstable();
                pids.dedup();
                if pids.is_empty() {
                    return Err(Error::not_found(format!(
                        "no application or window named {name:?}"
                    ))
                    .with_fix(
                        "`guiro apps` lists accessible applications; X11 windows are matched \
                         by class, title and process name",
                    ));
                }
                desktop::shoot_pids(&pids, None, None, name)
            }
            Shot::Element(handle) => {
                let node = self.node(handle)?;
                let what = label(node.role, node.name.as_deref());
                let pid = node.pid.ok_or_else(|| {
                    Error::unsupported(format!("{what} reports no process to find its window by"))
                })?;
                desktop::shoot_pids(&[pid], node.bounds, node.window_bounds, &what)
            }
        }
    }
}

/// §4: only `invoke` and `set_value` have an input path, only when the
/// element offered no semantic one, and never under `--no-fallback`.
fn falls_back(err: &Error, action: &Action) -> bool {
    err.code == ErrorCode::Unsupported
        && !action.no_fallback
        && matches!(action.kind, ActionKind::Invoke | ActionKind::SetValue)
}

/// How many elements a focus search walks before giving up: the whole desktop
/// can be tens of thousands of nodes, and `focused` must still answer.
const FOCUS_SEARCH_LIMIT: usize = 20_000;

/// A top-level window: Cinnamon's stage reports one as `focused` all the
/// time, so it says little about where the keyboard focus is.
fn is_window(role: guiro_core::Role) -> bool {
    matches!(role, guiro_core::Role::Window | guiro_core::Role::Dialog)
}

/// Of the windows under a point, the one whose process has the highest X11
/// window there (`heights`, from `x11::stacking_at`); on a tie, or for a
/// process with no X11 window at the point, the earlier one. Plasma's desktop
/// is a full-screen window of plasmashell on the accessibility bus, so the
/// first window in bus order was the desktop, not the window above it
/// (Plasma 6.3 X11, `guiro tui` cursor mode).
fn topmost<T>(
    under: Vec<(Option<u32>, T)>,
    heights: Option<&std::collections::HashMap<u32, usize>>,
) -> Option<T> {
    let height = |pid: Option<u32>| {
        heights
            .zip(pid)
            .and_then(|(heights, pid)| heights.get(&pid))
            .map_or(-1, |height| i64::try_from(*height).unwrap_or(i64::MAX))
    };
    let mut best: Option<(i64, T)> = None;
    for (pid, item) in under {
        let candidate = height(pid);
        if best.as_ref().is_none_or(|(top, _)| candidate > *top) {
            best = Some((candidate, item));
        }
    }
    best.map(|(_, item)| item)
}

fn contains(node: &Node, x: i32, y: i32) -> bool {
    node.bounds.is_some_and(|bounds| {
        x >= bounds.x && y >= bounds.y && x < bounds.x + bounds.w && y < bounds.y + bounds.h
    })
}

/// How many levels above a see-through pane [`behind`] looks for the elements
/// it covers. Electron 45 keeps the page one level up; the rest is slack for
/// a window frame with more layers.
const BEHIND_LEVELS: usize = 3;

/// A pane that says nothing and holds nothing: Chromium lays one over the
/// whole page and answers a hit-test with it, the last view that covers the
/// point, so the descent ends there (Electron 45, Greet button, 2026-12-14).
fn is_see_through(node: &Node) -> bool {
    node.role == Role::Pane
        && node.name.is_none()
        && node.description.is_none()
        && node.value.is_none()
        && node.child_count == 0
}

/// Chromium takes the text of a button and the like out of the tree, yet its
/// hit-test still names it (a `static` "Greet" under the `button`, which says
/// it has no children): an element the tree does not hold cannot be addressed
/// (`selector_for` fails on it), so the descent stops at the leaf.
fn is_leaf_of_the_tree(app: Option<&AppInfo>, node: &Node) -> bool {
    app.is_some_and(|app| app.chromium) && node.child_count == 0
}

/// An element and its reading.
type Found = (Handle, Node);

/// The tree around a hit-test answer, as three questions.
struct Layers<'a> {
    parent: &'a dyn Fn(&Handle) -> Result<Option<Handle>>,
    children: &'a dyn Fn(&Handle) -> Result<Vec<Found>>,
    /// Where the hit-test chain from this element ends.
    down: &'a dyn Fn(&Handle, Node) -> Result<Found>,
}

/// What lies under a see-through pane: the siblings that cover the point,
/// the last (topmost) first, then those of the levels above, each followed
/// down by the hit-test. The first answer that is not see-through itself
/// wins; `None` when there is none.
fn behind(layers: &Layers, over: &Handle, x: i32, y: i32) -> Result<Option<(Handle, Node)>> {
    let mut over = over.clone();
    for _ in 0..BEHIND_LEVELS {
        let Some(above) = (layers.parent)(&over)? else {
            break;
        };
        for (sibling, node) in (layers.children)(&above)?.into_iter().rev() {
            if sibling == over || !contains(&node, x, y) {
                continue;
            }
            let (end, end_node) = (layers.down)(&sibling, node)?;
            if !is_see_through(&end_node) {
                return Ok(Some((end, end_node)));
            }
        }
        over = above;
    }
    Ok(None)
}

/// How many levels above a hit-test answer [`leaf_above`] looks for the leaf
/// that holds it.
const PRUNED_LEVELS: usize = 4;

/// Chromium answers a hit-test, by turns, with a button and with the text
/// inside it, which its tree leaves out (the button has no children): the
/// topmost leaf above the answer, if there is one, is the element. A page's
/// document and the windows above it are not part of the search.
fn leaf_above(parent: &dyn Fn(&Handle) -> Result<Option<Found>>, found: Found) -> Found {
    let mut answer = found.clone();
    let mut at = found.0;
    for _ in 0..PRUNED_LEVELS {
        let Ok(Some((handle, node))) = parent(&at) else {
            break;
        };
        if matches!(
            node.role,
            Role::Document | Role::Window | Role::Dialog | Role::Application
        ) {
            break;
        }
        at = handle.clone();
        if node.child_count == 0 {
            answer = (handle, node);
        }
    }
    answer
}

impl AtSpiProvider {
    /// Waits for one event and reads the node it points at, so the caller sees
    /// the state *after* the change (§8).
    fn one_event(&self, timeout: Duration) -> Result<Option<Event>> {
        let bus = self.bus.clone();
        self.bus.block_on(async move {
            let Some(raw) = bus.events.next(timeout).await else {
                return Ok(None);
            };
            let Some(obj) = Obj::new(raw.object, None) else {
                return Ok(None);
            };
            let conn = bus.connection().connection();
            let app = {
                let accessible = obj
                    .object
                    .as_accessible_proxy(conn)
                    .await
                    .map_err(|err| zbus_error("the element", into_zbus(err)))?;
                Arc::new(node::app_info(&bus, &accessible, &obj.object).await)
            };
            let obj = Obj {
                object: obj.object,
                app: Some(app),
                above: None,
            };
            let handle = obj.handle();
            match node::read(conn, &obj, bus.session()).await {
                // The element is already gone: nothing to report, keep watching.
                Err(err) if err.code == guiro_core::ErrorCode::Stale => Ok(None),
                Err(err) => Err(err),
                Ok(node) => Ok(Some(Event {
                    kind: raw.kind,
                    detail: raw.detail,
                    handle,
                    node,
                })),
            }
        })
    }

    /// `Component.GetAccessibleAtPoint` from a window downwards, until the
    /// toolkit stops naming a deeper element (batch 03 task 2). Chromium may
    /// end it on a pane it has laid over the page: then what lies under that
    /// pane is the answer ([`behind`]).
    fn descend(&self, obj: Obj, node: Node, x: i32, y: i32) -> Result<(Handle, Node)> {
        let (end, end_node) = self.walk_down(obj, node, x, y);
        if !end.app.as_ref().is_some_and(|app| app.chromium) {
            return Ok((end.handle(), end_node));
        }
        let mut found = (end.handle(), end_node);
        if is_see_through(&found.1) {
            let layers = Layers {
                parent: &|handle| self.parent(handle),
                children: &|handle| self.children(handle),
                down: &|handle, node| {
                    let (end, node) = self.walk_down(node::obj_of(handle)?, node, x, y);
                    Ok((end.handle(), node))
                },
            };
            // A page that cannot be read leaves the pane as the answer.
            if let Ok(Some(under)) = behind(&layers, &found.0, x, y) {
                found = under;
            }
        }
        Ok(leaf_above(
            &|handle| match self.parent(handle)? {
                Some(parent) => Ok(Some((parent.clone(), self.node(&parent)?))),
                None => Ok(None),
            },
            found,
        ))
    }

    /// The hit-test chain: where it ends, the element and its reading.
    fn walk_down(&self, obj: Obj, node: Node, x: i32, y: i32) -> (Obj, Node) {
        let mut current = obj;
        let mut current_node = node;
        // The application answers each step: it could go round in a circle.
        for _ in 0..guiro_core::MAX_DEPTH {
            if is_leaf_of_the_tree(current.app.as_deref(), &current_node) {
                break;
            }
            let bus = self.bus.clone();
            let target = current.clone();
            // A point is asked in the page's units at every level: Chromium
            // takes X11 pixels even from its own views, whose extents it
            // answers in the application's units (GNOME 48, 200 %: a point
            // in the window's logical units found nothing, in pixels a pane).
            // For any other toolkit they are the application's own.
            let units = current
                .app
                .as_ref()
                .map_or(crate::scale::Units::SAME, |app| app.page_units);
            let child = self.bus.block_on(async move {
                let conn = bus.connection().connection();
                let component = node::component(conn, &target).await?;
                component
                    .get_accessible_at_point(units.app(x), units.app(y), CoordType::Screen)
                    .await
                    .map_err(|err| zbus_error("the element at the point", err))
            });
            let Ok(child) = child else {
                break;
            };
            if child.is_null() || Obj::key(&child) == Obj::key(&current.object) {
                break;
            }
            let Some(next) = Obj::new(child, current.app.clone()) else {
                break;
            };
            let handle = next.handle();
            match self.node(&handle) {
                Ok(node) => {
                    current = next;
                    current_node = node;
                }
                // A child that cannot be read is the end of the descent.
                Err(_) => break,
            }
        }
        (current, current_node)
    }
}

impl AtSpiProvider {
    /// `click`, `type`, `key` aimed at an element: re-read it (§4), then
    /// input at its centre, or into it once it has the focus.
    fn input_on(&self, handle: &Handle, action: &Action) -> Result<ActionOutcome> {
        let node = self.node(handle)?;
        if !node.is_enabled() {
            return Err(Error::disabled(&node, &action.kind.to_string()));
        }
        if action.kind == ActionKind::Click {
            let (x, y) = desktop::center(&node)?;
            desktop::in_front(&node, x, y)?;
            desktop::input(action, Some((x, y)))?;
        } else {
            // A typo in the chord must not move the focus first.
            if action.kind == ActionKind::Key {
                Chord::parse(action.chord.as_deref().unwrap_or_default())?;
            }
            // Keys go to the active window: the element's, in front.
            let window_at = desktop::center(&node).ok();
            if let Some((x, y)) = window_at {
                desktop::in_front(&node, x, y)?;
            }
            self.focus_for_input(handle, &node)?;
            desktop::input_into(action, None, window_at)?;
        }
        self.outcome(handle, action.kind)
    }

    /// The keyboard goes where the focus is: `Component.GrabFocus` first;
    /// a toolkit that refuses it (GTK4, batch 00) or a window the server has
    /// not focused gets a click at the element's centre.
    fn focus_for_input(&self, handle: &Handle, node: &Node) -> Result<()> {
        if node.has_state(State::Focused) {
            return Ok(());
        }
        let obj = node::obj_of(handle)?;
        let bus = self.bus.clone();
        let focus = Action::new(ActionKind::Focus);
        let grabbed = self
            .bus
            .block_on(async move { act::perform(&bus, &obj, &focus).await });
        if grabbed.is_ok_and(|outcome| outcome.target.has_state(State::Focused)) {
            return Ok(());
        }
        desktop::input(
            &Action::new(ActionKind::Click),
            Some(desktop::center(node)?),
        )
    }

    /// Input in place of a missing semantic action (§4 `via: input`).
    fn fallback(&self, handle: &Handle, action: &Action) -> Result<ActionOutcome> {
        let node = self.node(handle)?;
        let (x, y) = desktop::center(&node)?;
        desktop::in_front(&node, x, y)?;
        let input = Input::open()?;
        input.click(x, y, MouseButton::Left, 1)?;
        if action.kind == ActionKind::SetValue {
            // A password field does not show what it holds: nothing to compare,
            // and an error would repeat the password.
            let secret = node.has_state(State::Protected);
            let value = action.value.as_deref().unwrap_or_default();
            input.chord(&Chord::parse("ctrl+a")?)?;
            input.type_text(value)?;
            // The toolkit applies the keys on its own main loop.
            let deadline = Instant::now() + Duration::from_millis(1000);
            loop {
                let after = self.node(handle)?;
                if secret || after.value.as_deref() == Some(value) {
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
        self.outcome(handle, action.kind)
    }

    fn outcome(&self, handle: &Handle, kind: ActionKind) -> Result<ActionOutcome> {
        // Let the application handle the events before reading it back.
        std::thread::sleep(Duration::from_millis(100));
        Ok(ActionOutcome {
            ok: true,
            action: kind,
            via: Via::Input,
            target: self.node(handle)?,
        })
    }
}

/// `as_accessible_proxy` reports `AtspiError`; interface calls report
/// `zbus::Error`. Both land on the §6 codes.
pub(crate) fn into_zbus(err: AtspiError) -> atspi::zbus::Error {
    node::atspi_error_to_zbus(err)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use guiro_core::{Bounds, Role, Source};

    use super::*;

    fn read(index: usize, name: &str) -> Read {
        let mut node = Node::new(Role::Button, Source::A11y);
        node.name = Some(name.to_owned());
        (index, Ok((Handle::opaque(name), node)))
    }

    fn names(list: &[(Handle, Node)]) -> Vec<&str> {
        list.iter()
            .map(|(_, node)| node.name.as_deref().unwrap_or(""))
            .collect()
    }

    #[test]
    fn the_window_higher_on_screen_wins_over_the_desktop_below_it() {
        // plasmashell's desktop (pid 10) comes first on the bus; the sample
        // (pid 20) is above it in the stacking order at that point.
        let under = vec![(Some(10), "desktop"), (Some(20), "sample")];
        let heights = std::collections::HashMap::from([(10, 0), (20, 5)]);
        assert_eq!(topmost(under, Some(&heights)), Some("sample"));
    }

    #[test]
    fn without_a_stacking_order_the_first_window_is_taken() {
        let under = vec![(Some(10), "desktop"), (Some(20), "sample")];
        assert_eq!(topmost(under.clone(), None), Some("desktop"));
        // A process with no X11 window at the point ranks below any that has.
        let heights = std::collections::HashMap::from([(20, 0)]);
        assert_eq!(topmost(under, Some(&heights)), Some("sample"));
        assert_eq!(topmost(Vec::<(Option<u32>, &str)>::new(), None), None);
    }

    /// A tree for [`behind`]: the key of an element → its parent, its children
    /// (first is lowest) and its reading; `ends` says where the hit-test chain
    /// from an element ends, when it is not the element itself.
    #[derive(Default)]
    struct Tree {
        parents: HashMap<&'static str, &'static str>,
        kids: HashMap<&'static str, Vec<&'static str>>,
        nodes: HashMap<&'static str, Node>,
        ends: HashMap<&'static str, &'static str>,
    }

    impl Tree {
        fn add(&mut self, parent: Option<&'static str>, key: &'static str, node: Node) {
            if let Some(parent) = parent {
                self.parents.insert(key, parent);
                self.kids.entry(parent).or_default().push(key);
            }
            self.nodes.insert(key, node);
        }

        /// What `behind` makes of `over` at `x,y`: the key of the answer.
        fn behind(&self, over: &'static str, x: i32, y: i32) -> Option<String> {
            let parent = |handle: &Handle| -> Result<Option<Handle>> {
                Ok(self
                    .parents
                    .get(handle.key())
                    .map(|key| Handle::opaque(*key)))
            };
            let children = |handle: &Handle| -> Result<Vec<(Handle, Node)>> {
                Ok(self
                    .kids
                    .get(handle.key())
                    .into_iter()
                    .flatten()
                    .map(|key| (Handle::opaque(*key), self.nodes[key].clone()))
                    .collect())
            };
            let down = |handle: &Handle, node: Node| -> Result<(Handle, Node)> {
                let key = self.ends.get(handle.key()).copied();
                Ok(match key {
                    Some(key) => (Handle::opaque(key), self.nodes[key].clone()),
                    None => (handle.clone(), node),
                })
            };
            let layers = Layers {
                parent: &parent,
                children: &children,
                down: &down,
            };
            behind(&layers, &Handle::opaque(over), x, y)
                .unwrap()
                .map(|(handle, _)| handle.key().to_owned())
        }
    }

    fn view(role: Role, name: Option<&str>, children: usize, at: (i32, i32, i32, i32)) -> Node {
        let mut node = Node::new(role, Source::A11y);
        node.name = name.map(str::to_owned);
        node.child_count = children;
        node.bounds = Some(Bounds {
            x: at.0,
            y: at.1,
            w: at.2,
            h: at.3,
        });
        node
    }

    const WINDOW: (i32, i32, i32, i32) = (539, 233, 640, 480);

    /// Electron 45 on GNOME 48: the last child of a view is an empty pane over
    /// the window, the page is the one before it and its hit-test names the
    /// button (stand `debian`, `~/hit.py`, 2026-12-15).
    fn electron() -> Tree {
        let mut tree = Tree::default();
        tree.add(None, "views", view(Role::Pane, None, 2, WINDOW));
        tree.add(
            Some("views"),
            "page-view",
            view(Role::Pane, None, 2, WINDOW),
        );
        tree.add(Some("views"), "overlay", view(Role::Pane, None, 0, WINDOW));
        tree.ends.insert("page-view", "greet");
        tree.nodes.insert(
            "greet",
            view(Role::Button, Some("Greet"), 0, (777, 301, 50, 21)),
        );
        tree
    }

    #[test]
    fn only_a_pane_with_nothing_in_it_is_see_through() {
        assert!(is_see_through(&view(Role::Pane, None, 0, WINDOW)));
        assert!(!is_see_through(&view(
            Role::Pane,
            Some("Status"),
            0,
            WINDOW
        )));
        assert!(!is_see_through(&view(Role::Pane, None, 1, WINDOW)));
        assert!(!is_see_through(&view(Role::Button, None, 0, WINDOW)));
        let mut valued = view(Role::Pane, None, 0, WINDOW);
        valued.value = Some("3".to_owned());
        assert!(!is_see_through(&valued));
        let mut described = view(Role::Pane, None, 0, WINDOW);
        described.description = Some("a frame".to_owned());
        assert!(!is_see_through(&described));
    }

    #[test]
    fn a_chromium_button_is_where_the_descent_stops() {
        let app = |chromium| AppInfo {
            name: "electron".to_owned(),
            pid: 1,
            screen_coords: true,
            gtk4: false,
            origin: None,
            chromium,
            units: crate::scale::Units::SAME,
            page_units: crate::scale::Units::SAME,
        };
        let button = view(Role::Button, Some("Greet"), 0, (777, 301, 50, 21));
        let landmark = view(Role::Group, None, 6, (539, 293, 640, 149));
        assert!(is_leaf_of_the_tree(Some(&app(true)), &button));
        assert!(!is_leaf_of_the_tree(Some(&app(true)), &landmark));
        // Another toolkit's leaf is asked: its children may be real.
        assert!(!is_leaf_of_the_tree(Some(&app(false)), &button));
        assert!(!is_leaf_of_the_tree(None, &button));
    }

    /// The key `leaf_above` settles on, starting from `from`.
    fn leaf_of(tree: &Tree, from: &'static str) -> String {
        let parent = |handle: &Handle| -> Result<Option<Found>> {
            Ok(tree
                .parents
                .get(handle.key())
                .map(|key| (Handle::opaque(*key), tree.nodes[key].clone())))
        };
        let start = (Handle::opaque(from), tree.nodes[from].clone());
        leaf_above(&parent, start).0.key().to_owned()
    }

    /// The Greet button of the Electron sample and the text Chromium keeps
    /// under it: the document and the landmark list the button, the button
    /// says it has no children.
    fn page_with_a_button() -> Tree {
        let mut tree = Tree::default();
        let at = (539, 233, 640, 480);
        tree.add(None, "document", view(Role::Document, None, 1, at));
        tree.add(Some("document"), "landmark", view(Role::Group, None, 3, at));
        tree.add(
            Some("landmark"),
            "button",
            view(Role::Button, Some("Greet"), 0, (777, 301, 50, 21)),
        );
        tree.add(
            Some("button"),
            "text",
            view(Role::Text, Some("Greet"), 0, (785, 304, 34, 15)),
        );
        tree
    }

    #[test]
    fn the_text_inside_a_button_is_the_button() {
        let mut tree = page_with_a_button();
        assert_eq!(leaf_of(&tree, "text"), "button");
        // Asked about the button itself, or about an element with company.
        assert_eq!(leaf_of(&tree, "button"), "button");
        assert_eq!(leaf_of(&tree, "landmark"), "landmark");
        // A hidden chain: the topmost leaf holds all of it.
        tree.add(Some("text"), "run", view(Role::Text, None, 0, WINDOW));
        tree.nodes
            .insert("text", view(Role::Text, Some("Greet"), 1, WINDOW));
        assert_eq!(leaf_of(&tree, "run"), "button");
    }

    #[test]
    fn the_search_for_the_leaf_stays_below_the_document() {
        let mut tree = page_with_a_button();
        // A document with nothing listed in it is not an element to settle on.
        tree.nodes
            .insert("document", view(Role::Document, None, 0, WINDOW));
        tree.nodes
            .insert("landmark", view(Role::Group, None, 1, WINDOW));
        tree.nodes
            .insert("button", view(Role::Button, Some("Greet"), 1, WINDOW));
        assert_eq!(leaf_of(&tree, "text"), "text");
    }

    #[test]
    fn a_leaf_far_above_is_left_alone() {
        let mut tree = Tree::default();
        tree.add(None, "leaf", view(Role::Group, None, 0, WINDOW));
        let mut above = "leaf";
        for key in ["a", "b", "c", "d", "e"] {
            tree.add(Some(above), key, view(Role::Group, None, 1, WINDOW));
            above = key;
        }
        // Four levels reach `d`; the leaf is five above `e`.
        assert_eq!(leaf_of(&tree, "e"), "e");
        assert_eq!(leaf_of(&tree, "d"), "leaf");
    }

    #[test]
    fn a_pane_laid_over_the_page_gives_way_to_what_it_covers() {
        let tree = electron();
        assert_eq!(tree.behind("overlay", 801, 311).as_deref(), Some("greet"));
    }

    #[test]
    fn the_siblings_that_miss_the_point_are_not_asked() {
        let mut tree = electron();
        // The page view has shrunk away from the point.
        tree.nodes
            .insert("page-view", view(Role::Pane, None, 2, (539, 233, 100, 100)));
        assert_eq!(tree.behind("overlay", 801, 311), None);
    }

    #[test]
    fn the_sibling_on_top_is_asked_first_and_an_empty_one_is_passed() {
        let mut tree = electron();
        tree.add(Some("views"), "lower", view(Role::Pane, None, 1, WINDOW));
        tree.add(Some("views"), "empty", view(Role::Pane, None, 0, WINDOW));
        tree.kids
            .insert("views", vec!["lower", "page-view", "empty", "overlay"]);
        tree.ends.insert("lower", "other");
        tree.nodes
            .insert("other", view(Role::Button, Some("Other"), 0, WINDOW));
        // Last to first: `overlay` itself, `empty` (leads nowhere), then the
        // page, which is above `lower`.
        assert_eq!(tree.behind("overlay", 801, 311).as_deref(), Some("greet"));
        tree.ends.remove("page-view");
        tree.nodes
            .insert("page-view", view(Role::Pane, None, 0, WINDOW));
        assert_eq!(tree.behind("overlay", 801, 311).as_deref(), Some("other"));
    }

    #[test]
    fn the_search_climbs_a_few_levels_and_stops() {
        // `overlay` is alone in its view; the page sits next to that view.
        let mut tree = Tree::default();
        tree.add(None, "root", view(Role::Pane, None, 2, WINDOW));
        tree.add(Some("root"), "page-view", view(Role::Pane, None, 2, WINDOW));
        tree.add(Some("root"), "frame", view(Role::Pane, None, 1, WINDOW));
        tree.add(Some("frame"), "shell", view(Role::Pane, None, 1, WINDOW));
        tree.add(Some("shell"), "overlay", view(Role::Pane, None, 0, WINDOW));
        tree.ends.insert("page-view", "greet");
        tree.nodes.insert(
            "greet",
            view(Role::Button, Some("Greet"), 0, (777, 301, 50, 21)),
        );
        // The page is three levels up: in reach.
        assert_eq!(tree.behind("overlay", 801, 311).as_deref(), Some("greet"));
        // One level lower it is not.
        tree.add(Some("overlay"), "deeper", view(Role::Pane, None, 0, WINDOW));
        assert_eq!(tree.behind("deeper", 801, 311), None);
    }

    #[test]
    fn reads_come_back_in_the_order_they_were_given() {
        let list = in_order(vec![read(2, "c"), read(0, "a"), read(1, "b")]).unwrap();
        assert_eq!(names(&list), ["a", "b", "c"]);
    }

    #[test]
    fn a_gone_or_foreign_element_is_left_out() {
        let list = in_order(vec![
            read(0, "a"),
            (1, Err(Error::stale("the application closed"))),
            (2, Err(Error::unsupported("no Accessible interface"))),
            read(3, "d"),
        ])
        .unwrap();
        assert_eq!(names(&list), ["a", "d"]);
    }

    #[test]
    fn any_other_failure_fails_the_batch() {
        let err = in_order(vec![
            read(0, "a"),
            (1, Err(Error::internal("org.freedesktop.DBus.Error.Failed"))),
        ])
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::Internal);
    }
}
