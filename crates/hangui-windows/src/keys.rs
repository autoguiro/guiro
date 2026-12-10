//! Key positions (§4: evdev codes, `hangui_core::Chord`) → what `SendInput`
//! is given (batch 12 task 2).
//!
//! A key is sent by its scan code (`KEYEVENTF_SCANCODE`), so it means a
//! position on the keyboard, not a letter: `ctrl+a` selects all on a Russian
//! layout too (platform-notes.md, Windows; lumepeer ADR 0065). The few keys
//! whose scan code Windows does not map back one to one are sent by virtual
//! key instead.
//!
//! Plain data: the table is tested on every OS the workspace builds on.

/// How one key goes to `SendInput`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stroke {
    /// Set-1 scan code; `extended` adds the `E0` prefix
    /// (`KEYEVENTF_EXTENDEDKEY`).
    Scan { code: u16, extended: bool },
    /// A virtual key: Pause and NumLock share scan code `0x45` (Pause is the
    /// `E1` sequence), Print Screen is `E0 2A E0 37`, and F13–F24 have no
    /// scan code Windows maps back.
    Vk(u16),
}

/// `VK_NUMLOCK`, `VK_SNAPSHOT`, `VK_PAUSE`, `VK_F13`.
const VK_NUMLOCK: u16 = 0x90;
const VK_SNAPSHOT: u16 = 0x2C;
const VK_PAUSE: u16 = 0x13;
const VK_F13: u16 = 0x7C;

/// The stroke for an evdev code; `None` for a code no keyboard position of
/// §4 has.
pub(crate) fn stroke(evdev: u16) -> Option<Stroke> {
    let scan = |code: u16| {
        Some(Stroke::Scan {
            code,
            extended: false,
        })
    };
    let extended = |code: u16| {
        Some(Stroke::Scan {
            code,
            extended: true,
        })
    };
    match evdev {
        // Escape .. F10, the main block and the keypad: for these the evdev
        // code is the set-1 scan code itself (both come from the XT keyboard).
        69 => Some(Stroke::Vk(VK_NUMLOCK)),
        1..=68 | 70..=83 => scan(evdev),
        86 => scan(0x56),     // KEY_102ND, the key left of Z on ISO keyboards
        87 => scan(0x57),     // F11
        88 => scan(0x58),     // F12
        96 => extended(0x1C), // keypad Enter
        97 => extended(0x1D), // right Ctrl
        98 => extended(0x35), // keypad /
        99 => Some(Stroke::Vk(VK_SNAPSHOT)),
        100 => extended(0x38), // right Alt (AltGr)
        102 => extended(0x47), // Home
        103 => extended(0x48), // Up
        104 => extended(0x49), // Page Up
        105 => extended(0x4B), // Left
        106 => extended(0x4D), // Right
        107 => extended(0x4F), // End
        108 => extended(0x50), // Down
        109 => extended(0x51), // Page Down
        110 => extended(0x52), // Insert
        111 => extended(0x53), // Delete
        119 => Some(Stroke::Vk(VK_PAUSE)),
        125 => extended(0x5B), // left Windows
        126 => extended(0x5C), // right Windows
        127 => extended(0x5D), // Menu
        183..=194 => Some(Stroke::Vk(VK_F13 + (evdev - 183))),
        _ => None,
    }
}

/// What `type` sends for one UTF-16 unit: line breaks and tabs are keys (an
/// edit control does not take `\n` as a character), everything else goes as
/// the character itself (`KEYEVENTF_UNICODE`), whatever the layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Typed {
    Key(Stroke),
    Unit(u16),
    /// `\r` before `\n`: the `\n` is the Enter.
    Skip,
}

pub(crate) fn typed(text: &str) -> Vec<Typed> {
    let units: Vec<u16> = text.encode_utf16().collect();
    units
        .iter()
        .enumerate()
        .map(|(index, &unit)| match unit {
            0x0D if units.get(index + 1) == Some(&0x0A) => Typed::Skip,
            0x0A | 0x0D => Typed::Key(Stroke::Scan {
                code: 0x1C,
                extended: false,
            }),
            0x09 => Typed::Key(Stroke::Scan {
                code: 0x0F,
                extended: false,
            }),
            unit => Typed::Unit(unit),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use hangui_core::Chord;

    use super::*;

    fn of(chord: &str) -> Vec<Stroke> {
        let chord = Chord::parse(chord).unwrap();
        chord
            .modifiers
            .iter()
            .chain(std::iter::once(&chord.key))
            .map(|&code| stroke(code).unwrap_or_else(|| panic!("no stroke for {code}")))
            .collect()
    }

    fn scan(code: u16) -> Stroke {
        Stroke::Scan {
            code,
            extended: false,
        }
    }

    fn ext(code: u16) -> Stroke {
        Stroke::Scan {
            code,
            extended: true,
        }
    }

    #[test]
    fn chords_of_the_e2e_scenarios() {
        assert_eq!(of("ctrl+a"), [scan(0x1D), scan(0x1E)]);
        assert_eq!(of("alt+f4"), [scan(0x38), scan(0x3E)]);
        assert_eq!(of("enter"), [scan(0x1C)]);
        assert_eq!(
            of("ctrl+shift+escape"),
            [scan(0x1D), scan(0x2A), scan(0x01)]
        );
        assert_eq!(of("f12"), [scan(0x58)]);
    }

    #[test]
    fn navigation_keys_are_extended() {
        for name in [
            "home", "end", "pageup", "pagedown", "up", "down", "left", "right", "insert", "delete",
        ] {
            assert!(
                matches!(of(name)[..], [Stroke::Scan { extended: true, .. }]),
                "{name}"
            );
        }
        assert_eq!(of("super"), [ext(0x5B)]);
        assert_eq!(of("altgr"), [ext(0x38)]);
    }

    #[test]
    fn keys_without_a_scan_code_go_by_virtual_key() {
        assert_eq!(of("print"), [Stroke::Vk(VK_SNAPSHOT)]);
        assert_eq!(of("f13"), [Stroke::Vk(VK_F13)]);
        assert_eq!(of("f24"), [Stroke::Vk(VK_F13 + 11)]);
    }

    /// Every key name the core accepts has a stroke here.
    #[test]
    fn every_named_key_has_a_stroke() {
        let mut names: Vec<String> = ('a'..='z').map(String::from).collect();
        names.extend(('0'..='9').map(String::from));
        names.extend((1..=24).map(|n| format!("f{n}")));
        names.extend((0..=9).map(|n| format!("kp{n}")));
        names.extend(
            [
                "enter",
                "escape",
                "tab",
                "space",
                "backspace",
                "delete",
                "insert",
                "home",
                "end",
                "pageup",
                "pagedown",
                "up",
                "down",
                "left",
                "right",
                "ctrl",
                "shift",
                "alt",
                "altgr",
                "super",
                "menu",
                "minus",
                "equal",
                "comma",
                "period",
                "slash",
                "semicolon",
                "apostrophe",
                "grave",
                "backslash",
                "bracketleft",
                "bracketright",
                "print",
                "capslock",
            ]
            .map(str::to_owned),
        );
        for name in names {
            let chord = Chord::parse(&name).unwrap();
            assert!(stroke(chord.key).is_some(), "{name} ({})", chord.key);
        }
    }

    #[test]
    fn text_is_units_and_line_breaks_are_enter() {
        assert_eq!(
            typed("a\r\nb\tя"),
            [
                Typed::Unit(u16::from(b'a')),
                Typed::Skip,
                Typed::Key(scan(0x1C)),
                Typed::Unit(u16::from(b'b')),
                Typed::Key(scan(0x0F)),
                Typed::Unit(0x044F),
            ]
        );
        // A character outside the BMP is two units, sent one after the other.
        assert_eq!(typed("😀").len(), 2);
    }
}
