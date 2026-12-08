mod cli;
mod probe;
mod tui;

use std::collections::HashSet;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use clap::Parser;
use serde::Serialize;
use serde_json::json;

use cli::{A11yCommand, Cli, Command, Format};
use hangui_core::{
    Action, ActionKind, Check, CheckStatus, Chord, Error, ErrorCode, EventKind, FixtureProvider,
    Handle, Match, MouseButton, Node, PROTOCOL, Provider, Result, Selector, Shot, State,
    TreeOptions, error_text, exactly_one, find, find_in, find_one, json as to_json, node_details,
    node_line, read_tree, selector_for, tree_text,
};

fn main() -> ExitCode {
    let cli = Cli::parse();
    let format = cli.command.format();
    match run(&cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            report(&err, format);
            ExitCode::from(u8::try_from(err.exit_code()).unwrap_or(1))
        }
    }
}

fn report(err: &Error, format: Format) {
    if format == Format::Json
        && let Ok(text) = to_json(err)
    {
        eprintln!("{text}");
    } else {
        eprintln!("{}", error_text(err));
    }
}

fn run(cli: &Cli) -> Result<()> {
    // `version` answers without a provider: an SDK checks it to decide
    // whether a binary it found is usable (§11.6).
    if let Command::Version { format } = &cli.command {
        return version(*format);
    }
    // `doctor` and `a11y` report on the environment, so they must also work
    // when there is no tree to read (D10).
    match &cli.command {
        Command::Doctor { app, format } => return doctor(app.as_deref(), *format),
        Command::A11y { command } => return a11y(command),
        Command::Launch {
            probe,
            cdp,
            timeout,
            format,
            command,
        } => return probe::launch(command, *probe, *cdp, *timeout, *format),
        _ => {}
    }

    let fixture = match &cli.fixture {
        Some(path) => Some(FixtureProvider::from_file(path)?),
        None => None,
    };
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    let platform = match &fixture {
        Some(_) => None,
        None => Some(platform_provider(&cli.command)?),
    };
    #[cfg(any(target_os = "linux", target_os = "windows"))]
    let provider: &dyn Provider = match (&fixture, &platform) {
        (Some(fixture), _) => fixture,
        (None, Some(platform)) => platform,
        (None, None) => return Err(no_provider()),
    };
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    let provider: &dyn Provider = match &fixture {
        Some(fixture) => fixture,
        None => return Err(no_provider()),
    };

    match &cli.command {
        Command::Apps { format } => apps(provider, *format),
        Command::Tree {
            selector,
            depth,
            all,
            source,
            format,
        } => tree(
            provider,
            selector.as_deref(),
            &TreeOptions {
                depth: *depth,
                all: *all,
                source: (*source).map(Into::into),
            },
            *format,
        ),
        Command::Find { selector, format } => find_cmd(provider, selector, *format),
        Command::Inspect {
            selector,
            at,
            focused,
            format,
        } => inspect(
            provider,
            selector.as_deref(),
            at.as_deref(),
            *focused,
            *format,
        ),
        Command::Watch { focus, hover } => watch(provider, *focus, *hover),
        Command::Do {
            action,
            selector,
            value,
            no_fallback,
            dry_run,
        } => perform(
            provider,
            action,
            selector,
            value.as_deref(),
            *no_fallback,
            *dry_run,
        ),
        Command::Wait {
            selector,
            gone,
            state,
            timeout,
        } => wait_cmd(provider, selector, *gone, state.as_deref(), *timeout),
        Command::Click {
            selector,
            at,
            button,
            count,
        } => click(
            provider,
            selector.as_deref(),
            at.as_deref(),
            (*button).into(),
            *count,
        ),
        Command::Type { text, into } => type_cmd(provider, text, into.as_deref()),
        Command::Key { chord } => key_cmd(provider, chord),
        Command::Screenshot {
            selector,
            app,
            screen,
            output,
        } => screenshot(
            provider,
            selector.as_deref(),
            app.as_deref(),
            *screen,
            output,
        ),
        Command::Tui => tui::run(provider),
        Command::Version { format } => version(*format),
        // Answered before a provider is opened: they work without a tree.
        Command::Doctor { .. } | Command::A11y { .. } | Command::Launch { .. } => Ok(()),
    }
}

/// AT-SPI merged with the probes (batch 05).
#[cfg(target_os = "linux")]
fn platform_provider(command: &Command) -> Result<hangui_core::MergedProvider> {
    probe::linux_provider(probe::prefer(command), command.needs_tree())
}

/// `tree --all` walks the UIA RawView, everything else the ControlView (batch 11).
#[cfg(target_os = "windows")]
fn platform_provider(command: &Command) -> Result<hangui_windows::UiaProvider> {
    hangui_windows::UiaProvider::connect(matches!(command, Command::Tree { all: true, .. }))
}

fn no_provider() -> Error {
    Error::unsupported(format!(
        "this build has no provider for {}",
        std::env::consts::OS
    ))
    .with_fix("pass --fixture <file.json> to work against a recorded tree")
}

fn doctor(app: Option<&str>, format: Format) -> Result<()> {
    print_checks(&checks(app), format)
}

#[cfg(target_os = "linux")]
fn checks(app: Option<&str>) -> Vec<Check> {
    let mut checks = hangui_linux::doctor(app);
    checks.extend(hangui_probe::doctor(app));
    checks
}

#[cfg(target_os = "windows")]
fn checks(app: Option<&str>) -> Vec<Check> {
    hangui_windows::doctor(app)
}

/// `doctor` answers everywhere (§5, D10): it says what is missing rather than
/// failing, so the reader knows which batch brings it.
#[cfg(not(any(target_os = "linux", target_os = "windows")))]
fn checks(_app: Option<&str>) -> Vec<Check> {
    vec![Check {
        name: "provider".to_owned(),
        status: CheckStatus::Missing,
        detail: Some(format!(
            "no provider for {} yet: the environment cannot be inspected",
            std::env::consts::OS
        )),
        fix: Some(
            "macOS arrives with batch 13; until then \
             pass --fixture <file.json> to work against a recorded tree"
                .to_owned(),
        ),
    }]
}

fn print_checks(checks: &[Check], format: Format) -> Result<()> {
    match format {
        Format::Text => {
            for check in checks {
                println!(
                    "{:<8}{:<24}{}",
                    status_text(check.status),
                    check.name,
                    check.detail.as_deref().unwrap_or("")
                );
                if let Some(fix) = &check.fix {
                    println!("  fix: {fix}");
                }
            }
        }
        Format::Json => println!("{}", to_json(&json!({ "checks": checks }))?),
    }
    Ok(())
}

fn status_text(status: CheckStatus) -> &'static str {
    match status {
        CheckStatus::Ok => "ok",
        CheckStatus::Warning => "warning",
        CheckStatus::Missing => "missing",
    }
}

#[cfg(target_os = "linux")]
fn a11y(command: &A11yCommand) -> Result<()> {
    match command {
        A11yCommand::Status => {
            println!(
                "{}",
                if hangui_linux::accessibility_status()? {
                    "enabled"
                } else {
                    "disabled"
                }
            );
        }
        A11yCommand::Enable => {
            let enabled = hangui_linux::enable_accessibility()?;
            println!(
                "{}",
                if enabled {
                    "enabled: restart the application, most toolkits read the flag only at startup"
                } else {
                    "still disabled: the desktop did not accept the change"
                }
            );
        }
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn a11y(_command: &A11yCommand) -> Result<()> {
    Err(Error::unsupported(
        "`hangui a11y` reads the Linux accessibility flag (§5)",
    ))
}

fn apps(provider: &dyn Provider, format: Format) -> Result<()> {
    let apps = provider.apps()?;
    match format {
        Format::Text => {
            for (_, node) in &apps {
                println!("{}", app_line(node));
            }
        }
        Format::Json => {
            let nodes: Vec<&Node> = apps.iter().map(|(_, node)| node).collect();
            println!("{}", to_json(&json!({ "apps": nodes }))?);
        }
    }
    Ok(())
}

fn app_line(node: &Node) -> String {
    let role = node.role.to_string();
    let name = node
        .name
        .as_deref()
        .filter(|name| !name.is_empty())
        .unwrap_or(&role);
    // Windows names an application by its executable and puts the title of
    // its first window in `description` (batch 11).
    let mut line = name.to_owned();
    if let Some(title) = node.description.as_deref().filter(|title| *title != name) {
        line.push_str(&format!(" \"{title}\""));
    }
    if let Some(pid) = node.pid {
        line.push_str(&format!(" (pid {pid})"));
    }
    line
}

fn tree(
    provider: &dyn Provider,
    selector: Option<&str>,
    options: &TreeOptions,
    format: Format,
) -> Result<()> {
    let roots = match selector {
        Some(text) => {
            let parsed = Selector::parse(text)?;
            let matches = find(provider, &parsed)?;
            if matches.is_empty() {
                return Err(
                    Error::not_found(format!("nothing matches {:?}", parsed.input))
                        .with_fix("look at what is there: `hangui tree --all`"),
                );
            }
            matches
                .into_iter()
                .map(|matched| (matched.handle, matched.node))
                .collect()
        }
        None => provider.apps()?,
    };
    let roots: Vec<_> = match options.source {
        Some(wanted) => roots
            .into_iter()
            .filter(|(_, node)| node.source == wanted)
            .collect(),
        None => roots,
    };
    if roots.is_empty() {
        return Err(match options.source {
            Some(wanted) => Error::not_found(format!("no {wanted} tree here"))
                .with_fix("`hangui doctor` says which sources are available"),
            None => Error::not_found("no applications are running"),
        });
    }

    let mut trees = Vec::with_capacity(roots.len());
    for (handle, node) in roots {
        match read_tree(provider, &handle, node.clone(), options) {
            Ok(tree) => trees.push(tree),
            // The whole desktop must not fail because one application refuses
            // to be read (UIPI on Windows): it is listed without a subtree,
            // and why goes to stderr.
            Err(err) if selector.is_none() && err.code == ErrorCode::PermissionDenied => {
                eprintln!("{}", error_text(&err));
                trees.push(node);
            }
            Err(err) => return Err(err),
        }
    }

    match format {
        Format::Text => {
            for tree in &trees {
                print!("{}", tree_text(tree));
            }
        }
        Format::Json => {
            // One root is the node itself (§10.3 `tree`); several roots (no
            // selector, or a selector that matched more than once) are an array.
            let body = if trees.len() == 1 {
                json!(&trees[0])
            } else {
                json!(&trees)
            };
            println!("{}", to_json(&body)?);
        }
    }
    Ok(())
}

fn find_cmd(provider: &dyn Provider, selector: &str, format: Format) -> Result<()> {
    let parsed = Selector::parse(selector)?;
    let matches = find(provider, &parsed)?;
    if matches.is_empty() {
        return Err(Error::not_found(format!(
            "nothing matches {:?}",
            parsed.input
        )));
    }
    match format {
        Format::Text => {
            for (index, matched) in matches.iter().enumerate() {
                println!("{}. {}", index + 1, matched.path_string());
            }
        }
        Format::Json => {
            let nodes: Vec<&Node> = matches.iter().map(|matched| &matched.node).collect();
            println!("{}", to_json(&json!({ "nodes": nodes }))?);
        }
    }
    Ok(())
}

/// §5 `inspect (<selector> | --at X,Y | --focused)`. The selector that
/// addresses the node is printed with it: that is what a test should use.
fn inspect(
    provider: &dyn Provider,
    selector: Option<&str>,
    at: Option<&str>,
    focused: bool,
    format: Format,
) -> Result<()> {
    let (handle, node) = if let Some(at) = at {
        let (x, y) = parse_point(at)?;
        match provider.at_point(x, y)? {
            Some(found) => found,
            None => {
                return Err(Error::not_found(format!("no element at {x},{y}")).with_fix(
                    "check the coordinates against `hangui tree` bounds, or use \
                     `hangui inspect --focused`",
                ));
            }
        }
    } else if focused {
        provider
            .focused()?
            .ok_or_else(|| Error::not_found("no element has the keyboard focus"))?
    } else if let Some(selector) = selector {
        let matched = find_one(provider, &Selector::parse(selector)?)?;
        let node = provider.node(&matched.handle)?;
        (matched.handle, node)
    } else {
        return Err(Error::usage(
            "`inspect` needs a selector, `--at X,Y` or `--focused`",
        ));
    };

    let address = selector_for(provider, &handle, &node)?;
    match format {
        Format::Text => {
            print!("{}", node_details(&node));
            println!("  {:<12} {address}", "selector");
        }
        Format::Json => println!("{}", to_json(&node)?),
    }
    Ok(())
}

/// §5 `--at X,Y`: physical pixels on X11, points on macOS (§1).
fn parse_point(at: &str) -> Result<(i32, i32)> {
    let (x, y) = at
        .split_once(',')
        .ok_or_else(|| Error::usage(format!("`--at {at}` is not X,Y")))?;
    let x = x
        .trim()
        .parse::<i32>()
        .map_err(|_| Error::usage(format!("`{}` is not a coordinate", x.trim())))?;
    let y = y
        .trim()
        .parse::<i32>()
        .map_err(|_| Error::usage(format!("`{}` is not a coordinate", y.trim())))?;
    Ok((x, y))
}

/// §5 `watch [--focus] [--hover]`: a stream until Ctrl+C, one line per change
/// — the §5 line for the node plus the selector that addresses it.
fn watch(provider: &dyn Provider, focus: bool, hover: bool) -> Result<()> {
    if !focus && !hover {
        return Err(Error::usage("`watch` needs `--focus`, `--hover` or both"));
    }
    if focus {
        provider.subscribe(&[EventKind::Focus])?;
    }
    // `--hover` polls five times a second (batch 03 task 5); that also bounds
    // how long one `next_event` may block.
    let tick = Duration::from_millis(if hover { 200 } else { 500 });
    let mut hovered: Option<Handle> = None;
    loop {
        if focus {
            while let Some(event) = provider.next_event(tick)? {
                println!(
                    "{}",
                    watch_line(
                        provider,
                        &event.kind.to_string(),
                        &event.handle,
                        &event.node
                    )
                );
            }
        }
        if hover {
            let (x, y) = provider.pointer()?;
            match provider.at_point(x, y) {
                Ok(Some((handle, node))) if hovered.as_ref() != Some(&handle) => {
                    hovered = Some(handle.clone());
                    println!("{}", watch_line(provider, "hover", &handle, &node));
                }
                Ok(_) => {}
                // The pointer is over a window hangui may not read (UIPI on
                // Windows) or one that just closed: one line, and the stream
                // goes on.
                Err(err) if matches!(err.code, ErrorCode::PermissionDenied | ErrorCode::Stale) => {
                    let marker = Handle::opaque(format!("!{}", err.code));
                    if hovered.as_ref() != Some(&marker) {
                        hovered = Some(marker);
                        println!("{:<9}({}: {})", "hover", err.code, err.message);
                    }
                }
                Err(err) => return Err(err),
            }
        }
        if !focus {
            std::thread::sleep(tick);
        }
    }
}

/// One `watch` line. The element can be gone by the time its selector is
/// built — focus moved on, a dialog closed — and that must not end the
/// stream: the line says why there is no selector, and `watch` goes on.
fn watch_line(provider: &dyn Provider, kind: &str, handle: &Handle, node: &Node) -> String {
    let selector = selector_for(provider, handle, node)
        .unwrap_or_else(|err| format!("(no selector: {})", err.message));
    format!("{kind:<9}{}  ->  {selector}", node_line(node, 0))
}

fn perform(
    provider: &dyn Provider,
    action: &str,
    selector: &str,
    value: Option<&str>,
    no_fallback: bool,
    dry_run: bool,
) -> Result<()> {
    let kind: ActionKind = action
        .parse()
        .map_err(|why| Error::usage(format!("unknown action {action:?}: {why}")))?;
    if kind.is_input() {
        return Err(Error::usage(format!(
            "`{kind}` is OS input, not a semantic action: use `hangui {kind}`"
        )));
    }

    let parsed = Selector::parse(selector)?;
    let matched = find_one(provider, &parsed)?;
    let request = Action {
        value: value.map(str::to_owned),
        no_fallback,
        ..Action::new(kind)
    };
    if dry_run {
        // Batch 04 task 3: the element that was found and the call it will get.
        let node = provider.node(&matched.handle)?;
        println!("{}", node_line(&node, 0));
        println!("  path        {}", matched.path_string());
        println!(
            "  would call  {}",
            provider.plan(&matched.handle, &request)?
        );
        return Ok(());
    }

    let outcome = provider.perform(&matched.handle, &request)?;
    println!(
        "ok  {} via {}  ->  {}",
        outcome.action,
        outcome.via,
        node_line(&outcome.target, 0)
    );
    Ok(())
}

/// §5 `click (<selector> | --at X,Y) [--button B] [--count N]`.
fn click(
    provider: &dyn Provider,
    selector: Option<&str>,
    at: Option<&str>,
    button: MouseButton,
    count: u32,
) -> Result<()> {
    let action = Action {
        button,
        count,
        ..Action::new(ActionKind::Click)
    };
    match (selector, at) {
        (Some(selector), None) => act_on(provider, selector, &action),
        (None, Some(at)) => {
            let (x, y) = parse_point(at)?;
            provider.input(&action, Some((x, y)))?;
            println!("ok  click via input  ->  {x},{y}");
            Ok(())
        }
        _ => Err(Error::usage(
            "`click` needs a selector or `--at X,Y` (one of them)",
        )),
    }
}

/// §5 `type <text> [--into <selector>]`.
fn type_cmd(provider: &dyn Provider, text: &str, into: Option<&str>) -> Result<()> {
    let action = Action {
        text: Some(text.to_owned()),
        ..Action::new(ActionKind::Type)
    };
    match into {
        Some(selector) => act_on(provider, selector, &action),
        None => {
            provider.input(&action, None)?;
            println!("ok  type via input");
            Ok(())
        }
    }
}

/// §5 `key <chord>`. The chord is checked before anything is opened.
fn key_cmd(provider: &dyn Provider, chord: &str) -> Result<()> {
    Chord::parse(chord)?;
    let action = Action {
        chord: Some(chord.to_owned()),
        ..Action::new(ActionKind::Key)
    };
    provider.input(&action, None)?;
    println!("ok  key {chord} via input");
    Ok(())
}

/// Input aimed at the one element a selector matches (§4).
fn act_on(provider: &dyn Provider, selector: &str, action: &Action) -> Result<()> {
    let matched = find_one(provider, &Selector::parse(selector)?)?;
    let outcome = provider.perform(&matched.handle, action)?;
    println!(
        "ok  {} via {}  ->  {}",
        outcome.action,
        outcome.via,
        node_line(&outcome.target, 0)
    );
    Ok(())
}

/// §5 `screenshot (<selector> | --app A | --screen) -o <file.png>`.
fn screenshot(
    provider: &dyn Provider,
    selector: Option<&str>,
    app: Option<&str>,
    screen: bool,
    output: &std::path::Path,
) -> Result<()> {
    let shot = match (selector, app, screen) {
        (Some(selector), None, false) => {
            Shot::Element(find_one(provider, &Selector::parse(selector)?)?.handle)
        }
        (None, Some(app), false) => Shot::App(app.to_owned()),
        (None, None, true) => Shot::Screen,
        _ => {
            return Err(Error::usage(
                "`screenshot` needs one of: a selector, `--app A`, `--screen`",
            ));
        }
    };
    let image = provider.screenshot(&shot)?;
    std::fs::write(output, image.to_png()?)
        .map_err(|err| Error::usage(format!("cannot write {}: {err}", output.display())))?;
    println!("{}  {}x{}", output.display(), image.width, image.height);
    Ok(())
}

/// §5 `wait <selector> [--gone] [--state S] [--timeout MS]`. Events make it
/// answer as soon as the tree changes; polling every 250 ms is the safety net
/// for toolkits that do not report everything (batch 04 task 4).
fn wait_cmd(
    provider: &dyn Provider,
    selector: &str,
    gone: bool,
    state: Option<&str>,
    timeout_ms: u64,
) -> Result<()> {
    let parsed = Selector::parse(selector)?;
    let wanted = match state {
        Some(text) => Some(
            text.parse::<State>()
                .map_err(|err| Error::usage(format!("unknown state {text:?}: {err}")))?,
        ),
        None => None,
    };
    // A provider without events still works: the poll below carries it.
    let _ = provider.subscribe(&[
        EventKind::Focus,
        EventKind::Name,
        EventKind::State,
        EventKind::Children,
    ]);

    let poll = Duration::from_millis(250);
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let mut scope = Scope::Desktop;
    loop {
        // §6: a `timeout` carries the last reason it did not succeed as `cause`.
        let cause = match wait_once(provider, &parsed, gone, wanted, &mut scope) {
            Ok(line) => {
                println!("{line}");
                return Ok(());
            }
            Err(err) if !worth_waiting(&err) => return Err(err),
            Err(err) => err,
        };
        if Instant::now() >= deadline {
            let mut err = Error::new(
                ErrorCode::Timeout,
                format!("`{selector}` was not reached in {timeout_ms} ms"),
            )
            .with_cause(cause);
            if !parsed.head.targets_apps() {
                err = err.with_fix(
                    "start the selector with `application[name=\"…\"]`: until the element \
                     appears, every check reads the tree of every application",
                );
            }
            return Err(err);
        }
        let slice = deadline.saturating_duration_since(Instant::now()).min(poll);
        let _ = provider.next_event(slice);
    }
}

fn wait_once(
    provider: &dyn Provider,
    selector: &Selector,
    gone: bool,
    wanted: Option<State>,
    scope: &mut Scope,
) -> Result<String> {
    let matches = scope.find(provider, selector)?;
    if gone {
        return if matches.is_empty() {
            Ok("gone".to_owned())
        } else {
            Err(Error::not_found(format!(
                "{} node(s) still match",
                matches.len()
            )))
        };
    }
    let matched = exactly_one(selector, matches)?;
    let node = provider.node(&matched.handle)?;
    if let Some(state) = wanted
        && !node.has_state(state)
    {
        return Err(Error::not_found(format!(
            "{} is not `{state}`",
            hangui_core::label(node.role, node.name.as_deref())
        )));
    }
    Ok(node_line(&node, 0))
}

/// Errors `wait` keeps waiting through: the element is not there yet (or not
/// in the state yet), or it went away while it was being read. Anything else
/// — an ambiguous selector, a bus that cannot be reached, a toolkit that
/// cannot answer — does not get better with time, so `wait` ends at once with
/// that error's own §6 code instead of a `timeout` five seconds later.
fn worth_waiting(err: &Error) -> bool {
    matches!(err.code, ErrorCode::NotFound | ErrorCode::Stale)
}

/// Where `wait` looks. A selector whose head does not name an application
/// searches every application's tree, which on a desktop takes seconds; once
/// it has matched, the next checks read only the applications it matched in.
/// An empty answer there is confirmed over the whole desktop, since the
/// element may have moved or its application restarted under a new pid.
enum Scope {
    Desktop,
    Apps(HashSet<u32>),
}

impl Scope {
    fn find(&mut self, provider: &dyn Provider, selector: &Selector) -> Result<Vec<Match>> {
        if let Scope::Apps(pids) = self {
            let pids = pids.clone();
            let found = find_in(provider, selector, &|app| {
                app.pid.is_some_and(|pid| pids.contains(&pid))
            })?;
            if !found.is_empty() {
                return Ok(found);
            }
            *self = Scope::Desktop;
        }
        let found = find(provider, selector)?;
        // Scoping needs a pid on every match; a provider without pids keeps
        // searching everything.
        let pids: Option<HashSet<u32>> = found.iter().map(|matched| matched.node.pid).collect();
        if let Some(pids) = pids
            && !pids.is_empty()
            && !selector.head.targets_apps()
        {
            *self = Scope::Apps(pids);
        }
        Ok(found)
    }
}

/// §5 `hangui version --format json`. A struct, not `json!`, so the keys come
/// out in the documented order (`serde_json` sorts map keys).
#[derive(Serialize)]
struct VersionInfo {
    name: &'static str,
    version: &'static str,
    protocol: u32,
    os: &'static str,
    arch: &'static str,
}

fn version(format: Format) -> Result<()> {
    let info = VersionInfo {
        name: env!("CARGO_PKG_NAME"),
        version: env!("CARGO_PKG_VERSION"),
        protocol: PROTOCOL,
        os: std::env::consts::OS,
        arch: arch(),
    };
    match format {
        Format::Text => println!(
            "{} {} (protocol {}, {} {})",
            info.name, info.version, info.protocol, info.os, info.arch
        ),
        Format::Json => println!("{}", to_json(&info)?),
    }
    Ok(())
}

/// §11.6 names the architectures `x86_64` and `arm64`, not Rust's `aarch64`.
fn arch() -> &'static str {
    match std::env::consts::ARCH {
        "aarch64" => "arm64",
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    fn sample() -> FixtureProvider {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/sample-app.json");
        FixtureProvider::from_file(&path).unwrap()
    }

    #[test]
    fn a_watch_line_survives_an_element_that_is_gone() {
        let provider = sample();
        let selector = Selector::parse(r#"button[name="Scan"]"#).unwrap();
        let matched = find_one(&provider, &selector).unwrap();
        let line = watch_line(&provider, "focus", &matched.handle, &matched.node);
        assert!(line.ends_with(r#">> *[id="scanButton"]"#), "{line}");

        // The same node under a handle whose ancestors no longer exist: the
        // selector cannot be built, the line is still printed.
        let gone = Handle::opaque("f9/0/3");
        let line = watch_line(&provider, "focus", &gone, &matched.node);
        assert!(line.starts_with(r#"focus    button "Scan""#), "{line}");
        assert!(line.contains("(no selector: "), "{line}");
    }

    #[test]
    fn only_absence_is_worth_waiting_for() {
        assert!(worth_waiting(&Error::not_found("x")));
        assert!(worth_waiting(&Error::stale("x")));
        assert!(!worth_waiting(&Error::ambiguous("x", Vec::new())));
        assert!(!worth_waiting(&Error::unsupported("x")));
        assert!(!worth_waiting(&Error::internal("x")));
        assert!(!worth_waiting(&Error::new(
            ErrorCode::PermissionDenied,
            "x"
        )));
    }

    #[test]
    fn wait_narrows_to_the_application_it_matched_in() {
        let provider = sample();
        let selector = Selector::parse(r#"button[name="Scan"]"#).unwrap();
        let mut scope = Scope::Desktop;
        assert_eq!(scope.find(&provider, &selector).unwrap().len(), 1);
        assert!(matches!(&scope, Scope::Apps(pids) if pids.contains(&4242)));

        // A stale pid finds nothing in scope and falls back to the desktop.
        let mut scope = Scope::Apps(HashSet::from([1]));
        assert_eq!(scope.find(&provider, &selector).unwrap().len(), 1);
        assert!(matches!(&scope, Scope::Apps(pids) if pids.contains(&4242)));

        // A head that names the application is never narrowed further.
        let app =
            Selector::parse(r#"application[name="sample-app"] >> button[name="Scan"]"#).unwrap();
        let mut scope = Scope::Desktop;
        assert_eq!(scope.find(&provider, &app).unwrap().len(), 1);
        assert!(matches!(scope, Scope::Desktop));
    }
}
