//! The probe rung in the CLI (batch 05): `hangui launch`, and on Linux the
//! provider that merges the AT-SPI tree with the probes'.

#[cfg(any(target_os = "linux", target_os = "windows"))]
use hangui_core::Source;
use hangui_core::{Error, Result};
use serde_json::json;

#[cfg(any(target_os = "linux", target_os = "windows"))]
use crate::cli::Command;
use crate::cli::{Format, ProbeArg};

/// The source `tree --source S` asks for: an application that has several
/// shows that one (task 5).
#[cfg(any(target_os = "linux", target_os = "windows"))]
pub fn prefer(command: &Command) -> Option<Source> {
    match command {
        Command::Tree { source, .. } => (*source).map(Into::into),
        _ => None,
    }
}

/// The whole ladder as one provider: AT-SPI, the probes, and the pixels of
/// every window (batch 07), last, so that an application shows its pixel
/// map only when nothing richer has one (or `--source vision` asks for it).
/// Without an accessibility bus the desktop (OS input and capture, batch 06)
/// stands in for AT-SPI when the command needs no tree, a probe answers for
/// some application, or the map asked for is the pixels'.
#[cfg(target_os = "linux")]
pub fn linux_provider(
    prefer: Option<Source>,
    needs_tree: bool,
) -> Result<hangui_core::MergedProvider> {
    let probe = hangui_probe::ProbeProvider::connect();
    let vision = crate::vision::provider();
    let pixels_will_do = prefer == Some(Source::Vision) && vision.has_windows();
    let desktop = hangui_linux::connect(needs_tree && !probe.has_apps() && !pixels_will_do)?;
    Ok(hangui_core::MergedProvider::new(
        vec![desktop, Box::new(probe), Box::new(vision)],
        prefer,
    ))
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
    pub app: Option<hangui_core::Node>,
    pub sources: Vec<&'static str>,
    pub log: std::path::PathBuf,
    /// Why there is no probe, when `auto` decided to start without one.
    pub note: Option<String>,
}

/// §5 `hangui launch [--probe auto|qt5|qt6|none] [--cdp] -- <cmd> [args]`.
pub fn launch(
    command: &[String],
    probe: ProbeArg,
    cdp: bool,
    timeout_ms: u64,
    format: Format,
) -> Result<()> {
    if cdp {
        return Err(Error::unsupported(
            "`--cdp` arrives with batch 10 (CDP and the Linux matrix)",
        ));
    }
    let started = start(command, probe, timeout_ms, &[], None)?;
    if let Some(note) = &started.note {
        eprintln!("hangui: {note}");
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
            if let Some(app) = &started.app_name {
                println!("  app     {app}");
            }
            println!("  output  {}", started.log.display());
        }
        Format::Json => println!(
            "{}",
            hangui_core::json(&json!({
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
#[cfg(target_os = "linux")]
pub fn start(
    command: &[String],
    probe: ProbeArg,
    timeout_ms: u64,
    env: &[(String, String)],
    cwd: Option<&std::path::Path>,
) -> Result<Started> {
    use hangui_core::Provider;
    use hangui_probe::ProbeChoice;

    let choice = match probe {
        ProbeArg::Auto => ProbeChoice::Auto,
        ProbeArg::Qt5 => ProbeChoice::Qt5,
        ProbeArg::Qt6 => ProbeChoice::Qt6,
        ProbeArg::None => ProbeChoice::None,
    };
    let launched = hangui_probe::launch_in(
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
        hangui_probe::ProbeProvider::connect()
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
    })
}

/// Without probes for this OS yet, `launch` starts the program as it is
/// (`--probe auto` or `none`): its accessibility tree is the map (batch 16,
/// so `POST /v1/launch` works on Windows before batch 12).
#[cfg(not(target_os = "linux"))]
pub fn start(
    command: &[String],
    probe: ProbeArg,
    _timeout_ms: u64,
    env: &[(String, String)],
    cwd: Option<&std::path::Path>,
) -> Result<Started> {
    if matches!(probe, ProbeArg::Qt5 | ProbeArg::Qt6) {
        return Err(Error::unsupported(format!(
            "probes are injected on Linux so far; {} arrives with its own batch (Windows: 12)",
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
    let log = std::env::temp_dir().join(format!("hangui-launch-{stamp}.log"));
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
        // CREATE_NEW_PROCESS_GROUP: Ctrl+C in hangui's console does not reach it.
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
) -> Result<hangui_core::MergedProvider> {
    let uia = hangui_windows::UiaProvider::connect(raw_view)?;
    Ok(hangui_core::MergedProvider::new(
        vec![
            Box::new(uia),
            Box::new(hangui_probe::ProbeProvider::connect()),
            Box::new(crate::vision::provider()),
        ],
        prefer,
    ))
}
