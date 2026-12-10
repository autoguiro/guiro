//! Reading one element: AT-SPI object → `hangui_core::Node` (§1).

use std::sync::Arc;

use atspi::proxy::accessible::{AccessibleProxy, ObjectRefExt};
use atspi::proxy::action::ActionProxy;
use atspi::proxy::application::ApplicationProxy;
use atspi::proxy::component::ComponentProxy;
use atspi::proxy::text::TextProxy;
use atspi::proxy::value::ValueProxy;
use atspi::zbus;
use atspi::{CoordType, Interface, ObjectRefOwned};
use hangui_core::{Bounds, Error, Node, Result, Role, Source};

use crate::bus::{Bus, Session, zbus_error};
use crate::map;

/// Which application an element belongs to: inherited downwards while the tree
/// is walked, so `app` and `pid` cost no extra D-Bus call per node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AppInfo {
    pub(crate) name: String,
    pub(crate) pid: u32,
    /// The application is an X11 client, so its `GetExtents(Screen)` answers
    /// are real screen coordinates (§1).
    pub(crate) screen_coords: bool,
}

/// The platform object behind a `Handle` (§8): AT-SPI is bus name + object
/// path, and both fit in the key, so the key alone identifies the element.
#[derive(Debug, Clone)]
pub(crate) struct Obj {
    pub(crate) object: ObjectRefOwned,
    pub(crate) app: Option<Arc<AppInfo>>,
}

impl Obj {
    pub(crate) fn new(object: ObjectRefOwned, app: Option<Arc<AppInfo>>) -> Option<Self> {
        if object.is_null() {
            return None;
        }
        Some(Self { object, app })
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
    pub(crate) fn handle(&self) -> hangui_core::Handle {
        hangui_core::Handle::with_data(Self::key(&self.object), Arc::new(self.clone()))
    }
}

/// Recovers the AT-SPI object from a handle. A handle that never came from
/// this provider (or an element that is gone) is `stale` (§6).
pub(crate) fn obj_of(handle: &hangui_core::Handle) -> Result<Obj> {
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
                match $ty::builder($conn)
                    .destination(destination)
                    .and_then(|builder| builder.path(path))
                {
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
    let states = map::states(state);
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
        node.bounds = screen_bounds(screen.ok(), screen_coords);
        node.window_bounds = sized(window.ok());
    }

    node.value = read_value(conn, obj, &interfaces, role).await;

    let mut native_actions: Vec<String> = Vec::new();
    if interfaces.contains(Interface::Action)
        && let Ok(action) = proxy!(ActionProxy, conn, obj)
        && let Ok(names) = action_names(&action).await
    {
        native_actions = names;
    }
    node.actions = map::actions(role, &states, interfaces, &native_actions);
    Ok(node)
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
pub(crate) async fn read_app(bus: &Bus, obj: Obj) -> Result<(hangui_core::Handle, Node)> {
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
    };
    let node = read(conn, &obj, bus.session()).await?;
    Ok((obj.handle(), node))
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
    let screen_coords = bus.has_screen_coords(pid) && !gtk4(conn, self_ref).await;
    AppInfo {
        name,
        pid,
        screen_coords,
    }
}

/// GTK4 does not know where its windows are, on X11 either: its
/// `GetExtents(Screen)` is `0,0` plus the size for every element (GTK 4.18
/// under XWayland, Debian 13), so its `bounds` are never screen coordinates.
/// The application object sits at the AT-SPI root path of the element's own
/// connection (GTK 4.18 answers `GetApplication` with the registry's root).
async fn gtk4(conn: &zbus::Connection, element: &ObjectRefOwned) -> bool {
    let Some(name) = element.name() else {
        return false;
    };
    let destination: zbus::names::BusName = name.clone().into();
    let Ok(builder) = ApplicationProxy::builder(conn)
        .destination(destination)
        .and_then(|builder| builder.path("/org/a11y/atspi/accessible/root"))
    else {
        return false;
    };
    let Ok(application) = builder.build().await else {
        return false;
    };
    let (toolkit, version) = tokio::join!(application.toolkit_name(), application.version());
    match (toolkit, version) {
        (Ok(toolkit), Ok(version)) => is_gtk4(&toolkit, &version),
        _ => false,
    }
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

/// `as_accessible_proxy` reports `AtspiError`, every interface call reports
/// `zbus::Error`; one mapping keeps both on the §6 codes.
pub(crate) fn atspi_error_to_zbus(err: atspi::AtspiError) -> zbus::Error {
    match err {
        atspi::AtspiError::IO(err) => zbus::Error::InputOutput(Arc::new(err)),
        atspi::AtspiError::Zbus(text) => zbus::Error::Failure(text),
        other => zbus::Error::Failure(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use atspi::zbus::names::UniqueName;
    use atspi::zbus::zvariant::ObjectPath;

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
        let bare = hangui_core::Handle::opaque(":1.9 /gone");
        let err = obj_of(&bare).unwrap_err();
        assert_eq!(err.code, hangui_core::ErrorCode::Stale);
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
