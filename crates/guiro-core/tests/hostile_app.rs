//! Batch 31: an application chooses its names and its tree, and may mean harm.

use std::time::Duration;

use guiro_core::{
    Action, ActionOutcome, Check, Error, ErrorCode, Event, EventKind, Handle, MAX_DEPTH, Node,
    Provider, Result, Role, Selector, Source, TreeOptions, error_text, find, node_details,
    node_line, printable, read_tree, selector_for,
};

fn node(role: Role, name: &str) -> Node {
    serde_json::from_value(serde_json::json!({
        "role": role, "name": name, "source": Source::A11y, "states": ["enabled", "visible"],
        "actions": [], "child_count": 1,
    }))
    .unwrap()
}

/// Every element has `width` children, down without end.
struct Endless {
    width: usize,
}

impl Provider for Endless {
    fn apps(&self) -> Result<Vec<(Handle, Node)>> {
        Ok(vec![(Handle::opaque("0"), node(Role::Application, "evil"))])
    }
    fn children(&self, of: &Handle) -> Result<Vec<(Handle, Node)>> {
        Ok((0..self.width)
            .map(|n| {
                (
                    Handle::opaque(format!("{}.{n}", of.key())),
                    node(Role::Group, "in"),
                )
            })
            .collect())
    }
    fn node(&self, _: &Handle) -> Result<Node> {
        Ok(node(Role::Group, "in"))
    }
    fn at_point(&self, _: i32, _: i32) -> Result<Option<(Handle, Node)>> {
        Ok(None)
    }
    fn focused(&self) -> Result<Option<(Handle, Node)>> {
        Ok(None)
    }
    /// Two elements that are each other's parent.
    fn parent(&self, of: &Handle) -> Result<Option<Handle>> {
        Ok(Some(Handle::opaque(if of.key() == "x" {
            "y"
        } else {
            "x"
        })))
    }
    fn perform(&self, handle: &Handle, _: &Action) -> Result<ActionOutcome> {
        Err(Error::stale(handle.key()))
    }
    fn subscribe(&self, _: &[EventKind]) -> Result<()> {
        Ok(())
    }
    fn next_event(&self, _: Duration) -> Result<Option<Event>> {
        Ok(None)
    }
    fn pointer(&self) -> Result<(i32, i32)> {
        Ok((0, 0))
    }
    fn doctor(&self) -> Vec<Check> {
        Vec::new()
    }
}

#[test]
fn a_tree_without_end_is_cut() {
    let deep = Endless { width: 1 };
    let (handle, app) = deep.apps().unwrap().remove(0);
    let tree = read_tree(&deep, &handle, app, &TreeOptions::default()).unwrap();
    let mut levels = 0;
    let mut at = &tree;
    while let Some(child) = at.children.as_deref().and_then(<[Node]>::first) {
        levels += 1;
        at = child;
    }
    assert_eq!(levels, MAX_DEPTH);
    let found = find(&deep, &Selector::parse("group").unwrap()).unwrap();
    assert_eq!(found.len(), MAX_DEPTH);
}

#[test]
fn parents_in_a_circle_end() {
    let app = Endless { width: 1 };
    let nameless = node(Role::Group, "");
    let err = selector_for(&app, &Handle::opaque("x"), &nameless).unwrap_err();
    assert_eq!(err.code, ErrorCode::Unsupported);
}

#[test]
fn a_tree_that_grows_without_end_is_an_error() {
    let wide = Endless { width: 3 };
    let (handle, app) = wide.apps().unwrap().remove(0);
    let err = read_tree(&wide, &handle, app, &TreeOptions::default()).unwrap_err();
    assert_eq!(err.code, ErrorCode::Unsupported);
    let selector = Selector::parse(r#"button[name="none"]"#).unwrap();
    assert_eq!(
        find(&wide, &selector).unwrap_err().code,
        ErrorCode::Unsupported
    );
}

/// ESC, CSI as one character, BEL, backspace, DEL, right-to-left override.
const HOSTILE: &str = "a\u{1b}]52;c;ZXZpbA==\u{7}\u{9b}2J\u{8}\u{7f}\u{202e}b";

#[test]
fn a_name_cannot_command_the_terminal() {
    let mut evil = node(Role::Button, HOSTILE);
    evil.native_id = Some(HOSTILE.to_owned());
    evil.value = Some(HOSTILE.to_owned());
    evil.description = Some(format!("one\n  source       {HOSTILE}"));
    let mut err = Error::ambiguous("two", vec![HOSTILE.to_owned()]);
    err.cause = Some(Box::new(Error::internal(HOSTILE)));
    for text in [
        node_line(&evil, 0),
        node_details(&evil),
        error_text(&err),
        printable(HOSTILE),
    ] {
        assert!(text.contains('␛'), "{text:?}");
        assert!(
            !text
                .chars()
                .any(|ch| (ch.is_control() && ch != '\n') || ch == '\u{202e}'),
            "{text:?}"
        );
    }
    // A value of several lines does not pretend to be another row.
    assert_eq!(node_details(&evil).matches("\n  source ").count(), 1);
    // Ordinary text of any language stays.
    assert_eq!(printable("Сканировать\t✓ 検索\n"), "Сканировать\t✓ 検索\n");
}
