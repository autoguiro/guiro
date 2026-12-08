//! Characters ↔ X keysyms, for `type` (§4): XTest looks a character up in
//! the keymap, the portal is handed the keysym and lets the compositor find
//! the key. Keymaps carry the *legacy* keysyms for Cyrillic (`Cyrillic_em` is
//! `0x6cd`, not the Unicode keysym `0x100043c`), so both directions go
//! through the legacy table first.

const RETURN: u32 = 0xff0d;
const TAB: u32 = 0xff09;

/// 0x6a1..=0x6af, 0x6b0 (№), 0x6b1..=0x6bf.
const CYRILLIC_MISC_LOWER: &str = "ђѓёєѕіїјљњћќґўџ";
const CYRILLIC_MISC_UPPER: &str = "ЂЃЁЄЅІЇЈЉЊЋЌҐЎЏ";
/// 0x6c0..=0x6df and 0x6e0..=0x6ff, in keysym order.
const CYRILLIC_LOWER: &str = "юабцдефгхийклмнопярстужвьызшэщчъ";
const CYRILLIC_UPPER: &str = "ЮАБЦДЕФГХИЙКЛМНОПЯРСТУЖВЬЫЗШЭЩЧЪ";

fn legacy_cyrillic(keysym: u32) -> Option<char> {
    let nth = |table: &str, base: u32| {
        usize::try_from(keysym - base)
            .ok()
            .and_then(|index| table.chars().nth(index))
    };
    match keysym {
        0x6a1..=0x6af => nth(CYRILLIC_MISC_LOWER, 0x6a1),
        0x6b0 => Some('№'),
        0x6b1..=0x6bf => nth(CYRILLIC_MISC_UPPER, 0x6b1),
        0x6c0..=0x6df => nth(CYRILLIC_LOWER, 0x6c0),
        0x6e0..=0x6ff => nth(CYRILLIC_UPPER, 0x6e0),
        _ => None,
    }
}

/// The character a keysym types, if it types one.
pub(crate) fn to_char(keysym: u32) -> Option<char> {
    match keysym {
        0x20..=0x7e | 0xa0..=0xff => char::from_u32(keysym),
        0x0100_0100..=0x0110_ffff => char::from_u32(keysym - 0x0100_0000),
        RETURN => Some('\n'),
        TAB => Some('\t'),
        _ => legacy_cyrillic(keysym),
    }
}

/// The keysym of a character: Latin-1 as itself, Cyrillic as the legacy
/// keysym keymaps use, everything else as the Unicode keysym.
pub(crate) fn from_char(c: char) -> u32 {
    let code = u32::from(c);
    match c {
        '\n' | '\r' => return RETURN,
        '\t' => return TAB,
        _ => {}
    }
    if (0x20..=0x7e).contains(&code) || (0xa0..=0xff).contains(&code) {
        return code;
    }
    for (table, base) in [
        (CYRILLIC_MISC_LOWER, 0x6a1),
        (CYRILLIC_MISC_UPPER, 0x6b1),
        (CYRILLIC_LOWER, 0x6c0),
        (CYRILLIC_UPPER, 0x6e0),
    ] {
        if let Some(index) = table.chars().position(|have| have == c) {
            return base + u32::try_from(index).unwrap_or(0);
        }
    }
    if c == '№' {
        return 0x6b0;
    }
    0x0100_0000 + code
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cyrillic_uses_the_legacy_keysyms_of_keymaps() {
        assert_eq!(from_char('м'), 0x6cd);
        assert_eq!(from_char('М'), 0x6ed);
        assert_eq!(from_char('ё'), 0x6a3);
        assert_eq!(to_char(0x6cd), Some('м'));
        assert_eq!(to_char(0x6d2), Some('р'));
        assert_eq!(to_char(0x6c9), Some('и'));
        assert_eq!(to_char(0x6b0), Some('№'));
    }

    #[test]
    fn latin_and_unicode_round_trip() {
        for c in ['H', 'e', ',', ' ', '1', 'é', '€', '\n', '\t', 'щ', 'Ї'] {
            assert_eq!(to_char(from_char(c)), Some(c), "{c:?}");
        }
        assert_eq!(from_char('€'), 0x0100_20ac);
        assert_eq!(to_char(0xffe1), None); // Shift_L types nothing
    }
}
