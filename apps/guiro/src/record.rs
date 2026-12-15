//! §5 `guiro record`, `guiro fetch video` and the hidden `guiro frame`
//! (batch 23): the CLI side of `guiro_record`.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use guiro_core::{Error, Provider, Result, Shot};
use guiro_record::{Options, Summary};
use serde_json::json;

use crate::cli::Format;

/// `--fps`, `--duration` and `--no-marks`, checked.
pub fn options(fps: u32, duration: Option<f64>, marks: bool) -> Result<Options> {
    let max = match duration {
        None => None,
        Some(seconds) => match Duration::try_from_secs_f64(seconds) {
            Ok(max) if !max.is_zero() => Some(max),
            _ => {
                return Err(Error::usage(format!(
                    "`--duration {seconds}` is not a positive number of seconds"
                )));
            }
        },
    };
    let options = Options { fps, marks, max };
    guiro_record::validate(&options)?;
    Ok(options)
}

/// Records until Ctrl+C, SIGTERM or `--duration`, then prints what was written.
pub fn run(
    provider: &dyn Provider,
    shot: &Shot,
    output: &Path,
    options: &Options,
    format: Format,
) -> Result<()> {
    let stop = stop_on_signal();
    let summary = guiro_record::record(provider, shot, output, options, stop, &mut |started| {
        eprintln!(
            "guiro: recording {}x{} at {} fps to {} — Ctrl+C to stop",
            started.width,
            started.height,
            started.fps,
            output.display()
        );
    })?;
    print(&summary, format)
}

fn print(summary: &Summary, format: Format) -> Result<()> {
    match format {
        Format::Text => {
            #[allow(clippy::cast_precision_loss)]
            let seconds = summary.duration_ms as f64 / 1000.0;
            println!(
                "{}  {}x{}  {:.1} s  {} frames ({} dropped)",
                summary.path.display(),
                summary.width,
                summary.height,
                seconds,
                summary.frames,
                summary.dropped
            );
        }
        Format::Json => println!("{}", guiro_core::json(summary)?),
    }
    Ok(())
}

/// A flag Ctrl+C and SIGTERM set: the recording then closes its file
/// instead of the process dying mid-fragment.
fn stop_on_signal() -> &'static AtomicBool {
    static STOP: AtomicBool = AtomicBool::new(false);
    let spawned = std::thread::Builder::new()
        .name("guiro-signals".to_owned())
        .spawn(|| {
            let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                return;
            };
            runtime.block_on(async {
                #[cfg(unix)]
                {
                    use tokio::signal::unix::{SignalKind, signal};
                    let Ok(mut term) = signal(SignalKind::terminate()) else {
                        let _ = tokio::signal::ctrl_c().await;
                        return;
                    };
                    tokio::select! {
                        _ = tokio::signal::ctrl_c() => {}
                        _ = term.recv() => {}
                    }
                }
                #[cfg(not(unix))]
                let _ = tokio::signal::ctrl_c().await;
            });
            STOP.store(true, Ordering::SeqCst);
        });
    if spawned.is_err() {
        eprintln!("guiro: cannot watch for Ctrl+C; the recording stops at --duration");
    }
    &STOP
}

/// `guiro fetch video`: Cisco's codec into the cache ahead of time.
pub fn fetch(format: Format) -> Result<()> {
    let path = guiro_record::codec::ensure()?;
    match format {
        Format::Text => {
            println!("{}", path.display());
            println!("{}", guiro_record::NOTICE);
        }
        Format::Json => println!(
            "{}",
            guiro_core::json(&json!({
                "dir": guiro_record::codec::dir(),
                "files": [path],
            }))?
        ),
    }
    Ok(())
}

/// `guiro frame <video> --at MS -o <png>` (hidden): the acceptance scripts
/// check what a recording shows after a click.
pub fn frame(video: &Path, at: u64, output: &Path) -> Result<()> {
    let image = guiro_record::frame_at(video, at)?;
    std::fs::write(output, image.to_png()?)
        .map_err(|err| Error::usage(format!("cannot write {}: {err}", output.display())))?;
    println!("{}  {}x{}", output.display(), image.width, image.height);
    Ok(())
}
