//! OS input on an X server through XTest (§4 `via: input`, batch 06 task 4).
//!
//! A keycode is the evdev code + 8 (lumepeer ADR 0003). `type` looks every
//! character up in the server's keymap first and refuses the whole text,
//! naming what is missing, before it presses anything.

use std::collections::HashMap;

use hangui_core::{Chord, Error, KEY_LEFTSHIFT, MouseButton, Result};
use x11rb::connection::{Connection, RequestConnection as _};
use x11rb::protocol::xproto::{ConnectionExt as _, Window};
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
        self.fake(MOTION_NOTIFY, 0, x, y)?;
        self.sync()?;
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

    /// The server's keymap as `(keycode, keysyms of that keycode)`.
    fn keymap(&self) -> Result<Vec<(u8, Vec<u32>)>> {
        let setup = self.connection.setup();
        let (first, last) = (setup.min_keycode, setup.max_keycode);
        let reply = self
            .connection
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
         or use `hangui do set_value` on the element"
    } else {
        "add a layout that has them (`setxkbmap us,ru`), or use `hangui do set_value` on the \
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
        assert_eq!(err.code, hangui_core::ErrorCode::Unsupported);
        assert!(err.message.contains("'м', '€'"), "{}", err.message);
        let err = plan(&us_ru(), "р").unwrap_err();
        assert!(err.fix.unwrap().contains("another layout"));
    }
}
