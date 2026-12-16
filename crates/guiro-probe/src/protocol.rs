//! The wire format of contracts.md §9: one JSON line per request and reply.

use std::collections::BTreeMap;

use guiro_core::{Error, ErrorCode, Result, Via};
use serde::Deserialize;
use serde_json::{Value, json};

/// One connection to a probe. A request is one line without the newline;
/// the reply is the next line the probe writes.
pub trait Transport: Send {
    fn request(&mut self, line: &str) -> Result<String>;
}

/// `{"cmd":"hello"}`: who answers on the socket.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Hello {
    pub toolkit: String,
    pub version: String,
    pub pid: u32,
    #[serde(default)]
    pub app: String,
    /// The Qt platform plugin (`xcb`, `windows`, `wayland`): window geometry
    /// is global on X11 and Windows, not on Wayland (§1 `bounds`).
    #[serde(default)]
    pub platform: Option<String>,
    pub protocol: u32,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct TreeReply {
    #[serde(default)]
    pub app: String,
    #[serde(default)]
    pub platform: Option<String>,
    pub windows: Vec<Window>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Window {
    pub id: String,
    pub class: String,
    #[serde(default)]
    pub title: String,
    pub visible: bool,
    #[serde(default)]
    pub active: bool,
    pub geometry: Rect,
    pub root: Option<Item>,
}

/// A `QWidget` or `QQuickItem`, as the probe reports it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Item {
    pub id: String,
    pub class: String,
    #[serde(rename = "objectName", default)]
    pub object_name: Option<String>,
    pub visible: bool,
    pub enabled: bool,
    #[serde(default)]
    pub focused: bool,
    /// Coordinates inside the window.
    pub rect: Rect,
    /// `QQuickItem::z`, absent when 0: Qt Quick draws and hit-tests siblings
    /// by `z`, then by their order (a `Controls 2` window's background is a
    /// later sibling with `z: -1`, drawn under the content).
    #[serde(default)]
    pub z: f64,
    #[serde(default)]
    pub props: BTreeMap<String, String>,
    /// Properties among `text`, `value`, `checked` that can be set.
    #[serde(default)]
    pub writable: Vec<String>,
    /// Methods among `click()`, `clicked()`, `toggle()` the object has.
    #[serde(default)]
    pub methods: Vec<String>,
    pub acc: Option<Acc>,
    #[serde(default)]
    pub children: Vec<Item>,
    /// Set when `depth` cut the children off.
    #[serde(default)]
    pub child_count: Option<usize>,
}

/// What `QAccessible::queryAccessibleInterface` said about the object.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Acc {
    /// `QAccessible::Role`.
    pub role: i64,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub value: Option<String>,
    #[serde(default)]
    pub states: Vec<String>,
    /// `QAccessibleActionInterface` names: `Press`, `SetFocus`, `Toggle`, ...
    #[serde(default)]
    pub actions: Vec<String>,
}

pub fn hello_request() -> String {
    json!({ "cmd": "hello" }).to_string()
}

pub fn tree_request() -> String {
    json!({ "cmd": "tree" }).to_string()
}

/// Parses a reply line, turning a §6 error body into an `Error`.
pub fn parse_reply<T: serde::de::DeserializeOwned>(line: &str) -> Result<T> {
    let value: Value = serde_json::from_str(line).map_err(|err| {
        Error::internal(format!("the probe sent something that is not JSON: {err}"))
    })?;
    if let Some(err) = reply_error(&value) {
        return Err(err);
    }
    serde_json::from_value(value)
        .map_err(|err| Error::internal(format!("the probe's reply has an unexpected shape: {err}")))
}

/// `{"ok":true,"via":…}` of `act`, `key` and `type`.
pub fn parse_done(line: &str) -> Result<Via> {
    #[derive(Deserialize)]
    struct Done {
        ok: bool,
        via: String,
    }
    let done: Done = parse_reply(line)?;
    if !done.ok {
        return Err(Error::internal(
            "the probe answered ok: false without an error",
        ));
    }
    done.via
        .parse()
        .map_err(|_| Error::internal(format!("the probe answered an unknown via `{}`", done.via)))
}

fn reply_error(value: &Value) -> Option<Error> {
    let code = value.get("error")?.as_str()?;
    let message = value
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("the probe gave no message");
    let code = match code.parse::<ErrorCode>() {
        Ok(code) => code,
        Err(_) => ErrorCode::Internal,
    };
    Some(Error::new(code, format!("probe: {message}")))
}

/// The map of a large window is a few MB. The probe runs inside the
/// application, which could answer without end.
const MAX_REPLY: u64 = 64 * 1024 * 1024;

/// One line of answer; empty when the connection is closed.
pub(crate) fn read_reply(reader: &mut impl std::io::BufRead) -> std::io::Result<String> {
    read_line(reader, MAX_REPLY)
}

fn read_line(reader: &mut impl std::io::BufRead, max: u64) -> std::io::Result<String> {
    use std::io::{BufRead as _, Read as _};
    let mut reply = String::new();
    reader.take(max).read_line(&mut reply)?;
    if reply.len() as u64 == max && !reply.ends_with('\n') {
        return Err(std::io::Error::other("its answer does not end"));
    }
    Ok(reply)
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_answer_without_end_is_given_up() {
        let read = |text: &str| super::read_line(&mut text.as_bytes(), 4);
        assert_eq!(read("abc\nd").unwrap(), "abc\n");
        assert_eq!(read("ab").unwrap(), "ab");
        assert_eq!(read("").unwrap(), "");
        assert!(read("abcdefgh").is_err());
    }

    use super::*;

    #[test]
    fn errors_keep_their_code() {
        let err = parse_done(r#"{"error":"disabled","message":"the element is not enabled"}"#)
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::Disabled);
        assert_eq!(err.message, "probe: the element is not enabled");

        let err = parse_done(r#"{"error":"something_new","message":"x"}"#).unwrap_err();
        assert_eq!(err.code, ErrorCode::Internal);
    }

    #[test]
    fn done_names_the_rung() {
        assert_eq!(
            parse_done(r#"{"ok":true,"via":"semantic"}"#).unwrap(),
            Via::Semantic
        );
        assert_eq!(
            parse_done(r#"{"ok":true,"via":"in_process"}"#).unwrap(),
            Via::InProcess
        );
        assert!(parse_done("garbage").is_err());
    }
}
