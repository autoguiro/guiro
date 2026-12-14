//! Drawing marks over RGBA pixels (§12): straight alpha blending, the
//! built-in bitmap font, no dependencies.

use super::font;
use super::{Mark, MarkKind, Origin, Point};
use crate::action::{MouseButton, Via};
use crate::image::Image;

/// A click: `#FF3B30`, the fill at alpha 0.45, the ring at 0.8 (D22).
pub const CLICK_COLOR: [u8; 3] = [0xFF, 0x3B, 0x30];
pub const CLICK_ALPHA: f32 = 0.45;
pub const RING_ALPHA: f32 = 0.8;
/// The click circle, in picture pixels.
pub const CLICK_RADIUS: i64 = 28;
/// The frame around an element hit by a semantic action, in picture pixels.
pub const FRAME_WIDTH: i64 = 3;
/// Keys: `#0A84FF` at alpha 0.6 under white text.
pub const KEYS_COLOR: [u8; 3] = [0x0A, 0x84, 0xFF];
pub const KEYS_ALPHA: f32 = 0.6;
/// How long a click (or a frame) stays, in ms.
pub const CLICK_MS: u64 = 600;
/// How long the plaque stays after the last key, in ms.
pub const KEYS_MS: u64 = 1500;
/// Keys closer than this join one plaque, in ms.
pub const KEYS_GLUE_MS: u64 = 1500;
/// The plaque shows the end of the text: this many characters.
pub const KEYS_TAIL: usize = 40;

const RING_WIDTH: i64 = 3;
/// The second ring of a double click, outside the first.
const RING_GAP: i64 = 5;
const WHITE: [u8; 3] = [0xFF, 0xFF, 0xFF];

/// Draws `marks` over `image`, which shows the screen from `origin` at
/// `scale` picture pixels per screen unit.
///
/// `now` is a video frame's time (`Mark::t` base): each mark is visible for
/// its time and fades over the last third of it; marks later than `now` are
/// not drawn. `None` is a still: every mark given is drawn without fading —
/// pass [`last_action`] for the marks of the last action.
pub fn draw(image: &mut Image, marks: &[Mark], now: Option<u64>, origin: &Origin, scale: f64) {
    let text_scale = if image.width >= 1280 { 2 } else { 1 };
    for mark in marks.iter().filter(|mark| mark.kind != MarkKind::Keys) {
        let Some(alpha) = visibility(mark.t, now, CLICK_MS) else {
            continue;
        };
        let pointlike = mark.kind == MarkKind::Click || mark.via == Via::Input;
        if pointlike {
            if let Some((x, y)) = place_point(mark, origin, scale) {
                click(image, x, y, mark, alpha);
            }
        } else if let Some(rect) = place_rect(mark, origin, scale) {
            frame(image, rect, &mark.action.to_string(), alpha, text_scale);
        }
    }

    let keys: Vec<&Mark> = marks
        .iter()
        .filter(|mark| mark.kind == MarkKind::Keys)
        .filter(|mark| now.is_none_or(|now| mark.t <= now))
        .filter(|mark| mark.pid.is_none() || origin.pid.is_none() || mark.pid == origin.pid)
        .collect();
    let group = last_group(&keys);
    if let Some(last) = group.last()
        && let Some(alpha) = visibility(last.t, now, KEYS_MS)
    {
        let text = keys_text(group.iter().copied());
        plaque(image, &text, alpha, text_scale);
    }
}

/// The marks of the last action in `marks`: the last one, and for keys the
/// keys glued to it (`H e l l o` is one action on the plaque).
#[must_use]
pub fn last_action(marks: &[Mark]) -> &[Mark] {
    let Some(last) = marks.last() else {
        return marks;
    };
    let mut start = marks.len() - 1;
    if last.kind == MarkKind::Keys {
        while start > 0
            && marks[start - 1].kind == MarkKind::Keys
            && marks[start].t.saturating_sub(marks[start - 1].t) <= KEYS_GLUE_MS
        {
            start -= 1;
        }
    }
    &marks[start..]
}

/// The run of keys at the end of `keys` whose gaps are within the glue time.
fn last_group<'a>(keys: &[&'a Mark]) -> Vec<&'a Mark> {
    let Some(mut start) = keys.len().checked_sub(1) else {
        return Vec::new();
    };
    while start > 0 && keys[start].t.saturating_sub(keys[start - 1].t) <= KEYS_GLUE_MS {
        start -= 1;
    }
    keys[start..].to_vec()
}

/// The plaque's text for glued keys: typed text runs together, chords stand
/// apart (`Hello`, `Ctrl+A Del`), and only the last [`KEYS_TAIL`] characters.
pub fn keys_text<'a>(marks: impl IntoIterator<Item = &'a Mark>) -> String {
    let mut out = String::new();
    let mut after_chord = false;
    for mark in marks {
        if let Some(chord) = &mark.chord {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(&pretty_chord(chord));
            after_chord = true;
        } else if let Some(text) = &mark.text {
            if after_chord {
                out.push(' ');
            }
            out.push_str(text);
            after_chord = false;
        }
    }
    let count = out.chars().count();
    out.chars().skip(count.saturating_sub(KEYS_TAIL)).collect()
}

/// `ctrl+s` → `Ctrl+S`, `delete` → `Del`.
#[must_use]
pub fn pretty_chord(chord: &str) -> String {
    chord
        .split('+')
        .map(|part| {
            let lower = part.trim().to_lowercase();
            match lower.as_str() {
                "ctrl" | "control" | "lctrl" | "rctrl" => "Ctrl".to_owned(),
                "delete" | "del" => "Del".to_owned(),
                "escape" | "esc" => "Esc".to_owned(),
                "pageup" | "pgup" => "PgUp".to_owned(),
                "pagedown" | "pgdn" => "PgDn".to_owned(),
                "return" => "Enter".to_owned(),
                "meta" | "super" | "win" => "Super".to_owned(),
                _ => {
                    let mut chars = lower.chars();
                    match chars.next() {
                        Some(first) => first.to_uppercase().chain(chars).collect(),
                        None => "+".to_owned(),
                    }
                }
            }
        })
        .collect::<Vec<_>>()
        .join("+")
}

/// The alpha factor of a mark of `duration` ms at `now`: `None` when it is
/// not (or not yet) visible; 1 for two thirds, then down to 0.
fn visibility(t: u64, now: Option<u64>, duration: u64) -> Option<f32> {
    let Some(now) = now else {
        return Some(1.0);
    };
    if now < t {
        return None;
    }
    let age = now - t;
    if age >= duration {
        return None;
    }
    let tail = duration / 3;
    if age <= duration - tail {
        return Some(1.0);
    }
    #[allow(clippy::cast_precision_loss)]
    Some((duration - age) as f32 / tail as f32)
}

// ---- placing marks in the picture ---------------------------------------------------

/// A mark's element rectangle in picture pixels: from screen coordinates
/// when both sides have them, else from window coordinates of the same window.
fn place_rect(mark: &Mark, origin: &Origin, scale: f64) -> Option<(f64, f64, f64, f64)> {
    let map = |b: crate::node::Bounds, (ox, oy): (i32, i32)| {
        (
            f64::from(b.x - ox) * scale,
            f64::from(b.y - oy) * scale,
            f64::from(b.w) * scale,
            f64::from(b.h) * scale,
        )
    };
    if let (Some(bounds), Some(at)) = (mark.bounds, origin.screen) {
        return Some(map(bounds, at));
    }
    if let (Some(bounds), Some(at)) = (mark.window_bounds, origin.window)
        && mark.pid == origin.pid
    {
        return Some(map(bounds, at));
    }
    None
}

/// A click's point in picture pixels.
fn place_point(mark: &Mark, origin: &Origin, scale: f64) -> Option<(f64, f64)> {
    if let Some(Point { x, y }) = mark.at {
        let (ox, oy) = origin.screen?;
        return Some((f64::from(x - ox) * scale, f64::from(y - oy) * scale));
    }
    place_rect(mark, origin, scale).map(|(x, y, w, h)| (x + w / 2.0, y + h / 2.0))
}

// ---- the shapes ------------------------------------------------------------------------

#[allow(clippy::cast_possible_truncation)]
fn round(value: f64) -> i64 {
    value.round() as i64
}

fn click(image: &mut Image, x: f64, y: f64, mark: &Mark, alpha: f32) {
    let (cx, cy) = (round(x), round(y));
    if cx < 0 || cy < 0 || cx >= i64::from(image.width) || cy >= i64::from(image.height) {
        return; // outside the picture: not drawn (§12)
    }
    let double = mark.count.unwrap_or(1) >= 2;
    let outer = if double {
        CLICK_RADIUS + RING_GAP + RING_WIDTH
    } else {
        CLICK_RADIUS
    };
    let inner = CLICK_RADIUS - RING_WIDTH;
    for py in cy - outer..=cy + outer {
        for px in cx - outer..=cx + outer {
            let d2 = (px - cx).pow(2) + (py - cy).pow(2);
            let a = if d2 <= inner * inner {
                CLICK_ALPHA
            } else if d2 <= CLICK_RADIUS * CLICK_RADIUS
                || (double
                    && d2 > (CLICK_RADIUS + RING_GAP).pow(2)
                    && d2 <= (CLICK_RADIUS + RING_GAP + RING_WIDTH).pow(2))
            {
                RING_ALPHA
            } else {
                continue;
            };
            blend(image, px, py, CLICK_COLOR, a * alpha);
        }
    }
    let letter = match mark.button {
        Some(MouseButton::Right) => Some("R"),
        Some(MouseButton::Middle) => Some("M"),
        _ => None,
    };
    if let Some(letter) = letter {
        let s = 2;
        let w = i64::from(font::WIDTH) * s;
        let h = i64::from(font::HEIGHT) * s;
        text(image, cx - w / 2, cy - h / 2, letter, s, WHITE, alpha);
    }
}

fn frame(image: &mut Image, rect: (f64, f64, f64, f64), label: &str, alpha: f32, s: i64) {
    let (x0, y0) = (round(rect.0), round(rect.1));
    let (x1, y1) = (round(rect.0 + rect.2), round(rect.1 + rect.3));
    if x1 <= 0 || y1 <= 0 || x0 >= i64::from(image.width) || y0 >= i64::from(image.height) {
        return;
    }
    let (ox0, oy0, ox1, oy1) = (
        x0 - FRAME_WIDTH,
        y0 - FRAME_WIDTH,
        x1 + FRAME_WIDTH,
        y1 + FRAME_WIDTH,
    );
    for py in oy0..oy1 {
        for px in ox0..ox1 {
            if px >= x0 && px < x1 && py >= y0 && py < y1 {
                continue;
            }
            blend(image, px, py, CLICK_COLOR, CLICK_ALPHA * alpha);
        }
    }
    // The action's name on a label above the frame (below it at the top edge).
    let pad = 2 * s;
    let w = text_width(label, s) + 2 * pad;
    let h = i64::from(font::HEIGHT) * s + 2 * pad;
    let ly = if oy0 - h >= 0 { oy0 - h } else { oy1 };
    fill(image, ox0, ly, w, h, CLICK_COLOR, RING_ALPHA * alpha, 0);
    text(image, ox0 + pad, ly + pad, label, s, WHITE, alpha);
}

fn plaque(image: &mut Image, label: &str, alpha: f32, s: i64) {
    let pad_x = 10 * s;
    let pad_y = 6 * s;
    let w = text_width(label, s) + 2 * pad_x;
    let h = i64::from(font::HEIGHT) * s + 2 * pad_y;
    let x = (i64::from(image.width) - w) / 2;
    let y = i64::from(image.height) - h - 16 * s;
    let y = y.max(0);
    fill(image, x, y, w, h, KEYS_COLOR, KEYS_ALPHA * alpha, 6 * s);
    text(image, x + pad_x, y + pad_y, label, s, WHITE, alpha);
}

fn text_width(text: &str, s: i64) -> i64 {
    i64::try_from(text.chars().count()).unwrap_or(0) * i64::from(font::WIDTH) * s
}

/// A rectangle, its corners cut round with `radius`.
#[allow(clippy::too_many_arguments)]
fn fill(image: &mut Image, x: i64, y: i64, w: i64, h: i64, color: [u8; 3], a: f32, radius: i64) {
    for py in y..y + h {
        for px in x..x + w {
            if radius > 0 {
                let dx = (x + radius - px).max(px - (x + w - 1 - radius)).max(0);
                let dy = (y + radius - py).max(py - (y + h - 1 - radius)).max(0);
                if dx * dx + dy * dy > radius * radius {
                    continue;
                }
            }
            blend(image, px, py, color, a);
        }
    }
}

/// Text in the built-in font, `s` times enlarged; a character outside the
/// font is `?`.
fn text(image: &mut Image, x: i64, y: i64, text: &str, s: i64, color: [u8; 3], a: f32) {
    let question = font::index('?').unwrap_or(0);
    let advance = i64::from(font::WIDTH) * s;
    for (i, ch) in text.chars().enumerate() {
        let glyph = &font::GLYPHS[font::index(ch).unwrap_or(question)];
        let gx = x + i64::try_from(i).unwrap_or(0) * advance;
        for (row, bits) in glyph.iter().enumerate() {
            for col in 0..font::WIDTH {
                if bits & (0x80 >> col) == 0 {
                    continue;
                }
                let px = gx + i64::from(col) * s;
                let py = y + i64::try_from(row).unwrap_or(0) * s;
                for dy in 0..s {
                    for dx in 0..s {
                        blend(image, px + dx, py + dy, color, a);
                    }
                }
            }
        }
    }
}

/// `color` over the pixel at `a`; the pixel keeps its own alpha.
fn blend(image: &mut Image, x: i64, y: i64, color: [u8; 3], a: f32) {
    if x < 0 || y < 0 || x >= i64::from(image.width) || y >= i64::from(image.height) || a <= 0.0 {
        return;
    }
    let (Ok(x), Ok(y), Ok(width)) = (
        usize::try_from(x),
        usize::try_from(y),
        usize::try_from(image.width),
    ) else {
        return;
    };
    let at = (y * width + x) * 4;
    let a = a.min(1.0);
    for (channel, value) in image.rgba[at..at + 3].iter_mut().zip(color) {
        let mixed = f32::from(*channel) * (1.0 - a) + f32::from(value) * a;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        {
            *channel = mixed.round().clamp(0.0, 255.0) as u8;
        }
    }
}
