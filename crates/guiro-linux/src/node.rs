//! Reading one element: AT-SPI object → `guiro_core::Node` (§1).

use std::collections::HashMap;
use std::sync::Arc;

use atspi::proxy::accessible::{AccessibleProxy, ObjectRefExt};
use atspi::proxy::action::ActionProxy;
use atspi::proxy::application::ApplicationProxy;
use atspi::proxy::component::ComponentProxy;
use atspi::proxy::text::TextProxy;
use atspi::proxy::value::ValueProxy;
use atspi::zbus;
use atspi::{CoordType, Interface, ObjectRefOwned};
use guiro_core::{Bounds, Error, Node, Result, Role, Source};

use crate::bus::{Bus, Session, zbus_error};
use crate::map;
use crate::pages::{self, Above};
use crate::scale::{self, Units};

/// Which application an element belongs to: inherited downwards while the tree
/// is walked, so `app` and `pid` cost no extra D-Bus call per node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AppInfo {
    pub(crate) name: String,
    pub(crate) pid: u32,
    /// The application is an X11 client, so its `GetExtents(Screen)` answers
    /// are real screen coordinates (§1).
    pub(crate) screen_coords: bool,
    /// A GTK4 application: its window extents are doubled below a stack page
    /// (`pages`).
    pub(crate) gtk4: bool,
    /// Where the window content of a GTK4 X11 client starts on the screen:
    /// its `GetExtents(Window)` shifted by this are its `bounds`.
    pub(crate) origin: Option<(i32, i32)>,
    /// Chromium (Electron, Chrome, VS Code): it answers a hit-test with the
    /// last view that covers the point, whether or not the page is under it.
    pub(crate) chromium: bool,
    /// What its extents count in, on a scaled Wayland session.
    pub(crate) units: Units,
    /// The same for the elements of a web page it shows, which a Chromium
    /// application counts apart from its own; and what Chromium takes a
    /// hit-test point in, whatever the element asked (`provider::walk_down`).
    pub(crate) page_units: Units,
}

impl AppInfo {
    /// The units of one element of the application, told by its attributes.
    fn units_of(&self, attributes: &HashMap<String, String>) -> Units {
        if scale::chromium_page(attributes) {
            self.page_units
        } else {
            self.units
        }
    }
}

/// The platform object behind a `Handle` (§8): AT-SPI is bus name + object
/// path, and both fit in the key, so the key alone identifies the element.
#[derive(Debug, Clone)]
pub(crate) struct Obj {
    pub(crate) object: ObjectRefOwned,
    pub(crate) app: Option<Arc<AppInfo>>,
    /// What the walk down to the element learnt about the elements above it,
    /// for a GTK4 application; `None` for a handle that did not come down the
    /// tree, whose ancestors are then read by climbing (`climb`).
    pub(crate) above: Option<Above>,
}

impl Obj {
    pub(crate) fn new(object: ObjectRefOwned, app: Option<Arc<AppInfo>>) -> Option<Self> {
        if object.is_null() {
            return None;
        }
        Some(Self {
            object,
            app,
            above: None,
        })
    }

    #[must_use]
    pub(crate) fn with_above(self, above: Option<Above>) -> Self {
        Self { above, ..self }
    }

    #[must_use]
    pub(crate) fn key(object: &ObjectRefOwned) -> String {
        format!(
            "{} {}",
            object.name_as_str().unwrap_or_default(),
            object.path_as_str()
        )
    }

    #[must_use]
    pub(crate) fn handle(&self) -> guiro_core::Handle {
        guiro_core::Handle::with_data(Self::key(&self.object), Arc::new(self.clone()))
    }
}

/// Recovers the AT-SPI object from a handle. A handle that never came from
/// this provider (or an element that is gone) is `stale` (§6).
pub(crate) fn obj_of(handle: &guiro_core::Handle) -> Result<Obj> {
    handle
        .data::<Obj>()
        .cloned()
        .ok_or_else(|| Error::stale(format!("no such element: {:?}", handle.key())))
}

/// Builds a proxy for `obj`. Every AT-SPI interface lives on the application's
/// bus name at the object's path.
macro_rules! proxy {
    ($ty:ident, $conn:expr, $obj:expr) => {{
        let name = $obj.object.name().cloned();
        let path = $obj.object.path().clone();
        match name {
            Some(name) => {
                let destination: atspi::zbus::names::BusName = name.into();
                // No property cache: a cached proxy asks `GetAll` for the
                // whole interface on first use, and Qt 6's AT-SPI adaptor
                // crashes the application on `GetAll` of `Value` (kwrite,
                // Qt 6.8, 2026-12-12); a plain `Get` of one property works
                // everywhere and needs no `PropertiesChanged` match rule.
                match $ty::builder($conn)
                    .destination(destination)
                    .and_then(|builder| builder.path(path))
                    .map(|builder| {
                        builder.cache_properties(atspi::zbus::proxy::CacheProperties::No)
                    }) {
                    Ok(builder) => builder.build().await,
                    Err(err) => Err(err),
                }
            }
            None => Err(atspi::zbus::Error::Failure(
                "object has no bus name".to_owned(),
            )),
        }
    }};
}

pub(crate) use proxy;

/// The registry's desktop object: the parent of every application, and not
/// part of any tree (§8 `parent` answers `None` for an application).
pub(crate) const DESKTOP_ROOT: &str = "/org/a11y/atspi/accessible/root";

/// The `Component` interface of an element: geometry and hit-testing.
pub(crate) async fn component<'a>(
    conn: &'a zbus::Connection,
    obj: &Obj,
) -> Result<ComponentProxy<'a>> {
    proxy!(ComponentProxy, conn, obj).map_err(|err| zbus_error("component", err))
}

/// Reads every §1 property of one element. Calls that AT-SPI answers
/// per-interface are made concurrently: one node is 8-12 round trips on a
/// Unix socket, and the bus multiplexes them.
pub(crate) async fn read(conn: &zbus::Connection, obj: &Obj, session: Session) -> Result<Node> {
    let accessible = obj
        .object
        .as_accessible_proxy(conn)
        .await
        .map_err(|err| zbus_error("accessible", atspi_error_to_zbus(err)))?;

    // Nine round trips per element, made concurrently: the bus multiplexes
    // them and one element must not cost nine latencies (batch 02 task 4).
    let (
        native_role,
        role_name,
        name,
        description,
        accessible_id,
        attributes,
        state,
        child_count,
        interfaces,
    ) = tokio::join!(
        accessible.get_role(),
        accessible.get_role_name(),
        accessible.name(),
        accessible.description(),
        accessible.accessible_id(),
        accessible.get_attributes(),
        accessible.get_state(),
        accessible.child_count(),
        accessible.get_interfaces(),
    );

    let native_role = native_role.map_err(|err| zbus_error("role", err))?;
    let state = state.map_err(|err| zbus_error("state", err))?;
    let role = map::role_of(native_role, state);
    let states = map::states_of(native_role, state);
    let attributes = attributes.unwrap_or_default();
    // An element that does not answer `GetInterfaces` is still readable; the
    // per-interface reads below simply do not happen.
    let interfaces = interfaces.unwrap_or_default();

    let mut node = Node::new(role, Source::A11y);
    node.native_role = kept(role_name.ok());
    node.name = kept(name.ok());
    node.description = kept(description.ok());
    // §1: `native_id` is AT-SPI's `accessible_id`, or the `id` attribute.
    node.native_id = kept(accessible_id.ok()).or_else(|| kept(attributes.get("id").cloned()));
    node.states = states.clone();
    node.child_count = usize::try_from(child_count.unwrap_or(0)).unwrap_or(0);
    if let Some(app) = &obj.app {
        node.app = Some(app.name.clone());
        node.pid = Some(app.pid);
    }

    if interfaces.contains(Interface::Component) {
        let component =
            proxy!(ComponentProxy, conn, obj).map_err(|err| zbus_error("component", err))?;
        let (screen, window) = tokio::join!(
            component.get_extents(CoordType::Screen),
            component.get_extents(CoordType::Window),
        );
        // §1: screen coordinates only from a client that has them.
        let screen_coords = obj
            .app
            .as_ref()
            .map_or(session == Session::X11, |app| app.screen_coords);
        let units = obj
            .app
            .as_ref()
            .map_or(Units::SAME, |app| app.units_of(&attributes));
        let (screen, window) = (screen.ok(), window.ok());
        // GTK 4.18 counts the offset of a stack page's widget twice (`pages`):
        // put right in the toolkit's units, before they are converted.
        let own_window = match (
            sized(window),
            obj.app.as_deref().is_some_and(|app| app.gtk4),
        ) {
            (Some(own), true) => Some(pages::mended(own, above_of(conn, obj).await.off_of(own))),
            (own, _) => own,
        };
        node.window_bounds = own_window.map(|bounds| units.rect(bounds));
        node.bounds = screen_bounds(screen, screen_coords)
            .map(|bounds| units.rect(bounds))
            .or_else(|| {
                shifted(
                    node.window_bounds,
                    obj.app.as_ref().and_then(|app| app.origin),
                )
            });
        // In a page the toolkit's own window coordinates are off too.
        if let Some(app) = &obj.app
            && units != app.units
            && let (Some(at), Some(screen), Some(window)) = (node.bounds, screen, window)
            && node.window_bounds.is_some()
        {
            node.window_bounds = Some(app.units.page_window(at, screen, window));
        }
    }

    node.value = read_value(conn, obj, &interfaces, role).await;

    let mut native_actions: Vec<String> = Vec::new();
    let process = obj.object.name().map(|name| name.as_str().to_string());
    if interfaces.contains(Interface::Action)
        && !process.as_ref().is_some_and(|name| silent_on_actions(name))
        && let Ok(action) = proxy!(ActionProxy, conn, obj)
    {
        match tokio::time::timeout(OPTIONAL_CALL, action_names(&action)).await {
            Ok(Ok(names)) => native_actions = names,
            Ok(Err(_)) => {}
            Err(_) => {
                if let Some(name) = process {
                    mark_silent_on_actions(name);
                }
            }
        }
    }
    node.actions = map::actions(role, &states, interfaces, &native_actions);
    Ok(node)
}

/// How long an element may take to list its actions. WebKitGTK's web
/// process never answers `GetActions` on some nodes (lumepeer-desktop on the
/// debian stand, 2026-12-12), and zbus waits for a reply forever: without
/// a limit one such node hangs every search that passes it. No answer in
/// time reads as no actions.
pub(crate) const OPTIONAL_CALL: std::time::Duration = std::time::Duration::from_millis(1500);

/// Bus names (processes) that once let `GetActions` run out of time: they
/// are not asked again in this guiro process, so a web page of 30 nodes costs
/// one timeout, not 30.
static SILENT_ON_ACTIONS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

fn silent_on_actions(name: &str) -> bool {
    SILENT_ON_ACTIONS
        .lock()
        .is_ok_and(|names| names.iter().any(|n| n == name))
}

fn mark_silent_on_actions(name: String) {
    if let Ok(mut names) = SILENT_ON_ACTIONS.lock()
        && !names.contains(&name)
    {
        names.push(name);
    }
}

/// The machine names of an element's actions. `GetActions` gives the
/// *localized* names, which Chromium leaves empty and Firefox fills with
/// `;;;` (batch 10: Electron 45, Firefox ESR 153); `GetName(i)` has the
/// name then.
pub(crate) async fn action_names(action: &ActionProxy<'_>) -> zbus::Result<Vec<String>> {
    let list = action.get_actions().await?;
    let mut names = Vec::with_capacity(list.len());
    for (index, item) in list.into_iter().enumerate() {
        if !item.name.chars().any(char::is_alphabetic)
            && let Ok(index) = i32::try_from(index)
            && let Ok(name) = action.get_name(index).await
        {
            names.push(name);
        } else {
            names.push(item.name);
        }
    }
    Ok(names)
}

/// `value` comes from `Value` (numbers) or, for text-bearing elements, from
/// `Text` (batch 02 task 3). A label's text is already its `name`, so plain
/// `text`/`heading` nodes do not duplicate it here.
async fn read_value(
    conn: &zbus::Connection,
    obj: &Obj,
    interfaces: &atspi::InterfaceSet,
    role: Role,
) -> Option<String> {
    if interfaces.contains(Interface::Value) {
        let value = proxy!(ValueProxy, conn, obj).ok()?;
        let current = value.current_value().await.ok()?;
        return Some(format!("{current}"));
    }
    let texty = interfaces.contains(Interface::EditableText)
        || matches!(role, Role::Edit | Role::Document | Role::ComboBox);
    if !texty || !interfaces.contains(Interface::Text) {
        return None;
    }
    let text = proxy!(TextProxy, conn, obj).ok()?;
    // `-1` is AT-SPI's "to the end".
    kept(text.get_text(0, -1).await.ok())
}

/// Reads an application node: the §1 node plus the `AppInfo` its whole
/// subtree inherits.
pub(crate) async fn read_app(bus: &Bus, obj: Obj) -> Result<(guiro_core::Handle, Node)> {
    let conn = bus.connection().connection();
    let app = {
        let accessible = obj
            .object
            .as_accessible_proxy(conn)
            .await
            .map_err(|err| zbus_error("the application", atspi_error_to_zbus(err)))?;
        Arc::new(app_info(bus, &accessible, &obj.object).await)
    };
    let obj = Obj {
        object: obj.object,
        app: Some(app),
        above: None,
    };
    let node = read(conn, &obj, bus.session()).await?;
    Ok((obj.handle(), node))
}

/// What a read of `obj` needs from the elements above it: what the walk down
/// brought, else what climbing to the window finds.
async fn above_of(conn: &zbus::Connection, obj: &Obj) -> Above {
    match obj.above {
        Some(above) => above,
        None => climb(conn, obj).await,
    }
}

/// What the children of `obj` need (`pages`): `None` for an application that
/// does not count its windows twice.
pub(crate) async fn below(conn: &zbus::Connection, obj: &Obj) -> Option<Above> {
    if !obj.app.as_deref().is_some_and(|app| app.gtk4) {
        return None;
    }
    // The application's own object has no extents, and its windows nothing above.
    if obj.object.path_as_str() == DESKTOP_ROOT {
        return Some(Above::default());
    }
    let above = above_of(conn, obj).await;
    Some(above.below(window_extents(conn, &obj.object).await))
}

/// `GetExtents(Window)` of an element, as the toolkit answers it.
async fn window_extents(conn: &zbus::Connection, object: &ObjectRefOwned) -> Option<Bounds> {
    let obj = Obj::new(object.clone(), None)?;
    let component = component(conn, &obj).await.ok()?;
    let (x, y, w, h) = component.get_extents(CoordType::Window).await.ok()?;
    sized(Some((x, y, w, h)))
}

/// The most elements above one that `climb` goes through: a tree is not that
/// deep, and a cycle in a broken one must not hang a read.
const MAX_CLIMB: usize = 128;

/// What the elements above `obj` say, read from the element up to its window.
/// For a handle that did not come down the tree (an event, a hit test, a
/// parent): about a dozen round trips, where the walk down needs one.
async fn climb(conn: &zbus::Connection, obj: &Obj) -> Above {
    let mut ancestors = Vec::new();
    let mut current = obj.object.clone();
    for _ in 0..MAX_CLIMB {
        let Ok(accessible) = current.as_accessible_proxy(conn).await else {
            break;
        };
        let Ok(parent) = accessible.parent().await else {
            break;
        };
        // The application's object is the window's parent, and has none.
        if parent.is_null() || parent.path_as_str() == DESKTOP_ROOT {
            break;
        }
        ancestors.push(window_extents(conn, &parent).await);
        current = parent;
    }
    Above::of_chain(ancestors.into_iter().rev())
}

/// Which application an element belongs to: `Accessible.GetApplication` (the
/// element itself when it *is* the application), then its name and pid.
pub(crate) async fn app_info(
    bus: &Bus,
    accessible: &AccessibleProxy<'_>,
    self_ref: &ObjectRefOwned,
) -> AppInfo {
    let conn = bus.connection().connection();
    let name = kept(accessible.name().await.ok()).unwrap_or_default();
    let object = accessible
        .get_application()
        .await
        .ok()
        .filter(|object| !object.is_null())
        .unwrap_or_else(|| self_ref.clone());
    // Every object of an application lives on the application's own
    // connection, so the element's bus name gives its pid. GTK 4.18 answers
    // `GetApplication` with the registry's root (owned by at-spi2-registryd,
    // measured in batch 10), so the application object is only the fallback.
    let pid = match process_id(conn, self_ref).await {
        Some(pid) => pid,
        None => process_id(conn, &object).await.unwrap_or(0),
    };
    let x11_client = bus.has_screen_coords(pid);
    // Every application is asked, not only X11 clients: a GTK4 window on
    // Wayland has window extents too, and they are doubled just the same
    // (`pages`). An application that does not answer is not GTK4 for now.
    let (toolkit, version) = tokio::time::timeout(OPTIONAL_CALL, toolkit(conn, self_ref))
        .await
        .unwrap_or_default();
    let gtk4 = is_gtk4(&toolkit, &version);
    let units = if x11_client {
        units(conn, self_ref, pid).await
    } else {
        Units::SAME
    };
    let chromium = toolkit.eq_ignore_ascii_case("chromium");
    AppInfo {
        units,
        chromium,
        page_units: if chromium { units.page() } else { units },
        name,
        pid,
        screen_coords: x11_client && !gtk4,
        gtk4,
        origin: if gtk4 && x11_client {
            crate::x11::content_origin(pid)
        } else {
            None
        },
    }
}

/// The units an X11 application answers in. Asked for only where toolkits are
/// told to scale themselves: its windows' widths here and on the X server say
/// whether this one did.
async fn units(conn: &zbus::Connection, element: &ObjectRefOwned, pid: u32) -> Units {
    let factors = scale::factors();
    if factors.toolkit == 1 {
        return Units::SAME;
    }
    Units::of(
        factors,
        &window_widths(conn, element).await,
        &crate::x11::window_widths(pid),
    )
}

/// Widths of the windows of the element's application, as AT-SPI has them.
async fn window_widths(conn: &zbus::Connection, element: &ObjectRefOwned) -> Vec<i32> {
    let Some(name) = element.name() else {
        return Vec::new();
    };
    let destination: zbus::names::BusName = name.clone().into();
    let Ok(builder) = AccessibleProxy::builder(conn)
        .destination(destination)
        .and_then(|builder| builder.path(DESKTOP_ROOT))
        .map(|builder| builder.cache_properties(zbus::proxy::CacheProperties::No))
    else {
        return Vec::new();
    };
    let Ok(root) = builder.build().await else {
        return Vec::new();
    };
    let mut widths = Vec::new();
    // A handful of windows tells the units; an application may have many.
    for window in root
        .get_children()
        .await
        .unwrap_or_default()
        .into_iter()
        .take(5)
    {
        let obj = Obj {
            object: window,
            app: None,
            above: None,
        };
        if let Ok(component) = component(conn, &obj).await
            && let Ok((_, _, width, _)) = component.get_extents(CoordType::Screen).await
        {
            widths.push(width);
        }
    }
    widths
}

/// The toolkit of the element's application and its version, both empty where
/// it does not say. The application object sits at the AT-SPI root path of the
/// element's own connection (GTK 4.18 answers `GetApplication` with the
/// registry's root).
///
/// GTK4 does not know where its windows are, on X11 either: its
/// `GetExtents(Screen)` is `0,0` plus the size for every element (GTK 4.18
/// under XWayland, Debian 13), so its `bounds` are never screen coordinates.
async fn toolkit(conn: &zbus::Connection, element: &ObjectRefOwned) -> (String, String) {
    let Some(name) = element.name() else {
        return Default::default();
    };
    let destination: zbus::names::BusName = name.clone().into();
    let Ok(builder) = ApplicationProxy::builder(conn)
        .destination(destination)
        .and_then(|builder| builder.path(DESKTOP_ROOT))
        .map(|builder| builder.cache_properties(zbus::proxy::CacheProperties::No))
    else {
        return Default::default();
    };
    let Ok(application) = builder.build().await else {
        return Default::default();
    };
    let (toolkit, version) = tokio::join!(application.toolkit_name(), application.version());
    (toolkit.unwrap_or_default(), version.unwrap_or_default())
}

fn is_gtk4(toolkit: &str, version: &str) -> bool {
    toolkit.eq_ignore_ascii_case("gtk") && version.split('.').next() == Some("4")
}

/// The pid of an application. The bus knows which process owns the
/// connection, and that is the answer to trust: `Application.Id` is the pid
/// only in some toolkits — GTK3's bridge answers a small counter and GTK4
/// leaves it 0 (measured on the WSL stand), so it is only the fallback.
async fn process_id(conn: &zbus::Connection, object: &ObjectRefOwned) -> Option<u32> {
    if let Some(name) = object.name() {
        let destination: zbus::names::BusName = name.clone().into();
        if let Ok(dbus) = zbus::fdo::DBusProxy::new(conn).await
            && let Ok(pid) = dbus.get_connection_unix_process_id(destination).await
            && pid > 0
        {
            return Some(pid);
        }
    }
    let obj = Obj {
        object: object.clone(),
        app: None,
        above: None,
    };
    if let Ok(application) = proxy!(ApplicationProxy, conn, &obj)
        && let Ok(pid) = application.id().await
        && pid > 0
    {
        return u32::try_from(pid).ok();
    }
    None
}

/// An empty string is not a value: §1 says the field is omitted, not blank.
fn kept(value: Option<impl AsRef<str>>) -> Option<String> {
    let text = value?;
    let text = text.as_ref();
    if text.is_empty() {
        None
    } else {
        Some(text.to_owned())
    }
}

/// §1: a client that does not know its position on screen answers
/// `GetExtents(Screen)` with something window-relative — GTK4 with `0,0`
/// (batch 00), GTK3's bridge with the window coordinates. Neither may be
/// published as `bounds`, so they are only trusted from a client that has
/// screen coordinates (an X11 or XWayland one).
fn screen_bounds(extents: Option<(i32, i32, i32, i32)>, screen_coords: bool) -> Option<Bounds> {
    let (x, y, w, h) = extents?;
    if w == 0 && h == 0 || !screen_coords {
        return None;
    }
    Some(Bounds { x, y, w, h })
}

/// Window-relative extents: only a zero-sized rectangle means "not given".
fn sized(extents: Option<(i32, i32, i32, i32)>) -> Option<Bounds> {
    let (x, y, w, h) = extents?;
    if w == 0 && h == 0 {
        return None;
    }
    Some(Bounds { x, y, w, h })
}

/// GTK4 on X11: window-relative extents moved to where the window's content
/// is on the screen (`x11::content_origin`).
fn shifted(window: Option<Bounds>, origin: Option<(i32, i32)>) -> Option<Bounds> {
    let (dx, dy) = origin?;
    let bounds = window?;
    Some(Bounds {
        x: bounds.x + dx,
        y: bounds.y + dy,
        ..bounds
    })
}

/// `as_accessible_proxy` reports `AtspiError`, every interface call reports
/// `zbus::Error`; one mapping keeps both on the §6 codes.
pub(crate) fn atspi_error_to_zbus(err: atspi::AtspiError) -> zbus::Error {
    match err {
        atspi::AtspiError::IO(err) => zbus::Error::InputOutput(Arc::new(err)),
        atspi::AtspiError::Zbus(text) => zbus::Error::Failure(text),
        other => zbus::Error::Failure(other.to_string()),
    }
}

/// `GetChildren` read without the typed reply. WebKitGTK names the
/// accessible root of its web process by a well-known bus name
/// (`org.webkit.app-…`) where AT-SPI expects a unique one (`:1.42`); the
/// typed `ObjectRef` refuses the whole list then, and every search that
/// passes the application fails. Here a well-known name becomes its owner
/// (`GetNameOwner`), so the web content is walked too; a reference whose
/// name has no owner (a null child, a process gone) is left out.
pub(crate) async fn children_raw(
    conn: &atspi::zbus::Connection,
    parent: &atspi::ObjectRefOwned,
) -> atspi::zbus::Result<Vec<atspi::ObjectRefOwned>> {
    use atspi::zbus::names::UniqueName;
    use atspi::zbus::zvariant::OwnedObjectPath;

    let Some(name) = parent.name() else {
        return Ok(Vec::new());
    };
    let reply = conn
        .call_method(
            Some(name.as_str()),
            parent.path().as_str(),
            Some("org.a11y.atspi.Accessible"),
            "GetChildren",
            &(),
        )
        .await?;
    let raw: Vec<(String, OwnedObjectPath)> = reply.body().deserialize()?;
    let mut children = Vec::with_capacity(raw.len());
    for (name, path) in raw {
        let owner = if name.starts_with(':') {
            name
        } else if name.is_empty() {
            continue;
        } else {
            let Ok(reply) = conn
                .call_method(
                    Some("org.freedesktop.DBus"),
                    "/org/freedesktop/DBus",
                    Some("org.freedesktop.DBus"),
                    "GetNameOwner",
                    &(name.as_str(),),
                )
                .await
            else {
                continue;
            };
            let Ok(owner) = reply.body().deserialize::<String>() else {
                continue;
            };
            owner
        };
        let Ok(unique) = UniqueName::try_from(owner) else {
            continue;
        };
        children.push(atspi::ObjectRef::new_owned(unique, path.into_inner()));
    }
    Ok(children)
}

#[cfg(test)]
mod tests {
    use super::*;
    use atspi::zbus::names::UniqueName;
    use atspi::zbus::zvariant::ObjectPath;

    /// lumepeer-desktop (WebKitGTK) on the debian stand: one child named
    /// `org.webkit.app-…` made every unscoped search fail with
    /// "Invalid unique name".
    #[test]
    fn a_child_named_by_a_well_known_bus_name_is_walked() {
        use std::io::{BufRead, BufReader};
        use std::process::{Command, Stdio};

        use atspi::zbus::names::UniqueName;
        use atspi::zbus::zvariant::{ObjectPath, OwnedObjectPath};

        struct Web;
        #[zbus::interface(name = "org.a11y.atspi.Accessible")]
        impl Web {
            fn get_children(&self) -> Vec<(String, OwnedObjectPath)> {
                Vec::new()
            }
        }
        struct Root;
        #[zbus::interface(name = "org.a11y.atspi.Accessible")]
        impl Root {
            fn get_children(&self) -> Vec<(String, OwnedObjectPath)> {
                let path = |p: &str| OwnedObjectPath::try_from(p.to_string()).unwrap();
                vec![
                    (
                        "org.webkit.app-test".into(),
                        path("/org/a11y/webkit/accessible/root"),
                    ),
                    (String::new(), path("/org/a11y/atspi/null")),
                    ("org.gone.app".into(), path("/gone")),
                ]
            }
        }

        let mut daemon = Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--print-address=1"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("dbus-daemon runs the fake AT-SPI bus");
        let mut address = String::new();
        BufReader::new(daemon.stdout.take().unwrap())
            .read_line(&mut address)
            .unwrap();
        let address = address.trim().to_string();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let (typed_failed, children, web) = runtime.block_on(async {
            let builder = || zbus::connection::Builder::address(address.as_str()).unwrap();
            let web = builder()
                .name("org.webkit.app-test")
                .unwrap()
                .serve_at("/org/a11y/webkit/accessible/root", Web)
                .unwrap()
                .build()
                .await
                .unwrap();
            let app = builder()
                .serve_at("/org/a11y/atspi/accessible/root", Root)
                .unwrap()
                .build()
                .await
                .unwrap();
            let client = builder().build().await.unwrap();
            let app_name = app.unique_name().unwrap().to_string();
            let typed = atspi::proxy::accessible::AccessibleProxy::builder(&client)
                .destination(app_name.clone())
                .unwrap()
                .path("/org/a11y/atspi/accessible/root")
                .unwrap()
                .build()
                .await
                .unwrap();
            let typed_failed = typed.get_children().await.is_err();
            let parent = atspi::ObjectRef::new_owned(
                UniqueName::try_from(app_name).unwrap(),
                ObjectPath::try_from("/org/a11y/atspi/accessible/root").unwrap(),
            );
            let children = children_raw(&client, &parent).await.unwrap();
            (
                typed_failed,
                children,
                web.unique_name().unwrap().to_string(),
            )
        });
        let _ = daemon.kill();
        let _ = daemon.wait();
        assert!(typed_failed, "the typed reply refuses a well-known name");
        assert_eq!(
            children.len(),
            1,
            "the null child and the name without owner are left out"
        );
        assert_eq!(children[0].name().unwrap().as_str(), web);
        assert_eq!(
            children[0].path().as_str(),
            "/org/a11y/webkit/accessible/root"
        );
    }

    /// kwrite (Qt 6.8, KDE Plasma on the debian stand) died with SIGSEGV on
    /// `Properties.GetAll("org.a11y.atspi.Value")`, which a property-caching
    /// zbus proxy sends on its first property read. The value is read with
    /// one `Get`: the other properties of the interface are never asked.
    #[test]
    fn a_value_is_read_without_asking_for_every_property() {
        use std::io::{BufRead, BufReader};
        use std::process::{Command, Stdio};
        use std::sync::atomic::{AtomicUsize, Ordering};

        use atspi::zbus::names::UniqueName;
        use atspi::zbus::zvariant::ObjectPath;

        static OTHERS: AtomicUsize = AtomicUsize::new(0);
        struct Slider;
        #[zbus::interface(name = "org.a11y.atspi.Value")]
        impl Slider {
            #[zbus(property)]
            fn current_value(&self) -> f64 {
                4.5
            }
            #[zbus(property)]
            fn minimum_value(&self) -> f64 {
                OTHERS.fetch_add(1, Ordering::SeqCst);
                0.0
            }
            #[zbus(property)]
            fn maximum_value(&self) -> f64 {
                OTHERS.fetch_add(1, Ordering::SeqCst);
                10.0
            }
        }

        let mut daemon = Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--print-address=1"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("dbus-daemon runs the fake AT-SPI bus");
        let mut address = String::new();
        BufReader::new(daemon.stdout.take().unwrap())
            .read_line(&mut address)
            .unwrap();
        let address = address.trim().to_string();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let value = runtime.block_on(async {
            let builder = || zbus::connection::Builder::address(address.as_str()).unwrap();
            let app = builder()
                .serve_at("/org/a11y/atspi/accessible/7", Slider)
                .unwrap()
                .build()
                .await
                .unwrap();
            let client = builder().build().await.unwrap();
            let object = atspi::ObjectRef::new_owned(
                UniqueName::try_from(app.unique_name().unwrap().to_string()).unwrap(),
                ObjectPath::try_from("/org/a11y/atspi/accessible/7").unwrap(),
            );
            let obj = Obj {
                object,
                app: None,
                above: None,
            };
            let interfaces = atspi::InterfaceSet::new(Interface::Value);
            read_value(&client, &obj, &interfaces, Role::Slider).await
        });
        let _ = daemon.kill();
        let _ = daemon.wait();
        assert_eq!(value.as_deref(), Some("4.5"));
        assert_eq!(
            OTHERS.load(Ordering::SeqCst),
            0,
            "only CurrentValue is read (no GetAll)"
        );
    }

    fn obj(name: &'static str, path: &'static str) -> ObjectRefOwned {
        atspi::ObjectRef::new_owned(
            UniqueName::from_static_str_unchecked(name),
            ObjectPath::from_static_str_unchecked(path),
        )
    }

    #[test]
    fn key_is_bus_name_plus_path() {
        assert_eq!(
            Obj::key(&obj(":1.42", "/org/a11y/atspi/accessible/1/2")),
            ":1.42 /org/a11y/atspi/accessible/1/2"
        );
    }

    #[test]
    fn null_reference_has_no_handle() {
        let null = ObjectRefOwned::from(atspi::ObjectRef::Null);
        assert!(Obj::new(null, None).is_none());
    }

    #[test]
    fn handle_survives_the_round_trip() {
        let obj = Obj::new(obj(":1.7", "/a/b"), None).unwrap();
        let handle = obj.handle();
        let back = obj_of(&handle).unwrap();
        assert_eq!(back.object.path_as_str(), "/a/b");
        assert_eq!(back.object.name_as_str(), Some(":1.7"));
    }

    #[test]
    fn a_handle_without_data_is_stale() {
        let bare = guiro_core::Handle::opaque(":1.9 /gone");
        let err = obj_of(&bare).unwrap_err();
        assert_eq!(err.code, guiro_core::ErrorCode::Stale);
    }

    /// §1: a Wayland client has no screen coordinates, so `bounds` stays
    /// absent whatever it answered, while `window_bounds` carries the
    /// rectangle the toolkit does know.
    #[test]
    fn wayland_screen_extents_are_dropped() {
        assert_eq!(screen_bounds(Some((0, 0, 56, 40)), false), None);
        // GTK3's bridge answers with window coordinates, which look plausible
        // and are still not screen ones.
        assert_eq!(screen_bounds(Some((26, 23, 680, 37)), false), None);
        assert_eq!(
            sized(Some((0, 0, 56, 40))),
            Some(Bounds {
                x: 0,
                y: 0,
                w: 56,
                h: 40
            })
        );
    }

    #[test]
    fn x11_screen_extents_are_kept() {
        assert_eq!(
            screen_bounds(Some((0, 0, 800, 600)), true),
            Some(Bounds {
                x: 0,
                y: 0,
                w: 800,
                h: 600
            })
        );
        assert_eq!(
            screen_bounds(Some((173, 126, 1000, 580)), true),
            Some(Bounds {
                x: 173,
                y: 126,
                w: 1000,
                h: 580
            })
        );
    }

    /// gnome-calculator 48 under Cinnamon X11: button «7» answers `24,428` in
    /// its window; the window content starts at `173,126` on the screen.
    #[test]
    fn gtk4_window_extents_move_to_the_window_content() {
        let seven = sized(Some((24, 428, 70, 44)));
        assert_eq!(
            shifted(seven, Some((173, 126))),
            Some(Bounds {
                x: 197,
                y: 554,
                w: 70,
                h: 44
            })
        );
        assert_eq!(shifted(seven, None), None);
        assert_eq!(shifted(None, Some((173, 126))), None);
    }

    #[test]
    fn an_empty_rectangle_is_not_a_rectangle() {
        assert_eq!(screen_bounds(Some((10, 10, 0, 0)), true), None);
        assert_eq!(sized(Some((10, 10, 0, 0))), None);
    }

    /// `Application.ToolkitName`/`Version` as GTK 4.18, GTK 3.24 and Qt 5 answer.
    #[test]
    fn only_gtk4_is_recognised() {
        assert!(is_gtk4("GTK", "4.18.6"));
        assert!(!is_gtk4("GTK", "3.24.49"));
        assert!(!is_gtk4("Qt", "4.8.7"));
        assert!(!is_gtk4("GTK", ""));
    }

    #[test]
    fn empty_strings_are_omitted() {
        assert_eq!(kept(Some(String::new())), None);
        assert_eq!(kept(Some("7".to_owned())).as_deref(), Some("7"));
        assert_eq!(kept(None::<String>), None);
    }
}
