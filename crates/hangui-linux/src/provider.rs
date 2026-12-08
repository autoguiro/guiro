//! The `a11y` provider: AT-SPI behind the synchronous `Provider` seam (D6).

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use atspi::proxy::accessible::ObjectRefExt;
use atspi::{AtspiError, CoordType, ObjectRefOwned};
use hangui_core::{
    Action, ActionOutcome, Check, Error, ErrorCode, Event, EventKind, Handle, Node, Provider,
    Result, State,
};
use tokio::task::JoinSet;

use crate::act;
use crate::bus::{Bus, zbus_error};
use crate::node::{self, AppInfo, Obj};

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
    ) -> Result<Vec<(Handle, Node)>> {
        let mut set: JoinSet<Read> = JoinSet::new();
        for (index, (object, app)) in objects.into_iter().enumerate() {
            let bus = bus.clone();
            set.spawn(async move {
                let Some(obj) = Obj::new(object, app) else {
                    return (index, Err(Error::stale("null object reference")));
                };
                let handle = obj.handle();
                let result = node::read(bus.connection().connection(), &obj, bus.session())
                    .await
                    .map(|node| (handle, node));
                (index, result)
            });
        }
        collect(set).await
    }
}

/// Waits for every read of a batch. A task that panicked is an error, not a
/// missing element.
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
            let (children, app) = {
                let accessible = parent
                    .object
                    .as_accessible_proxy(bus.connection().connection())
                    .await
                    .map_err(|err| zbus_error("the element", into_zbus(err)))?;
                let children = accessible
                    .get_children()
                    .await
                    .map_err(|err| zbus_error("the children of the element", err))?;
                // Descendants inherit `app`/`pid`; a handle that arrived
                // without one (hit-test, focus) asks the element instead.
                let app = match &parent.app {
                    Some(app) => Some(app.clone()),
                    None => Some(Arc::new(
                        node::app_info(&bus, &accessible, &parent.object).await,
                    )),
                };
                (children, app)
            };
            Self::read_all(
                bus,
                children
                    .into_iter()
                    .map(|child| (child, app.clone()))
                    .collect(),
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
        for (app, _) in self.apps()? {
            for (window, node) in self.children(&app)? {
                if !contains(&node, x, y) {
                    found_window |= node.bounds.is_some();
                    continue;
                }
                return self.descend(node::obj_of(&window)?, node, x, y).map(Some);
            }
        }
        if !found_window {
            return Err(Error::unsupported(
                "no application reports screen coordinates, so nothing can be found by position",
            )
            .with_fix(
                "use `hangui inspect --focused` or `hangui watch --focus`; `--at X,Y` works \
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
        let mut queue: VecDeque<Handle> = apps.into_iter().map(|(handle, _)| handle).collect();
        let mut seen = 0;
        while let Some(handle) = queue.pop_front() {
            if seen > FOCUS_SEARCH_LIMIT {
                break;
            }
            for (child, node) in self.children(&handle)? {
                seen += 1;
                if node.has_state(State::Focused) {
                    return Ok(Some((child, node)));
                }
                queue.push_back(child);
            }
        }
        Ok(None)
    }

    /// The parent of an element. An application's parent is the desktop,
    /// which is not part of any tree: `None` (§8).
    fn parent(&self, handle: &Handle) -> Result<Option<Handle>> {
        let obj = node::obj_of(handle)?;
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
            if parent.is_null() || parent.path_as_str() == node::DESKTOP_ROOT {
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

    fn perform(&self, handle: &Handle, action: &Action) -> Result<ActionOutcome> {
        let obj = node::obj_of(handle)?;
        let bus = self.bus.clone();
        self.bus
            .block_on(async move { act::perform(&bus, &obj, action).await })
    }

    fn plan(&self, handle: &Handle, action: &Action) -> Result<String> {
        let obj = node::obj_of(handle)?;
        let bus = self.bus.clone();
        self.bus
            .block_on(async move { act::plan(&bus, &obj, action).await })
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
                 `hangui inspect --focused` or `hangui watch --focus`",
            )
        })
    }

    fn doctor(&self) -> Vec<Check> {
        self.doctor_checks()
    }
}

/// How many elements a focus search walks before giving up: the whole desktop
/// can be tens of thousands of nodes, and `focused` must still answer.
const FOCUS_SEARCH_LIMIT: usize = 20_000;

fn contains(node: &Node, x: i32, y: i32) -> bool {
    node.bounds.is_some_and(|bounds| {
        x >= bounds.x && y >= bounds.y && x < bounds.x + bounds.w && y < bounds.y + bounds.h
    })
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
            };
            let handle = obj.handle();
            match node::read(conn, &obj, bus.session()).await {
                // The element is already gone: nothing to report, keep watching.
                Err(err) if err.code == hangui_core::ErrorCode::Stale => Ok(None),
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
    /// toolkit stops naming a deeper element (batch 03 task 2).
    fn descend(&self, obj: Obj, node: Node, x: i32, y: i32) -> Result<(Handle, Node)> {
        let mut current = obj;
        let mut current_node = node;
        loop {
            let bus = self.bus.clone();
            let target = current.clone();
            let child = self.bus.block_on(async move {
                let conn = bus.connection().connection();
                let component = node::component(conn, &target).await?;
                component
                    .get_accessible_at_point(x, y, CoordType::Screen)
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
        Ok((current.handle(), current_node))
    }
}

/// `as_accessible_proxy` reports `AtspiError`; interface calls report
/// `zbus::Error`. Both land on the §6 codes.
pub(crate) fn into_zbus(err: AtspiError) -> atspi::zbus::Error {
    node::atspi_error_to_zbus(err)
}

#[cfg(test)]
mod tests {
    use hangui_core::{Role, Source};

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
