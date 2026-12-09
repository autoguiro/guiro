//! The probe rung in the CLI (batch 05): `hangui launch`, and on Linux the
//! provider that merges the AT-SPI tree with the probes'.

#[cfg(target_os = "linux")]
use hangui_core::Source;
use hangui_core::{Error, Result};
use serde_json::json;

#[cfg(target_os = "linux")]
use crate::cli::Command;
use crate::cli::{Format, ProbeArg};

/// The source `tree --source S` asks for: an application that has several
/// shows that one (task 5).
#[cfg(target_os = "linux")]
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
    let started = start(command, probe, timeout_ms)?;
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
#[cfg(target_os = "linux")]
pub fn start(command: &[String], probe: ProbeArg, timeout_ms: u64) -> Result<Started> {
    use hangui_core::Provider;
    use hangui_probe::ProbeChoice;

    let choice = match probe {
        ProbeArg::Auto => ProbeChoice::Auto,
        ProbeArg::Qt5 => ProbeChoice::Qt5,
        ProbeArg::Qt6 => ProbeChoice::Qt6,
        ProbeArg::None => ProbeChoice::None,
    };
    let launched = hangui_probe::launch(
        command,
        choice,
        std::time::Duration::from_millis(timeout_ms),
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

#[cfg(not(target_os = "linux"))]
pub fn start(_command: &[String], _probe: ProbeArg, _timeout_ms: u64) -> Result<Started> {
    Err(Error::unsupported(format!(
        "`launch` injects probes on Linux so far; {} arrives with its own batch (Windows: 12)",
        std::env::consts::OS
    )))
}
