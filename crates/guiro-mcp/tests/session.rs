//! Batch 08 task 6: every tool of §7 on `FixtureProvider` — refs, `stale`,
//! `disabled`, the cut of a large snapshot, the PNG of a `vision` map.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use guiro_core::{
    Action, ActionKind, ActionOutcome, Check, Error, ErrorCode, Event, EventKind, FixtureProvider,
    Handle, Image, Node, Provider, Result, Shot, Source,
};
use guiro_mcp::{
    ActArgs, ClickAtArgs, CloseArgs, DoctorArgs, FindArgs, Host, LaunchArgs, LaunchRequest,
    Launched, PressKeyArgs, RefArgs, ScreenshotArgs, Session, SnapshotArgs, StartRecordingArgs,
    StopRecordingArgs, TargetArgs, TypeTextArgs, WaitForArgs,
};

type Inputs = Arc<Mutex<Vec<(ActionKind, Option<String>, Option<(i32, i32)>)>>>;

/// The fixture plus what a desktop adds: OS input (recorded) and capture
/// (a 2×2 image). `gone` makes every element vanish, as a closed window does.
#[derive(Clone)]
struct Desk {
    fixture: Arc<FixtureProvider>,
    inputs: Inputs,
    gone: Arc<AtomicBool>,
}

impl Desk {
    fn new(fixture: FixtureProvider) -> Self {
        Self {
            fixture: Arc::new(fixture),
            inputs: Arc::default(),
            gone: Arc::default(),
        }
    }

    fn check(&self) -> Result<()> {
        if self.gone.load(Ordering::SeqCst) {
            Err(Error::stale("the element no longer exists"))
        } else {
            Ok(())
        }
    }
}

impl Provider for Desk {
    fn apps(&self) -> Result<Vec<(Handle, Node)>> {
        self.fixture.apps()
    }
    fn children(&self, of: &Handle) -> Result<Vec<(Handle, Node)>> {
        self.fixture.children(of)
    }
    fn node(&self, handle: &Handle) -> Result<Node> {
        self.check()?;
        self.fixture.node(handle)
    }
    fn at_point(&self, x: i32, y: i32) -> Result<Option<(Handle, Node)>> {
        self.fixture.at_point(x, y)
    }
    fn focused(&self) -> Result<Option<(Handle, Node)>> {
        self.fixture.focused()
    }
    fn parent(&self, handle: &Handle) -> Result<Option<Handle>> {
        self.fixture.parent(handle)
    }
    fn perform(&self, handle: &Handle, action: &Action) -> Result<ActionOutcome> {
        self.check()?;
        self.fixture.perform(handle, action)
    }
    fn subscribe(&self, kinds: &[EventKind]) -> Result<()> {
        self.fixture.subscribe(kinds)
    }
    fn next_event(&self, timeout: Duration) -> Result<Option<Event>> {
        self.fixture.next_event(timeout)
    }
    fn pointer(&self) -> Result<(i32, i32)> {
        self.fixture.pointer()
    }
    fn doctor(&self) -> Vec<Check> {
        self.fixture.doctor()
    }
    fn input(&self, action: &Action, at: Option<(i32, i32)>) -> Result<()> {
        let detail = action.text.clone().or_else(|| action.chord.clone());
        self.inputs.lock().unwrap().push((action.kind, detail, at));
        Ok(())
    }
    fn screenshot(&self, _shot: &Shot) -> Result<Image> {
        Image::new(2, 2, vec![255; 16])
    }
}

struct TestHost(Desk);

impl Host for TestHost {
    fn open(&self) -> Result<Box<dyn Provider>> {
        Ok(Box::new(self.0.clone()))
    }
    fn launch(&self, request: &LaunchRequest) -> Result<Launched> {
        assert_eq!(request.probe, "auto");
        assert_eq!(request.command, ["/opt/app/bin/app", "--flag"]);
        assert_eq!(request.timeout, Duration::from_millis(10_000));
        let app = self.0.fixture.apps()?.remove(0).1;
        Ok(Launched {
            pid: 4242,
            app: Some(app),
            log: Some("/tmp/launch.log".to_owned()),
            note: None,
        })
    }
    fn doctor(&self, app: Option<&str>) -> Vec<Check> {
        let mut checks = self.0.fixture.doctor();
        checks[0].fix = app.map(|app| format!("fix for {app}"));
        checks
    }
}

fn sample() -> (Session, Desk) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/sample-app.json");
    from(FixtureProvider::from_file(&path).unwrap())
}

fn from(fixture: FixtureProvider) -> (Session, Desk) {
    let desk = Desk::new(fixture);
    (Session::new(Box::new(TestHost(desk.clone()))), desk)
}

/// What the model sees for an error.
fn fails<T: std::fmt::Debug>(result: Result<T>) -> Error {
    result.expect_err("the tool should fail")
}

/// The ref the snapshot gave the line containing `needle`.
fn ref_of(text: &str, needle: &str) -> String {
    let line = text
        .lines()
        .find(|line| line.contains(needle))
        .unwrap_or_else(|| panic!("no line with {needle:?} in\n{text}"));
    let start = line.find("[e").unwrap() + 1;
    let end = line[start..].find(']').unwrap() + start;
    line[start..end].to_owned()
}

fn snapshot(session: &mut Session, app: &str) -> String {
    session
        .call(|s| {
            s.snapshot(&SnapshotArgs {
                app: Some(app.to_owned()),
                ..SnapshotArgs::default()
            })
        })
        .unwrap()
        .text
}

fn act(session: &mut Session, reference: &str, action: &str) -> Result<String> {
    session
        .call(|s| {
            s.act(&ActArgs {
                target: Some(reference.to_owned()),
                selector: None,
                action: action.to_owned(),
                value: None,
                ..Default::default()
            })
        })
        .map(|reply| reply.text)
}

#[test]
fn list_apps_names_pid_and_source() {
    let (mut session, _) = sample();
    let text = session.call(Session::list_apps).unwrap().text;
    assert_eq!(
        text.trim(),
        r#""sample-app" pid 4242 source a11y [focused]"#
    );
}

#[test]
fn snapshot_prefixes_every_line_with_a_ref() {
    let (mut session, _) = sample();
    let text = snapshot(&mut session, "sample-app");
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], r#"[e1] application "sample-app" [focused]"#);
    assert_eq!(
        lines[1],
        r##"  [e2] window "Sample Application" #mainWindow [focused]"##
    );
    assert!(
        text.contains(r##"[e16] button "Scan" #scanButton [default] (invoke,focus)"##),
        "{text}"
    );
    // Hidden nodes stay out, as in `tree` without `--all`.
    assert_eq!(lines.len(), 21, "{text}");
}

#[test]
fn act_by_ref_reaches_the_element_and_reports_section_four() {
    let (mut session, desk) = sample();
    let text = snapshot(&mut session, "sample-app");
    let scan = ref_of(&text, r#"button "Scan" #"#);
    let reply = act(&mut session, &scan, "invoke").unwrap();
    assert_eq!(
        reply,
        format!(
            r##"ok  invoke via semantic  ->  [{scan}] button "Scan" #scanButton [default] (invoke,focus)"##
        )
    );
    let journal = desk.fixture.journal();
    assert_eq!(journal.len(), 1);
    assert_eq!(journal[0].action.kind, ActionKind::Invoke);

    // `set_value` carries its value; the node is read back.
    let host = ref_of(&text, "#hostInput");
    let reply = session
        .call(|s| {
            s.act(&ActArgs {
                target: Some(host.clone()),
                selector: None,
                action: "set_value".to_owned(),
                value: Some("example.org".to_owned()),
                ..Default::default()
            })
        })
        .unwrap();
    assert!(
        reply.text.starts_with("ok  set_value via semantic"),
        "{}",
        reply.text
    );
    let journal = desk.fixture.journal();
    assert_eq!(journal[1].action.value.as_deref(), Some("example.org"));
}

#[test]
fn act_by_selector_needs_exactly_one_match() {
    let (mut session, desk) = sample();
    let reply = session
        .call(|s| {
            s.act(&ActArgs {
                target: None,
                selector: Some(r#"check_box[name="Enable proxy"]"#.to_owned()),
                action: "toggle".to_owned(),
                value: None,
                ..Default::default()
            })
        })
        .unwrap();
    assert!(reply.text.contains("[checkable,checked]"), "{}", reply.text);
    assert_eq!(desk.fixture.journal().len(), 1);

    let err = fails(session.call(|s| {
        s.act(&ActArgs {
            target: None,
            selector: Some("button".to_owned()),
            action: "invoke".to_owned(),
            value: None,
            ..Default::default()
        })
    }));
    assert_eq!(err.code, ErrorCode::Ambiguous);
    assert_eq!(err.candidates.as_ref().map(Vec::len), Some(3));
    assert!(err.fix.unwrap().contains("ref"));
}

#[test]
fn a_disabled_element_is_an_error_with_a_fix() {
    let (mut session, desk) = sample();
    let text = snapshot(&mut session, "sample-app");
    let reports = ref_of(&text, r#"button "Reports""#);
    let err = fails(act(&mut session, &reports, "invoke"));
    assert_eq!(err.code, ErrorCode::Disabled);
    assert!(err.fix.is_some());
    assert!(desk.fixture.journal().is_empty());
}

#[test]
fn refs_live_until_the_next_snapshot() {
    let (mut session, _) = sample();
    // `find` hands out refs too.
    let found = session
        .call(|s| {
            s.find(&FindArgs {
                selector: r#"tab[name="Network"]"#.to_owned(),
            })
        })
        .unwrap()
        .text;
    assert!(
        found.starts_with(r#"[e1] tab "Network" (select,focus)"#),
        "{found}"
    );
    assert!(
        found.contains(r#"in application "sample-app" > window"#),
        "{found}"
    );

    let text = snapshot(&mut session, "sample-app");
    let last = text.lines().count();
    let beyond = format!("e{}", last + 1);
    let err = fails(act(&mut session, &beyond, "invoke"));
    assert_eq!(err.code, ErrorCode::Stale);
    assert!(err.fix.unwrap().contains("snapshot"));

    // Something that is not a ref at all is a usage error, not `stale`.
    let err = fails(act(&mut session, "Scan", "invoke"));
    assert_eq!(err.code, ErrorCode::Usage);
}

#[test]
fn an_element_that_went_away_is_stale_and_says_to_look_again() {
    let (mut session, desk) = sample();
    let text = snapshot(&mut session, "sample-app");
    let scan = ref_of(&text, r#"button "Scan" #"#);
    desk.gone.store(true, Ordering::SeqCst);
    let err = fails(act(&mut session, &scan, "invoke"));
    assert_eq!(err.code, ErrorCode::Stale);
    assert!(err.fix.unwrap().contains("call `snapshot` again"));
}

#[test]
fn inspect_and_selector_for_give_the_stable_selector() {
    let (mut session, _) = sample();
    let text = snapshot(&mut session, "sample-app");
    let scan = ref_of(&text, r#"button "Scan" #"#);
    let details = session
        .call(|s| {
            s.inspect(&TargetArgs {
                target: Some(scan.clone()),
                selector: None,
            })
        })
        .unwrap()
        .text;
    assert!(
        details.starts_with(&format!("[{scan}] button \"Scan\"")),
        "{details}"
    );
    assert!(
        details.contains(r#"selector     application[name="sample-app"] >> *[id="scanButton"]"#),
        "{details}"
    );
    let selector = session
        .call(|s| {
            s.selector_for(&RefArgs {
                target: scan.clone(),
            })
        })
        .unwrap()
        .text;
    assert_eq!(
        selector,
        r#"application[name="sample-app"] >> *[id="scanButton"]"#
    );

    let err = fails(session.call(|s| s.inspect(&TargetArgs::default())));
    assert_eq!(err.code, ErrorCode::Usage);
}

#[test]
fn a_large_tree_is_cut_breadth_first_with_a_hint() {
    let (session, _) = sample();
    let mut session = session.with_budget(6);
    let text = snapshot(&mut session, "sample-app");
    // The upper levels are complete; what was not read is marked.
    assert!(text.contains("[e3] menu_bar …"), "{text}");
    assert!(
        text.contains(r#"tab_panel "General" … 1 children"#),
        "{text}"
    );
    assert!(text.contains("(cut at 6 nodes:"), "{text}");

    // An explicit depth is the model asking for exactly that much.
    let text = session
        .call(|s| {
            s.snapshot(&SnapshotArgs {
                app: Some("sample-app".to_owned()),
                depth: Some(1),
                ..SnapshotArgs::default()
            })
        })
        .unwrap()
        .text;
    assert_eq!(text.lines().count(), 2, "{text}");
    assert!(!text.contains("cut at"), "{text}");
}

#[test]
fn snapshot_of_a_part_and_of_a_source() {
    let (mut session, _) = sample();
    let text = session
        .call(|s| {
            s.snapshot(&SnapshotArgs {
                app: Some("4242".to_owned()),
                selector: Some("group".to_owned()),
                ..SnapshotArgs::default()
            })
        })
        .unwrap()
        .text;
    assert!(text.starts_with(r#"[e1] group "Scan settings""#), "{text}");
    assert_eq!(text.lines().count(), 8, "{text}");

    let err = fails(session.call(|s| {
        s.snapshot(&SnapshotArgs {
            source: Some("probe".to_owned()),
            ..SnapshotArgs::default()
        })
    }));
    assert_eq!(err.code, ErrorCode::NotFound);
    let err = fails(session.call(|s| {
        s.snapshot(&SnapshotArgs {
            app: Some("nope".to_owned()),
            ..SnapshotArgs::default()
        })
    }));
    assert!(err.fix.unwrap().contains("list_apps"));
}

#[test]
fn an_application_without_a_tree_points_at_launch() {
    let (mut session, _) = from(
        FixtureProvider::from_json(
            r#"{"role":"application","name":"kesl-gui","pid":7,"source":"a11y","states":["enabled"]}"#,
        )
        .unwrap(),
    );
    let text = snapshot(&mut session, "kesl-gui");
    assert!(text.contains("shows no tree"), "{text}");
    assert!(text.contains("`launch`"), "{text}");
    let apps = session.call(Session::list_apps).unwrap().text;
    assert!(apps.contains("no tree: `launch` it with a probe"), "{apps}");
}

#[test]
fn a_vision_map_comes_with_its_image() {
    let (mut session, _) = from(
        FixtureProvider::from_json(
            r#"{"role":"application","name":"game","pid":9,"source":"vision","states":["enabled"],
                "children":[{"role":"button","name":"Play","confidence":0.9,
                             "states":["enabled","visible"]}]}"#,
        )
        .unwrap(),
    );
    let reply = session
        .call(|s| {
            s.snapshot(&SnapshotArgs {
                app: Some("game".to_owned()),
                ..SnapshotArgs::default()
            })
        })
        .unwrap();
    assert!(
        reply.text.contains(r#"[e2] button "Play""#),
        "{}",
        reply.text
    );
    let png = reply.png.expect("a vision snapshot carries a PNG");
    assert_eq!(&png[1..4], b"PNG");

    // An a11y map does not.
    let (mut session, _) = sample();
    let reply = session
        .call(|s| s.snapshot(&SnapshotArgs::default()))
        .unwrap();
    assert!(reply.png.is_none());
}

/// The probe's map by default, the pixels' one when `source` asks for it.
struct TwoSources {
    probe: Desk,
    vision: Desk,
}

impl Host for TwoSources {
    fn open(&self) -> Result<Box<dyn Provider>> {
        Ok(Box::new(self.probe.clone()))
    }
    fn open_for(&self, source: Source) -> Result<Box<dyn Provider>> {
        assert_eq!(source, Source::Vision);
        Ok(Box::new(self.vision.clone()))
    }
    fn launch(&self, _: &LaunchRequest) -> Result<Launched> {
        unreachable!()
    }
    fn doctor(&self, _: Option<&str>) -> Vec<Check> {
        Vec::new()
    }
}

#[test]
fn a_snapshot_of_one_source_opens_the_provider_that_shows_it() {
    let app = |source: &str, button: &str| {
        Desk::new(
            FixtureProvider::from_json(&format!(
                r#"{{"role":"application","name":"kesl-gui","pid":7,"source":"{source}",
                    "states":["enabled"],"children":[{{"role":"button","name":"{button}",
                    "source":"{source}","states":["enabled","visible"]}}]}}"#
            ))
            .unwrap(),
        )
    };
    let mut session = Session::new(Box::new(TwoSources {
        probe: app("probe", "Scan"),
        vision: app("vision", "View"),
    }));
    let snapshot = |session: &mut Session, source: Option<&str>| {
        session
            .call(|s| {
                s.snapshot(&SnapshotArgs {
                    source: source.map(str::to_owned),
                    ..SnapshotArgs::default()
                })
            })
            .unwrap()
    };
    let reply = snapshot(&mut session, None);
    assert!(reply.text.contains(r#"button "Scan""#), "{}", reply.text);
    let reply = snapshot(&mut session, Some("vision"));
    assert!(reply.text.contains(r#"button "View""#), "{}", reply.text);
    assert!(reply.png.is_some());
}

/// A ref from a `snapshot` with `source` is acted on by the provider that
/// read it: the default one holds no connection to that source (on Windows a
/// Qt app's UIA tree is shown by default, and its probe nodes only so).
#[test]
fn a_ref_from_a_sourced_snapshot_is_acted_on_by_that_source() {
    let app = |source: &str| {
        Desk::new(
            FixtureProvider::from_json(&format!(
                r#"{{"role":"application","name":"kesl-gui","pid":7,"source":"{source}",
                    "states":["enabled"],"children":[{{"role":"button","name":"View",
                    "source":"{source}","states":["enabled","visible"],"actions":["invoke"]}}]}}"#
            ))
            .unwrap(),
        )
    };
    let default = app("probe");
    // The default provider refuses: only the vision one may answer.
    default.gone.store(true, Ordering::SeqCst);
    let mut session = Session::new(Box::new(TwoSources {
        probe: default,
        vision: app("vision"),
    }));
    let reply = session
        .call(|s| {
            s.snapshot(&SnapshotArgs {
                source: Some("vision".to_owned()),
                ..SnapshotArgs::default()
            })
        })
        .unwrap();
    assert!(
        reply.text.contains(r#"[e2] button "View""#),
        "{}",
        reply.text
    );
    let text = act(&mut session, "e2", "invoke").unwrap();
    assert!(text.contains(r#"[e2] button "View""#), "{text}");
    let text = session
        .call(|s| {
            s.inspect(&TargetArgs {
                target: Some("e2".to_owned()),
                selector: None,
            })
        })
        .unwrap()
        .text;
    assert!(text.contains(r#"button "View""#), "{text}");
}

#[test]
fn input_tools_go_through_the_desktop() {
    let (mut session, desk) = sample();
    // The window of sample-app is at 100,100.
    let reply = session
        .call(|s| {
            s.click_at(&ClickAtArgs {
                app: "sample-app".to_owned(),
                x: 10,
                y: 20,
                ..Default::default()
            })
        })
        .unwrap();
    assert!(
        reply.text.contains("(110,120 on the screen)"),
        "{}",
        reply.text
    );

    session
        .call(|s| {
            s.type_text(&TypeTextArgs {
                text: "hello".to_owned(),
                target: None,
                ..Default::default()
            })
        })
        .unwrap();
    session
        .call(|s| {
            s.press_key(&PressKeyArgs {
                chord: "ctrl+a".to_owned(),
                ..Default::default()
            })
        })
        .unwrap();
    let err = fails(session.call(|s| {
        s.press_key(&PressKeyArgs {
            chord: "ctrl+nope".to_owned(),
            ..Default::default()
        })
    }));
    assert_eq!(err.code, ErrorCode::Usage);

    let inputs = desk.inputs.lock().unwrap().clone();
    assert_eq!(
        inputs,
        vec![
            (ActionKind::Click, None, Some((110, 120))),
            (ActionKind::Type, Some("hello".to_owned()), None),
            (ActionKind::Key, Some("ctrl+a".to_owned()), None),
        ]
    );

    // Typing and keys are their own tools, not `act` actions.
    let text = snapshot(&mut session, "sample-app");
    let host = ref_of(&text, "#hostInput");
    let err = fails(act(&mut session, &host, "type"));
    assert!(err.fix.unwrap().contains("type_text"));

    // Typing into a ref goes to that element (§4, the node is re-read).
    let reply = session
        .call(|s| {
            s.type_text(&TypeTextArgs {
                text: "x".to_owned(),
                target: Some(host.clone()),
                ..Default::default()
            })
        })
        .unwrap();
    assert!(
        reply.text.starts_with("ok  type via input  ->  ["),
        "{}",
        reply.text
    );
}

#[test]
fn wait_for_reports_the_node_or_gone() {
    let (mut session, _) = sample();
    let text = session
        .call(|s| {
            s.wait_for(&WaitForArgs {
                selector: r#"button[name="Scan"]"#.to_owned(),
                gone: false,
                timeout_ms: Some(0),
            })
        })
        .unwrap()
        .text;
    assert_eq!(
        text,
        r##"[e1] button "Scan" #scanButton [default] (invoke,focus)"##
    );
    let text = session
        .call(|s| {
            s.wait_for(&WaitForArgs {
                selector: r#"dialog[name="Save"]"#.to_owned(),
                gone: true,
                timeout_ms: Some(0),
            })
        })
        .unwrap()
        .text;
    assert_eq!(text, "gone");
    let err = fails(session.call(|s| {
        s.wait_for(&WaitForArgs {
            selector: r#"dialog[name="Save"]"#.to_owned(),
            gone: false,
            timeout_ms: Some(0),
        })
    }));
    assert_eq!(err.code, ErrorCode::Timeout);
}

#[test]
fn screenshot_launch_and_doctor() {
    let (mut session, _) = sample();
    let reply = session
        .call(|s| {
            s.screenshot(&ScreenshotArgs {
                app: Some("sample-app".to_owned()),
                target: None,
                ..Default::default()
            })
        })
        .unwrap();
    assert_eq!(reply.text, "2x2 PNG");
    assert!(reply.png.is_some());
    let err = fails(session.call(|s| s.screenshot(&ScreenshotArgs::default())));
    assert_eq!(err.code, ErrorCode::Usage);

    let text = session
        .call(|s| {
            s.launch(&LaunchArgs {
                command: "/opt/app/bin/app".to_owned(),
                args: vec!["--flag".to_owned()],
                probe: None,
            })
        })
        .unwrap()
        .text;
    assert!(
        text.starts_with("launched /opt/app/bin/app (pid 4242)"),
        "{text}"
    );
    assert!(
        text.contains(r#"next `snapshot` with app="sample-app""#),
        "{text}"
    );

    let text = session
        .call(|s| {
            s.doctor(&DoctorArgs {
                app: Some("sample-app".to_owned()),
            })
        })
        .unwrap()
        .text;
    assert!(text.starts_with("ok      fixture"), "{text}");
    assert!(text.contains("fix: fix for sample-app"), "{text}");
}

#[test]
fn a_closed_session_forgets_its_refs_and_opens_again() {
    let (mut session, _) = sample();
    let text = snapshot(&mut session, "sample-app");
    let scan = ref_of(&text, r#"button "Scan" #"#);
    session.close();
    let err = fails(act(&mut session, &scan, "invoke"));
    assert_eq!(err.code, ErrorCode::Stale);
    assert!(session.call(Session::list_apps).is_ok());
}

/// Starts a program without a probe: the application is on the bus (pid 7)
/// or the process is gone, as `alive` says.
struct NoProbe {
    desk: Desk,
    alive: bool,
}

impl Host for NoProbe {
    fn open(&self) -> Result<Box<dyn Provider>> {
        Ok(Box::new(self.desk.clone()))
    }
    fn launch(&self, _: &LaunchRequest) -> Result<Launched> {
        Ok(Launched {
            pid: 7,
            app: None,
            log: None,
            note: Some("started without a probe".to_owned()),
        })
    }
    fn doctor(&self, _: Option<&str>) -> Vec<Check> {
        Vec::new()
    }
    fn alive(&self, _: u32) -> bool {
        self.alive
    }
}

#[test]
fn launch_without_a_probe_answers_once_the_application_is_on_the_bus() {
    let desk = || {
        Desk::new(
            FixtureProvider::from_json(
                r#"{"role":"application","name":"gnome-calculator","pid":7,"source":"a11y",
                    "states":["enabled"],"children":[]}"#,
            )
            .unwrap(),
        )
    };
    let args = LaunchArgs {
        command: "gnome-calculator".to_owned(),
        args: Vec::new(),
        probe: None,
    };
    let mut session = Session::new(Box::new(NoProbe {
        desk: desk(),
        alive: true,
    }));
    let text = session.call(|s| s.launch(&args)).unwrap().text;
    assert!(
        text.contains(r#"next `snapshot` with app="gnome-calculator""#),
        "{text}"
    );

    let mut session = Session::new(Box::new(NoProbe {
        desk: desk(),
        alive: false,
    }));
    let text = session.call(|s| s.launch(&args)).unwrap().text;
    assert!(text.contains("no probe answered"), "{text}");
}

/// Records what `close` was asked for; `killed` is the answer of the next
/// call, `None` makes it fail.
struct Closing {
    desk: Desk,
    calls: Arc<Mutex<Vec<(u32, Duration)>>>,
    killed: Arc<Mutex<Option<bool>>>,
}

impl Host for Closing {
    fn open(&self) -> Result<Box<dyn Provider>> {
        Ok(Box::new(self.desk.clone()))
    }
    fn launch(&self, request: &LaunchRequest) -> Result<Launched> {
        TestHost(self.desk.clone()).launch(request)
    }
    fn doctor(&self, _: Option<&str>) -> Vec<Check> {
        Vec::new()
    }
    fn close(&self, pid: u32, timeout: Duration) -> Result<bool> {
        self.calls.lock().unwrap().push((pid, timeout));
        self.killed
            .lock()
            .unwrap()
            .ok_or_else(|| Error::internal("cannot terminate"))
    }
}

#[test]
fn close_stops_only_what_launch_started() {
    let (_, desk) = sample();
    let calls = Arc::new(Mutex::new(Vec::new()));
    let killed = Arc::new(Mutex::new(None));
    let mut session = Session::new(Box::new(Closing {
        desk,
        calls: calls.clone(),
        killed: killed.clone(),
    }));
    let close = |session: &mut Session, timeout_ms| {
        session.call(|s| {
            s.close_app(&CloseArgs {
                pid: 4242,
                timeout_ms,
            })
        })
    };

    // Running, but not started by this session: never signalled.
    let err = fails(close(&mut session, None));
    assert_eq!(err.code, ErrorCode::NotFound);
    assert_eq!(
        err.fix.as_deref(),
        Some("`close` stops only applications started with `launch`")
    );
    assert!(calls.lock().unwrap().is_empty());

    session
        .call(|s| {
            s.launch(&LaunchArgs {
                command: "/opt/app/bin/app".to_owned(),
                args: vec!["--flag".to_owned()],
                probe: None,
            })
        })
        .unwrap();
    // A failed `close` keeps the pid: it can be asked again.
    assert_eq!(fails(close(&mut session, None)).code, ErrorCode::Internal);
    *killed.lock().unwrap() = Some(true);
    assert_eq!(
        close(&mut session, Some(200)).unwrap().text,
        "closed pid 4242: it did not quit in 200 ms and was killed\n"
    );
    assert_eq!(fails(close(&mut session, None)).code, ErrorCode::NotFound);
    assert_eq!(
        *calls.lock().unwrap(),
        [
            (4242, Duration::from_millis(5000)),
            (4242, Duration::from_millis(200))
        ]
    );
}

/// Batch 22 task 6: an action with `screenshot: true` comes back with the
/// PNG of its window, and the marks of that action are drawn on it.
#[test]
fn an_action_can_bring_its_window_with_the_marks() {
    struct Painted(Desk);
    impl Host for Painted {
        fn open(&self) -> Result<Box<dyn Provider>> {
            Ok(Box::new(Grey(self.0.clone())))
        }
        fn launch(&self, _request: &LaunchRequest) -> Result<Launched> {
            unreachable!()
        }
        fn doctor(&self, _app: Option<&str>) -> Vec<Check> {
            Vec::new()
        }
    }
    let (_, desk) = sample();
    let mut session = Session::new(Box::new(Painted(desk)));
    let text = snapshot(&mut session, "sample-app");
    let scan = ref_of(&text, "#scanButton");
    let reply = session
        .call(|s| {
            s.act(&ActArgs {
                target: Some(scan.clone()),
                action: "click".to_owned(),
                screenshot: true,
                settle_ms: Some(0),
                ..Default::default()
            })
        })
        .unwrap();
    assert!(
        reply.text.contains("800x600 PNG of \"sample-app\""),
        "{}",
        reply.text
    );
    let png = reply.png.expect("a PNG");
    let decoder = png::Decoder::new(std::io::Cursor::new(png));
    let mut reader = decoder.read_info().unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    // The window is at (100, 100), the button's centre at (160, 492).
    let at = usize::try_from((392 * info.width + 60) * 4).unwrap();
    assert!(
        buf[at] > 0xd0 && buf[at + 1] < 0xa0,
        "{:?}",
        &buf[at..at + 4]
    );

    // Without `screenshot` there is no picture.
    let reply = session
        .call(|s| {
            s.act(&ActArgs {
                target: Some(scan.clone()),
                action: "invoke".to_owned(),
                ..Default::default()
            })
        })
        .unwrap();
    assert!(reply.png.is_none());

    // `screenshot` with `marks` draws the last action.
    let reply = session
        .call(|s| {
            s.screenshot(&ScreenshotArgs {
                app: Some("sample-app".to_owned()),
                marks: true,
                ..Default::default()
            })
        })
        .unwrap();
    assert!(reply.png.is_some());
}

/// The desk with the fixture's own screenshot: a grey window of its size.
struct Grey(Desk);

impl Provider for Grey {
    fn apps(&self) -> Result<Vec<(Handle, Node)>> {
        self.0.apps()
    }
    fn children(&self, of: &Handle) -> Result<Vec<(Handle, Node)>> {
        self.0.children(of)
    }
    fn node(&self, handle: &Handle) -> Result<Node> {
        self.0.node(handle)
    }
    fn at_point(&self, x: i32, y: i32) -> Result<Option<(Handle, Node)>> {
        self.0.at_point(x, y)
    }
    fn focused(&self) -> Result<Option<(Handle, Node)>> {
        self.0.focused()
    }
    fn parent(&self, handle: &Handle) -> Result<Option<Handle>> {
        self.0.parent(handle)
    }
    fn perform(&self, handle: &Handle, action: &Action) -> Result<ActionOutcome> {
        self.0.perform(handle, action)
    }
    fn subscribe(&self, kinds: &[EventKind]) -> Result<()> {
        self.0.subscribe(kinds)
    }
    fn next_event(&self, timeout: Duration) -> Result<Option<Event>> {
        self.0.next_event(timeout)
    }
    fn pointer(&self) -> Result<(i32, i32)> {
        self.0.pointer()
    }
    fn doctor(&self) -> Vec<Check> {
        self.0.doctor()
    }
    fn screenshot(&self, shot: &Shot) -> Result<Image> {
        self.0.fixture.screenshot(shot)
    }
}

// ---- recording (batch 24) -------------------------------------------------------

#[test]
fn recording_errors_need_no_codec() {
    let (mut session, _) = sample();
    let err = fails(session.stop_recording(&StopRecordingArgs {
        id: "r1".into(),
        path: None,
    }));
    assert_eq!(err.code, ErrorCode::NotFound);
    let err = fails(session.start_recording(&StartRecordingArgs::default()));
    assert_eq!(err.code, ErrorCode::Usage);
    let err = fails(session.start_recording(&StartRecordingArgs {
        app: Some("sample-app".into()),
        fps: Some(60),
        ..StartRecordingArgs::default()
    }));
    assert_eq!(err.code, ErrorCode::Usage);
}

#[test]
#[ignore = "downloads Cisco's OpenH264 at the first run"]
fn a_recording_ends_with_its_path_and_last_frame() {
    let (mut session, _) = sample();
    let started = session
        .start_recording(&StartRecordingArgs {
            app: Some("sample-app".into()),
            ..StartRecordingArgs::default()
        })
        .unwrap();
    assert!(
        started.text.starts_with("recording r1: 16x16 at 10 fps"),
        "{}",
        started.text
    );
    let err = fails(session.start_recording(&StartRecordingArgs {
        screen: true,
        ..StartRecordingArgs::default()
    }));
    assert_eq!(err.code, ErrorCode::Usage);
    std::thread::sleep(Duration::from_millis(300));
    let path = std::env::temp_dir().join(format!("guiro-mcp-{}.mp4", std::process::id()));
    let stopped = session
        .stop_recording(&StopRecordingArgs {
            id: "r1".into(),
            path: Some(path.display().to_string()),
        })
        .unwrap();
    assert!(
        stopped.text.starts_with(&path.display().to_string()),
        "{}",
        stopped.text
    );
    assert!(stopped.text.contains("the last frame"), "{}", stopped.text);
    assert!(stopped.png.is_some());
    assert!(std::fs::metadata(&path).unwrap().len() > 0);
    std::fs::remove_file(&path).unwrap();
}
