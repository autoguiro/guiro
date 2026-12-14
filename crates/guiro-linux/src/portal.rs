//! The Wayland side of `via: input` and of screen capture: one portal session
//! that is both RemoteDesktop and ScreenCast (lumepeer ADR 0010), so pointer
//! coordinates and frames live in the same stream space (batch 06 task 3).
//!
//! Consent is asked once: `SelectDevices` carries `persist_mode = 2` and the
//! last `restore_token`, and every `Start` hands out a new single-use token
//! that is saved at once in `$XDG_STATE_HOME/guiro/portal-token-<desktop>` (ADR 0160;
//! one per desktop, because each desktop's portal refuses another's token).

use std::path::PathBuf;
use std::time::Duration;

use ashpd::desktop::remote_desktop::{
    DeviceType, KeyState, NotifyKeyboardKeycodeOptions, NotifyKeyboardKeysymOptions,
    NotifyPointerButtonOptions, NotifyPointerMotionAbsoluteOptions, NotifyPointerMotionOptions,
    RemoteDesktop, SelectDevicesOptions, StartOptions,
};
use ashpd::desktop::screencast::{CursorMode, Screencast, SelectSourcesOptions, SourceType};
use ashpd::desktop::{PersistMode, Session};
use guiro_core::{Chord, Error, ErrorCode, Image, MouseButton, Result};
use tokio::runtime::{Builder, Runtime};

use crate::keysym;
use crate::pipewire::Live;
use crate::scale;

/// How long `Start` may wait for the person to answer the consent dialog.
const CONSENT_TIMEOUT: Duration = Duration::from_secs(120);
/// evdev pointer buttons (`BTN_LEFT` …).
const BTN_LEFT: i32 = 0x110;
const BTN_RIGHT: i32 = 0x111;
const BTN_MIDDLE: i32 = 0x112;

/// One granted monitor stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Stream {
    pub(crate) node: u32,
    pub(crate) x: i32,
    pub(crate) y: i32,
    pub(crate) width: i32,
    pub(crate) height: i32,
}

pub(crate) struct Portal {
    runtime: Runtime,
    remote: RemoteDesktop,
    screencast: Screencast,
    session: Session<RemoteDesktop>,
    streams: Vec<Stream>,
    keyboard: bool,
    pointer: bool,
}

impl Portal {
    /// Creates the session and starts it: the first time a dialog asks the
    /// person, afterwards the saved token answers.
    ///
    /// # Errors
    /// `unsupported` when the desktop has no RemoteDesktop/ScreenCast portal,
    /// `permission_denied` when the dialog was declined, `timeout` when no
    /// one answered it.
    pub(crate) fn open() -> Result<Self> {
        let runtime = Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|err| Error::internal(format!("cannot start the runtime: {err}")))?;
        // A restore token is spent by the session that reads it: two guiro
        // processes starting at once (a recording and a click) would leave
        // the second one to the consent dialog.
        let turn = token_lock();
        let (remote, screencast, session, streams, devices) = runtime.block_on(start())?;
        drop(turn);
        Ok(Self {
            runtime,
            remote,
            screencast,
            session,
            streams,
            keyboard: devices.contains(DeviceType::Keyboard),
            pointer: devices.contains(DeviceType::Pointer),
        })
    }

    pub(crate) fn click(&self, x: i32, y: i32, button: MouseButton, count: u32) -> Result<()> {
        if !self.pointer {
            return Err(not_granted("the pointer"));
        }
        let (at, sx, sy) = to_stream(&self.streams, x, y)?;
        // The portal takes stream pixels, which are not screen units on a
        // scaled monitor.
        let ((ax, ay), (dx, dy)) = reach(at, sx, sy, scale::stream(at.x, at.y));
        let code = match button {
            MouseButton::Left => BTN_LEFT,
            MouseButton::Right => BTN_RIGHT,
            MouseButton::Middle => BTN_MIDDLE,
        };
        self.runtime.block_on(async {
            self.remote
                .notify_pointer_motion_absolute(
                    &self.session,
                    at.node,
                    ax,
                    ay,
                    NotifyPointerMotionAbsoluteOptions::default(),
                )
                .await
                .map_err(call_error)?;
            if dx != 0.0 || dy != 0.0 {
                self.remote
                    .notify_pointer_motion(
                        &self.session,
                        dx,
                        dy,
                        NotifyPointerMotionOptions::default(),
                    )
                    .await
                    .map_err(call_error)?;
            }
            for _ in 0..count.max(1) {
                for state in [KeyState::Pressed, KeyState::Released] {
                    self.remote
                        .notify_pointer_button(
                            &self.session,
                            code,
                            state,
                            NotifyPointerButtonOptions::default(),
                        )
                        .await
                        .map_err(call_error)?;
                }
            }
            Ok(())
        })
    }

    pub(crate) fn chord(&self, chord: &Chord) -> Result<()> {
        if !self.keyboard {
            return Err(not_granted("the keyboard"));
        }
        let codes: Vec<i32> = chord
            .modifiers
            .iter()
            .chain(std::iter::once(&chord.key))
            .map(|code| i32::from(*code))
            .collect();
        self.runtime.block_on(async {
            for code in &codes {
                self.keycode(*code, KeyState::Pressed).await?;
            }
            for code in codes.iter().rev() {
                self.keycode(*code, KeyState::Released).await?;
            }
            Ok(())
        })
    }

    /// Types by keysym: the compositor finds the key on the active layout.
    pub(crate) fn type_text(&self, text: &str) -> Result<()> {
        if !self.keyboard {
            return Err(not_granted("the keyboard"));
        }
        self.runtime.block_on(async {
            for c in text.chars() {
                let sym = i32::try_from(keysym::from_char(c)).unwrap_or(0);
                for state in [KeyState::Pressed, KeyState::Released] {
                    self.remote
                        .notify_keyboard_keysym(
                            &self.session,
                            sym,
                            state,
                            NotifyKeyboardKeysymOptions::default(),
                        )
                        .await
                        .map_err(call_error)?;
                }
            }
            Ok(())
        })
    }

    async fn keycode(&self, code: i32, state: KeyState) -> Result<()> {
        self.remote
            .notify_keyboard_keycode(
                &self.session,
                code,
                state,
                NotifyKeyboardKeycodeOptions::default(),
            )
            .await
            .map_err(call_error)
    }

    /// One frame of the first granted monitor, with the stream's position so
    /// the caller can place it.
    pub(crate) fn frame(&self) -> Result<(Stream, Image)> {
        let (stream, mut live) = self.live()?;
        let image = live.frame(Duration::from_secs(5))?;
        Ok((stream, logical(stream, image)?))
    }

    /// The first granted monitor as a PipeWire stream, which a recording
    /// keeps open. The session (`self`) must outlive it.
    pub(crate) fn live(&self) -> Result<(Stream, Live)> {
        let stream = *self.streams.first().ok_or_else(|| {
            Error::unsupported("the portal granted no monitor to capture")
                .with_fix("run again and choose a monitor in the dialog")
        })?;
        let fd = self
            .runtime
            .block_on(self.screencast.open_pipe_wire_remote(
                &self.session,
                ashpd::desktop::screencast::OpenPipeWireRemoteOptions::default(),
            ))
            .map_err(call_error)?;
        Ok((stream, Live::connect(Some(fd), stream.node)?))
    }
}

/// A monitor's picture at the size of its screen coordinates. A scaled GNOME
/// streams physical pixels while the stream's size, accessibility `bounds`
/// and input marks are logical (measured at 200 %, batch 25).
pub(crate) fn logical(stream: Stream, image: Image) -> Result<Image> {
    match (u32::try_from(stream.width), u32::try_from(stream.height)) {
        (Ok(width), Ok(height))
            if width > 0 && height > 0 && (width < image.width || height < image.height) =>
        {
            image.shrink(width, height)
        }
        _ => Ok(image),
    }
}

impl Drop for Portal {
    fn drop(&mut self) {
        let _ = self.runtime.block_on(self.session.close());
    }
}

type Started = (
    RemoteDesktop,
    Screencast,
    Session<RemoteDesktop>,
    Vec<Stream>,
    ashpd::enumflags2::BitFlags<DeviceType>,
);

async fn start() -> Result<Started> {
    // A connection of its own: zbus reads it on this runtime, which lives
    // as long as the session (lumepeer ADR 0159).
    let connection = ashpd::zbus::Connection::session().await.map_err(|err| {
        // No session bus means no portal either: `unsupported`, so the
        // caller may still fall back to XTest.
        Error::unsupported(format!("no session bus to reach the portal: {err}"))
            .with_fix("export DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/$(id -u)/bus")
    })?;
    let remote = RemoteDesktop::with_connection(connection.clone())
        .await
        .map_err(portal_error)?;
    let screencast = Screencast::with_connection(connection)
        .await
        .map_err(portal_error)?;
    let token = read_token();

    #[allow(
        clippy::default_trait_access,
        reason = "ashpd keeps CreateSessionOptions private"
    )]
    let session = remote
        .create_session(Default::default())
        .await
        .map_err(portal_error)?;
    let answer = async {
        // SelectDevices before SelectSources; only SelectDevices persists on
        // a combined session ("Remote desktop sessions cannot persist").
        remote
            .select_devices(
                &session,
                SelectDevicesOptions::default()
                    .set_devices(DeviceType::Keyboard | DeviceType::Pointer)
                    .set_persist_mode(PersistMode::ExplicitlyRevoked)
                    .set_restore_token(token.as_deref()),
            )
            .await
            .map_err(portal_error)?;
        screencast
            .select_sources(
                &session,
                SelectSourcesOptions::default()
                    .set_cursor_mode(CursorMode::Hidden)
                    .set_sources(ashpd::enumflags2::BitFlags::from(SourceType::Monitor))
                    .set_multiple(false)
                    .set_persist_mode(PersistMode::DoNot),
            )
            .await
            .map_err(portal_error)?;
        if token.is_none() {
            eprintln!(
                "guiro: asking for remote-desktop access; answer the dialog on the screen \
                 (asked once, the answer is remembered)"
            );
        }
        // `start` returns once the portal answered: with the dialog, when
        // the person did; with a token, at once.
        let request = tokio::time::timeout(
            CONSENT_TIMEOUT,
            remote.start(&session, None, StartOptions::default()),
        )
        .await
        .map_err(|_| {
            Error::new(
                ErrorCode::Timeout,
                "nobody answered the remote-desktop dialog in 120 s",
            )
        })?
        .map_err(portal_error)?;
        let response = request.response().map_err(portal_error)?;
        Ok::<_, Error>(response)
    }
    .await;
    let response = match answer {
        Ok(response) => response,
        Err(err) => {
            let _ = session.close().await;
            return Err(err);
        }
    };
    if let Some(token) = response.restore_token() {
        save_token(token);
    }
    let streams = response
        .streams()
        .iter()
        .map(|stream| {
            let (x, y) = stream.position().unwrap_or((0, 0));
            let (width, height) = stream.size().unwrap_or((0, 0));
            Stream {
                node: stream.pipe_wire_node_id(),
                x,
                y,
                width,
                height,
            }
        })
        .collect();
    let devices = response.devices();
    Ok((remote, screencast, session, streams, devices))
}

/// Screen coordinates to (stream, offset in the stream), still in screen
/// units. A monitor's stream starts at its `position` (unverified on a GNOME
/// with several monitors).
pub(crate) fn to_stream(streams: &[Stream], x: i32, y: i32) -> Result<(Stream, f64, f64)> {
    let inside = streams.iter().find(|stream| {
        stream.width > 0
            && stream.height > 0
            && x >= stream.x
            && y >= stream.y
            && x < stream.x + stream.width
            && y < stream.y + stream.height
    });
    let stream = match (inside, streams) {
        (Some(stream), _) => stream,
        // No size from the portal: the one stream is the screen.
        (None, [only]) if only.width <= 0 => only,
        (None, []) => {
            return Err(
                Error::unsupported("the portal granted no monitor to point at")
                    .with_fix("run again and choose a monitor in the dialog"),
            );
        }
        (None, _) => {
            return Err(Error::not_found(format!(
                "{x},{y} is not on the monitor shared through the portal"
            ))
            .with_fix("revoke the remote-desktop grant and choose the monitor the window is on"));
        }
    };
    Ok((*stream, f64::from(x - stream.x), f64::from(y - stream.y)))
}

/// The absolute position to ask for, in stream pixels, and the movement left
/// from there, in screen units, to reach a point of a stream.
///
/// xdg-desktop-portal refuses a position beyond the stream's size, which it
/// has in screen units, while Mutter reads stream pixels: on a scaled monitor
/// only the top-left part can be named. Relative motion covers the rest.
fn reach(at: Stream, x: f64, y: f64, scale: f64) -> ((f64, f64), (f64, f64)) {
    let axis = |offset: f64, size: i32| {
        let wanted = offset * scale;
        if size <= 0 || wanted < f64::from(size) {
            (wanted, 0.0)
        } else {
            let named = f64::from(size - 1);
            (named, offset - named / scale)
        }
    };
    let (ax, dx) = axis(x, at.width);
    let (ay, dy) = axis(y, at.height);
    ((ax, ay), (dx, dy))
}

fn not_granted(what: &str) -> Error {
    Error::new(
        ErrorCode::PermissionDenied,
        format!("the remote-desktop grant does not include {what}"),
    )
    .with_fix(format!(
        "delete {} and run again to be asked anew",
        token_path().map_or_else(
            || "the saved portal token".to_owned(),
            |p| p.display().to_string()
        )
    ))
}

/// A dismissed dialog is the person declining; a desktop without the portal
/// is that desktop's limit (ADR 0166).
fn portal_error(err: ashpd::Error) -> Error {
    match &err {
        ashpd::Error::Response(ashpd::desktop::ResponseError::Cancelled) => Error::new(
            ErrorCode::PermissionDenied,
            "the remote-desktop dialog was declined",
        )
        .with_fix("run again and allow access in the dialog"),
        ashpd::Error::PortalNotFound(_) => no_portal(&err),
        _ if service_unknown(&err) => no_portal(&err),
        _ => Error::internal(format!("the desktop portal failed: {err}")),
    }
}

fn no_portal(err: &ashpd::Error) -> Error {
    Error::unsupported(format!(
        "this desktop has no RemoteDesktop/ScreenCast portal ({err})"
    ))
    .with_fix(
        "Wayland input and capture need xdg-desktop-portal with a GNOME (≥ 45) or KDE (≥ 6) \
         backend; on Cinnamon log into the X11 session",
    )
}

fn service_unknown(err: &ashpd::Error) -> bool {
    use ashpd::zbus;
    let (ashpd::Error::Zbus(inner) | ashpd::Error::Portal(ashpd::PortalError::ZBus(inner))) = err
    else {
        return false;
    };
    match inner {
        zbus::Error::MethodError(name, _, _) => {
            matches!(
                name.as_str(),
                "org.freedesktop.DBus.Error.ServiceUnknown"
                    | "org.freedesktop.DBus.Error.UnknownMethod"
                    | "org.freedesktop.DBus.Error.UnknownInterface"
            )
        }
        zbus::Error::FDO(fdo) => matches!(
            **fdo,
            zbus::fdo::Error::ServiceUnknown(_)
                | zbus::fdo::Error::UnknownMethod(_)
                | zbus::fdo::Error::UnknownInterface(_)
        ),
        _ => false,
    }
}

fn call_error(err: ashpd::Error) -> Error {
    portal_error(err)
}

/// Held while a session starts, from reading the token to saving the next
/// one. Without a state directory there is no token to protect.
fn token_lock() -> Option<std::fs::File> {
    let dir = state_dir()?;
    std::fs::create_dir_all(&dir).ok()?;
    let file = std::fs::File::create(dir.join("portal-token.lock")).ok()?;
    file.lock().ok()?;
    Some(file)
}

/// Whether the session bus offers a ScreenCast portal that shares monitors,
/// for `doctor`; nothing is asked of the person.
pub(crate) fn screencast_probe() -> Result<()> {
    let runtime = Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|err| Error::internal(format!("cannot start the runtime: {err}")))?;
    runtime.block_on(async {
        let connection = ashpd::zbus::Connection::session()
            .await
            .map_err(|err| Error::internal(format!("no session bus: {err}")))?;
        let screencast = Screencast::with_connection(connection)
            .await
            .map_err(portal_error)?;
        let sources = screencast
            .available_source_types()
            .await
            .map_err(portal_error)?;
        if sources.contains(SourceType::Monitor) {
            Ok(())
        } else {
            Err(Error::unsupported(
                "the ScreenCast portal shares no monitor",
            ))
        }
    })
}

/// `$XDG_STATE_HOME/guiro/portal-token-<desktop>`, else
/// `~/.local/state/guiro/…`. One per desktop: each desktop's portal backend
/// issues its own restore tokens and refuses another's, so with one shared
/// file the first input in GNOME after a KDE Plasma session asked again
/// (debian, 2026-12-13: the token GNOME was handed had been written by
/// xdg-desktop-portal-kde).
pub(crate) fn token_path() -> Option<PathBuf> {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").ok();
    Some(state_dir()?.join(token_file(desktop.as_deref())))
}

/// The one file guiro 0.2.2 and older kept for every desktop.
pub(crate) fn shared_token_path() -> Option<PathBuf> {
    Some(state_dir()?.join("portal-token"))
}

fn state_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_STATE_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state"))
        })?;
    Some(base.join("guiro"))
}

/// `portal-token-gnome` for `XDG_CURRENT_DESKTOP=GNOME` (the first entry of
/// a list such as `ubuntu:GNOME`), `portal-token` without a desktop name.
fn token_file(desktop: Option<&str>) -> String {
    let name: String = desktop
        .unwrap_or_default()
        .split(':')
        .next()
        .unwrap_or_default()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect::<String>()
        .to_ascii_lowercase();
    if name.is_empty() {
        "portal-token".to_owned()
    } else {
        format!("portal-token-{name}")
    }
}

/// This desktop's token, else the shared file of guiro 0.2.2 and older (a
/// token of another desktop is only refused: the dialog appears, as it would
/// without one).
pub(crate) fn read_token() -> Option<String> {
    [token_path()?, shared_token_path()?]
        .iter()
        .find_map(|path| {
            let text = std::fs::read_to_string(path).ok()?;
            let token = text.trim();
            (!token.is_empty()).then(|| token.to_owned())
        })
}

/// Saved right after `Start`: the old token is already spent. Owner-only.
fn save_token(token: &str) {
    use std::io::Write as _;
    use std::os::unix::fs::OpenOptionsExt as _;
    let Some(path) = token_path() else {
        return;
    };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&path);
    match file.and_then(|mut file| file.write_all(token.as_bytes())) {
        Ok(()) => {}
        Err(err) => eprintln!(
            "guiro: cannot save the portal token to {}: {err}; the dialog will be shown again",
            path.display()
        ),
    }
}

/// Whether the session bus offers the RemoteDesktop portal, and its version
/// (persistence needs version 2, xdg-desktop-portal ≥ 1.17), for `doctor`.
pub(crate) fn probe() -> Result<u32> {
    let runtime = Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|err| Error::internal(format!("cannot start the runtime: {err}")))?;
    runtime.block_on(async {
        let connection = ashpd::zbus::Connection::session()
            .await
            .map_err(|err| Error::internal(format!("no session bus: {err}")))?;
        let remote = RemoteDesktop::with_connection(connection)
            .await
            .map_err(portal_error)?;
        // The proxy is created lazily; reading a property proves the
        // interface is really there.
        remote
            .available_device_types()
            .await
            .map_err(portal_error)?;
        Ok(remote.version())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stream(node: u32, x: i32, width: i32) -> Stream {
        Stream {
            node,
            x,
            y: 0,
            width,
            height: 1080,
        }
    }

    #[test]
    fn points_map_into_the_stream_that_contains_them() {
        let streams = [stream(40, 0, 1920), stream(41, 1920, 2560)];
        assert_eq!(
            to_stream(&streams, 100, 50).unwrap(),
            (streams[0], 100.0, 50.0)
        );
        assert_eq!(
            to_stream(&streams, 2000, 50).unwrap(),
            (streams[1], 80.0, 50.0)
        );
        let err = to_stream(&streams, 9000, 50).unwrap_err();
        assert_eq!(err.code, ErrorCode::NotFound);
        // A stream without a size is the whole screen.
        let unsized_stream = stream(7, 0, 0);
        assert_eq!(
            to_stream(&[unsized_stream], 5, 6).unwrap(),
            (unsized_stream, 5.0, 6.0)
        );
        assert!(to_stream(&[], 1, 1).is_err());
    }

    #[test]
    fn a_point_the_portal_refuses_is_reached_by_relative_motion() {
        // 1718x920 pixels at 200 %: a stream of 859x460 screen units.
        let at = Stream {
            height: 460,
            ..stream(1, 0, 859)
        };
        // Unscaled, every point of the stream can be named.
        assert_eq!(reach(at, 858.0, 459.0, 1.0), ((858.0, 459.0), (0.0, 0.0)));
        assert_eq!(reach(at, 400.0, 200.0, 2.0), ((800.0, 400.0), (0.0, 0.0)));
        // Each axis on its own: the last nameable pixel, then the rest.
        assert_eq!(reach(at, 600.0, 100.0, 2.0), ((858.0, 200.0), (171.0, 0.0)));
        assert_eq!(
            reach(at, 700.0, 300.0, 2.0),
            ((858.0, 459.0), (271.0, 70.5))
        );
        // No size from the portal: nothing to refuse by.
        assert_eq!(reach(stream(7, 0, 0), 5.0, 6.0, 2.0).0.0, 10.0);
    }

    #[test]
    fn the_token_lives_in_the_state_directory() {
        let path = token_path().unwrap();
        assert!(
            path.parent().unwrap().ends_with("guiro"),
            "{}",
            path.display()
        );
        assert!(shared_token_path().unwrap().ends_with("guiro/portal-token"));
    }

    /// GNOME refused the token xdg-desktop-portal-kde had handed out.
    #[test]
    fn every_desktop_keeps_its_own_token() {
        assert_eq!(token_file(Some("GNOME")), "portal-token-gnome");
        assert_eq!(token_file(Some("KDE")), "portal-token-kde");
        assert_eq!(token_file(Some("ubuntu:GNOME")), "portal-token-ubuntu");
        assert_eq!(token_file(Some("X-Cinnamon")), "portal-token-x-cinnamon");
        assert_eq!(token_file(Some("../a b")), "portal-token-ab");
        assert_eq!(token_file(Some("")), "portal-token");
        assert_eq!(token_file(None), "portal-token");
    }
}
