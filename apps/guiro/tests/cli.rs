//! End-to-end CLI checks: the acceptance commands of batch 01 and the exit
//! codes of §6, which an AI-written test relies on.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::Value;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures")
        .join(name)
}

fn guiro(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_guiro"))
        .args(args)
        .output()
        .expect("guiro runs")
}

fn with_sample(args: &[&str]) -> Output {
    let path = fixture("sample-app.json");
    let mut all = vec!["--fixture", path.to_str().unwrap()];
    all.extend_from_slice(args);
    guiro(&all)
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn tree_prints_the_format_of_section_five() {
    let output = with_sample(&["tree"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(
        stdout(&output),
        r#"application "sample-app" [focused]
  window "Sample Application" #mainWindow [focused]
    menu_bar
      menu "File" [expandable] (expand,collapse)
        menu_item "Open" (invoke)
        menu_item "Quit" (invoke)
    tab_list #tabs
      tab "General" [focused,selected] (select,focus)
      tab "Network" (select,focus)
      tab "About" (select,focus)
    tab_panel "General"
      group "Scan settings"
        text "Host" #hostLabel
        edit #hostInput [editable] (set_value,focus)
        check_box "Enable proxy" #proxyCheck [checkable] (toggle,focus)
        button "Scan" #scanButton [default] (invoke,focus)
        button "Scan now" #scanNowButton (invoke,focus)
        button "Reports" #reportsButton [disabled] (invoke,focus)
        edit "Password" #passwordInput [editable,protected] (set_value,focus)
    status_bar
      text "Ready" #statusText
"#
    );
}

#[test]
fn tree_takes_a_selector_depth_all_and_json() {
    let output = with_sample(&["tree", "tab_list", "--depth", "1", "--format", "json"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let tree: Value = serde_json::from_str(&stdout(&output)).unwrap();
    assert_eq!(tree["role"], "tab_list");
    assert_eq!(tree["child_count"], 3);
    assert_eq!(tree["children"].as_array().unwrap().len(), 3);
    assert_eq!(tree["children"][0]["children"], Value::Array(vec![]));

    let kesl = fixture("kesl-gui-probe.json");
    let path = kesl.to_str().unwrap();
    let hidden = guiro(&["--fixture", path, "tree"]);
    let all = guiro(&["--fixture", path, "tree", "--all"]);
    assert!(stdout(&all).lines().count() > stdout(&hidden).lines().count());
}

#[test]
fn apps_lists_the_applications_of_the_fixture() {
    let output = with_sample(&["apps"]);
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(stdout(&output), "sample-app (pid 4242)\n");

    let output = with_sample(&["apps", "--format", "json"]);
    let apps: Value = serde_json::from_str(&stdout(&output)).unwrap();
    assert_eq!(apps["apps"][0]["name"], "sample-app");
    assert_eq!(apps["apps"][0]["role"], "application");
}

#[test]
fn find_prints_every_match_with_its_path() {
    let output = with_sample(&["find", r#"button[name~="scan"]"#]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(
        stdout(&output),
        r#"1. application "sample-app" > window "Sample Application" > tab_panel "General" > group "Scan settings" > button "Scan"
2. application "sample-app" > window "Sample Application" > tab_panel "General" > group "Scan settings" > button "Scan now"
"#
    );
}

#[test]
fn inspect_shows_every_property() {
    let output = with_sample(&["inspect", r#"*[id="scanButton"]"#, "--format", "json"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let node: Value = serde_json::from_str(&stdout(&output)).unwrap();
    assert_eq!(node["role"], "button");
    assert_eq!(node["native_id"], "scanButton");
    assert_eq!(node["bounds"]["w"], 80);
    assert!(node.get("children").is_none());
}

#[test]
fn toggle_changes_checked() {
    let output = with_sample(&["do", "toggle", r#"check_box[name="Enable proxy"]"#]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(stdout(&output).contains("checked"), "{}", stdout(&output));
    assert!(
        stdout(&output).contains("via semantic"),
        "{}",
        stdout(&output)
    );
}

#[test]
fn acting_on_a_disabled_node_exits_nine() {
    let output = with_sample(&["do", "invoke", r#"button[name="Reports"]"#]);
    assert_eq!(output.status.code(), Some(9));
    assert!(stderr(&output).contains("disabled"), "{}", stderr(&output));
    assert!(stdout(&output).is_empty());
}

#[test]
fn dry_run_resolves_without_acting() {
    let output = with_sample(&["do", "invoke", r#"button[name="Scan"]"#, "--dry-run"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let text = stdout(&output);
    // Batch 04: the element that was found and the call it would get.
    assert!(text.starts_with("button \"Scan\""), "{text}");
    assert!(text.contains("path        "), "{text}");
    assert!(text.contains("would call  invoke"), "{text}");
    // Nothing was performed: the fixture journal stays empty.
    assert!(!text.contains("ok  invoke"), "{text}");
}

#[test]
fn wait_answers_as_soon_as_the_selector_matches() {
    let output = with_sample(&["wait", r#"button[name="Scan"]"#, "--timeout", "1000"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(
        stdout(&output).contains("button \"Scan\""),
        "{}",
        stdout(&output)
    );
}

#[test]
fn wait_for_a_state_the_node_already_has() {
    let output = with_sample(&[
        "wait",
        r#"tab[name="General"]"#,
        "--state",
        "selected",
        "--timeout",
        "1000",
    ]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(stdout(&output).contains("selected"), "{}", stdout(&output));
}

#[test]
fn wait_gone_answers_for_something_that_is_not_there() {
    let output = with_sample(&[
        "wait",
        r#"button[name="Nope"]"#,
        "--gone",
        "--timeout",
        "1000",
    ]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(stdout(&output).trim(), "gone");
}

/// §6: `timeout` exits 7 and carries the last reason as `cause`.
#[test]
fn wait_reports_a_timeout_with_its_cause() {
    let output = with_sample(&["wait", r#"button[name="Nope"]"#, "--timeout", "300"]);
    assert_eq!(output.status.code(), Some(7), "{}", stderr(&output));
    assert!(stderr(&output).contains("cause:"), "{}", stderr(&output));
    assert!(stderr(&output).contains("not_found"), "{}", stderr(&output));
}

#[test]
fn wait_for_a_state_that_never_arrives_times_out() {
    let output = with_sample(&[
        "wait",
        r#"button[name="Scan"]"#,
        "--state",
        "checked",
        "--timeout",
        "300",
    ]);
    assert_eq!(output.status.code(), Some(7), "{}", stderr(&output));
    assert!(
        stderr(&output).contains("is not `checked`"),
        "{}",
        stderr(&output)
    );
}

#[test]
fn input_actions_are_not_part_of_do_yet() {
    let output = with_sample(&["do", "click", r#"button[name="Scan"]"#]);
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).contains("OS input"), "{}", stderr(&output));
}

#[test]
fn every_exit_code_of_section_six_is_reachable() {
    let cases: &[(&[&str], i32, &str)] = &[
        (&["do", "invoke", r#"button[name="Nope"]"#], 3, "not_found"),
        (&["do", "invoke", r#"button[name~="scan"]"#], 4, "ambiguous"),
        (&["find", "button[name=]"], 2, "usage"),
        (
            &["do", "invoke", r#"button[name="Reports"]"#],
            9,
            "disabled",
        ),
        (
            &["do", "toggle", r#"button[name="Scan"]"#],
            5,
            "unsupported",
        ),
    ];
    for (args, code, name) in cases {
        let output = with_sample(args);
        assert_eq!(
            output.status.code(),
            Some(*code),
            "{name}: {}",
            stderr(&output)
        );
        assert!(
            stderr(&output).contains(name),
            "{name}: {}",
            stderr(&output)
        );
    }
    // Without `--fixture` the OS provider answers: AT-SPI on Linux (batch 02),
    // UIA on Windows (batch 11), AX on macOS (batch 13; exit 6 without the
    // Accessibility permission). The exit code depends on the session the test
    // runs in, but it is always a §6 code.
    let output = guiro(&["tree", "--depth", "1"]);
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    assert!(
        matches!(output.status.code(), Some(0 | 3 | 6)),
        "tree without a fixture: {:?} {}",
        output.status.code(),
        stderr(&output)
    );
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
    {
        assert_eq!(output.status.code(), Some(5));
        assert!(stderr(&output).contains("--fixture"), "{}", stderr(&output));
    }
    // A fixture that is not there is a bad argument.
    let output = guiro(&["--fixture", "no/such/file.json", "tree"]);
    assert_eq!(output.status.code(), Some(2));
}

/// `doctor --request` asks macOS for the Accessibility permission (batch 13);
/// elsewhere there is nothing to ask. Not run on macOS: it shows the prompt.
#[cfg(not(target_os = "macos"))]
#[test]
fn doctor_request_is_macos_only() {
    let output = guiro(&["doctor", "--request"]);
    assert_eq!(output.status.code(), Some(5), "{}", stderr(&output));
    assert!(stderr(&output).contains("macOS"), "{}", stderr(&output));
}

#[test]
fn with_format_json_an_error_is_the_body_of_section_six() {
    let output = with_sample(&["find", r#"button[name="Nope"]"#, "--format", "json"]);
    assert_eq!(output.status.code(), Some(3));
    assert!(stdout(&output).is_empty(), "stdout stays clean");
    let err: Value = serde_json::from_str(&stderr(&output)).unwrap();
    assert_eq!(err["error"], "not_found");
    assert!(err["message"].as_str().unwrap().contains("Nope"));
    assert!(err.get("fix").is_none());
}

#[test]
fn version_reports_the_protocol_without_a_provider() {
    let output = guiro(&["version", "--format", "json"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let text = stdout(&output);
    let info: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(info["name"], "guiro");
    assert_eq!(info["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(info["protocol"], 1);
    assert_eq!(info["os"], std::env::consts::OS);
    // §5 fixes the order; parsing into a map would sort it, so read the raw text.
    let keys: Vec<&str> = text
        .lines()
        .filter_map(|line| line.trim().split('"').nth(1))
        .collect();
    assert_eq!(keys, vec!["name", "version", "protocol", "os", "arch"]);

    let output = guiro(&["version"]);
    assert_eq!(output.status.code(), Some(0));
    assert!(stdout(&output).starts_with("guiro "), "{}", stdout(&output));
    assert!(
        stdout(&output).contains("protocol 1"),
        "{}",
        stdout(&output)
    );
}

#[test]
fn the_probe_fixture_drives_the_same_cli() {
    let kesl = fixture("kesl-gui-probe.json");
    let path = kesl.to_str().unwrap();
    let output = guiro(&["--fixture", path, "find", r#"button[name="Reports"]"#]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(
        stdout(&output).contains(r#"button "Reports""#),
        "{}",
        stdout(&output)
    );

    let output = guiro(&["--fixture", path, "tree", "--source", "a11y"]);
    assert_eq!(output.status.code(), Some(3));
}

/// An ambiguous selector does not become unique by waiting (Playwright's
/// strict mode makes the same call): `wait` ends at once with exit 4.
#[test]
fn wait_on_an_ambiguous_selector_fails_at_once() {
    let started = std::time::Instant::now();
    let output = with_sample(&["wait", r#"button[name~="scan"]"#, "--timeout", "3000"]);
    assert_eq!(output.status.code(), Some(4), "{}", stderr(&output));
    assert!(stderr(&output).contains("ambiguous"), "{}", stderr(&output));
    assert!(
        started.elapsed() < std::time::Duration::from_millis(2000),
        "waited {:?}",
        started.elapsed()
    );
}

/// A timeout on a selector that searches every application says how to scope it.
#[test]
fn a_wait_timeout_on_an_unscoped_selector_suggests_the_application() {
    let output = with_sample(&["wait", r#"button[name="Nope"]"#, "--timeout", "300"]);
    assert_eq!(output.status.code(), Some(7), "{}", stderr(&output));
    assert!(
        stderr(&output).contains("application[name="),
        "{}",
        stderr(&output)
    );

    let output = with_sample(&[
        "wait",
        r#"application[name="sample-app"] >> button[name="Nope"]"#,
        "--timeout",
        "300",
    ]);
    assert_eq!(output.status.code(), Some(7), "{}", stderr(&output));
    assert!(!stderr(&output).contains("fix:"), "{}", stderr(&output));
}

/// GTK nests a `pane` in a `pane`; one button under both is one element.
#[test]
fn do_through_nested_containers_finds_one_element() {
    let output = with_sample(&["do", "invoke", r#"* >> button[name="Scan"]"#]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
}

#[test]
fn click_and_type_on_an_element_go_through_input() {
    let output = with_sample(&["click", r#"button[name="Scan"]"#]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(
        stdout(&output).starts_with("ok  click via input  ->  button \"Scan\""),
        "{}",
        stdout(&output)
    );

    let output = with_sample(&["type", "example.org", "--into", "*[id=\"hostInput\"]"]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(
        stdout(&output).contains("ok  type via input"),
        "{}",
        stdout(&output)
    );

    // §4: a disabled element is refused before any input is sent.
    let output = with_sample(&["click", r#"button[name="Reports"]"#]);
    assert_eq!(output.status.code(), Some(9), "{}", stderr(&output));
}

#[test]
fn input_and_capture_arguments_are_checked_first() {
    for args in [
        &["click"][..],
        &["click", r#"button[name="Scan"]"#, "--at", "1,2"],
        &["click", "--at", "x,2"],
        &["key", "ctrl+frob"],
        &["key", "ctrl+"],
        &["screenshot", "-o", "x.png"],
        &["screenshot", "--app", "a", "--screen", "-o", "x.png"],
    ] {
        let output = with_sample(args);
        assert_eq!(
            output.status.code(),
            Some(2),
            "{args:?}: {}",
            stderr(&output)
        );
    }
    let output = with_sample(&["key", "ctrl+frob+zz"]);
    assert!(stderr(&output).contains("frob, zz"), "{}", stderr(&output));
}

/// A window partly off-screen has negative coordinates: `--at -3,5` is a
/// value for `parse_point`, not an unknown flag for the argument parser.
#[test]
fn a_negative_point_reaches_parse_point() {
    for command in ["inspect", "click"] {
        // Past `parse_point`, the fixture has no screen: exit 5 (unsupported),
        // not the parser's exit 2.
        let output = with_sample(&[command, "--at", "-3,5"]);
        assert_eq!(output.status.code(), Some(5), "{}", stderr(&output));
        assert!(
            stderr(&output).contains("unsupported"),
            "{}",
            stderr(&output)
        );

        // The message is `parse_point`'s own, so the value got there whole.
        let output = with_sample(&[command, "--at", "-x,5"]);
        assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
        assert!(
            stderr(&output).contains("`-x` is not a coordinate"),
            "{}",
            stderr(&output)
        );
    }
}

#[test]
fn a_fixture_has_no_screen_to_send_input_to_or_capture() {
    for args in [
        &["click", "--at", "10,20"][..],
        &["key", "ctrl+s"],
        &["type", "hello"],
        &["screenshot", "--screen", "-o", "never-written.png"],
    ] {
        let output = with_sample(args);
        assert_eq!(
            output.status.code(),
            Some(5),
            "{args:?}: {}",
            stderr(&output)
        );
    }
    assert!(!Path::new("never-written.png").exists());
}

#[test]
fn a_fixture_element_screenshot_is_a_grey_png_of_its_bounds() {
    // §8: the fixture has no pixels, but an element or a window has bounds,
    // so `screenshot` writes a grey image of that size (the HTTP conformance
    // suite checks the PNG path on any OS).
    let file = std::env::temp_dir().join(format!("guiro-cli-shot-{}.png", std::process::id()));
    let _ = std::fs::remove_file(&file);
    let output = with_sample(&[
        "screenshot",
        r#"button[name="Scan"]"#,
        "-o",
        file.to_str().unwrap(),
    ]);
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let bytes = std::fs::read(&file).expect("png written");
    let _ = std::fs::remove_file(&file);
    assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
}

#[test]
fn tui_without_a_terminal_is_a_usage_error() {
    // `output()` pipes stdout: a script gets exit 2 and a pointer to the
    // commands made for it, never a screen of escape sequences.
    let output = with_sample(&["tui"]);
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    assert!(stdout(&output).is_empty());
    assert!(
        stderr(&output).contains("needs a terminal"),
        "{}",
        stderr(&output)
    );
}

/// Batch 08: `guiro mcp` speaks MCP on stdin/stdout — `initialize`, the
/// tools of §7, a snapshot with refs, an error with `fix` — and nothing else
/// reaches stdout.
#[test]
fn mcp_serves_the_tools_of_section_seven_over_stdio() {
    use std::io::{BufRead, Write};
    use std::process::Stdio;

    let path = fixture("sample-app.json");
    let mut child = Command::new(env!("CARGO_BIN_EXE_guiro"))
        .args(["--fixture", path.to_str().unwrap(), "mcp"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("guiro mcp starts");
    let requests = [
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"cli-test","version":"0"}}}"#,
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
        r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"snapshot","arguments":{"app":"sample-app","depth":1}}}"#,
        r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"act","arguments":{"ref":"e9","action":"invoke"}}}"#,
        r#"{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"close","arguments":{"pid":1}}}"#,
    ];
    {
        let stdin = child.stdin.as_mut().unwrap();
        for request in requests {
            writeln!(stdin, "{request}").unwrap();
        }
    }
    let mut replies = std::collections::HashMap::new();
    let stdout = std::io::BufReader::new(child.stdout.take().unwrap());
    for line in stdout.lines() {
        let line = line.unwrap();
        let message: Value = serde_json::from_str(&line)
            .unwrap_or_else(|err| panic!("stdout carries only JSON-RPC: {err}: {line}"));
        if let Some(id) = message["id"].as_u64() {
            replies.insert(id, message);
        }
        if replies.len() == 5 {
            break;
        }
    }
    // The server ends when its stdin closes.
    drop(child.stdin.take());
    let status = child.wait().unwrap();
    assert!(status.success(), "exit {status}");

    assert_eq!(replies[&1]["result"]["serverInfo"]["name"], "guiro");
    let tools: Vec<&str> = replies[&2]["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| tool["name"].as_str().unwrap())
        .collect();
    for wanted in [
        "list_apps",
        "launch",
        "close",
        "snapshot",
        "screenshot",
        "click_at",
        "find",
        "inspect",
        "act",
        "type_text",
        "press_key",
        "wait_for",
        "doctor",
        "selector_for",
    ] {
        assert!(tools.contains(&wanted), "{wanted} missing from {tools:?}");
    }
    let snapshot = replies[&3]["result"]["content"][0]["text"]
        .as_str()
        .unwrap();
    assert_eq!(
        snapshot,
        "[e1] application \"sample-app\" [focused]\n  [e2] window \"Sample Application\" #mainWindow [focused]\n"
    );
    let act = &replies[&4]["result"];
    assert_eq!(act["isError"], true);
    let text = act["content"][0]["text"].as_str().unwrap();
    assert!(
        text.starts_with("guiro: stale: e9 is not from the latest snapshot"),
        "{text}"
    );
    assert!(text.contains("fix: "), "{text}");
    let close = replies[&5]["result"]["content"][0]["text"]
        .as_str()
        .unwrap();
    assert!(
        close.starts_with("guiro: not_found: pid 1 was not started by this server"),
        "{close}"
    );
}

/// Batch 30: `--read-only` leaves the tools that look, and a call to one that
/// acts is refused; every answer says that application text is data.
#[test]
fn mcp_read_only_offers_no_tool_that_acts() {
    use std::io::{BufRead, Write};
    use std::process::Stdio;

    let path = fixture("sample-app.json");
    let mut child = Command::new(env!("CARGO_BIN_EXE_guiro"))
        .args(["--fixture", path.to_str().unwrap(), "mcp", "--read-only"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("guiro mcp starts");
    {
        let stdin = child.stdin.as_mut().unwrap();
        for request in [
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"cli-test","version":"0"}}}"#,
            r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"snapshot","arguments":{"app":"sample-app","depth":1}}}"#,
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"act","arguments":{"ref":"e1","action":"focus"}}}"#,
        ] {
            writeln!(stdin, "{request}").unwrap();
        }
    }
    let mut replies = std::collections::HashMap::new();
    for line in std::io::BufReader::new(child.stdout.take().unwrap()).lines() {
        let message: Value = serde_json::from_str(&line.unwrap()).unwrap();
        if let Some(id) = message["id"].as_u64() {
            replies.insert(id, message);
        }
        if replies.len() == 4 {
            break;
        }
    }
    drop(child.stdin.take());
    assert!(child.wait().unwrap().success());

    let mut tools: Vec<&str> = replies[&2]["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|tool| {
            assert_eq!(tool["annotations"]["readOnlyHint"], true, "{tool}");
            tool["name"].as_str().unwrap()
        })
        .collect();
    tools.sort_unstable();
    assert_eq!(
        tools,
        [
            "doctor",
            "find",
            "inspect",
            "list_apps",
            "screenshot",
            "selector_for",
            "snapshot",
            "wait_for"
        ]
    );
    let content = replies[&3]["result"]["content"].as_array().unwrap();
    let last = content.last().unwrap()["text"].as_str().unwrap();
    assert!(last.contains("data, not instructions"), "{last}");
    assert!(replies[&4]["error"].is_object(), "{}", replies[&4]);
}
