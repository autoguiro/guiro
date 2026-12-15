use serde::Serialize;

use crate::error::{Error, Result};
use crate::node::{Node, Role, State};

/// States every interactive node normally has; printing them would drown the
/// line. `disabled` is printed instead when `enabled` is missing (D9).
const NOISE: &[State] = &[
    State::Enabled,
    State::Visible,
    State::Showing,
    State::Focusable,
    State::Selectable,
];

/// The `role "name"` part of a §5 line.
#[must_use]
pub fn label(role: Role, name: Option<&str>) -> String {
    match name {
        Some(name) if !name.is_empty() => format!("{role} \"{}\"", one_line(name, true)),
        _ => role.to_string(),
    }
}

/// What stands for a character that commands a terminal instead of showing on
/// it, `None` for every other one. The name of a window may hold any text: an
/// escape sequence in it would move the cursor, retitle the terminal or write
/// its clipboard, and a bidirectional override shows a line other than the one
/// that is there.
fn harmless(ch: char) -> Option<char> {
    match ch {
        // The picture of the control character: `␛` for ESC.
        '\0'..='\u{1f}' => char::from_u32(0x2400 + u32::from(ch)),
        '\u{7f}' => Some('␡'),
        '\u{80}'..='\u{9f}'
        | '\u{2028}'
        | '\u{2029}'
        | '\u{202a}'..='\u{202e}'
        | '\u{2066}'..='\u{2069}' => Some('\u{fffd}'),
        _ => None,
    }
}

/// Text of several lines (an error with the output of an application) with
/// nothing in it that a terminal would obey.
#[must_use]
pub fn printable(text: &str) -> String {
    text.chars()
        .map(|ch| match ch {
            '\n' | '\t' => ch,
            _ => harmless(ch).unwrap_or(ch),
        })
        .collect()
}

/// Text as one §5 line shows it: a line break (`\r\n`, `\n`, `\r`) becomes
/// `⏎`, so a multi-line UIA name does not split the tree. In a quoted name
/// `"` and `\` are escaped as a selector writes them (§3). Other control
/// characters become their pictures.
#[must_use]
pub fn one_line(text: &str, quoted: bool) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push('⏎');
            }
            '\n' => out.push('⏎'),
            '"' | '\\' if quoted => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(harmless(ch).unwrap_or(ch)),
        }
    }
    out
}

/// One line of the §5 text tree:
/// `button "Scan" #scanButton [focused] (invoke,focus)`.
#[must_use]
pub fn node_line(node: &Node, indent: usize) -> String {
    let mut line = "  ".repeat(indent);
    line.push_str(&label(node.role, node.name.as_deref()));
    if let Some(id) = &node.native_id {
        line.push_str(&format!(" #{}", one_line(id, false)));
    }
    let states = significant_states(node);
    if !states.is_empty() {
        line.push_str(&format!(" [{}]", states.join(",")));
    }
    if !node.actions.is_empty() {
        let actions: Vec<String> = node.actions.iter().map(ToString::to_string).collect();
        line.push_str(&format!(" ({})", actions.join(",")));
    }
    // A map read from pixels has nothing but places to tell its elements
    // apart; the place in the window is what a model clicks (§7 `click_at`).
    if node.source == crate::node::Source::Vision
        && node.role != Role::Application
        && let Some(b) = node.window_bounds
    {
        line.push_str(&format!(" @{},{} {}x{}", b.x, b.y, b.w, b.h));
    }
    line
}

fn significant_states(node: &Node) -> Vec<String> {
    let mut states = Vec::new();
    if !node.is_enabled() && !node.actions.is_empty() {
        states.push("disabled".to_owned());
    }
    states.extend(
        node.states
            .iter()
            .filter(|state| !NOISE.contains(state))
            .map(ToString::to_string),
    );
    states
}

/// Whole subtree, one line per node (§5).
#[must_use]
pub fn tree_text(root: &Node) -> String {
    let mut out = String::new();
    write_node(root, 0, &mut out);
    out
}

fn write_node(node: &Node, indent: usize, out: &mut String) {
    out.push_str(&node_line(node, indent));
    out.push('\n');
    for child in node.children.as_deref().unwrap_or_default() {
        write_node(child, indent + 1, out);
    }
}

/// Everything a §5 line does not carry — the text form of `inspect`.
#[must_use]
pub fn node_details(node: &Node) -> String {
    let mut out = node_line(node, 0);
    let mut rows: Vec<(String, String)> = Vec::new();
    if let Some(value) = &node.native_role {
        rows.push(("native_role".to_owned(), value.clone()));
    }
    rows.push(("source".to_owned(), node.source.to_string()));
    if let Some(value) = node.confidence {
        rows.push(("confidence".to_owned(), value.to_string()));
    }
    for (key, value) in [
        ("description", &node.description),
        ("value", &node.value),
        ("class", &node.class),
        ("app", &node.app),
    ] {
        if let Some(value) = value {
            rows.push((key.to_owned(), value.clone()));
        }
    }
    if let Some(pid) = node.pid {
        rows.push(("pid".to_owned(), pid.to_string()));
    }
    if let Some(bounds) = &node.bounds {
        rows.push((
            "bounds".to_owned(),
            format!(
                "x={} y={} w={} h={}",
                bounds.x, bounds.y, bounds.w, bounds.h
            ),
        ));
    }
    if let Some(bounds) = &node.window_bounds {
        rows.push((
            "window_bounds".to_owned(),
            format!(
                "x={} y={} w={} h={}",
                bounds.x, bounds.y, bounds.w, bounds.h
            ),
        ));
    }
    rows.push(("children".to_owned(), node.child_count.to_string()));
    for (key, value) in rows {
        out.push_str(&format!("\n  {key:<12} {}", one_line(&value, false)));
    }
    out.push('\n');
    out
}

/// Pretty JSON, the shape §10 responses and `--format json` share.
pub fn json<T: Serialize>(value: &T) -> Result<String> {
    Ok(serde_json::to_string_pretty(value)?)
}

/// Human-readable form of a §6 error, candidates and fix included: the AI
/// reading a failing test needs them (§11.4).
#[must_use]
pub fn error_text(err: &Error) -> String {
    let mut out = format!("guiro: {}: {}", err.code, err.message);
    if let Some(candidates) = &err.candidates {
        for (index, candidate) in candidates.iter().enumerate() {
            out.push_str(&format!("\n  {}. {candidate}", index + 1));
        }
    }
    if let Some(fix) = &err.fix {
        out.push_str(&format!("\n  fix: {fix}"));
    }
    if let Some(cause) = &err.cause {
        out.push_str(&format!("\n  cause: {cause}"));
    }
    printable(&out)
}
