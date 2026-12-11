//! §4 chords as CDP key events: evdev positions (`hangui_core::Chord`) →
//! DOM `code`, `key` and the Windows virtual-key code Chromium wants in
//! `Input.dispatchKeyEvent`.

use hangui_core::{Chord, Error, Result};
use serde_json::{Value, json};

/// A key as `Input.dispatchKeyEvent` names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DomKey {
    pub code: &'static str,
    /// What the key prints unshifted on a US layout, or its DOM name.
    pub key: &'static str,
    pub shifted: &'static str,
    pub vk: u32,
    /// `Input` modifier bit (Alt 1, Ctrl 2, Meta 4, Shift 8); 0 for a key.
    pub modifier: u32,
}

const fn k(code: &'static str, key: &'static str, shifted: &'static str, vk: u32) -> DomKey {
    DomKey {
        code,
        key,
        shifted,
        vk,
        modifier: 0,
    }
}

const fn m(code: &'static str, key: &'static str, vk: u32, modifier: u32) -> DomKey {
    DomKey {
        code,
        key,
        shifted: key,
        vk,
        modifier,
    }
}

/// evdev code → DOM key.
#[allow(clippy::too_many_lines)]
pub fn dom_key(evdev: u16) -> Option<DomKey> {
    const LETTERS: [(u16, &str, &str, &str); 26] = [
        (30, "KeyA", "a", "A"),
        (48, "KeyB", "b", "B"),
        (46, "KeyC", "c", "C"),
        (32, "KeyD", "d", "D"),
        (18, "KeyE", "e", "E"),
        (33, "KeyF", "f", "F"),
        (34, "KeyG", "g", "G"),
        (35, "KeyH", "h", "H"),
        (23, "KeyI", "i", "I"),
        (36, "KeyJ", "j", "J"),
        (37, "KeyK", "k", "K"),
        (38, "KeyL", "l", "L"),
        (50, "KeyM", "m", "M"),
        (49, "KeyN", "n", "N"),
        (24, "KeyO", "o", "O"),
        (25, "KeyP", "p", "P"),
        (16, "KeyQ", "q", "Q"),
        (19, "KeyR", "r", "R"),
        (31, "KeyS", "s", "S"),
        (20, "KeyT", "t", "T"),
        (22, "KeyU", "u", "U"),
        (47, "KeyV", "v", "V"),
        (17, "KeyW", "w", "W"),
        (45, "KeyX", "x", "X"),
        (21, "KeyY", "y", "Y"),
        (44, "KeyZ", "z", "Z"),
    ];
    if let Some((_, code, key, shifted)) = LETTERS.iter().find(|(e, ..)| *e == evdev) {
        let vk = u32::from(shifted.as_bytes()[0]);
        return Some(k(code, key, shifted, vk));
    }
    const DIGITS: [(&str, &str, &str); 10] = [
        ("Digit1", "1", "!"),
        ("Digit2", "2", "@"),
        ("Digit3", "3", "#"),
        ("Digit4", "4", "$"),
        ("Digit5", "5", "%"),
        ("Digit6", "6", "^"),
        ("Digit7", "7", "&"),
        ("Digit8", "8", "*"),
        ("Digit9", "9", "("),
        ("Digit0", "0", ")"),
    ];
    if (2..=11).contains(&evdev) {
        let (code, key, shifted) = DIGITS[usize::from(evdev - 2)];
        return Some(k(code, key, shifted, u32::from(key.as_bytes()[0])));
    }
    if let Some(n) = match evdev {
        59..=68 => Some(evdev - 58),
        87 | 88 => Some(evdev - 76),
        _ => None,
    } {
        const F: [&str; 12] = [
            "F1", "F2", "F3", "F4", "F5", "F6", "F7", "F8", "F9", "F10", "F11", "F12",
        ];
        let name = F[usize::from(n - 1)];
        return Some(k(name, name, name, 111 + u32::from(n)));
    }
    Some(match evdev {
        1 => k("Escape", "Escape", "Escape", 27),
        12 => k("Minus", "-", "_", 189),
        13 => k("Equal", "=", "+", 187),
        14 => k("Backspace", "Backspace", "Backspace", 8),
        15 => k("Tab", "Tab", "Tab", 9),
        26 => k("BracketLeft", "[", "{", 219),
        27 => k("BracketRight", "]", "}", 221),
        28 | 96 => k("Enter", "Enter", "Enter", 13),
        39 => k("Semicolon", ";", ":", 186),
        40 => k("Quote", "'", "\"", 222),
        41 => k("Backquote", "`", "~", 192),
        43 => k("Backslash", "\\", "|", 220),
        51 => k("Comma", ",", "<", 188),
        52 => k("Period", ".", ">", 190),
        53 => k("Slash", "/", "?", 191),
        57 => k("Space", " ", " ", 32),
        102 => k("Home", "Home", "Home", 36),
        103 => k("ArrowUp", "ArrowUp", "ArrowUp", 38),
        104 => k("PageUp", "PageUp", "PageUp", 33),
        105 => k("ArrowLeft", "ArrowLeft", "ArrowLeft", 37),
        106 => k("ArrowRight", "ArrowRight", "ArrowRight", 39),
        107 => k("End", "End", "End", 35),
        108 => k("ArrowDown", "ArrowDown", "ArrowDown", 40),
        109 => k("PageDown", "PageDown", "PageDown", 34),
        110 => k("Insert", "Insert", "Insert", 45),
        111 => k("Delete", "Delete", "Delete", 46),
        127 => k("ContextMenu", "ContextMenu", "ContextMenu", 93),
        29 => m("ControlLeft", "Control", 17, 2),
        97 => m("ControlRight", "Control", 17, 2),
        42 => m("ShiftLeft", "Shift", 16, 8),
        54 => m("ShiftRight", "Shift", 16, 8),
        56 => m("AltLeft", "Alt", 18, 1),
        100 => m("AltRight", "Alt", 18, 1),
        125 => m("MetaLeft", "Meta", 91, 4),
        126 => m("MetaRight", "Meta", 91, 4),
        _ => return None,
    })
}

/// The `Input.dispatchKeyEvent` parameters that press and release `chord`,
/// in order.
pub fn chord_events(text: &str) -> Result<Vec<Value>> {
    let chord = Chord::parse(text)?;
    let lookup = |code: u16| {
        dom_key(code).ok_or_else(|| {
            Error::unsupported(format!("key {code} of {text:?} has no DOM name for CDP"))
        })
    };
    let modifiers: Vec<DomKey> = chord
        .modifiers
        .iter()
        .map(|&code| lookup(code))
        .collect::<Result<_>>()?;
    let key = lookup(chord.key)?;
    let mut events = Vec::new();
    let mut held = 0;
    for modifier in &modifiers {
        held |= modifier.modifier;
        events.push(event("rawKeyDown", modifier, modifier.key, held, None));
    }
    let shift = held & 8 != 0;
    let shown = if shift { key.shifted } else { key.key };
    // A printable key without Ctrl/Alt/Meta types its character.
    let types =
        key.modifier == 0 && held & 7 == 0 && (shown.chars().count() == 1 || shown == "Enter");
    let text_value = types.then(|| if shown == "Enter" { "\r" } else { shown });
    events.push(event(
        if types { "keyDown" } else { "rawKeyDown" },
        &key,
        shown,
        held | key.modifier,
        text_value,
    ));
    events.push(event("keyUp", &key, shown, held, None));
    for modifier in modifiers.iter().rev() {
        held &= !modifier.modifier;
        events.push(event("keyUp", modifier, modifier.key, held, None));
    }
    Ok(events)
}

fn event(kind: &str, key: &DomKey, shown: &str, modifiers: u32, text: Option<&str>) -> Value {
    let mut value = json!({
        "type": kind,
        "modifiers": modifiers,
        "code": key.code,
        "key": shown,
        "windowsVirtualKeyCode": key.vk,
        "nativeVirtualKeyCode": key.vk,
    });
    if let Some(text) = text {
        value["text"] = json!(text);
        value["unmodifiedText"] = json!(text);
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ctrl_a_holds_control_around_a() {
        let events = chord_events("ctrl+a").unwrap();
        let summary: Vec<(String, String, u64)> = events
            .iter()
            .map(|e| {
                (
                    e["type"].as_str().unwrap().to_owned(),
                    e["key"].as_str().unwrap().to_owned(),
                    e["modifiers"].as_u64().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            summary,
            vec![
                ("rawKeyDown".into(), "Control".into(), 2),
                ("rawKeyDown".into(), "a".into(), 2),
                ("keyUp".into(), "a".into(), 2),
                ("keyUp".into(), "Control".into(), 0),
            ]
        );
        assert!(events[1].get("text").is_none(), "ctrl+a types nothing");
        assert_eq!(events[1]["code"], "KeyA");
        assert_eq!(events[1]["windowsVirtualKeyCode"], 65);
    }

    #[test]
    fn shift_and_plain_keys_type_their_character() {
        let events = chord_events("shift+1").unwrap();
        assert_eq!(events[1]["text"], "!");
        assert_eq!(chord_events("enter").unwrap()[0]["text"], "\r");
        assert!(chord_events("f5").unwrap()[0].get("text").is_none());
        assert_eq!(chord_events("f5").unwrap()[0]["windowsVirtualKeyCode"], 116);
    }

    #[test]
    fn every_named_position_has_a_dom_key() {
        for name in [
            "escape",
            "tab",
            "enter",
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
            "f1",
            "f12",
            "minus",
            "slash",
            "ctrl",
            "shift",
            "alt",
            "super",
            "z",
            "0",
        ] {
            let code = hangui_core::key_code(name).unwrap();
            assert!(dom_key(code).is_some(), "{name} ({code})");
        }
    }
}
