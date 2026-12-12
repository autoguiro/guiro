//! OS input on an X server through XTest (§4 `via: input`, batch 06 task 4).
//!
//! A keycode is the evdev code + 8 (lumepeer ADR 0003). `type` looks every
//! character up in the server's keymap first and refuses the whole text,
//! naming what is missing, before it presses anything.

use std::collections::HashMap;

use guiro_core::{Chord, Error, KEY_LEFTSHIFT, MouseButton, Result};
use x11rb::connection::{Connection, RequestConnection as _};
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ClientMessageEvent, ConnectionExt as _, EventMask, Window,
};
use x11rb::protocol::xtest::{self, ConnectionExt as _};
use x11rb::rust_connection::RustConnection;

use crate::keysym;

const KEY_PRESS: u8 = 2;
const KEY_RELEASE: u8 = 3;
const BUTTON_PRESS: u8 = 4;
const BUTTON_RELEASE: u8 = 5;
const MOTION_NOTIFY: u8 = 6;

pub(crate) struct XTest {
    connection: RustConnection,
    root: Window,
}

/// Where a character is: the keycode and whether Shift is needed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Place {
    pub(crate) keycode: u8,
    pub(crate) shift: bool,
}

impl XTest {
    /// # Errors
    /// `unsupported` when there is no X server or it has no XTEST extension.
    pub(crate) fn connect() -> Result<Self> {
        let (connection, screen) = RustConnection::connect(None).map_err(|err| {
            Error::unsupported(format!("no X server to send input to: {err}")).with_fix(
                "set DISPLAY to the X server of the session (`DISPLAY=:0`); on Wayland the \
                 RemoteDesktop portal is used instead",
            )
        })?;
        let root = connection
            .setup()
            .roots
            .get(screen)
            .map(|screen| screen.root)
            .ok_or_else(|| Error::internal("the X server reported no screen"))?;
        let present = connection
            .extension_information(xtest::X11_EXTENSION_NAME)
            .map_err(|err| Error::internal(format!("asking the X server for XTEST: {err}")))?
            .is_some();
        if !present {
            return Err(Error::unsupported("the X server has no XTEST extension")
                .with_fix("XTEST is needed for `click`, `type` and `key` on X11"));
        }
        Ok(Self { connection, root })
    }

    /// Moves the pointer to `x,y` (root coordinates) and clicks `count` times.
    pub(crate) fn click(&self, x: i32, y: i32, button: MouseButton, count: u32) -> Result<()> {
        let x = i16::try_from(x).map_err(|_| Error::usage(format!("x={x} is off the screen")))?;
        let y = i16::try_from(y).map_err(|_| Error::usage(format!("y={y} is off the screen")))?;
        let detail = match button {
            MouseButton::Left => 1,
            MouseButton::Middle => 2,
            MouseButton::Right => 3,
        };
        self.activate_at(i32::from(x), i32::from(y));
        // The first event of the XTEST pointer switches the core pointer to
        // that device, and a press that comes with the switch was lost on
        // WSLg (batch 06): a motion one pixel off goes first.
        self.fake(MOTION_NOTIFY, 0, x.saturating_add(1), y)?;
        self.sync()?;
        std::thread::sleep(std::time::Duration::from_millis(30));
        self.fake(MOTION_NOTIFY, 0, x, y)?;
        self.sync()?;
        std::thread::sleep(std::time::Duration::from_millis(50));
        for _ in 0..count.max(1) {
            self.fake(BUTTON_PRESS, detail, 0, 0)?;
            self.fake(BUTTON_RELEASE, detail, 0, 0)?;
        }
        self.sync()
    }

    /// Presses the chord's modifiers in order, the key, and releases them in
    /// reverse.
    pub(crate) fn chord(&self, chord: &Chord) -> Result<()> {
        let codes: Vec<u8> = chord
            .modifiers
            .iter()
            .chain(std::iter::once(&chord.key))
            .map(|code| keycode(*code))
            .collect::<Result<_>>()?;
        for code in &codes {
            self.fake(KEY_PRESS, *code, 0, 0)?;
        }
        for code in codes.iter().rev() {
            self.fake(KEY_RELEASE, *code, 0, 0)?;
        }
        self.sync()
    }

    /// Types `text` with the keys of the current layout.
    pub(crate) fn type_text(&self, text: &str) -> Result<()> {
        let places = plan(&self.keymap()?, text)?;
        let shift = keycode(KEY_LEFTSHIFT)?;
        for place in places {
            if place.shift {
                self.fake(KEY_PRESS, shift, 0, 0)?;
            }
            self.fake(KEY_PRESS, place.keycode, 0, 0)?;
            self.fake(KEY_RELEASE, place.keycode, 0, 0)?;
            if place.shift {
                self.fake(KEY_RELEASE, shift, 0, 0)?;
            }
            // One round trip per character: a toolkit that reads the
            // keyboard state per event must see each key on its own.
            self.sync()?;
        }
        Ok(())
    }

    /// Asks the window manager to activate the window under `x,y`, the
    /// way a real click would, and waits briefly until it has. A window
    /// manager that activates on click eats the first click into an inactive
    /// window otherwise (Weston's xwm on WSLg, batch 06), and keys go to the
    /// active window. Without a window manager (`_NET_ACTIVE_WINDOW`
    /// unknown) nothing happens.
    pub(crate) fn activate_at(&self, x: i32, y: i32) {
        let Some(client) = self.client_at(x, y) else {
            return;
        };
        let Some(active) = self.atom(b"_NET_ACTIVE_WINDOW") else {
            return;
        };
        if self.active(active) == Some(client) {
            return;
        }
        // Source 2 (a pager): the request comes from outside the client.
        let event = ClientMessageEvent::new(32, client, active, [2, 0, 0, 0, 0]);
        let mask = EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY;
        if self
            .connection
            .send_event(false, self.root, mask, event)
            .is_err()
        {
            return;
        }
        let _ = self.sync();
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(500);
        while std::time::Instant::now() < deadline {
            if self.active(active) == Some(client) {
                // Let the toolkit see the focus before the input arrives.
                std::thread::sleep(std::time::Duration::from_millis(50));
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    /// The managed (`WM_STATE`) window under a root point.
    fn client_at(&self, x: i32, y: i32) -> Option<Window> {
        let x = i16::try_from(x).ok()?;
        let y = i16::try_from(y).ok()?;
        let wm_state = self.atom(b"WM_STATE")?;
        let mut window = self.root;
        // Descend from the root through the windows that contain the point,
        // stopping at the first one the window manager marked.
        for _ in 0..8 {
            let child = self
                .connection
                .translate_coordinates(self.root, window, x, y)
                .ok()?
                .reply()
                .ok()?
                .child;
            if child == x11rb::NONE {
                return None;
            }
            let marked = self
                .connection
                .get_property(false, child, wm_state, Atom::from(0u32), 0, 0)
                .ok()?
                .reply()
                .ok()?
                .type_
                != Atom::from(AtomEnum::NONE);
            if marked {
                return Some(child);
            }
            window = child;
        }
        None
    }

    fn active(&self, atom: Atom) -> Option<Window> {
        let reply = self
            .connection
            .get_property(false, self.root, atom, Atom::from(AtomEnum::WINDOW), 0, 1)
            .ok()?
            .reply()
            .ok()?;
        reply.value32()?.next()
    }

    fn atom(&self, name: &[u8]) -> Option<Atom> {
        let reply = self.connection.intern_atom(true, name).ok()?.reply().ok()?;
        (reply.atom != Atom::from(AtomEnum::NONE)).then_some(reply.atom)
    }

    /// The keymap the XTEST keyboard types with, as `(keycode, keysyms)`.
    ///
    /// The core keymap is that of the keyboard that sent the last event: on
    /// WSLg it was the seat's layout until the first XTest key, and the
    /// XTEST keyboard's own afterwards (batch 06). A Shift press and release
    /// first makes the XTEST keyboard the last one, so the keymap read is the
    /// one the keys will be typed with.
    fn keymap(&self) -> Result<Vec<(u8, Vec<u32>)>> {
        let shift = keycode(KEY_LEFTSHIFT)?;
        self.fake(KEY_PRESS, shift, 0, 0)?;
        self.fake(KEY_RELEASE, shift, 0, 0)?;
        self.sync()?;
        read_keymap(&self.connection)
    }

    fn fake(&self, kind: u8, detail: u8, x: i16, y: i16) -> Result<()> {
        self.connection
            .xtest_fake_input(kind, detail, x11rb::CURRENT_TIME, self.root, x, y, 0)
            .map_err(|err| Error::internal(format!("XTEST FakeInput: {err}")))?;
        Ok(())
    }

    /// A round trip: every request before it has been processed.
    fn sync(&self) -> Result<()> {
        self.connection
            .get_input_focus()
            .map_err(|err| Error::internal(format!("X server: {err}")))?
            .reply()
            .map_err(|err| Error::internal(format!("X server: {err}")))?;
        Ok(())
    }
}

fn keycode(evdev: u16) -> Result<u8> {
    u8::try_from(evdev + 8)
        .map_err(|_| Error::unsupported(format!("evdev key {evdev} has no X11 keycode")))
}

/// The keymap of the X server as it is, without pressing anything: under
/// Wayland, XWayland's keymap follows the compositor's layouts, and a fake
/// key press would itself ask the RemoteDesktop portal (GNOME 46+).
fn read_keymap(connection: &RustConnection) -> Result<Vec<(u8, Vec<u32>)>> {
    let setup = connection.setup();
    let (first, last) = (setup.min_keycode, setup.max_keycode);
    let reply = connection
        .get_keyboard_mapping(first, last - first + 1)
        .map_err(|err| Error::internal(format!("reading the keymap: {err}")))?
        .reply()
        .map_err(|err| Error::internal(format!("reading the keymap: {err}")))?;
    let per = usize::from(reply.keysyms_per_keycode.max(1));
    Ok(reply
        .keysyms
        .chunks(per)
        .enumerate()
        .map(|(index, syms)| {
            (
                first.saturating_add(u8::try_from(index).unwrap_or(u8::MAX)),
                syms.to_vec(),
            )
        })
        .collect())
}

/// Whether the session's layout can type `text`, checked on XWayland's
/// keymap before the RemoteDesktop portal types it: the compositor drops a
/// keysym that no key of the active layout has, and the portal answers
/// "done" all the same (debian stand, GNOME 48, layout `us`: "мир" vanished
/// from "Hello, мир 123"). No X server: nothing to check against, `Ok`.
pub(crate) fn check_layout(text: &str) -> Result<()> {
    let Ok((connection, _)) = RustConnection::connect(None) else {
        return Ok(());
    };
    let Ok(keymap) = read_keymap(&connection) else {
        return Ok(());
    };
    plan(&keymap, text).map(|_| ())
}

/// Where each character of `text` is on `keymap`. Only the first group (the
/// layout that is active by default) is used, levels 1 and 2 (Shift); a
/// character that is only on another layout is reported as missing with a
/// hint, because switching layouts behind the user's back is not ours to do.
pub(crate) fn plan(keymap: &[(u8, Vec<u32>)], text: &str) -> Result<Vec<Place>> {
    let mut first_group: HashMap<char, Place> = HashMap::new();
    let mut other_group: HashMap<char, u8> = HashMap::new();
    for (code, syms) in keymap {
        for (index, sym) in syms.iter().enumerate() {
            let Some(c) = keysym::to_char(*sym) else {
                continue;
            };
            match index {
                0 | 1 => {
                    first_group.entry(c).or_insert(Place {
                        keycode: *code,
                        shift: index == 1,
                    });
                }
                _ => {
                    other_group.entry(c).or_insert(*code);
                }
            }
        }
    }
    let mut places = Vec::with_capacity(text.len());
    let mut missing: Vec<char> = Vec::new();
    for c in text.chars() {
        let c = if c == '\r' { '\n' } else { c };
        match first_group.get(&c) {
            Some(place) => places.push(*place),
            None if !missing.contains(&c) => missing.push(c),
            None => {}
        }
    }
    if missing.is_empty() {
        return Ok(places);
    }
    let list: Vec<String> = missing.iter().map(|c| format!("{c:?}")).collect();
    let elsewhere = missing.iter().any(|c| other_group.contains_key(c));
    Err(Error::unsupported(format!(
        "the current keyboard layout cannot type {}; nothing was typed",
        list.join(", ")
    ))
    .with_fix(if elsewhere {
        "the characters are on another layout of this keymap: switch to it and run again, \
         or use `guiro do set_value` on the element"
    } else {
        "add a layout that has them (GNOME: Settings → Keyboard → Input Sources; X11: \
         `setxkbmap us,ru`), or use `guiro do set_value` on the \
         element"
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn us_ru() -> Vec<(u8, Vec<u32>)> {
        vec![
            // keycode 43 = evdev 35 (`h`): h H, group 2 Cyrillic_er Р
            (43, vec![u32::from('h'), u32::from('H'), 0x6d2, 0x6f2]),
            (26, vec![u32::from('e'), u32::from('E')]),
            (10, vec![u32::from('1'), u32::from('!')]),
            (65, vec![u32::from(' ')]),
        ]
    }

    #[test]
    fn plan_uses_shift_for_the_second_level() {
        let places = plan(&us_ru(), "He 1!").unwrap();
        assert_eq!(
            places,
            [
                Place {
                    keycode: 43,
                    shift: true
                },
                Place {
                    keycode: 26,
                    shift: false
                },
                Place {
                    keycode: 65,
                    shift: false
                },
                Place {
                    keycode: 10,
                    shift: false
                },
                Place {
                    keycode: 10,
                    shift: true
                },
            ]
        );
    }

    #[test]
    fn missing_characters_are_listed_once_and_nothing_is_typed() {
        let err = plan(&us_ru(), "hмм€").unwrap_err();
        assert_eq!(err.code, guiro_core::ErrorCode::Unsupported);
        assert!(err.message.contains("'м', '€'"), "{}", err.message);
        let err = plan(&us_ru(), "р").unwrap_err();
        assert!(err.fix.unwrap().contains("another layout"));
    }
}
