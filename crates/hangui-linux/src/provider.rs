//! The `a11y` provider: AT-SPI behind the synchronous `Provider` seam (D6).

use std::sync::Arc;

use atspi::proxy::accessible::ObjectRefExt;
use atspi::{AtspiError, ObjectRefOwned};
use hangui_core::{Action, ActionOutcome, Check, Error, Handle, Node, Provider, Result};
use tokio::task::JoinSet;

use crate::bus::{Bus, zbus_error};
use crate::node::{self, AppInfo, Obj};

type Read = (usize, Result<(Handle, Node)>);

/// AT-SPI provider: applications are the children of the registry root, and
/// every element is addressed by bus name + object path (§8).
pub struct AtSpiProvider {
    bus: Arc<Bus>,
}

impl AtSpiProvider {
    /// # Errors
    /// `permission_denied` when the session bus or the accessibility bus is
    /// not reachable (§6, with a `fix`).
    pub fn connect() -> Result<Self> {
        Ok(Self {
            bus: Bus::connect()?,
        })
    }

    /// Shares an already open bus with `doctor`, which reports on the same
    /// connection it checked.
    pub(crate) fn from_bus(bus: Arc<Bus>) -> Self {
        Self { bus }
    }

    #[must_use]
    pub fn doctor_checks(&self) -> Vec<Check> {
        crate::doctor::checks(None)
    }

    /// Reads a batch of elements concurrently, in the order they were given.
    /// An element that fails to be read is dropped: the application may have
    /// closed mid-walk, and one dead node must not lose the whole tree
    /// (batch 02 task 6).
    async fn read_all(
        bus: Arc<Bus>,
        objects: Vec<(ObjectRefOwned, Option<Arc<AppInfo>>)>,
    ) -> Vec<(Handle, Node)> {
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

/// Restores the order the elements were given in.
async fn collect(mut set: JoinSet<Read>) -> Vec<(Handle, Node)> {
    let mut slots: Vec<Option<(Handle, Node)>> = vec![None; set.len()];
    while let Some(done) = set.join_next().await {
        if let Ok((index, Ok(pair))) = done {
            slots[index] = Some(pair);
        }
    }
    slots.into_iter().flatten().collect()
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
            Ok(collect(set).await)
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
            Ok(Self::read_all(
                bus,
                children
                    .into_iter()
                    .map(|child| (child, app.clone()))
                    .collect(),
            )
            .await)
        })
    }

    fn node(&self, handle: &Handle) -> Result<Node> {
        let obj = node::obj_of(handle)?;
        let bus = self.bus.clone();
        self.bus.block_on(async move {
            node::read(bus.connection().connection(), &obj, bus.session()).await
        })
    }

    fn at_point(&self, _x: i32, _y: i32) -> Result<Option<(Handle, Node)>> {
        Err(Error::unsupported("hit-testing arrives with batch 03"))
    }

    fn focused(&self) -> Result<Option<(Handle, Node)>> {
        Err(Error::unsupported("focus tracking arrives with batch 03"))
    }

    fn perform(&self, _handle: &Handle, action: &Action) -> Result<ActionOutcome> {
        action.validate()?;
        Err(Error::unsupported(format!(
            "`{}` on Linux arrives with batch 04",
            action.kind
        )))
    }

    fn doctor(&self) -> Vec<Check> {
        self.doctor_checks()
    }
}

/// `as_accessible_proxy` reports `AtspiError`; interface calls report
/// `zbus::Error`. Both land on the §6 codes.
pub(crate) fn into_zbus(err: AtspiError) -> atspi::zbus::Error {
    node::atspi_error_to_zbus(err)
}
