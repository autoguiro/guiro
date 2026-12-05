//! Matching over `FixtureProvider`: combinators, `:nth`, attribute operators,
//! and the two errors a caller must be able to tell apart (§3, §6).

use std::path::{Path, PathBuf};

use hangui_core::{ErrorCode, FixtureProvider, Provider, Role, Selector, find, find_one};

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

fn names(provider: &dyn Provider, selector: &str) -> Vec<Option<String>> {
    let parsed = Selector::parse(selector).unwrap();
    find(provider, &parsed)
        .unwrap()
        .iter()
        .map(|matched| matched.node.name.clone())
        .collect()
}

fn count(provider: &dyn Provider, selector: &str) -> usize {
    names(provider, selector).len()
}

#[test]
fn child_combinator_only_reaches_direct_children() {
    let provider = sample();
    assert_eq!(
        names(&provider, r#"window[name="Sample Application"] > tab_list"#).len(),
        1
    );
    // `tab` is a grandchild of the window, so `>` finds nothing …
    assert_eq!(
        count(&provider, r#"window[name="Sample Application"] > tab"#),
        0
    );
    // … and `>>` finds all three.
    assert_eq!(
        count(&provider, r#"window[name="Sample Application"] >> tab"#),
        3
    );
}

#[test]
fn nth_counts_matching_siblings_from_one() {
    let provider = sample();
    assert_eq!(
        names(&provider, "tab_list > tab:nth(2)"),
        vec![Some("Network".to_owned())]
    );
    assert_eq!(
        names(&provider, "tab_list > tab:nth(1)"),
        vec![Some("General".to_owned())]
    );
    assert_eq!(count(&provider, "tab_list > tab:nth(4)"), 0);
    // Counted among the matches, not among all children of the parent.
    assert_eq!(
        names(&provider, r#"tab_list > tab[name~="net"]:nth(1)"#),
        vec![Some("Network".to_owned())]
    );
    assert_eq!(count(&provider, r#"tab_list > tab[name~="net"]:nth(2)"#), 0);
}

#[test]
fn operators_differ_in_case_sensitivity() {
    let provider = sample();
    assert_eq!(count(&provider, r#"button[name="Scan"]"#), 1);
    assert_eq!(count(&provider, r#"button[name="scan"]"#), 0);
    assert_eq!(count(&provider, r#"button[name~="SCAN"]"#), 2);
    assert_eq!(count(&provider, r#"button[name^="Sca"]"#), 2);
    assert_eq!(count(&provider, r#"button[name^="sca"]"#), 0);
    assert_eq!(count(&provider, r#"button[name$="now"]"#), 1);
    assert_eq!(count(&provider, r#"button[name$="Now"]"#), 0);
}

#[test]
fn filters_read_every_attribute_of_the_node() {
    let provider = sample();
    assert_eq!(count(&provider, r#"*[id="scanButton"]"#), 1);
    assert_eq!(count(&provider, r#"*[class="GtkButton"]"#), 0);
    assert_eq!(count(&provider, r#"*[native_role="push button"]"#), 3);
    assert_eq!(count(&provider, r#"*[description~="full scan"]"#), 1);
    assert_eq!(count(&provider, r#"*[value="localhost"]"#), 1);
    assert_eq!(count(&provider, r#"*[app="sample-app"]"#), 1);
    assert_eq!(count(&provider, r#"*[pid="4242"]"#), 1);
    assert_eq!(count(&provider, r#"edit[source="a11y"]"#), 1);
    assert_eq!(count(&provider, r#"edit[source="probe"]"#), 0);
    // A node without the attribute never matches.
    assert_eq!(count(&provider, r#"button[id="hostInput"]"#), 0);
}

#[test]
fn pseudo_classes_read_states() {
    let provider = sample();
    assert_eq!(count(&provider, "button"), 3);
    assert_eq!(count(&provider, "button:enabled"), 2);
    assert_eq!(count(&provider, "tab:selected"), 1);
    assert_eq!(count(&provider, "tab:focused"), 1);
    assert_eq!(count(&provider, "check_box:checked"), 0);
    assert_eq!(count(&provider, "menu:visible"), 1);
    assert_eq!(count(&provider, "menu_item:enabled"), 2);
    // `:visible` is the only visibility pseudo (§3): the reports button is
    // shown but not enabled, so it passes `:visible` and fails `:enabled`.
    assert_eq!(count(&provider, r#"button[name="Reports"]:visible"#), 1);
    assert_eq!(count(&provider, r#"button[name="Reports"]:enabled"#), 0);
}

#[test]
fn the_head_step_addresses_applications_when_it_names_one() {
    let provider = sample();
    assert_eq!(count(&provider, r#"application[name="sample-app"]"#), 1);
    assert_eq!(count(&provider, r#"application[pid="4242"] >> edit"#), 1);
    // Without an app-scoped head the search still covers every application.
    assert_eq!(count(&provider, "edit"), 1);
    assert_eq!(count(&provider, r#"application[name="other"] >> edit"#), 0);
}

#[test]
fn a_missing_node_is_not_found() {
    let provider = sample();
    let err = find_one(
        &provider,
        &Selector::parse(r#"button[name="Nope"]"#).unwrap(),
    )
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound);
    assert_eq!(err.exit_code(), 3);
    assert!(err.message.contains("Nope"), "{err}");
}

#[test]
fn more_than_one_match_is_ambiguous_and_lists_candidates() {
    let provider = sample();
    let err = find_one(
        &provider,
        &Selector::parse(r#"button[name~="scan"]"#).unwrap(),
    )
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::Ambiguous);
    assert_eq!(err.exit_code(), 4);
    let candidates = err.candidates.expect("candidates");
    assert_eq!(candidates.len(), 2);
    assert!(
        candidates[0].ends_with(r#"button "Scan""#),
        "{candidates:?}"
    );
    assert!(
        candidates[1].ends_with(r#"button "Scan now""#),
        "{candidates:?}"
    );
    assert!(
        candidates[0].starts_with(r#"application "sample-app" > "#),
        "{candidates:?}"
    );
}

#[test]
fn exactly_one_match_is_returned_with_its_handle() {
    let provider = sample();
    let matched = find_one(
        &provider,
        &Selector::parse(r#"*[id="scanButton"]"#).unwrap(),
    )
    .unwrap();
    assert_eq!(matched.node.role, Role::Button);
    assert_eq!(matched.node.name.as_deref(), Some("Scan"));
    // The handle reads back the same node.
    assert_eq!(provider.node(&matched.handle).unwrap(), matched.node);
}

#[test]
fn the_probe_fixture_matches_through_its_own_source() {
    let provider = kesl();
    assert_eq!(count(&provider, r#"application[name="kesl-gui"]"#), 1);
    assert!(count(&provider, r#"*[source="probe"]"#) > 300);
    assert_eq!(count(&provider, r#"*[source="a11y"]"#), 0);
    assert_eq!(
        names(&provider, r#"button[name="Reports"]"#),
        vec![Some("Reports".to_owned())]
    );
    // The PoC map: `View`, `Reports`, `Backup`, `Settings` and friends.
    assert_eq!(count(&provider, "button"), 12);
    assert_eq!(count(&provider, r#"window[name~="kaspersky"]"#), 1);
    assert_eq!(count(&provider, "dialog"), 1);
    assert_eq!(count(&provider, r#"button[name="View"]:enabled"#), 1);
}
