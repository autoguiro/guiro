//! Rendering snapshots (§1 JSON, §5 text) — these strings are what an AI or a
//! human reads, so they are pinned literally.

use std::path::{Path, PathBuf};

use guiro_core::{
    ActionKind, Bounds, Error, ErrorCode, FixtureProvider, Node, Provider, Role, Selector, Source,
    State, TreeOptions, error_text, find_one, json, node_details, node_line, read_tree, tree_text,
};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

fn sample() -> FixtureProvider {
    FixtureProvider::from_file(&fixture("sample-app.json")).unwrap()
}

fn kesl() -> FixtureProvider {
    FixtureProvider::from_file(&fixture("kesl-gui-probe.json")).unwrap()
}

fn subtree(provider: &dyn Provider, selector: &str, options: &TreeOptions) -> Node {
    let parsed = Selector::parse(selector).unwrap();
    let matched = find_one(provider, &parsed).unwrap();
    read_tree(provider, &matched.handle, matched.node, options).unwrap()
}

fn count_nodes(node: &Node) -> usize {
    1 + node
        .children
        .as_deref()
        .unwrap_or_default()
        .iter()
        .map(count_nodes)
        .sum::<usize>()
}

#[test]
fn node_json_has_the_field_order_of_the_contract() {
    let node = Node {
        role: Role::Button,
        native_role: Some("push button".to_owned()),
        source: Source::A11y,
        confidence: Some(1.0),
        name: Some("Scan".to_owned()),
        description: Some("Start a full scan".to_owned()),
        value: Some("42".to_owned()),
        native_id: Some("scanButton".to_owned()),
        class: Some("QPushButton".to_owned()),
        app: Some("kesl-gui".to_owned()),
        pid: Some(1234),
        bounds: Some(Bounds {
            x: 10,
            y: 20,
            w: 80,
            h: 24,
        }),
        window_bounds: Some(Bounds {
            x: 24,
            y: 428,
            w: 56,
            h: 40,
        }),
        states: [State::Enabled, State::Focusable, State::Visible].into(),
        actions: vec![ActionKind::Invoke, ActionKind::Focus],
        child_count: 0,
        children: Some(Vec::new()),
    };
    assert_eq!(
        json(&node).unwrap(),
        r#"{
  "role": "button",
  "native_role": "push button",
  "source": "a11y",
  "confidence": 1.0,
  "name": "Scan",
  "description": "Start a full scan",
  "value": "42",
  "native_id": "scanButton",
  "class": "QPushButton",
  "app": "kesl-gui",
  "pid": 1234,
  "bounds": {
    "x": 10,
    "y": 20,
    "w": 80,
    "h": 24
  },
  "window_bounds": {
    "x": 24,
    "y": 428,
    "w": 56,
    "h": 40
  },
  "states": [
    "enabled",
    "visible",
    "focusable"
  ],
  "actions": [
    "invoke",
    "focus"
  ],
  "child_count": 0,
  "children": []
}"#
    );
}

#[test]
fn a_field_the_os_did_not_give_is_omitted_not_nulled() {
    let node = Node::new(Role::Pane, Source::Probe);
    assert_eq!(
        json(&node).unwrap(),
        r#"{
  "role": "pane",
  "source": "probe",
  "child_count": 0
}"#
    );
}

#[test]
fn text_tree_is_one_indented_line_per_node() {
    let provider = sample();
    let tree = subtree(&provider, "tab_list", &TreeOptions::default());
    assert_eq!(
        tree_text(&tree),
        r#"tab_list #tabs
  tab "General" [focused,selected] (select,focus)
  tab "Network" (select,focus)
  tab "About" (select,focus)
"#
    );
}

#[test]
fn a_disabled_node_says_so_in_the_text_tree() {
    let provider = sample();
    let tree = subtree(
        &provider,
        r#"group[name="Scan settings"]"#,
        &TreeOptions::default(),
    );
    assert_eq!(
        tree_text(&tree),
        r#"group "Scan settings"
  text "Host" #hostLabel
  edit #hostInput [editable] (set_value,focus)
  check_box "Enable proxy" #proxyCheck [checkable] (toggle,focus)
  button "Scan" #scanButton [default] (invoke,focus)
  button "Scan now" #scanNowButton (invoke,focus)
  button "Reports" #reportsButton [disabled] (invoke,focus)
  edit "Password" #passwordInput [editable,protected] (set_value,focus)
"#
    );
}

#[test]
fn invisible_nodes_are_hidden_unless_all() {
    let provider = kesl();
    let (handle, node) = provider.apps().unwrap().remove(0);
    let visible = read_tree(&provider, &handle, node.clone(), &TreeOptions::default()).unwrap();
    let all = read_tree(
        &provider,
        &handle,
        node,
        &TreeOptions {
            all: true,
            ..TreeOptions::default()
        },
    )
    .unwrap();
    assert_eq!(count_nodes(&all), 373);
    assert!(count_nodes(&visible) < count_nodes(&all));
    assert!(tree_text(&all).contains("button \"Reports\""));
}

#[test]
fn depth_limits_how_far_the_walk_goes() {
    let provider = sample();
    let (handle, node) = provider.apps().unwrap().remove(0);
    let tree = read_tree(
        &provider,
        &handle,
        node,
        &TreeOptions {
            depth: Some(2),
            ..TreeOptions::default()
        },
    )
    .unwrap();
    assert_eq!(
        tree_text(&tree),
        r#"application "sample-app" [focused]
  window "Sample Application" #mainWindow [focused]
    menu_bar
    tab_list #tabs
    tab_panel "General"
    status_bar
"#
    );
}

#[test]
fn source_keeps_only_one_rung_of_the_ladder() {
    let provider = kesl();
    let (handle, node) = provider.apps().unwrap().remove(0);
    let tree = read_tree(
        &provider,
        &handle,
        node,
        &TreeOptions {
            source: Some(Source::A11y),
            ..TreeOptions::default()
        },
    )
    .unwrap();
    assert_eq!(count_nodes(&tree), 1);
}

#[test]
fn inspect_shows_what_the_one_line_format_leaves_out() {
    let provider = sample();
    let node = provider
        .node(
            &find_one(
                &provider,
                &Selector::parse(r#"*[id="scanButton"]"#).unwrap(),
            )
            .unwrap()
            .handle,
        )
        .unwrap();
    assert_eq!(
        node_line(&node, 0),
        r#"button "Scan" #scanButton [default] (invoke,focus)"#
    );
    assert_eq!(
        node_details(&node),
        r#"button "Scan" #scanButton [default] (invoke,focus)
  native_role  push button
  source       a11y
  description  Start a full scan
  app          sample-app
  pid          4242
  bounds       x=120 y=480 w=80 h=24
  children     0
"#
    );
}

#[test]
fn an_error_reads_as_the_body_of_section_six() {
    let err = Error::new(ErrorCode::PermissionDenied, "AT-SPI is disabled")
        .with_fix("gsettings set … IsEnabled true");
    assert_eq!(
        json(&err).unwrap(),
        r#"{
  "error": "permission_denied",
  "message": "AT-SPI is disabled",
  "fix": "gsettings set … IsEnabled true"
}"#
    );
    assert_eq!(err.to_string(), "permission_denied: AT-SPI is disabled");
}

#[test]
fn an_error_text_lists_candidates_and_the_fix() {
    let err = Error::ambiguous(
        r#"2 nodes match "button[name~="scan"]""#,
        vec![
            r#"window > button "Scan""#.to_owned(),
            r#"window > button "Scan now""#.to_owned(),
        ],
    )
    .with_fix("narrow the selector");
    assert_eq!(
        error_text(&err),
        r#"guiro: ambiguous: 2 nodes match "button[name~="scan"]"
  1. window > button "Scan"
  2. window > button "Scan now"
  fix: narrow the selector"#
    );
}

#[test]
fn a_vision_line_ends_with_its_place_in_the_window() {
    let mut node = Node::new(Role::Button, Source::Vision);
    node.name = Some("View".to_owned());
    node.actions = vec![ActionKind::Invoke];
    node.states = [State::Enabled, State::Visible].into();
    node.window_bounds = Some(Bounds {
        x: 24,
        y: 428,
        w: 56,
        h: 40,
    });
    assert_eq!(
        node_line(&node, 1),
        r#"  button "View" (invoke) @24,428 56x40"#
    );
    // Other sources keep the line of §5 as it was.
    node.source = Source::Probe;
    assert_eq!(node_line(&node, 0), r#"button "View" (invoke)"#);
}

#[test]
fn a_multi_line_name_stays_on_one_line() {
    // UIA names such as Notepad's status bar `Line 1,\r\nColumn 1` (batch 11).
    let provider = FixtureProvider::from_json(
        r#"{
          "role": "application", "source": "a11y", "name": "n", "app": "n", "pid": 7, "states": ["enabled"],
          "children": [
            {"role": "text", "name": "Line 1,\r\nColumn 1", "native_id": "a\nb", "states": ["enabled", "visible"]},
            {"role": "button", "name": "say \"hi\" \\ bye", "states": ["enabled", "visible"]}
          ]
        }"#,
    )
    .unwrap();
    let (app, _) = provider.apps().unwrap().remove(0);
    let children = provider.children(&app).unwrap();
    assert_eq!(
        node_line(&children[0].1, 0),
        "text \"Line 1,⏎Column 1\" #a⏎b"
    );
    assert_eq!(
        node_line(&children[1].1, 0),
        r#"button "say \"hi\" \\ bye""#
    );
    // The quoted name in the line is the selector value: copy it, and it matches.
    let text = format!("button[name=\"{}\"]", r#"say \"hi\" \\ bye"#);
    assert_eq!(
        find_one(&provider, &Selector::parse(&text).unwrap())
            .unwrap()
            .handle,
        children[1].0
    );
    // JSON keeps the name as the toolkit gave it.
    assert!(
        json(&children[0].1)
            .unwrap()
            .contains(r#""Line 1,\r\nColumn 1""#)
    );
}
