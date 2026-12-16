//! The probe client against recorded probe answers (batch 05 «Готово»):
//! `testapp-qt5.9.5.json` — probes/qt5/testapp under Qt 5.9.5 in WSL;
//! `kesl-gui-qt5.9.5.json` — the PoC answer of kesl-gui (Ubuntu VM),
//! converted to the §9 format.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use guiro_core::{
    Action, ActionKind, ActionOutcome, Check, Error, ErrorCode, Event, EventKind, Handle,
    MergedProvider, Node, Provider, Role, Selector, Source, State, TreeOptions, Via, find,
    find_one, read_tree, selector_for, tree_text,
};
use guiro_probe::{ProbeProvider, Transport};
use serde_json::Value;

struct Replay {
    hello: String,
    tree: String,
    done: String,
    sent: Arc<Mutex<Vec<Value>>>,
}

impl Transport for Replay {
    fn request(&mut self, line: &str) -> guiro_core::Result<String> {
        let request: Value = serde_json::from_str(line).unwrap();
        let cmd = request["cmd"].as_str().unwrap().to_owned();
        self.sent.lock().unwrap().push(request);
        Ok(match cmd.as_str() {
            "hello" => self.hello.clone(),
            "tree" => self.tree.clone(),
            _ => self.done.clone(),
        })
    }
}

fn provider(file: &str, done: &str) -> (ProbeProvider, Arc<Mutex<Vec<Value>>>) {
    provider_on(file, done, None)
}

/// The recorded application as if the Qt platform plugin were `platform`.
fn provider_on(
    file: &str,
    done: &str,
    platform: Option<&str>,
) -> (ProbeProvider, Arc<Mutex<Vec<Value>>>) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(file);
    let mut recorded: Value =
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    if let Some(platform) = platform {
        recorded["hello"]["platform"] = platform.into();
        recorded["tree"]["platform"] = platform.into();
    }
    let sent = Arc::new(Mutex::new(Vec::new()));
    let replay = Replay {
        hello: recorded["hello"].to_string(),
        tree: recorded["tree"].to_string(),
        done: done.to_owned(),
        sent: sent.clone(),
    };
    (
        ProbeProvider::from_transports(vec![Box::new(replay)]).unwrap(),
        sent,
    )
}

const OK: &str = r#"{"ok":true,"via":"semantic"}"#;

fn one(provider: &ProbeProvider, selector: &str) -> (Handle, Node) {
    let found = find_one(provider, &Selector::parse(selector).unwrap()).unwrap();
    (found.handle, found.node)
}

/// Batch 26: the window's client area is in screen pixels on Windows as it is
/// on X11, so marks and clicks by the probe's boxes land on the widget; on
/// Wayland Qt gives no screen position.
#[test]
fn windows_and_x11_probe_boxes_are_on_the_screen_wayland_ones_are_not() {
    for (platform, on_screen) in [
        ("xcb", true),
        ("windows", true),
        ("cocoa", true),
        ("wayland", false),
    ] {
        let (provider, _) = provider_on("testapp-qt5.9.5.json", OK, Some(platform));
        let (_, greet) = one(&provider, r#"button[name="Greet"]"#);
        assert_eq!(greet.bounds.is_some(), on_screen, "{platform}");
        assert!(greet.window_bounds.is_some(), "{platform}");
    }
}

#[test]
fn kesl_gui_map_reads_like_the_poc() {
    let (provider, _) = provider("kesl-gui-qt5.9.5.json", OK);
    let apps = provider.apps().unwrap();
    assert_eq!(apps.len(), 1);
    let (handle, app) = apps.into_iter().next().unwrap();
    assert_eq!(app.name.as_deref(), Some("kesl-gui"));
    assert_eq!(app.source, Source::Probe);

    // Recorded after "View" was pressed: the page with the button is hidden
    // now, `--all` shows it.
    let options = TreeOptions {
        all: true,
        ..TreeOptions::default()
    };
    let tree = read_tree(&provider, &handle, app, &options).unwrap();
    let text = tree_text(&tree);
    assert!(
        text.contains("window \"Kaspersky Endpoint Security 12.5 for Linux\""),
        "{text}"
    );
    assert!(
        text.contains("button \"View\" [offscreen] (invoke)"),
        "{text}"
    );
    assert!(
        text.contains("button \"Reports\" [disabled,offscreen] (invoke)"),
        "{text}"
    );

    let (_, view) = one(
        &provider,
        r#"application[name="kesl-gui"] >> *[name="View"]"#,
    );
    assert_eq!(view.role, Role::Button);
    assert!(view.class.as_deref().unwrap().starts_with("KLButton"));
    // Window (173,126) + position in the window: screen coordinates on X11.
    let (wb, b) = (view.window_bounds.unwrap(), view.bounds.unwrap());
    assert_eq!((b.x - wb.x, b.y - wb.y), (173, 126));
}

#[test]
fn a_disabled_button_is_refused_before_the_probe_is_asked() {
    let (provider, sent) = provider("kesl-gui-qt5.9.5.json", OK);
    let (handle, reports) = one(&provider, r#"*[name="Reports"]"#);
    assert!(!reports.has_state(State::Enabled));
    let err = provider
        .perform(&handle, &Action::new(ActionKind::Invoke))
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Disabled);
    assert_eq!(err.exit_code(), 9);
    assert!(sent.lock().unwrap().iter().all(|r| r["cmd"] != "act"));
}

#[test]
fn invoke_goes_to_the_probe_with_the_object_id() {
    let (provider, sent) = provider("kesl-gui-qt5.9.5.json", OK);
    let (handle, _) = one(&provider, r#"*[name="View"]"#);
    let outcome = provider
        .perform(&handle, &Action::new(ActionKind::Invoke))
        .unwrap();
    assert_eq!(outcome.via, Via::Semantic);
    let sent = sent.lock().unwrap();
    let act = sent.iter().find(|r| r["cmd"] == "act").unwrap();
    assert_eq!(act["action"], "invoke");
    assert!(handle.key().ends_with(act["id"].as_str().unwrap()));
}

#[test]
fn every_kesl_node_gets_a_selector_that_finds_it() {
    let (provider, _) = provider("kesl-gui-qt5.9.5.json", OK);
    let all = find(&provider, &Selector::parse("*").unwrap()).unwrap();
    assert!(all.len() > 300, "{}", all.len());
    for found in all.iter().step_by(9) {
        let selector = selector_for(&provider, &found.handle, &found.node).unwrap();
        let again = find_one(&provider, &Selector::parse(&selector).unwrap()).unwrap();
        assert_eq!(again.handle, found.handle, "{selector}");
    }
}

#[test]
fn widgets_map_to_roles_states_and_actions() {
    let (provider, _) = provider("testapp-qt5.9.5.json", OK);
    let (_, edit) = one(&provider, r#"*[id="nameEdit"]"#);
    assert_eq!(edit.role, Role::Edit);
    assert!(edit.has_state(State::Editable));
    assert!(edit.actions.contains(&ActionKind::SetValue));

    let (_, greet) = one(&provider, r#"button[name="Greet"]"#);
    assert_eq!(greet.native_id.as_deref(), Some("greetButton"));
    assert!(greet.actions.contains(&ActionKind::Invoke));
    assert!(!greet.actions.contains(&ActionKind::Toggle));

    let (_, remember) = one(&provider, r#"check_box[name="Remember"]"#);
    assert!(remember.has_state(State::Checkable));
    assert!(!remember.has_state(State::Checked));
    assert!(remember.actions.contains(&ActionKind::Toggle));

    let (_, count) = one(&provider, r#"spin_button[id="count"]"#);
    assert_eq!(count.value.as_deref(), Some("0"));

    let (_, reports) = one(&provider, r#"button[name="Reports"]"#);
    assert!(!reports.is_enabled());

    // The window takes the top-level widget's name and class.
    let (_, window) = one(&provider, r#"window[name="guiro Qt5 widgets"]"#);
    assert_eq!(window.class.as_deref(), Some("QWidget"));
    assert_eq!(window.native_id.as_deref(), Some("mainWindow"));

    // A Quick item without an accessible interface: role from the class,
    // name from `text`, invoke from its `clicked()` signal.
    let (_, view) = one(&provider, r#"*[id="viewButton"]"#);
    assert_eq!(view.name.as_deref(), Some("View"));
    assert!(view.actions.contains(&ActionKind::Invoke));
}

#[test]
fn type_and_key_carry_their_argument() {
    let (provider, sent) = provider("testapp-qt5.9.5.json", r#"{"ok":true,"via":"in_process"}"#);
    let (handle, _) = one(&provider, r#"*[id="nameEdit"]"#);
    let outcome = provider
        .perform(
            &handle,
            &Action {
                text: Some("Мир 42".into()),
                ..Action::new(ActionKind::Type)
            },
        )
        .unwrap();
    assert_eq!(outcome.via, Via::InProcess);
    provider
        .perform(
            &handle,
            &Action {
                chord: Some("ctrl+a".into()),
                ..Action::new(ActionKind::Key)
            },
        )
        .unwrap();
    let sent = sent.lock().unwrap();
    assert!(
        sent.iter()
            .any(|r| r["cmd"] == "type" && r["text"] == "Мир 42")
    );
    assert!(
        sent.iter()
            .any(|r| r["cmd"] == "key" && r["chord"] == "ctrl+a")
    );

    // §4: an argument is required before anything is sent.
    let err = provider
        .perform(&handle, &Action::new(ActionKind::Type))
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Usage);
}

#[test]
fn hit_test_finds_the_deepest_element() {
    let (provider, _) = provider("testapp-qt5.9.5.json", OK);
    let (_, greet) = one(&provider, r#"button[name="Greet"]"#);
    let b = greet.bounds.unwrap();
    let (handle, hit) = provider
        .at_point(b.x + b.w / 2, b.y + b.h / 2)
        .unwrap()
        .unwrap();
    assert_eq!(hit.name.as_deref(), Some("Greet"));
    let selector = selector_for(&provider, &handle, &hit).unwrap();
    assert!(
        selector.ends_with(r#">> *[id="greetButton"]"#),
        "{selector}"
    );
    assert!(provider.at_point(-5000, -5000).unwrap().is_none());
}

/// kesl-gui on the «Protection Center» page (Debian 13 stand, 2026-12-10): a
/// window-sized `QQuickRectangle` with `z: 10` and no children lies over the
/// content (a frame). Qt passes input through it, and so does the hit-test;
/// the back button's icon is part of the button.
#[test]
fn hit_test_passes_through_a_frame_on_top_to_the_button() {
    let (provider, _) = provider("kesl-gui-live-qt5.9.5.json", OK);
    let (_, back) = one(
        &provider,
        r#"application[name="kesl-gui"] >> pane[name="Protection Center"] >> button"#,
    );
    let b = back.bounds.unwrap();
    let (_, hit) = provider
        .at_point(b.x + b.w / 2, b.y + b.h / 2)
        .unwrap()
        .unwrap();
    assert_eq!(hit.role, Role::Button, "{hit:?}");
    assert_eq!(hit.bounds, back.bounds);
    assert_eq!(hit.class, back.class);
}

#[test]
fn probe_errors_keep_their_code() {
    let (provider, _) = provider(
        "testapp-qt5.9.5.json",
        r#"{"error":"stale","message":"no live object with id q1; request a new tree"}"#,
    );
    let (handle, _) = one(&provider, r#"button[name="Greet"]"#);
    let err = provider
        .perform(&handle, &Action::new(ActionKind::Invoke))
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Stale);
}

/// The platform beside the probe: no tree, a pointer.
struct Pointer(Arc<Mutex<Vec<String>>>);

impl Provider for Pointer {
    fn apps(&self) -> guiro_core::Result<Vec<(Handle, Node)>> {
        Ok(Vec::new())
    }
    fn children(&self, _: &Handle) -> guiro_core::Result<Vec<(Handle, Node)>> {
        Ok(Vec::new())
    }
    fn node(&self, _: &Handle) -> guiro_core::Result<Node> {
        Err(Error::stale("no tree"))
    }
    fn at_point(&self, _: i32, _: i32) -> guiro_core::Result<Option<(Handle, Node)>> {
        Ok(None)
    }
    fn focused(&self) -> guiro_core::Result<Option<(Handle, Node)>> {
        Ok(None)
    }
    fn parent(&self, _: &Handle) -> guiro_core::Result<Option<Handle>> {
        Ok(None)
    }
    fn perform(&self, _: &Handle, _: &Action) -> guiro_core::Result<ActionOutcome> {
        Err(Error::stale("no tree"))
    }
    fn subscribe(&self, _: &[EventKind]) -> guiro_core::Result<()> {
        Ok(())
    }
    fn next_event(&self, _: Duration) -> guiro_core::Result<Option<Event>> {
        Ok(None)
    }
    fn pointer(&self) -> guiro_core::Result<(i32, i32)> {
        Ok((0, 0))
    }
    fn doctor(&self) -> Vec<Check> {
        Vec::new()
    }
    fn click_node(&self, node: &Node, action: &Action) -> guiro_core::Result<()> {
        let name = node.name.clone().unwrap_or_default();
        self.0
            .lock()
            .unwrap()
            .push(format!("{name} x{}", action.count));
        Ok(())
    }
}

/// `click <selector>` on an element only the probe has: the probe has no
/// pointer, the platform clicks. It answered `unsupported` before.
#[test]
fn a_click_on_a_probe_element_goes_to_the_platform() {
    let (probe, _) = provider("testapp-qt5.9.5.json", OK);
    let clicks = Arc::new(Mutex::new(Vec::new()));
    let merged = MergedProvider::new(
        vec![Box::new(Pointer(clicks.clone())), Box::new(probe)],
        None,
    );
    let button = |name: &str| {
        let selector = format!("button[name=\"{name}\"]");
        find_one(&merged, &Selector::parse(&selector).unwrap())
            .unwrap()
            .handle
    };
    let mut double = Action::new(ActionKind::Click);
    double.count = 2;
    let outcome = merged.perform(&button("Greet"), &double).unwrap();
    assert_eq!(outcome.via, Via::Input);
    assert_eq!(outcome.target.name.as_deref(), Some("Greet"));
    assert_eq!(*clicks.lock().unwrap(), ["Greet x2"]);

    let err = merged
        .perform(&button("Reports"), &Action::new(ActionKind::Click))
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::Disabled);
    assert_eq!(clicks.lock().unwrap().len(), 1);
}

/// Batch 30: a socket or pipe named after one process whose probe claims to
/// be another is not shown.
#[test]
fn a_probe_that_claims_another_pid_is_ignored() {
    struct At(u32, u32);
    impl guiro_probe::Connector for At {
        fn pids(&self) -> Vec<u32> {
            vec![self.0]
        }
        fn connect(&self, _pid: u32) -> guiro_core::Result<Box<dyn Transport>> {
            let path =
                Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/testapp-qt5.9.5.json");
            let mut recorded: Value =
                serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
            recorded["hello"]["pid"] = self.1.into();
            Ok(Box::new(Replay {
                hello: recorded["hello"].to_string(),
                tree: recorded["tree"].to_string(),
                done: OK.to_owned(),
                sent: Arc::new(Mutex::new(Vec::new())),
            }))
        }
    }
    assert!(ProbeProvider::with_connector(Box::new(At(7, 7))).has_apps());
    assert!(!ProbeProvider::with_connector(Box::new(At(7, 8))).has_apps());
}
