//! Keys by position on macOS (batch 14 task 2): evdev code → `kVK_*`
//! (`HIToolbox/Events.h`), and how `type` splits a text into events.
//!
//! The table is lumepeer's (ADR 0108, `capture/macos_keys.rs`): a chord is
//! pressed by key code, because `CGEventKeyboardSetUnicodeString` carries no
//! key code and `cmd+c` sent as a character is a stray "c", not a copy.
//! Plain integers, so it builds and is tested on every OS.
//!
//! Apple's numbering follows the original Macintosh keyboard, not a row
//! order: every entry is written next to the key it names.

/// `kVK_*` of the position an evdev code names; `None` where a Mac keyboard
/// has no such key (PrintScreen, ScrollLock, Pause, NumLock, Insert, the
/// menu key, F21-F24). `NumLock` is not `kVK_ANSI_KeypadClear` and `Insert`
/// not `kVK_Help`: same place on old keyboards, different keys.
#[must_use]
#[allow(clippy::too_many_lines)]
pub(crate) const fn key_code(evdev: u16) -> Option<u16> {
    Some(match evdev {
        1 => 0x35,   // Escape
        2 => 0x12,   // 1
        3 => 0x13,   // 2
        4 => 0x14,   // 3
        5 => 0x15,   // 4
        6 => 0x17,   // 5 — 5 and 6 are inverted in Apple's numbering
        7 => 0x16,   // 6
        8 => 0x1A,   // 7
        9 => 0x1C,   // 8
        10 => 0x19,  // 9
        11 => 0x1D,  // 0
        12 => 0x1B,  // Minus
        13 => 0x18,  // Equal
        14 => 0x33,  // Backspace -> kVK_Delete
        15 => 0x30,  // Tab
        16 => 0x0C,  // Q
        17 => 0x0D,  // W
        18 => 0x0E,  // E
        19 => 0x0F,  // R
        20 => 0x11,  // T
        21 => 0x10,  // Y
        22 => 0x20,  // U
        23 => 0x22,  // I
        24 => 0x1F,  // O
        25 => 0x23,  // P
        26 => 0x21,  // BracketLeft
        27 => 0x1E,  // BracketRight
        28 => 0x24,  // Enter -> kVK_Return
        29 => 0x3B,  // ControlLeft
        30 => 0x00,  // A
        31 => 0x01,  // S
        32 => 0x02,  // D
        33 => 0x03,  // F
        34 => 0x05,  // G
        35 => 0x04,  // H — G and H are inverted in Apple's numbering
        36 => 0x26,  // J
        37 => 0x28,  // K
        38 => 0x25,  // L
        39 => 0x29,  // Semicolon
        40 => 0x27,  // Quote
        41 => 0x32,  // Grave
        42 => 0x38,  // ShiftLeft
        43 => 0x2A,  // Backslash
        44 => 0x06,  // Z
        45 => 0x07,  // X
        46 => 0x08,  // C
        47 => 0x09,  // V
        48 => 0x0B,  // B
        49 => 0x2D,  // N
        50 => 0x2E,  // M
        51 => 0x2B,  // Comma
        52 => 0x2F,  // Period
        53 => 0x2C,  // Slash
        54 => 0x3C,  // ShiftRight
        55 => 0x43,  // KeypadMultiply
        56 => 0x3A,  // AltLeft -> kVK_Option
        57 => 0x31,  // Space
        58 => 0x39,  // CapsLock
        59 => 0x7A,  // F1
        60 => 0x78,  // F2
        61 => 0x63,  // F3
        62 => 0x76,  // F4
        63 => 0x60,  // F5
        64 => 0x61,  // F6
        65 => 0x62,  // F7
        66 => 0x64,  // F8
        67 => 0x65,  // F9
        68 => 0x6D,  // F10
        71 => 0x59,  // Keypad7
        72 => 0x5B,  // Keypad8
        73 => 0x5C,  // Keypad9
        74 => 0x4E,  // KeypadMinus
        75 => 0x56,  // Keypad4
        76 => 0x57,  // Keypad5
        77 => 0x58,  // Keypad6
        78 => 0x45,  // KeypadPlus
        79 => 0x53,  // Keypad1
        80 => 0x54,  // Keypad2
        81 => 0x55,  // Keypad3
        82 => 0x52,  // Keypad0
        83 => 0x41,  // KeypadDecimal
        86 => 0x0A,  // IntlBackslash -> kVK_ISO_Section
        87 => 0x67,  // F11
        88 => 0x6F,  // F12
        89 => 0x5E,  // IntlRo -> kVK_JIS_Underscore
        96 => 0x4C,  // KeypadEnter
        97 => 0x3E,  // ControlRight
        98 => 0x4B,  // KeypadDivide
        100 => 0x3D, // AltRight -> kVK_RightOption
        102 => 0x73, // Home
        103 => 0x7E, // Up
        104 => 0x74, // PageUp
        105 => 0x7B, // Left
        106 => 0x7C, // Right
        107 => 0x77, // End
        108 => 0x7D, // Down
        109 => 0x79, // PageDown
        111 => 0x75, // Delete -> kVK_ForwardDelete
        113 => 0x4A, // Mute
        114 => 0x49, // VolumeDown
        115 => 0x48, // VolumeUp
        124 => 0x5D, // IntlYen -> kVK_JIS_Yen
        125 => 0x37, // MetaLeft -> kVK_Command
        126 => 0x36, // MetaRight -> kVK_RightCommand
        183 => 0x69, // F13
        184 => 0x6B, // F14
        185 => 0x71, // F15
        186 => 0x6A, // F16
        187 => 0x40, // F17
        188 => 0x4F, // F18
        189 => 0x50, // F19
        190 => 0x5A, // F20
        _ => return None,
    })
}

/// `CGEventFlags` a held modifier key adds to the events after it (the
/// device-independent masks); `0` for any other key.
#[must_use]
pub(crate) const fn modifier_flag(evdev: u16) -> u64 {
    match evdev {
        42 | 54 => 0x0002_0000,   // kCGEventFlagMaskShift
        29 | 97 => 0x0004_0000,   // kCGEventFlagMaskControl
        56 | 100 => 0x0008_0000,  // kCGEventFlagMaskAlternate
        125 | 126 => 0x0010_0000, // kCGEventFlagMaskCommand
        _ => 0,
    }
}

pub(crate) const KVK_RETURN: u16 = 0x24;
pub(crate) const KVK_TAB: u16 = 0x30;

/// One event pair of `type`: a key for line breaks and tabs (applications
/// handle them as keys, not as characters), else the UTF-16 units of one
/// character (a surrogate pair stays together).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Typed {
    Key(u16),
    Text(Vec<u16>),
}

pub(crate) fn typed(text: &str) -> Vec<Typed> {
    let mut out = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            // `\r\n` is one line break.
            '\r' if chars.peek() == Some(&'\n') => {}
            '\r' | '\n' => out.push(Typed::Key(KVK_RETURN)),
            '\t' => out.push(Typed::Key(KVK_TAB)),
            c => {
                let mut units = [0u16; 2];
                out.push(Typed::Text(c.encode_utf16(&mut units).to_vec()));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use hangui_core::Chord;

    use super::*;

    fn codes(chord: &str) -> Vec<u16> {
        let chord = Chord::parse(chord).unwrap();
        chord
            .modifiers
            .iter()
            .chain(std::iter::once(&chord.key))
            .map(|&code| key_code(code).unwrap_or_else(|| panic!("no kVK for evdev {code}")))
            .collect()
    }

    #[test]
    fn chords_press_mac_keys_by_position() {
        assert_eq!(codes("cmd+a"), [0x37, 0x00]);
        assert_eq!(codes("super+c"), [0x37, 0x08]);
        assert_eq!(codes("ctrl+shift+t"), [0x3B, 0x38, 0x11]);
        assert_eq!(codes("alt+f4"), [0x3A, 0x76]);
        assert_eq!(codes("enter"), [KVK_RETURN]);
        assert_eq!(codes("tab"), [KVK_TAB]);
        assert_eq!(codes("escape"), [0x35]);
        assert_eq!(codes("delete"), [0x75]);
        assert_eq!(codes("backspace"), [0x33]);
    }

    /// Apple inverts 5/6 and G/H relative to every other encoding.
    #[test]
    fn the_pairs_apple_inverts_are_the_way_round_apple_has_them() {
        assert_eq!(codes("5"), [0x17]);
        assert_eq!(codes("6"), [0x16]);
        assert_eq!(codes("g"), [0x05]);
        assert_eq!(codes("h"), [0x04]);
    }

    #[test]
    fn keys_a_mac_has_not_have_no_code() {
        for evdev in [0, 69, 70, 99, 110, 119, 127, 191, 194] {
            assert_eq!(key_code(evdev), None, "evdev {evdev}");
        }
    }

    /// A transcription slip shows as two positions pressing one key.
    #[test]
    fn every_position_names_a_key_of_its_own() {
        let mut seen = std::collections::BTreeMap::new();
        for evdev in 0..=255u16 {
            if let Some(code) = key_code(evdev)
                && let Some(previous) = seen.insert(code, evdev)
            {
                panic!("kVK {code:#04x} is claimed by evdev {previous} and {evdev}");
            }
        }
        assert!(seen.len() > 90, "only {} positions are mapped", seen.len());
    }

    #[test]
    fn modifiers_set_their_flags() {
        assert_eq!(modifier_flag(125), 0x0010_0000);
        assert_eq!(modifier_flag(42), 0x0002_0000);
        assert_eq!(modifier_flag(30), 0);
    }

    #[test]
    fn text_is_characters_and_line_breaks_are_keys() {
        assert_eq!(
            typed("a\r\nб\t😀"),
            [
                Typed::Text(vec![0x61]),
                Typed::Key(KVK_RETURN),
                Typed::Text(vec![0x0431]),
                Typed::Key(KVK_TAB),
                Typed::Text(vec![0xD83D, 0xDE00]),
            ]
        );
    }
}
