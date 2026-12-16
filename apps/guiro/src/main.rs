/// `println!` for text that may come from an application: nothing in it
/// commands the terminal (batch 31). JSON goes out as it is.
macro_rules! say {
    ($($arg:tt)*) => {
        println!("{}", guiro_core::printable(&format!($($arg)*)))
    };
}

mod cli;
mod config;
mod host;
mod mcp;
mod probe;
mod process;
mod record;
mod tui;
mod vision;

use std::process::ExitCode;
use std::time::Duration;

use clap::Parser;
use serde::Serialize;
use serde_json::json;

use cli::{A11yCommand, Cli, Command, FetchArg, Format};
use guiro_core::{
    Action, ActionKind, Check, CheckStatus, Chord, Error, ErrorCode, EventKind, FixtureProvider,
    Handle, MouseButton, Node, PROTOCOL, Provider, Result, Selector, Shot, State, TreeOptions,
    WaitOptions, error_text, find, find_one, json as to_json, node_details, node_line, one_line,
    read_tree, selector_for, tree_text, wait_for,
};

fn main() -> ExitCode {
    // The child that takes the pictures (`guiro_macos::helper`).
    #[cfg(target_os = "macos")]
    if std::env::args_os()
        .nth(1)
        .is_some_and(|first| first == guiro_macos::helper::ARGUMENT)
    {
        return match guiro_macos::helper::run() {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::FAILURE,
        };
    }
    let cli = Cli::parse();
    #[cfg(target_os = "macos")]
    guiro_macos::helper::use_helper();
    let _ = ONLY_FROM.set(probe::prefer(&cli.command));
    let format = cli.command.format();
    match run(&cli) {
        Ok(()) => ExitCode::SUCCESS,
        // `serve` is started by programs (the SDKs, §11.2): its error is the
        // last line of stderr, one line of §6 JSON.
        Err(err) if matches!(cli.command, Command::Serve { .. }) => {
            eprintln!(
                "{}",
                serde_json::to_string(&err).unwrap_or_else(|_| error_text(&err))
            );
            ExitCode::from(u8::try_from(err.exit_code()).unwrap_or(1))
        }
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
        Command::Doctor {
            app,
            format,
            request,
        } => return doctor(app.as_deref(), *format, *request),
        Command::A11y { command } => return a11y(command),
        Command::Launch {
            probe,
            cdp,
            timeout,
            format,
            command,
        } => return probe::launch(command, *probe, *cdp, *timeout, *format),
        // The session opens its provider at the first tool that needs one.
        Command::Mcp { read_only, out_dir } => {
            let config = guiro_http::config::load()?;
            let out_dirs = [config.out_dirs, out_dir.clone()].concat();
            return mcp::serve(
                cli.fixture.clone(),
                *read_only || config.read_only,
                out_dirs,
            );
        }
        Command::Config { command } => return config::run(command),
        Command::Token { rotate } => {
            say!("{}", guiro_http::config::token(*rotate)?);
            return Ok(());
        }
        Command::Fetch {
            what: FetchArg::Ocr,
            format,
        } => return vision::fetch(*format),
        Command::Fetch {
            what: FetchArg::Video,
            format,
        } => return record::fetch(*format),
        Command::Frame { video, at, output } => return record::frame(video, *at, output),
        Command::Serve {
            port,
            host,
            insecure_http,
            read_only,
            token,
            keep_apps,
            exit_with,
            out_dir,
        } => {
            let config = guiro_http::config::load()?;
            let options = guiro_http::Options {
                port: port.or(config.port).unwrap_or(guiro_http::DEFAULT_PORT),
                host: host
                    .clone()
                    .or(config.host)
                    .unwrap_or_else(|| "127.0.0.1".to_owned()),
                token: config::serve_token(token.as_deref()),
                config: guiro_http::config::user_file().ok(),
                insecure_http: *insecure_http || config.insecure_http,
                read_only: *read_only || config.read_only,
                fixture: cli.fixture.clone(),
                keep_apps: *keep_apps,
                exit_with: *exit_with,
                out_dirs: [config.out_dirs, out_dir.clone()].concat(),
            };
            return guiro_http::serve(options, Box::new(host::PlatformHost::new(None)));
        }
        _ => {}
    }

    let fixture = match &cli.fixture {
        Some(path) => Some(FixtureProvider::from_file(path)?),
        None => None,
    };
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    let platform = match &fixture {
        Some(_) => None,
        None => Some(platform_provider(&cli.command)?),
    };
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    let provider: &dyn Provider = match (&fixture, &platform) {
        (Some(fixture), _) => fixture,
        (None, Some(platform)) => platform,
        (None, None) => return Err(no_provider()),
    };
    #[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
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
        Command::Find {
            selector, format, ..
        } => find_cmd(provider, selector, *format),
        Command::Inspect {
            selector,
            at,
            focused,
            format,
            ..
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
            ..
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
            ..
        } => wait_cmd(provider, selector, *gone, state.as_deref(), *timeout),
        Command::Click {
            selector,
            at,
            button,
            count,
            ..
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
        Command::Record {
            selector,
            app,
            screen,
            output,
            fps,
            duration,
            no_marks,
            format,
        } => {
            let shot = shot_of(
                provider,
                selector.as_deref(),
                app.as_deref(),
                *screen,
                "record",
            )?;
            let options = record::options(*fps, *duration, !*no_marks)?;
            record::run(provider, &shot, output, &options, *format)
        }
        Command::Tui => tui::run(provider),
        Command::Version { format } => version(*format),
        // Answered before a provider is opened: they work without a tree.
        Command::Doctor { .. }
        | Command::A11y { .. }
        | Command::Launch { .. }
        | Command::Fetch { .. }
        | Command::Frame { .. }
        | Command::Mcp { .. }
        | Command::Config { .. }
        | Command::Token { .. }
        | Command::Serve { .. } => Ok(()),
    }
}

/// `--source S` of the command being run (`probe::prefer`), set once in
/// `main`: a selector then matches only that source's nodes.
static ONLY_FROM: std::sync::OnceLock<Option<guiro_core::Source>> = std::sync::OnceLock::new();

/// A selector of this command, restricted to `--source` when it was given.
fn parse_selector(text: &str) -> std::result::Result<Selector, guiro_core::ParseError> {
    let parsed = Selector::parse(text)?;
    Ok(match ONLY_FROM.get().copied().flatten() {
        Some(source) => parsed.only_from(source),
        None => parsed,
    })
}

/// AT-SPI merged with the probes (batch 05).
#[cfg(target_os = "linux")]
fn platform_provider(command: &Command) -> Result<guiro_core::MergedProvider> {
    probe::linux_provider(probe::prefer(command), command.needs_tree())
}

/// UIA merged with the probes and the pixels of every window (batch 12);
/// `tree --all` walks the UIA RawView, everything else the ControlView
/// (batch 11).
#[cfg(target_os = "windows")]
fn platform_provider(command: &Command) -> Result<guiro_core::MergedProvider> {
    probe::windows_provider(
        probe::prefer(command),
        matches!(command, Command::Tree { all: true, .. }),
    )
}

/// AX merged with the probes and the pixels of every window (batch 14);
/// without the Accessibility permission every command stops here (batch 13).
#[cfg(target_os = "macos")]
fn platform_provider(command: &Command) -> Result<guiro_core::MergedProvider> {
    probe::macos_provider(probe::prefer(command))
}

fn no_provider() -> Error {
    Error::unsupported(format!(
        "this build has no provider for {}",
        std::env::consts::OS
    ))
    .with_fix("pass --fixture <file.json> to work against a recorded tree")
}

fn doctor(app: Option<&str>, format: Format, request: bool) -> Result<()> {
    if request {
        request_permission()?;
    }
    print_checks(&checks(app), format)
}

/// `doctor --request`: the system's Accessibility and Screen Recording
/// prompts (batches 13, 14).
#[cfg(target_os = "macos")]
fn request_permission() -> Result<()> {
    let _ = guiro_macos::request_accessibility();
    Ok(())
}

#[cfg(not(target_os = "macos"))]
fn request_permission() -> Result<()> {
    Err(Error::unsupported(
        "`doctor --request` asks macOS for the Accessibility permission",
    ))
}

#[cfg(target_os = "linux")]
fn checks(app: Option<&str>) -> Vec<Check> {
    let mut checks = guiro_linux::doctor(app);
    checks.extend(guiro_probe::doctor(app));
    checks.extend(guiro_cdp::doctor(app));
    let vision = vision::checks(app, &checks);
    checks.extend(vision);
    checks.push(guiro_record::codec::check());
    checks
}

#[cfg(target_os = "windows")]
fn checks(app: Option<&str>) -> Vec<Check> {
    let mut checks = guiro_windows::doctor(app);
    checks.extend(guiro_probe::doctor(app));
    let vision = vision::checks(app, &checks);
    checks.extend(vision);
    checks.push(guiro_record::codec::check());
    checks
}

#[cfg(target_os = "macos")]
fn checks(app: Option<&str>) -> Vec<Check> {
    let mut checks = guiro_macos::doctor(app);
    checks.extend(guiro_probe::doctor(app));
    let vision = vision::checks(app, &checks);
    checks.extend(vision);
    checks.push(guiro_record::codec::check());
    checks
}

/// `doctor` answers everywhere (§5, D10): it says what is missing rather than
/// failing, so the reader knows which batch brings it.
#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
fn checks(_app: Option<&str>) -> Vec<Check> {
    vec![Check {
        name: "provider".to_owned(),
        status: CheckStatus::Missing,
        detail: Some(format!(
            "no provider for {} yet: the environment cannot be inspected",
            std::env::consts::OS
        )),
        fix: Some(
            "guiro reads Linux, Windows and macOS; elsewhere \
             pass --fixture <file.json> to work against a recorded tree"
                .to_owned(),
        ),
    }]
}

fn print_checks(checks: &[Check], format: Format) -> Result<()> {
    match format {
        Format::Text => {
            for check in checks {
                say!(
                    // 23 + a space: a longer name (`app:<path>`) still
                    // stands apart from its detail.
                    "{:<8}{:<23} {}",
                    status_text(check.status),
                    check.name,
                    check.detail.as_deref().unwrap_or("")
                );
                if let Some(fix) = &check.fix {
                    say!("  fix: {fix}");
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
            say!(
                "{}",
                if guiro_linux::accessibility_status()? {
                    "enabled"
                } else {
                    "disabled"
                }
            );
        }
        A11yCommand::Enable => {
            let enabled = guiro_linux::enable_accessibility()?;
            say!(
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
        "`guiro a11y` reads the Linux accessibility flag (§5)",
    ))
}

fn apps(provider: &dyn Provider, format: Format) -> Result<()> {
    let apps = provider.apps()?;
    match format {
        Format::Text => {
            for (_, node) in &apps {
                say!("{}", app_line(node));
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
    let mut line = one_line(name, false);
    if let Some(title) = node.description.as_deref().filter(|title| *title != name) {
        line.push_str(&format!(" \"{}\"", one_line(title, false)));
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
            let parsed = parse_selector(text)?;
            let matches = find(provider, &parsed)?;
            if matches.is_empty() {
                return Err(
                    Error::not_found(format!("nothing matches {:?}", parsed.input))
                        .with_fix("look at what is there: `guiro tree --all`"),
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
                .with_fix("`guiro doctor` says which sources are available"),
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
    let parsed = parse_selector(selector)?;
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
                say!("{}. {}", index + 1, matched.path_string());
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
                    "check the coordinates against `guiro tree` bounds, or use \
                     `guiro inspect --focused`",
                ));
            }
        }
    } else if focused {
        provider
            .focused()?
            .ok_or_else(|| Error::not_found("no element has the keyboard focus"))?
    } else if let Some(selector) = selector {
        let matched = find_one(provider, &parse_selector(selector)?)?;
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
            say!("  {:<12} {address}", "selector");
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
                say!(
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
                    say!("{}", watch_line(provider, "hover", &handle, &node));
                }
                Ok(_) => {}
                // The pointer is over a window guiro may not read (UIPI on
                // Windows) or one that just closed: one line, and the stream
                // goes on.
                Err(err) if matches!(err.code, ErrorCode::PermissionDenied | ErrorCode::Stale) => {
                    let marker = Handle::opaque(format!("!{}", err.code));
                    if hovered.as_ref() != Some(&marker) {
                        hovered = Some(marker);
                        say!("{:<9}({}: {})", "hover", err.code, err.message);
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
            "`{kind}` is OS input, not a semantic action: use `guiro {kind}`"
        )));
    }

    let parsed = parse_selector(selector)?;
    let matched = find_one(provider, &parsed)?;
    let request = Action {
        value: value.map(str::to_owned),
        no_fallback,
        ..Action::new(kind)
    };
    if dry_run {
        // Batch 04 task 3: the element that was found and the call it will get.
        let node = provider.node(&matched.handle)?;
        say!("{}", node_line(&node, 0));
        say!("  path        {}", matched.path_string());
        say!(
            "  would call  {}",
            provider.plan(&matched.handle, &request)?
        );
        return Ok(());
    }

    let outcome = guiro_core::marks::perform(provider, &matched.handle, &request)?;
    say!(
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
            guiro_core::marks::input(provider, &action, Some((x, y)))?;
            say!("ok  click via input  ->  {x},{y}");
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
            guiro_core::marks::input(provider, &action, None)?;
            say!("ok  type via input");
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
    guiro_core::marks::input(provider, &action, None)?;
    say!("ok  key {chord} via input");
    Ok(())
}

/// Input aimed at the one element a selector matches (§4).
fn act_on(provider: &dyn Provider, selector: &str, action: &Action) -> Result<()> {
    let matched = find_one(provider, &parse_selector(selector)?)?;
    let outcome = guiro_core::marks::perform(provider, &matched.handle, action)?;
    say!(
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
    let shot = shot_of(provider, selector, app, screen, "screenshot")?;
    let image = provider.screenshot(&shot)?;
    std::fs::write(output, image.to_png()?)
        .map_err(|err| Error::usage(format!("cannot write {}: {err}", output.display())))?;
    say!("{}  {}x{}", output.display(), image.width, image.height);
    Ok(())
}

/// What `screenshot` and `record` capture: one of a selector (exactly one
/// match), `--app A`, `--screen`.
fn shot_of(
    provider: &dyn Provider,
    selector: Option<&str>,
    app: Option<&str>,
    screen: bool,
    command: &str,
) -> Result<Shot> {
    match (selector, app, screen) {
        (Some(selector), None, false) => Ok(Shot::Element(
            find_one(provider, &parse_selector(selector)?)?.handle,
        )),
        (None, Some(app), false) => Ok(Shot::App(app.to_owned())),
        (None, None, true) => Ok(Shot::Screen),
        _ => Err(Error::usage(format!(
            "`{command}` needs one of: a selector, `--app A`, `--screen`"
        ))),
    }
}

/// §5 `wait <selector> [--gone] [--state S] [--timeout MS]`.
fn wait_cmd(
    provider: &dyn Provider,
    selector: &str,
    gone: bool,
    state: Option<&str>,
    timeout_ms: u64,
) -> Result<()> {
    let parsed = parse_selector(selector)?;
    let state = match state {
        Some(text) => Some(
            text.parse::<State>()
                .map_err(|err| Error::usage(format!("unknown state {text:?}: {err}")))?,
        ),
        None => None,
    };
    let options = WaitOptions {
        gone,
        state,
        timeout: Duration::from_millis(timeout_ms),
    };
    match wait_for(provider, &parsed, &options)? {
        Some((_, node)) => say!("{}", node_line(&node, 0)),
        None => say!("gone"),
    }
    Ok(())
}

/// §5 `guiro version --format json`. A struct, not `json!`, so the keys come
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
        // Cisco's licence asks for the notice wherever its codec is offered.
        Format::Text => say!(
            "{} {} (protocol {}, {} {})\n{}",
            info.name,
            info.version,
            info.protocol,
            info.os,
            info.arch,
            guiro_record::NOTICE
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
}
