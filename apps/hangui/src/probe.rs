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

/// AT-SPI and the probes as one provider. Without an accessibility bus the
/// probes alone still answer, if any application runs with one.
#[cfg(target_os = "linux")]
pub fn linux_provider(prefer: Option<Source>) -> Result<hangui_core::MergedProvider> {
    use hangui_core::Provider;

    let probe = hangui_probe::ProbeProvider::connect();
    let mut providers: Vec<Box<dyn Provider>> = Vec::new();
    match hangui_linux::AtSpiProvider::connect() {
        Ok(a11y) => providers.push(Box::new(a11y)),
        Err(err) if !probe.has_apps() => return Err(err),
        Err(_) => {}
    }
    providers.push(Box::new(probe));
    Ok(hangui_core::MergedProvider::new(providers, prefer))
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
    launch_platform(command, probe, timeout_ms, format)
}

#[cfg(target_os = "linux")]
fn launch_platform(
    command: &[String],
    probe: ProbeArg,
    timeout_ms: u64,
    format: Format,
) -> Result<()> {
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
    if let Some(note) = &launched.note {
        eprintln!("hangui: {note}");
    }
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
    let sources: Vec<&str> = if launched.hello.is_some() {
        vec!["probe"]
    } else {
        Vec::new()
    };
    match format {
        Format::Text => {
            println!("launched {} (pid {answered})", launched.program.display());
            if let (Some(build), Some(hello)) = (&launched.probe, &launched.hello) {
                println!(
                    "  probe   {} {} build for Qt {}.{} ({})",
                    hello.toolkit,
                    hello.version,
                    build.version.0,
                    build.version.1,
                    build.path.display()
                );
                println!("  app     {}", hello.app);
            }
            println!("  output  {}", launched.log.display());
        }
        Format::Json => println!(
            "{}",
            hangui_core::json(&json!({
                "pid": answered,
                "app": app,
                "sources": sources,
                "log": launched.log,
            }))?
        ),
    }
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn launch_platform(
    _command: &[String],
    _probe: ProbeArg,
    _timeout_ms: u64,
    _format: Format,
) -> Result<()> {
    let _ = json!(null);
    Err(Error::unsupported(format!(
        "`launch` injects probes on Linux so far; {} arrives with its own batch (Windows: 12)",
        std::env::consts::OS
    )))
}
