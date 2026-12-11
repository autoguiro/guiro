//! The accessibility bus: one current-thread tokio runtime, opened once per
//! process (D6 — the `Provider` trait stays synchronous).

use std::collections::HashSet;
use std::future::Future;
use std::sync::{Arc, OnceLock};

use atspi::zbus;
use atspi::{AccessibilityConnection, AtspiError};
use hangui_core::{Error, ErrorCode, Result};
use tokio::runtime::{Builder, Runtime};

/// What the session is: `XDG_SESSION_TYPE`, then `WAYLAND_DISPLAY`, then
/// `DISPLAY`; unknown counts as Wayland (platform-notes.md, «Координаты»).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Session {
    X11,
    Wayland,
    Unknown,
}

impl Session {
    pub(crate) fn detect() -> Self {
        match std::env::var("XDG_SESSION_TYPE") {
            Ok(value) if value.eq_ignore_ascii_case("x11") => return Self::X11,
            Ok(value) if value.eq_ignore_ascii_case("wayland") => return Self::Wayland,
            _ => {}
        }
        if std::env::var_os("WAYLAND_DISPLAY").is_some() {
            return Self::Wayland;
        }
        if std::env::var_os("DISPLAY").is_some() {
            return Self::X11;
        }
        Self::Unknown
    }
}

pub(crate) struct Bus {
    runtime: Runtime,
    connection: AccessibilityConnection,
    session: Session,
    x11_pids: OnceLock<Option<HashSet<u32>>>,
    pub(crate) events: crate::events::Events,
}

impl Bus {
    /// Connects to the session bus, asks `org.a11y.Bus` for the accessibility
    /// bus address and connects to it. Shared through an `Arc`: `doctor` runs
    /// its checks over the same connection the provider uses.
    pub(crate) fn connect() -> Result<Arc<Self>> {
        let runtime = Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|err| Error::internal(format!("cannot start the runtime: {err}")))?;
        let connection = runtime
            .block_on(AccessibilityConnection::new())
            .map_err(bus_error)?;
        Ok(Arc::new(Self {
            runtime,
            connection,
            session: Session::detect(),
            x11_pids: OnceLock::new(),
            events: crate::events::Events::new(),
        }))
    }

    pub(crate) fn connection(&self) -> &AccessibilityConnection {
        &self.connection
    }

    #[must_use]
    pub(crate) fn session(&self) -> Session {
        self.session
    }

    /// Whether a process can answer `GetExtents(Screen)` with real screen
    /// coordinates: only an X11 (or XWayland) client can (§1). Asked of the X
    /// server at most once per process.
    pub(crate) fn has_screen_coords(&self, pid: u32) -> bool {
        self.session == Session::X11
            || self
                .x11_pids
                .get_or_init(crate::x11::client_pids)
                .as_ref()
                .is_some_and(|pids| pids.contains(&pid))
    }

    /// Runs one request against the bus. Every AT-SPI call goes through here,
    /// so the runtime outlives all futures it polls.
    pub(crate) fn block_on<T>(&self, future: impl Future<Output = T>) -> T {
        self.runtime.block_on(future)
    }
}

/// No session bus, no accessibility bus: there is something to enable, so
/// this is `permission_denied` with a `fix` (§6, batch 02 task 6).
pub(crate) fn bus_error(err: AtspiError) -> Error {
    let detail = err.to_string();
    match err {
        AtspiError::IO(_) | AtspiError::Zbus(_) => Error::new(
            ErrorCode::PermissionDenied,
            format!("the accessibility bus is not reachable: {detail}"),
        )
        .with_fix(
            "run inside the graphical session of the same user; over SSH export \
             DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/$(id -u)/bus and start \
             at-spi2-core (org.a11y.Bus)",
        ),
        _ => Error::internal(format!("accessibility bus: {detail}")),
    }
}

/// Maps a failed AT-SPI call. A dead application or a gone element is `stale`
/// (§6), a missing interface or method is `unsupported` (D9); anything else
/// is `internal`, with the D-Bus text kept for debugging.
pub(crate) fn zbus_error(context: &str, err: zbus::Error) -> Error {
    match &err {
        zbus::Error::MethodError(name, message, _) => {
            let name = name.to_string();
            let text = message.as_deref().unwrap_or("");
            if name.contains("ServiceUnknown")
                || name.contains("UnknownObject")
                || name.contains("NoReply")
                || name.contains("Timeout")
                || name.contains("Disconnected")
            {
                Error::stale(format!("{context}: the element is gone ({name} {text})"))
            } else if name.contains("UnknownMethod")
                || name.contains("UnknownInterface")
                || name.contains("UnknownProperty")
                || name.contains("NotSupported")
            {
                Error::unsupported(format!("{context}: {name} {text}").trim().to_owned())
            } else {
                Error::internal(format!("{context}: {name} {text}"))
            }
        }
        zbus::Error::Connection(..) | zbus::Error::InputOutput(_) | zbus::Error::Handshake(_) => {
            bus_error(AtspiError::Zbus(err.to_string()))
        }
        _ => Error::internal(format!("{context}: {err}")),
    }
}
