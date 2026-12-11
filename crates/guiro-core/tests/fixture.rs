//! `FixtureProvider`: the stand-in every later batch tests against. It has to
//! behave like a provider — re-read before acting, refuse a disabled node
//! (D9), and let a test observe what it did.

use std::path::{Path, PathBuf};

use hangui_core::{
    Action, ActionKind, ErrorCode, FixtureProvider, MouseButton, Provider, Role, Selector, State,
    Via, find_one,
};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

fn sample() -> FixtureProvider {
    FixtureProvider::from_file(&fixture("sample-app.json")).unwrap()
}

fn handle(provider: &FixtureProvider, selector: &str) -> hangui_core::Handle {
    let parsed = Selector::parse(selector).unwrap();
    find_one(provider, &parsed).unwrap().handle
}

#[test]
fn child_count_comes_from_the_file_and_children_are_not_leaked() {
    let provider = sample();
    let apps = provider.apps().unwrap();
    assert_eq!(apps.len(), 1);
    let (_, app) = &apps[0];
    assert_eq!(app.role, Role::Application);
    assert_eq!(app.child_count, 1);
    assert!(app.children.is_none());
    // `source`, `app` and `pid` are inherited from the root of the file.
    let group = provider
        .node(&handle(&provider, r#"group[name="Scan settings"]"#))
        .unwrap();
    assert_eq!(group.child_count, 6);
    assert_eq!(group.app.as_deref(), Some("sample-app"));
    assert_eq!(group.pid, Some(4242));
}

#[test]
fn toggle_flips_checked_and_the_journal_remembers() {
    let provider = sample();
    let target = handle(&provider, r#"check_box[name="Enable proxy"]"#);
    assert!(!provider.node(&target).unwrap().has_state(State::Checked));

    let outcome = provider
        .perform(&target, &Action::new(ActionKind::Toggle))
        .unwrap();

    assert!(outcome.ok);
    assert_eq!(outcome.action, ActionKind::Toggle);
    assert_eq!(outcome.via, Via::Semantic);
    assert!(outcome.target.has_state(State::Checked));
    assert!(provider.node(&target).unwrap().has_state(State::Checked));

    // And back.
    provider
        .perform(&target, &Action::new(ActionKind::Toggle))
        .unwrap();
    assert!(!provider.node(&target).unwrap().has_state(State::Checked));

    let journal = provider.journal();
    assert_eq!(journal.len(), 2);
    assert_eq!(journal[0].handle, target);
    assert_eq!(journal[0].action.kind, ActionKind::Toggle);
}

#[test]
fn set_value_type_and_focus_change_the_fixture() {
    let provider = sample();
    let edit = handle(&provider, r#"*[id="hostInput"]"#);
    let mut action = Action::new(ActionKind::SetValue);
    action.value = Some("10.0.0.1".to_owned());
    provider.perform(&edit, &action).unwrap();
    assert_eq!(
        provider.node(&edit).unwrap().value.as_deref(),
        Some("10.0.0.1")
    );

    let mut typed = Action::new(ActionKind::Type);
    typed.text = Some("/api".to_owned());
    typed.no_fallback = true;
    provider.perform(&edit, &typed).unwrap();
    assert_eq!(
        provider.node(&edit).unwrap().value.as_deref(),
        Some("10.0.0.1/api")
    );

    // Focus is exclusive: it moves off the tab that had it.
    assert!(provider.focused().unwrap().is_some());
    provider
        .perform(&edit, &Action::new(ActionKind::Focus))
        .unwrap();
    let focused = provider.focused().unwrap().unwrap();
    assert_eq!(focused.1.native_id.as_deref(), Some("hostInput"));
}

#[test]
fn acting_on_a_disabled_node_is_an_error_not_ok() {
    let provider = sample();
    let target = handle(&provider, r#"button[name="Reports"]"#);
    let err = provider
        .perform(&target, &Action::new(ActionKind::Invoke))
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Disabled);
    assert_eq!(err.exit_code(), 9);
    assert!(err.message.contains(r#"button "Reports""#), "{err}");
    assert!(err.fix.is_some());
    assert!(provider.journal().is_empty());
}

#[test]
fn an_action_the_node_does_not_have_is_unsupported() {
    let provider = sample();
    let target = handle(&provider, r#"button[name="Scan"]"#);
    let err = provider
        .perform(&target, &Action::new(ActionKind::Toggle))
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Unsupported);
    assert_eq!(err.exit_code(), 5);
    assert!(err.fix.unwrap().contains("invoke"), "fix lists what works");
}

#[test]
fn an_action_without_its_argument_is_a_usage_error() {
    let provider = sample();
    let target = handle(&provider, r#"*[id="hostInput"]"#);
    let err = provider
        .perform(&target, &Action::new(ActionKind::SetValue))
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Usage);
    assert!(err.message.contains("value"), "{err}");
}

#[test]
fn input_actions_are_reported_as_input() {
    let provider = sample();
    let target = handle(&provider, r#"button[name="Scan"]"#);
    let action = Action {
        button: MouseButton::Right,
        count: 2,
        ..Action::new(ActionKind::Click)
    };
    let outcome = provider.perform(&target, &action).unwrap();
    assert_eq!(outcome.via, Via::Input);
    assert_eq!(provider.journal()[0].action.count, 2);
}

#[test]
fn a_handle_that_is_not_in_the_file_is_stale() {
    let provider = sample();
    let err = provider
        .node(&hangui_core::Handle::opaque("f0/99"))
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Stale);
    assert_eq!(err.exit_code(), 8);
    let err = provider
        .children(&hangui_core::Handle::opaque("nonsense"))
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Stale);
}

#[test]
fn the_fixture_has_no_screen() {
    let provider = sample();
    let err = provider.at_point(10, 20).unwrap_err();
    assert_eq!(err.code, ErrorCode::Unsupported);
    assert_eq!(provider.doctor().len(), 1);
    assert_eq!(provider.doctor()[0].name, "fixture");
}

#[test]
fn a_fixture_can_be_built_from_a_string() {
    let provider = FixtureProvider::from_json(
        r#"{
             "role": "application", "name": "tiny", "source": "probe",
             "children": [{ "role": "window", "name": "W", "states": ["enabled", "visible"] }]
           }"#,
    )
    .unwrap();
    let apps = provider.apps().unwrap();
    assert_eq!(apps[0].1.source, hangui_core::Source::Probe);
    let windows = provider.children(&apps[0].0).unwrap();
    assert_eq!(windows[0].1.name.as_deref(), Some("W"));
    assert_eq!(windows[0].1.source, hangui_core::Source::Probe);
}

#[test]
fn a_broken_fixture_is_a_usage_error() {
    let err = FixtureProvider::from_json("{").unwrap_err();
    assert_eq!(err.code, ErrorCode::Usage);
    let err = FixtureProvider::from_file(Path::new("no/such/file.json")).unwrap_err();
    assert_eq!(err.code, ErrorCode::Usage);
    let err = FixtureProvider::from_json(r#"{"role": "toaster"}"#).unwrap_err();
    assert_eq!(err.code, ErrorCode::Usage);
}
