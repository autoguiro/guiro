//! Matching over `FixtureProvider`: combinators, `:nth`, attribute operators,
//! and the two errors a caller must be able to tell apart (§3, §6).

use std::path::{Path, PathBuf};
use std::time::Duration;

use hangui_core::{
    Action, ActionOutcome, Check, Error, ErrorCode, Event, EventKind, FixtureProvider, Handle,
    Node, Provider, Role, Selector, Source, find, find_in, find_one,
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

/// Two panes, one inside the other, around two buttons: the GTK shape, where
/// every `GtkBox` is a `pane`.
const NESTED: &str = r#"{
  "role": "application", "source": "a11y", "name": "nested", "app": "nested", "pid": 7,
  "states": ["enabled"],
  "children": [{
    "role": "window", "name": "W", "states": ["enabled", "visible"],
    "children": [{
      "role": "pane", "states": ["enabled", "visible"],
      "children": [{
        "role": "pane", "states": ["enabled", "visible"],
        "children": [
          {"role": "button", "name": "7", "states": ["enabled", "visible"], "actions": ["invoke"]},
          {"role": "button", "name": "8", "states": ["enabled", "visible"], "actions": ["invoke"]}
        ]
      }]
    }]
  }]
}"#;

#[test]
fn a_descendant_under_nested_matches_is_found_once() {
    let provider = FixtureProvider::from_json(NESTED).unwrap();
    // Both panes match `pane`; a button under both is still one node.
    assert_eq!(count(&provider, "pane >> button"), 2);
    let matched = find_one(
        &provider,
        &Selector::parse(r#"pane >> button[name="7"]"#).unwrap(),
    )
    .unwrap();
    assert_eq!(matched.node.name.as_deref(), Some("7"));
    // `*` matches every ancestor: still one result per node.
    assert_eq!(count(&provider, "* >> button"), 2);
    assert_eq!(count(&provider, "* >> *"), 4);
}

#[test]
fn nth_under_nested_matches_counts_each_sibling_once() {
    let provider = FixtureProvider::from_json(NESTED).unwrap();
    assert_eq!(
        names(&provider, "pane >> button:nth(2)"),
        vec![Some("8".to_owned())]
    );
    assert_eq!(
        names(&provider, "* >> button:nth(1)"),
        vec![Some("7".to_owned())]
    );
}

#[test]
fn a_descendant_never_repeats_a_node_in_the_real_fixtures() {
    for provider in [sample(), kesl()] {
        let all = find(&provider, &Selector::parse("*").unwrap()).unwrap();
        let under_any = find(&provider, &Selector::parse("* >> *").unwrap()).unwrap();
        let mut keys: Vec<&str> = under_any.iter().map(|m| m.handle.key()).collect();
        let total = keys.len();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), total, "`* >> *` reported a node twice");
        // Every node below the first level is under some `*`, the first level is not.
        assert!(total < all.len());
    }
}

#[test]
fn find_in_walks_only_the_applications_in_scope() {
    let provider = sample();
    let selector = Selector::parse(r#"button[name="Scan"]"#).unwrap();
    let in_scope = find_in(&provider, &selector, &|app| app.pid == Some(4242)).unwrap();
    assert_eq!(in_scope.len(), 1);
    let out_of_scope = find_in(&provider, &selector, &|app| app.pid == Some(1)).unwrap();
    assert!(out_of_scope.is_empty());
    // A head that names applications is not scoped: it reads no deeper anyway.
    let app = Selector::parse(r#"application[name="sample-app"]"#).unwrap();
    assert_eq!(find_in(&provider, &app, &|_| false).unwrap().len(), 1);
}

/// The sample application plus one listed first whose children cannot be
/// read: one the OS refuses to read (UIPI on Windows, `PermissionDenied`), or
/// one that has exited while the registry still lists it (`Stale`).
struct WithUnreadable {
    inner: FixtureProvider,
    name: &'static str,
    code: ErrorCode,
}

impl WithUnreadable {
    fn elevated() -> Self {
        Self {
            inner: sample(),
            name: "Taskmgr",
            code: ErrorCode::PermissionDenied,
        }
    }

    /// An earlier instance of the sample application, killed a moment ago.
    fn exited() -> Self {
        Self {
            inner: sample(),
            name: "sample-app",
            code: ErrorCode::Stale,
        }
    }

    fn unreadable(&self) -> (Handle, Node) {
        let mut node = Node::new(Role::Application, Source::A11y);
        node.name = Some(self.name.to_owned());
        node.pid = Some(7);
        node.child_count = 1;
        (Handle::opaque("app:7"), node)
    }
}

impl Provider for WithUnreadable {
    fn apps(&self) -> hangui_core::Result<Vec<(Handle, Node)>> {
        let mut apps = vec![self.unreadable()];
        apps.extend(self.inner.apps()?);
        Ok(apps)
    }
    fn children(&self, of: &Handle) -> hangui_core::Result<Vec<(Handle, Node)>> {
        if of.key() == "app:7" {
            return Err(Error::new(
                self.code,
                format!("{} cannot be read", self.name),
            ));
        }
        self.inner.children(of)
    }
    fn node(&self, handle: &Handle) -> hangui_core::Result<Node> {
        self.inner.node(handle)
    }
    fn at_point(&self, x: i32, y: i32) -> hangui_core::Result<Option<(Handle, Node)>> {
        self.inner.at_point(x, y)
    }
    fn focused(&self) -> hangui_core::Result<Option<(Handle, Node)>> {
        self.inner.focused()
    }
    fn parent(&self, handle: &Handle) -> hangui_core::Result<Option<Handle>> {
        self.inner.parent(handle)
    }
    fn perform(&self, handle: &Handle, action: &Action) -> hangui_core::Result<ActionOutcome> {
        self.inner.perform(handle, action)
    }
    fn subscribe(&self, kinds: &[EventKind]) -> hangui_core::Result<()> {
        self.inner.subscribe(kinds)
    }
    fn next_event(&self, timeout: Duration) -> hangui_core::Result<Option<Event>> {
        self.inner.next_event(timeout)
    }
    fn pointer(&self) -> hangui_core::Result<(i32, i32)> {
        self.inner.pointer()
    }
    fn doctor(&self) -> Vec<Check> {
        self.inner.doctor()
    }
}

#[test]
fn an_application_that_refuses_to_be_read_does_not_hide_the_others() {
    let provider = WithUnreadable::elevated();
    // Found elsewhere: the refusal is not an error.
    assert_eq!(
        names(&provider, r#"button[name="Scan"]"#),
        [Some("Scan".to_owned())]
    );
    // Found nowhere: an empty answer, so `wait` keeps waiting.
    let nothing = Selector::parse(r#"button[name="Nope"]"#).unwrap();
    assert!(find(&provider, &nothing).unwrap().is_empty());
    // Addressed directly: the refusal is the answer.
    let direct = Selector::parse(r#"application[name="Taskmgr"] >> button"#).unwrap();
    let err = find(&provider, &direct).unwrap_err();
    assert_eq!(err.code, ErrorCode::PermissionDenied);
}

/// The registry may list an application that has exited for a few seconds
/// (WSLg keeps a killed one), and reading it answers `stale`. A search skips
/// it, even one that names it: the new instance of the same name answers.
#[test]
fn an_application_that_has_exited_is_skipped() {
    let provider = WithUnreadable::exited();
    // The head reads no deeper than the registry, which lists both.
    assert_eq!(count(&provider, r#"application[name="sample-app"]"#), 2);
    // Descendant: the exited instance has nothing, the live one has the button.
    assert_eq!(
        names(
            &provider,
            r#"application[name="sample-app"] >> button[name="Scan"]"#
        ),
        [Some("Scan".to_owned())]
    );
    // Child: the same children as without the exited instance.
    let child = r#"application[name="sample-app"] > *"#;
    assert_eq!(names(&provider, child), names(&sample(), child));
    // A search that names no application walks past it.
    assert_eq!(
        names(&provider, r#"button[name="Scan"]"#),
        [Some("Scan".to_owned())]
    );
    // Only the exited instance: an empty answer, so `wait` keeps waiting.
    let gone = Selector::parse(r#"application[pid="7"] >> button"#).unwrap();
    assert!(find(&provider, &gone).unwrap().is_empty());
}
