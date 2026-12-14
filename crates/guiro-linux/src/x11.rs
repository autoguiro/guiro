//! X11 top-level windows, for the `doctor` check «the window is there, the
//! accessibility tree is not». libxcb is loaded at runtime (`dl-libxcb`), so
//! a machine without X11 simply gets `None` (D18). Points go in and come out
//! in screen coordinates (`scale`).

use x11rb::connection::Connection;
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ClientMessageEvent, ConnectionExt as _, EventMask, Window,
};
use x11rb::rust_connection::RustConnection;

use crate::scale;

pub(crate) struct XWindow {
    pub(crate) id: Window,
    pub(crate) pid: u32,
    pub(crate) name: String,
    pub(crate) class: String,
}

/// Top-level windows of the display in `$DISPLAY`. `None` when there is no X
/// server or no libxcb to talk to it with.
pub(crate) fn windows() -> Option<Vec<XWindow>> {
    let (connection, screen) = RustConnection::connect(None).ok()?;
    let root = connection.setup().roots.get(screen)?.root;
    let pid_atom = intern(&connection, b"_NET_WM_PID")?;
    let wm_name = intern(&connection, b"_NET_WM_NAME");

    // Rootless XWayland may publish no `_NET_CLIENT_LIST` (WSLg). Its window
    // manager (Weston's xwm) still reparents clients into frames, so the
    // children of the root are frames and GTK's 10x10 leader window, not the
    // clients: the client is the window carrying `WM_STATE` (ICCCM) under a
    // root child — measured in batch 06, where the leader made `GetImage`
    // fail with BadMatch.
    let mut ids = intern(&connection, b"_NET_CLIENT_LIST")
        .map(|atom| window_list(&connection, root, atom))
        .unwrap_or_default();
    if ids.is_empty() {
        let wm_state = intern(&connection, b"WM_STATE");
        let top = connection.query_tree(root).ok()?.reply().ok()?.children;
        ids = top
            .into_iter()
            .map(|window| {
                wm_state
                    .and_then(|atom| managed(&connection, window, atom, 2))
                    .unwrap_or(window)
            })
            .collect();
    }

    let own = std::process::id();
    let mut out = Vec::new();
    for id in ids {
        // No map-state filter: under XWayland the client window stays
        // `IsUnMapped` while the compositor shows it (measured on WSLg), and
        // `_NET_WM_PID` alone already excludes the compositor's own windows.
        if id == root {
            continue;
        }
        let Some(pid) = cardinal(&connection, id, pid_atom) else {
            continue;
        };
        if pid == own {
            continue;
        }
        let name = wm_name
            .and_then(|atom| text(&connection, id, atom))
            .or_else(|| text(&connection, id, Atom::from(AtomEnum::WM_NAME)))
            .unwrap_or_default();
        out.push(XWindow {
            id,
            pid,
            name,
            class: wm_class(&connection, id),
        });
    }
    Some(out)
}

/// Pids that own a top-level X11 window. Only those processes know where on/// screen their windows are: a native Wayland client is never told its
/// position, so the `GetExtents(Screen)` it answers with is window-relative
/// and must not be published as `bounds` (§1). GTK4 answers `0,0` (batch 00);
/// GTK3 answers window coordinates — both are wrong as screen coordinates.
///
/// An XWayland client counts as X11: its coordinates live in the X coordinate
/// space, the same one `inspect --at` and a click address (batch 03).
pub(crate) fn client_pids() -> Option<std::collections::HashSet<u32>> {
    Some(windows()?.into_iter().map(|window| window.pid).collect())
}

/// Widths of the content of the top-level windows of `pid`, in X11 pixels:
/// without the client-side shadow, which is not part of what AT-SPI measures.
pub(crate) fn window_widths(pid: u32) -> Vec<i32> {
    let Ok((connection, _)) = RustConnection::connect(None) else {
        return Vec::new();
    };
    windows()
        .unwrap_or_default()
        .into_iter()
        .filter(|window| window.pid == pid)
        .filter_map(|window| {
            let geometry = connection.get_geometry(window.id).ok()?.reply().ok()?;
            let [left, right, ..] = frame_extents(&connection, window.id).unwrap_or_default();
            let shadow = i32::try_from(left.saturating_add(right)).ok()?;
            Some(i32::from(geometry.width) - shadow)
        })
        .filter(|width| *width > 1)
        .collect()
}

/// Where the content of the only window of `pid` starts on the screen. GTK4 answers `GetExtents(Screen)` with `0,0` on X11 too, but
/// its `GetExtents(Window)` is right and counts from the window's content —
/// inside the client-side shadow that `_GTK_FRAME_EXTENTS` declares (measured:
/// gnome-calculator 48 under Cinnamon X11, button «7» at `24,428` in its
/// window). `None` when the process has no window or several: an element's
/// window coordinates do not say which of them it is in.
pub(crate) fn content_origin(pid: u32) -> Option<(i32, i32)> {
    let (connection, screen) = RustConnection::connect(None).ok()?;
    let root = connection.setup().roots.get(screen)?.root;
    let mut placed = windows()?
        .into_iter()
        .filter(|window| window.pid == pid)
        .filter_map(|window| {
            let geometry = connection.get_geometry(window.id).ok()?.reply().ok()?;
            // GTK gives its 1x1 client-leader window a `_NET_WM_PID` too.
            (geometry.width > 1 && geometry.height > 1).then_some(window.id)
        });
    let window = placed.next()?;
    if placed.next().is_some() {
        return None;
    }
    let origin = connection
        .translate_coordinates(window, root, 0, 0)
        .ok()?
        .reply()
        .ok()?;
    let [left, _, top, _] = frame_extents(&connection, window).unwrap_or_default();
    let factor = scale::x11();
    Some((
        (i32::from(origin.dst_x) + i32::try_from(left).ok()?).div_euclid(factor),
        (i32::from(origin.dst_y) + i32::try_from(top).ok()?).div_euclid(factor),
    ))
}

/// `_GTK_FRAME_EXTENTS` of a window: the client-side shadow around its
/// content, `[left, right, top, bottom]`. Absent on windows without one.
pub(crate) fn frame_extents(connection: &RustConnection, window: Window) -> Option<[u32; 4]> {
    let atom = intern(connection, b"_GTK_FRAME_EXTENTS")?;
    let reply = connection
        .get_property(false, window, atom, Atom::from(AtomEnum::CARDINAL), 0, 4)
        .ok()?
        .reply()
        .ok()?;
    let values: Vec<u32> = reply.value32()?.collect();
    <[u32; 4]>::try_from(values).ok()
}

/// Where the pointer is (`QueryPointer` on the root window). `watch --hover`
/// polls this five times a second (batch 03 task 5).
pub(crate) fn pointer() -> Option<(i32, i32)> {
    let (connection, screen) = RustConnection::connect(None).ok()?;
    let root = connection.setup().roots.get(screen)?.root;
    let reply = connection.query_pointer(root).ok()?.reply().ok()?;
    let factor = scale::x11();
    Some((
        i32::from(reply.root_x).div_euclid(factor),
        i32::from(reply.root_y).div_euclid(factor),
    ))
}

/// The owner of the active window, if a window manager publishes
/// `_NET_ACTIVE_WINDOW`: where a focus search should look first.
pub(crate) fn active_window_pid() -> Option<u32> {
    let (connection, screen) = RustConnection::connect(None).ok()?;
    let root = connection.setup().roots.get(screen)?.root;
    let active = intern(&connection, b"_NET_ACTIVE_WINDOW")?;
    let window = window_list(&connection, root, active).first().copied()?;
    let pid = intern(&connection, b"_NET_WM_PID")?;
    cardinal(&connection, window, pid)
}

/// For each process with a window under the screen point `x,y`: the height of
/// its highest such window in `_NET_CLIENT_LIST_STACKING` (0 is the bottom).
/// A pid alone is not enough: plasmashell owns both the desktop, the lowest
/// window, and the panel, one of the highest, so only the windows that
/// contain the point count. `None` without a window manager that publishes
/// the stacking order.
pub(crate) fn stacking_at(x: i32, y: i32) -> Option<std::collections::HashMap<u32, usize>> {
    let (connection, screen) = RustConnection::connect(None).ok()?;
    let root = connection.setup().roots.get(screen)?.root;
    let stacking = intern(&connection, b"_NET_CLIENT_LIST_STACKING")?;
    let pid_atom = intern(&connection, b"_NET_WM_PID")?;
    let factor = scale::x11();
    let (x, y) = (x * factor, y * factor);
    let windows = window_list(&connection, root, stacking);
    if windows.is_empty() {
        return None;
    }
    let mut heights = std::collections::HashMap::new();
    for (height, window) in windows.into_iter().enumerate() {
        let Some(geometry) = connection
            .get_geometry(window)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
        else {
            continue;
        };
        let Some(origin) = connection
            .translate_coordinates(window, root, 0, 0)
            .ok()
            .and_then(|cookie| cookie.reply().ok())
        else {
            continue;
        };
        let (left, top) = (i32::from(origin.dst_x), i32::from(origin.dst_y));
        let inside = x >= left
            && y >= top
            && x < left + i32::from(geometry.width)
            && y < top + i32::from(geometry.height);
        if !inside {
            continue;
        }
        if let Some(pid) = cardinal(&connection, window, pid_atom) {
            heights.insert(pid, height);
        }
    }
    Some(heights)
}

/// Before input lands at the screen point `x,y` on an element of `pid`: asks
/// the window manager to activate the process's highest window at that point
/// (`_NET_ACTIVE_WINDOW`, source 2 like a pager), waits up to a second, and
/// says whether the point is now that window's. Without this a click on a
/// covered window landed on the window over it and was reported `ok`
/// (GNOME 48 on Wayland: a gnome-calculator under a KWrite dialog, 2026-12-13).
///
/// On an X11 session the stacking order decides; under XWayland native
/// Wayland windows are not in it, so the window has to be the active one
/// (the compositor raises the focused window).
///
/// `None`: nothing to decide — no X server, a window manager without
/// `_NET_ACTIVE_WINDOW` and `_NET_CLIENT_LIST_STACKING` (Weston's xwm), or no
/// X11 window of `pid` at the point.
pub(crate) fn raise_at(pid: u32, x: i32, y: i32, x11_session: bool) -> Option<bool> {
    let (connection, screen) = RustConnection::connect(None).ok()?;
    let root = connection.setup().roots.get(screen)?.root;
    let active = intern(&connection, b"_NET_ACTIVE_WINDOW")?;
    let stacking = intern(&connection, b"_NET_CLIENT_LIST_STACKING")?;
    let pid_atom = intern(&connection, b"_NET_WM_PID")?;
    let factor = scale::x11();
    let (x, y) = (x * factor, y * factor);
    let at_point = || -> Vec<(Window, u32)> {
        window_list(&connection, root, stacking)
            .into_iter()
            .filter(|&window| contains(&connection, root, window, x, y))
            .map(|window| (window, cardinal(&connection, window, pid_atom).unwrap_or(0)))
            .collect()
    };
    let target = top_of(&at_point(), Some(pid))?;
    let is_active = || window_list(&connection, root, active).first() == Some(&target);
    if !is_active() {
        let event = ClientMessageEvent::new(32, target, active, [2, 0, 0, 0, 0]);
        let mask = EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY;
        connection.send_event(false, root, mask, event).ok()?;
        connection.flush().ok()?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(1000);
        while !is_active() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        // Let the toolkit see the focus before the input arrives.
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    Some(if x11_session {
        top_of(&at_point(), None) == Some(target)
    } else {
        is_active()
    })
}

/// The highest of the windows at a point (stacking order, bottom first),
/// or the highest one of `pid`.
fn top_of(at_point: &[(Window, u32)], pid: Option<u32>) -> Option<Window> {
    at_point
        .iter()
        .rev()
        .find(|(_, owner)| pid.is_none_or(|pid| *owner == pid))
        .map(|(window, _)| *window)
}

/// Whether a (larger than 1x1) window covers the root point `x,y`.
fn contains(connection: &RustConnection, root: Window, window: Window, x: i32, y: i32) -> bool {
    let Some(geometry) = connection
        .get_geometry(window)
        .ok()
        .and_then(|cookie| cookie.reply().ok())
    else {
        return false;
    };
    let Some(origin) = connection
        .translate_coordinates(window, root, 0, 0)
        .ok()
        .and_then(|cookie| cookie.reply().ok())
    else {
        return false;
    };
    let (left, top) = (i32::from(origin.dst_x), i32::from(origin.dst_y));
    let (w, h) = (i32::from(geometry.width), i32::from(geometry.height));
    w > 1 && h > 1 && x >= left && y >= top && x < left + w && y < top + h
}

/// The window at or below `window` (at most `depth` levels) that the window
/// manager marked with `WM_STATE`: the client inside a frame.
fn managed(connection: &RustConnection, window: Window, atom: Atom, depth: u8) -> Option<Window> {
    let has = connection
        .get_property(false, window, atom, Atom::from(0u32), 0, 0)
        .ok()?
        .reply()
        .ok()?
        .type_
        != Atom::from(AtomEnum::NONE);
    if has {
        return Some(window);
    }
    if depth == 0 {
        return None;
    }
    let children = connection.query_tree(window).ok()?.reply().ok()?.children;
    children
        .into_iter()
        .find_map(|child| managed(connection, child, atom, depth - 1))
}

fn intern(connection: &RustConnection, name: &[u8]) -> Option<Atom> {
    let reply = connection.intern_atom(true, name).ok()?.reply().ok()?;
    (reply.atom != Atom::from(AtomEnum::NONE)).then_some(reply.atom)
}

fn window_list(connection: &RustConnection, window: Window, atom: Atom) -> Vec<Window> {
    let Ok(cookie) =
        connection.get_property(false, window, atom, Atom::from(AtomEnum::WINDOW), 0, 4096)
    else {
        return Vec::new();
    };
    let Ok(reply) = cookie.reply() else {
        return Vec::new();
    };
    reply
        .value32()
        .map(|values| values.collect())
        .unwrap_or_default()
}

fn cardinal(connection: &RustConnection, window: Window, atom: Atom) -> Option<u32> {
    let reply = connection
        .get_property(false, window, atom, Atom::from(AtomEnum::CARDINAL), 0, 1)
        .ok()?
        .reply()
        .ok()?;
    reply.value32()?.next().filter(|pid| *pid > 0)
}

/// `ANY` as the type: `_NET_WM_NAME` is UTF-8, `WM_NAME` may be latin-1, and
/// either way the bytes are what the window manager wrote.
fn text(connection: &RustConnection, window: Window, atom: Atom) -> Option<String> {
    let reply = connection
        .get_property(false, window, atom, Atom::from(0u32), 0, 1024)
        .ok()?
        .reply()
        .ok()?;
    let value = String::from_utf8_lossy(&reply.value).trim().to_string();
    (!value.is_empty()).then_some(value)
}

/// `WM_CLASS` is two NUL-separated strings, instance and class; the class is
/// what a person recognises (`kesl-gui`, `XClock`).
fn wm_class(connection: &RustConnection, window: Window) -> String {
    let Ok(cookie) = connection.get_property(
        false,
        window,
        Atom::from(AtomEnum::WM_CLASS),
        Atom::from(0u32),
        0,
        256,
    ) else {
        return String::new();
    };
    let Ok(reply) = cookie.reply() else {
        return String::new();
    };
    let parts: Vec<String> = reply
        .value
        .split(|byte| *byte == 0)
        .map(|part| String::from_utf8_lossy(part).trim().to_string())
        .filter(|part| !part.is_empty())
        .collect();
    parts.last().cloned().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::top_of;

    /// Windows at a point, bottom first: the desktop, the calculator, a
    /// KWrite dialog over it.
    #[test]
    fn the_highest_window_at_a_point_is_found() {
        let at_point = [(1, 900), (2, 42), (3, 77), (4, 42)];
        assert_eq!(top_of(&at_point, None), Some(4));
        assert_eq!(top_of(&at_point, Some(42)), Some(4));
        assert_eq!(top_of(&at_point, Some(77)), Some(3));
        assert_eq!(top_of(&at_point, Some(5)), None);
        assert_eq!(top_of(&[], None), None);
    }
}
