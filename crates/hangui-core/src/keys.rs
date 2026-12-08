//! Key chords of §4 `key` (`ctrl+s`, `alt+f4`, `enter`).
//!
//! A key is a *position* on the keyboard, named after what that position
//! prints on a US layout; its canonical code is the Linux evdev code
//! (`linux/input-event-codes.h`), as in lumepeer ADR 0065/0108. X11 adds 8
//! to get a keycode, the Wayland portal takes the evdev code as it is, and
//! Windows/macOS map from it (batches 12, 14). So `ctrl+a` selects all on a
//! Russian layout too: the position is the same, the letter is not.

use crate::error::{Error, Result};

/// One parsed chord: modifiers in the order they were written, then the key.
/// Pressed in that order and released in reverse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chord {
    pub modifiers: Vec<u16>,
    pub key: u16,
}

impl Chord {
    /// Parses `ctrl+shift+t`, case-insensitively. A chord made only of
    /// modifiers (`ctrl`, `shift+alt`) presses the last one as the key.
    pub fn parse(text: &str) -> Result<Self> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Err(Error::usage(
                "an empty chord: name a key, e.g. `enter` or `ctrl+s`",
            ));
        }
        // `+` alone (or as the last part, `ctrl++`) is the key that prints
        // `=`/`+` on a US layout.
        let mut parts: Vec<String> = Vec::new();
        let mut rest = trimmed;
        while !rest.is_empty() {
            match rest.find('+') {
                Some(0) => {
                    parts.push("+".to_owned());
                    rest = rest[1..].strip_prefix('+').unwrap_or(&rest[1..]);
                }
                Some(index) => {
                    parts.push(rest[..index].to_owned());
                    rest = &rest[index + 1..];
                    if rest.is_empty() {
                        return Err(Error::usage(format!(
                            "chord {text:?} ends with `+`: name the key after it"
                        )));
                    }
                }
                None => {
                    parts.push(rest.to_owned());
                    rest = "";
                }
            }
        }
        let mut codes = Vec::with_capacity(parts.len());
        let mut unknown = Vec::new();
        for part in &parts {
            match code(part.trim()) {
                Some(found) => codes.push(found),
                None => unknown.push(part.trim().to_owned()),
            }
        }
        if !unknown.is_empty() {
            return Err(Error::usage(format!(
                "unknown key name(s) in {text:?}: {}",
                unknown.join(", ")
            ))
            .with_fix(
                "keys are named by their position on a US keyboard: a-z, 0-9, f1-f24, \
                 enter, escape, tab, space, backspace, delete, insert, home, end, pageup, \
                 pagedown, up, down, left, right, ctrl, shift, alt, altgr, super, menu, \
                 minus, equal, comma, period, slash, semicolon, apostrophe, grave, \
                 backslash, bracketleft, bracketright, kp0-kp9, print, capslock",
            ));
        }
        let key = codes.pop().unwrap_or_default();
        Ok(Self {
            modifiers: codes,
            key,
        })
    }
}

/// evdev codes of the modifiers `type` needs.
pub const KEY_LEFTSHIFT: u16 = 42;
pub const KEY_LEFTCTRL: u16 = 29;
pub const KEY_RIGHTALT: u16 = 100;

/// evdev code of a key name, or `None`.
#[must_use]
pub fn code(name: &str) -> Option<u16> {
    let lower = name.to_ascii_lowercase();
    let name = lower.as_str();
    if let Some(code) = NAMES.iter().find(|(n, _)| *n == name).map(|(_, c)| *c) {
        return Some(code);
    }
    let mut chars = name.chars();
    if let (Some(single), None) = (chars.next(), chars.next())
        && let Some(code) = position_of_char(single)
    {
        return Some(code);
    }
    if let Some(number) = name.strip_prefix('f').and_then(|n| n.parse::<u16>().ok()) {
        return match number {
            1..=10 => Some(58 + number),   // F1 = 59
            11 | 12 => Some(76 + number),  // F11 = 87
            13..=24 => Some(170 + number), // F13 = 183
            _ => None,
        };
    }
    if let Some(digit) = name
        .strip_prefix("kp")
        .and_then(|d| d.parse::<u8>().ok())
        .filter(|d| *d <= 9)
    {
        return Some(KEYPAD[usize::from(digit)]);
    }
    None
}

/// The key that prints `c` (unshifted) on a US layout.
fn position_of_char(c: char) -> Option<u16> {
    let c = c.to_ascii_lowercase();
    if c.is_ascii_lowercase() {
        let index = usize::from(c as u8 - b'a');
        return Some(LETTERS[index]);
    }
    if c.is_ascii_digit() {
        return Some(match c {
            '0' => 11,
            digit => 1 + u16::from(digit as u8 - b'0'), // '1' = 2
        });
    }
    Some(match c {
        '-' => 12,
        '=' | '+' => 13,
        '[' => 26,
        ']' => 27,
        ';' => 39,
        '\'' => 40,
        '`' => 41,
        '\\' => 43,
        ',' => 51,
        '.' => 52,
        '/' => 53,
        ' ' => 57,
        _ => return None,
    })
}

const LETTERS: [u16; 26] = [
    30, 48, 46, 32, 18, 33, 34, 35, 23, 36, 37, 38, 50, 49, 24, 25, 16, 19, 31, 20, 22, 47, 17, 45,
    21, 44,
];

const KEYPAD: [u16; 10] = [82, 79, 80, 81, 75, 76, 77, 71, 72, 73];

const NAMES: &[(&str, u16)] = &[
    ("escape", 1),
    ("esc", 1),
    ("minus", 12),
    ("equal", 13),
    ("plus", 13),
    ("backspace", 14),
    ("tab", 15),
    ("bracketleft", 26),
    ("bracketright", 27),
    ("enter", 28),
    ("return", 28),
    ("ctrl", KEY_LEFTCTRL),
    ("control", KEY_LEFTCTRL),
    ("lctrl", KEY_LEFTCTRL),
    ("semicolon", 39),
    ("apostrophe", 40),
    ("grave", 41),
    ("shift", KEY_LEFTSHIFT),
    ("lshift", KEY_LEFTSHIFT),
    ("backslash", 43),
    ("comma", 51),
    ("period", 52),
    ("dot", 52),
    ("slash", 53),
    ("rshift", 54),
    ("kpasterisk", 55),
    ("kpmultiply", 55),
    ("alt", 56),
    ("lalt", 56),
    ("space", 57),
    ("capslock", 58),
    ("numlock", 69),
    ("scrolllock", 70),
    ("kpminus", 74),
    ("kpplus", 78),
    ("kpdot", 83),
    ("kpenter", 96),
    ("rctrl", 97),
    ("kpslash", 98),
    ("kpdivide", 98),
    ("print", 99),
    ("printscreen", 99),
    ("sysrq", 99),
    ("altgr", KEY_RIGHTALT),
    ("ralt", KEY_RIGHTALT),
    ("home", 102),
    ("up", 103),
    ("pageup", 104),
    ("page_up", 104),
    ("pgup", 104),
    ("left", 105),
    ("right", 106),
    ("end", 107),
    ("down", 108),
    ("pagedown", 109),
    ("page_down", 109),
    ("pgdn", 109),
    ("insert", 110),
    ("ins", 110),
    ("delete", 111),
    ("del", 111),
    ("pause", 119),
    ("super", 125),
    ("meta", 125),
    ("win", 125),
    ("cmd", 125),
    ("lsuper", 125),
    ("rsuper", 126),
    ("menu", 127),
    ("compose", 127),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chords_name_positions_by_evdev_code() {
        assert_eq!(
            Chord::parse("ctrl+s").unwrap(),
            Chord {
                modifiers: vec![29],
                key: 31
            }
        );
        assert_eq!(Chord::parse("Alt+F4").unwrap().key, 62);
        assert_eq!(Chord::parse("enter").unwrap().key, 28);
        assert_eq!(Chord::parse("ctrl+shift+t").unwrap().modifiers, [29, 42]);
        assert_eq!(Chord::parse("f12").unwrap().key, 88);
        assert_eq!(Chord::parse("f13").unwrap().key, 183);
        assert_eq!(Chord::parse("kp7").unwrap().key, 71);
        assert_eq!(Chord::parse("1").unwrap().key, 2);
        assert_eq!(Chord::parse("0").unwrap().key, 11);
        assert_eq!(Chord::parse("ctrl++").unwrap().key, 13);
        assert_eq!(Chord::parse("ctrl+a").unwrap().key, 30);
        assert_eq!(Chord::parse("z").unwrap().key, 44);
        assert_eq!(Chord::parse("super").unwrap().key, 125);
    }

    #[test]
    fn unknown_names_are_a_usage_error_listing_them() {
        let err = Chord::parse("ctrl+frob+zz").unwrap_err();
        assert_eq!(err.code, crate::ErrorCode::Usage);
        assert!(err.message.contains("frob, zz"), "{}", err.message);
        assert!(Chord::parse("").is_err());
        assert!(Chord::parse("ctrl+").is_err());
        assert!(Chord::parse("f25").is_err());
    }
}
