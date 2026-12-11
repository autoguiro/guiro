//! Batch 03 task 4: the selector generated for a node must find exactly that
//! node — for every node of both fixtures, whatever its role, name or depth.

use std::path::{Path, PathBuf};

use hangui_core::{
    FixtureProvider, Handle, Node, Provider, Selector, find, find_one, selector_for,
};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

fn walk(provider: &dyn Provider, handle: &Handle, node: &Node, out: &mut Vec<(Handle, Node)>) {
    out.push((handle.clone(), node.clone()));
    for (child, child_node) in provider.children(handle).unwrap() {
        walk(provider, &child, &child_node, out);
    }
}

fn every_node(provider: &FixtureProvider) -> Vec<(Handle, Node)> {
    let mut out = Vec::new();
    for (handle, node) in provider.apps().unwrap() {
        walk(provider, &handle, &node, &mut out);
    }
    out
}

fn check(name: &str) -> (usize, usize, usize) {
    let provider = FixtureProvider::from_file(&fixture(name)).unwrap();
    let nodes = every_node(&provider);
    assert!(nodes.len() > 10, "{name}: fixture too small to be a test");

    let mut by_id = 0;
    let mut by_name = 0;
    let mut by_path = 0;
    let mut by_head = 0;
    for (handle, node) in &nodes {
        let text = selector_for(&provider, handle, node)
            .unwrap_or_else(|err| panic!("{name}: selector for {node:?}: {err}"));
        // The generated selector must parse and address exactly this node.
        let matched = find_one(&provider, &Selector::parse(&text).unwrap())
            .unwrap_or_else(|err| panic!("{name}: {text:?} does not match one node: {err}"));
        assert_eq!(
            &matched.handle, handle,
            "{name}: {text:?} matched another node"
        );
        // And it must not be ambiguous, which `find` proves by counting.
        assert_eq!(
            find(&provider, &Selector::parse(&text).unwrap())
                .unwrap()
                .len(),
            1
        );

        // `head >> …` is the id or name form, `head > *:nth(…)` the path form.
        match text.split_once(">>") {
            Some((_, tail)) if tail.contains("[id=") => by_id += 1,
            Some((_, tail)) if tail.contains("[name=") => by_name += 1,
            None if text.contains(":nth(") => by_path += 1,
            _ => by_head += 1, // the application node itself
        }
    }
    assert_eq!(
        by_id + by_name + by_path + by_head,
        nodes.len(),
        "{name}: every node was classified"
    );
    println!(
        "{name}: {} nodes — by id {by_id}, by name {by_name}, by path {by_path}, app {by_head}",
        nodes.len()
    );
    (by_id, by_name, by_path)
}

#[test]
fn every_node_of_the_sample_fixture_is_addressable() {
    let (by_id, by_name, by_path) = check("sample-app.json");
    // All three strategies have to be exercised by a real fixture, otherwise
    // the test would pass with a generator that always returns the path.
    assert!(by_id > 0, "no selector used `id`");
    assert!(by_name > 0, "no selector used `name`");
    assert!(by_path > 0, "no selector used a `:nth` path");
}

#[test]
fn every_node_of_the_probe_fixture_is_addressable() {
    // The QML tree of batch 01 carries no accessible ids, so names and paths
    // have to cover it between them.
    let (by_id, by_name, by_path) = check("kesl-gui-probe.json");
    assert!(
        by_id + by_name + by_path > 0,
        "no selector addressed a node"
    );
}

/// The generated selector is app-scoped (§11.3 `Locator` prefixes a selector
/// the same way), and the shortest strategy that is unique wins.
#[test]
fn the_shortest_unique_form_wins() {
    let provider = FixtureProvider::from_file(&fixture("sample-app.json")).unwrap();
    let nodes = every_node(&provider);
    let scan = nodes
        .iter()
        .find(|(_, node)| node.name.as_deref() == Some("Scan"))
        .expect("the sample fixture has a Scan button");
    let text = selector_for(&provider, &scan.0, &scan.1).unwrap();
    assert!(
        text.starts_with("application[name=\"sample-app\"]"),
        "{text}"
    );
    assert!(
        !text.contains(":nth("),
        "a unique name needs no path: {text}"
    );

    // A node with no name and no id falls back to the path.
    let anonymous = nodes
        .iter()
        .find(|(_, node)| node.name.is_none() && node.native_id.is_none())
        .expect("the sample fixture has an anonymous node");
    let text = selector_for(&provider, &anonymous.0, &anonymous.1).unwrap();
    assert!(text.contains(":nth("), "{text}");
}

#[test]
fn an_id_with_a_quote_falls_back_instead_of_failing() {
    // §3 cannot write `"` inside a value, so the generated selector must not
    // try: it falls back to the name.
    let provider = FixtureProvider::from_json(
        r#"{
          "role": "application", "source": "a11y", "name": "q", "app": "q", "pid": 9, "states": ["enabled"],
          "children": [
            {"role": "button", "name": "Go", "native_id": "say \"hi\"",
             "states": ["enabled", "visible"]}
          ]
        }"#,
    )
    .unwrap();
    let (app, _) = provider.apps().unwrap().remove(0);
    let (handle, node) = provider.children(&app).unwrap().remove(0);
    assert_eq!(node.native_id.as_deref(), Some(r#"say "hi""#));
    let text = selector_for(&provider, &handle, &node).unwrap();
    assert_eq!(text, r#"application[name="q"] >> button[name="Go"]"#);
    let matched = find_one(&provider, &Selector::parse(&text).unwrap()).unwrap();
    assert_eq!(matched.handle, handle);
}
