//! The probe rung in the CLI (batch 05): `guiro launch`, and on Linux the
//! provider that merges the AT-SPI tree with the probes'.

use guiro_core::Source;
use guiro_core::{Error, Result};
use serde_json::json;

use crate::cli::Command;
use crate::cli::{Format, ProbeArg};

/// The source `--source S` asks for: an application that has several
/// shows that one (task 5). `find`, `inspect`, `do`, `wait` and `click` take
/// it too, so an element only a probe sees is addressable on Windows, where
/// UIA lists every application with a tree (contracts §8).
pub fn prefer(command: &Command) -> Option<Source> {
    match command {
        Command::Tree { source, .. }
        | Command::Find { source, .. }
        | Command::Inspect { source, .. }
        | Command::Do { source, .. }
        | Command::Wait { source, .. }
        | Command::Click { source, .. } => (*source).map(Into::into),
        _ => None,
    }
}

/// The whole ladder as one provider: AT-SPI, the probes, and the pixels of
/// every window (batch 07), last, so that an application shows its pixel
/// map only when nothing richer has one (or `--source vision` asks for it).
/// CDP (batch 10) goes first: an application started with `launch --cdp` is
/// Chromium, whose AT-SPI tree is a window frame unless the renderer was
/// forced to publish it, and the one over CDP is the renderer's own.
/// Without an accessibility bus the desktop (OS input and capture, batch 06)
/// stands in for AT-SPI when the command needs no tree, a probe or CDP
/// answers for some application, or the map asked for is the pixels'.
#[cfg(target_os = "linux")]
pub fn linux_provider(
    prefer: Option<Source>,
    needs_tree: bool,
) -> Result<guiro_core::MergedProvider> {
    let cdp = guiro_cdp::CdpProvider::connect();
    let probe = guiro_probe::ProbeProvider::connect();
    let vision = crate::vision::provider();
    let pixels_will_do = prefer == Some(Source::Vision) && vision.has_windows();
    let desktop = guiro_linux::connect(
        needs_tree && !probe.has_apps() && !cdp.has_apps() && !pixels_will_do,
    )?;
    // CDP and the probe count in their own units on a scaled session.
    let cdp = guiro_linux::in_screen_units(Box::new(cdp), guiro_linux::Boxes::X11Pixels);
    let probe = guiro_linux::in_screen_units(Box::new(probe), guiro_linux::Boxes::Toolkit);
    Ok(guiro_core::MergedProvider::new(
        vec![cdp, desktop, probe, Box::new(vision)],
        prefer,
    ))
}

/// `launch --cdp`: Chromium/Electron with a DevTools port (batch 10).
#[cfg(target_os = "linux")]
fn start_cdp(
    command: &[String],
    probe: ProbeArg,
    timeout_ms: u64,
    env: &[(String, String)],
    cwd: Option<&std::path::Path>,
) -> Result<Started> {
    use guiro_core::Provider;

    if matches!(probe, ProbeArg::Qt5 | ProbeArg::Qt6) {
        return Err(Error::usage(
            "`--cdp` starts Chromium/Electron; a Qt probe does not go with it",
        ));
    }
    let launched = guiro_cdp::launch(
        command,
        std::time::Duration::from_millis(timeout_ms),
        env,
        cwd,
    )?;
    // The page may take a moment to exist after the port opens.
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(timeout_ms);
    let app = loop {
        let found = guiro_cdp::CdpProvider::connect()
            .apps()?
            .into_iter()
            .map(|(_, node)| node)
            .find(|node| node.pid == Some(launched.pid));
        match found {
            Some(node) if node.child_count > 0 || std::time::Instant::now() >= deadline => {
                break Some(node);
            }
            None if std::time::Instant::now() >= deadline => break None,
            _ => std::thread::sleep(std::time::Duration::from_millis(200)),
        }
    };
    Ok(Started {
        pid: launched.pid,
        program: launched.program,
        probe: None,
        app_name: Some(launched.app),
        app,
        sources: vec!["cdp"],
        log: launched.log,
        note: None,
        cdp_port: Some(launched.port),
    })
}

/// What `launch` started: printed by the CLI, reported by MCP's `launch`.
pub struct Started {
    /// The process that answered (a launcher that forks is not the one started).
    pub pid: u32,
    pub program: std::path::PathBuf,
    /// `qt5 5.9.5 build for Qt 5.9 (<path>)`, when a probe answered.
    pub probe: Option<String>,
    /// The application's name as the probe says it.
    pub app_name: Option<String>,
    /// The application as `tree` shows it.
    pub app: Option<guiro_core::Node>,
    pub sources: Vec<&'static str>,
    pub log: std::path::PathBuf,
    /// Why there is no probe, when `auto` decided to start without one.
    pub note: Option<String>,
    /// The DevTools port, when started with `--cdp` (batch 10).
    pub cdp_port: Option<u16>,
}

/// §5 `guiro launch [--probe auto|qt5|qt6|none] [--cdp] -- <cmd> [args]`.
pub fn launch(
    command: &[String],
    probe: ProbeArg,
    cdp: bool,
    timeout_ms: u64,
    format: Format,
) -> Result<()> {
    let started = start(command, probe, cdp, timeout_ms, &[], None)?;
    if let Some(note) = &started.note {
        eprintln!("guiro: {note}");
    }
    match format {
        Format::Text => {
            println!(
                "launched {} (pid {})",
                started.program.display(),
                started.pid
            );
            if let Some(probe) = &started.probe {
                println!("  probe   {probe}");
            }
            if let Some(port) = started.cdp_port {
                println!("  cdp     DevTools on 127.0.0.1:{port}");
            }
            if let Some(app) = &started.app_name {
                println!("  app     {app}");
            }
            println!("  output  {}", started.log.display());
        }
        Format::Json => println!(
            "{}",
            guiro_core::json(&json!({
                "pid": started.pid,
                "app": started.app,
                "sources": started.sources,
                "log": started.log,
            }))?
        ),
    }
    Ok(())
}

/// Starts `command` with the probe `probe` asks for and waits for it.
/// `env` is added to the inherited environment; `cwd` is where it runs
/// (§10.3 `launch`).
#[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
pub fn start(
    command: &[String],
    probe: ProbeArg,
    cdp: bool,
    timeout_ms: u64,
    env: &[(String, String)],
    cwd: Option<&std::path::Path>,
) -> Result<Started> {
    use guiro_core::Provider;
    use guiro_probe::ProbeChoice;

    if cdp {
        #[cfg(target_os = "linux")]
        return start_cdp(command, probe, timeout_ms, env, cwd);
        #[cfg(not(target_os = "linux"))]
        return Err(cdp_elsewhere());
    }
    let choice = match probe {
        ProbeArg::Auto => ProbeChoice::Auto,
        ProbeArg::Qt5 => ProbeChoice::Qt5,
        ProbeArg::Qt6 => ProbeChoice::Qt6,
        ProbeArg::None => ProbeChoice::None,
    };
    let launched = guiro_probe::launch_in(
        command,
        choice,
        std::time::Duration::from_millis(timeout_ms),
        env,
        cwd,
    )?;
    // The application as `tree` shows it: the probe's node of the process
    // that answered.
    let answered = launched
        .hello
        .as_ref()
        .map_or(launched.pid, |hello| hello.pid);
    let app = if launched.hello.is_some() {
        guiro_probe::ProbeProvider::connect()
            .apps()?
            .into_iter()
            .map(|(_, node)| node)
            .find(|node| node.pid == Some(answered))
    } else {
        None
    };
    let probe = match (&launched.probe, &launched.hello) {
        (Some(build), Some(hello)) => Some(format!(
            "{} {} build for Qt {}.{} ({})",
            hello.toolkit,
            hello.version,
            build.version.0,
            build.version.1,
            build.path.display()
        )),
        _ => None,
    };
    Ok(Started {
        pid: answered,
        program: launched.program,
        probe,
        app_name: launched.hello.as_ref().map(|hello| hello.app.clone()),
        app,
        sources: if launched.hello.is_some() {
            vec!["probe"]
        } else {
            Vec::new()
        },
        log: launched.log,
        note: launched.note,
        cdp_port: None,
    })
}

/// Without probes for this OS, `launch` starts the program as it
/// is (`--probe auto` or `none`): its accessibility tree is the map.
#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
pub fn start(
    command: &[String],
    probe: ProbeArg,
    cdp: bool,
    _timeout_ms: u64,
    env: &[(String, String)],
    cwd: Option<&std::path::Path>,
) -> Result<Started> {
    if cdp {
        return Err(cdp_elsewhere());
    }
    if matches!(probe, ProbeArg::Qt5 | ProbeArg::Qt6) {
        return Err(Error::unsupported(format!(
            "probes are injected on Linux and Windows so far; {} arrives with its own batch",
            std::env::consts::OS
        ))
        .with_fix("launch with `--probe none` (or `auto`): the accessibility tree is the map"));
    }
    let (program, args) = command
        .split_first()
        .ok_or_else(|| Error::usage("`launch` needs a command after `--`"))?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let log = std::env::temp_dir().join(format!("guiro-launch-{stamp}.log"));
    let out = std::fs::File::create(&log)
        .map_err(|err| Error::internal(format!("cannot create {}: {err}", log.display())))?;
    let err = out
        .try_clone()
        .map_err(|err| Error::internal(format!("log file: {err}")))?;
    let mut cmd = std::process::Command::new(program);
    cmd.args(args)
        .envs(env.iter().map(|(key, value)| (key, value)))
        .stdin(std::process::Stdio::null())
        .stdout(out)
        .stderr(err);
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NEW_PROCESS_GROUP: Ctrl+C in guiro's console does not reach it.
        cmd.creation_flags(0x0000_0200);
    }
    let child = cmd
        .spawn()
        .map_err(|err| Error::not_found(format!("cannot start {program}: {err}")))?;
    Ok(Started {
        pid: child.id(),
        program: std::path::PathBuf::from(program),
        probe: None,
        app_name: None,
        app: None,
        sources: Vec::new(),
        log,
        cdp_port: None,
        note: (probe == ProbeArg::Auto).then(|| {
            format!(
                "no probes for {} yet: started without one",
                std::env::consts::OS
            )
        }),
    })
}

/// The ladder on Windows (batch 12): UIA, the probes (named pipes), and the
/// pixels of every window last, as on Linux. `raw_view` walks the UIA
/// RawView (`tree --all`).
#[cfg(target_os = "windows")]
pub fn windows_provider(
    prefer: Option<Source>,
    raw_view: bool,
) -> Result<guiro_core::MergedProvider> {
    let uia = guiro_windows::UiaProvider::connect(raw_view)?;
    Ok(guiro_core::MergedProvider::new(
        vec![
            Box::new(uia),
            Box::new(guiro_probe::ProbeProvider::connect()),
            Box::new(crate::vision::provider()),
        ],
        prefer,
    ))
}

/// `launch --cdp` outside Linux: the CDP rung is wired there only (batch 10).
#[cfg(not(target_os = "linux"))]
fn cdp_elsewhere() -> Error {
    Error::unsupported(format!(
        "the CDP rung is wired on Linux so far, not on {}",
        std::env::consts::OS
    ))
    .with_fix("launch without `--cdp`: the accessibility tree is the map")
}

/// The ladder on macOS (batch 14): AX, the probes (Unix sockets, §9), and
/// the pixels of every window last, as on Linux and Windows.
#[cfg(target_os = "macos")]
pub fn macos_provider(prefer: Option<Source>) -> Result<guiro_core::MergedProvider> {
    let ax = guiro_macos::AxProvider::connect()?;
    Ok(guiro_core::MergedProvider::new(
        vec![
            Box::new(ax),
            Box::new(guiro_probe::ProbeProvider::connect()),
            Box::new(crate::vision::provider()),
        ],
        prefer,
    ))
}
