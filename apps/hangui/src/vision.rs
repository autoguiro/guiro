//! The vision rung in the CLI (batch 07): the platform's windows, pixels and
//! input for `hangui_vision`, `hangui fetch ocr`, and what `doctor` says
//! about reading a window from its pixels.

use hangui_core::{Check, CheckStatus, Result};
use serde_json::json;

use crate::cli::Format;

/// X11/XWayland windows, `GetImage` and the batch 06 input (XTest or the
/// RemoteDesktop portal).
#[cfg(target_os = "linux")]
struct LinuxScreen;

#[cfg(target_os = "linux")]
impl hangui_vision::Screen for LinuxScreen {
    fn windows(&self) -> Result<Vec<hangui_vision::ScreenWindow>> {
        Ok(hangui_linux::top_windows()?
            .into_iter()
            .map(|window| hangui_vision::ScreenWindow {
                id: u64::from(window.id),
                pid: window.pid,
                app: window.app,
                title: window.title,
                rect: window.rect,
            })
            .collect())
    }

    fn capture(&self, window: u64) -> Result<hangui_core::Image> {
        let id = u32::try_from(window)
            .map_err(|_| hangui_core::Error::stale(format!("{window:#x} is not an X11 window")))?;
        hangui_linux::capture_window(id)
    }

    fn input(
        &self,
        action: &hangui_core::Action,
        at: Option<(i32, i32)>,
        focus_at: Option<(i32, i32)>,
    ) -> Result<()> {
        hangui_linux::send_input(action, at, focus_at)
    }

    fn input_name(&self) -> String {
        hangui_linux::input_backend().to_owned()
    }
}

/// The vision provider of this platform, OCR loaded at its first reading.
#[cfg(target_os = "linux")]
pub fn provider() -> hangui_vision::VisionProvider {
    hangui_vision::VisionProvider::new(Box::new(LinuxScreen), Box::new(hangui_vision::Ocr::new()))
}

/// §5 `hangui fetch ocr`: the models into the cache now (CI, machines that
/// will have no network later).
pub fn fetch(format: Format) -> Result<()> {
    let paths = hangui_vision::models::ensure()?;
    match format {
        Format::Text => {
            for path in &paths {
                println!("{}", path.display());
            }
        }
        Format::Json => println!(
            "{}",
            hangui_core::json(&json!({
                "dir": hangui_vision::models::dir(),
                "files": paths,
            }))?
        ),
    }
    Ok(())
}

/// The vision lines of `doctor`: whether the models are there and, for an
/// application, whether pixels are its only map — then `doctor` says how to
/// read them (batch 07 task 3).
pub fn checks(app: Option<&str>, others: &[Check]) -> Vec<Check> {
    let mut out = Vec::new();
    if let Some(app) = app {
        out.push(window_check(app, others));
    }
    out.push(hangui_vision::doctor());
    out
}

#[cfg(target_os = "linux")]
fn window_check(app: &str, others: &[Check]) -> Check {
    let wanted = app.to_lowercase();
    let all = hangui_linux::top_windows().unwrap_or_default();
    // The name can be on any window of the process: GTK titles its 1x1
    // client leader with the program name and the main window otherwise.
    let pids: Vec<u32> = all
        .iter()
        .filter(|window| {
            window.app.to_lowercase().contains(&wanted)
                || window.title.to_lowercase().contains(&wanted)
                || std::fs::read_to_string(format!("/proc/{}/comm", window.pid))
                    .is_ok_and(|comm| comm.trim().to_lowercase().contains(&wanted))
                || window.pid.to_string() == wanted
        })
        .map(|window| window.pid)
        .collect();
    let windows: Vec<hangui_linux::TopWindow> = all
        .into_iter()
        .filter(|window| pids.contains(&window.pid))
        .filter(|window| window.rect.w > 10 && window.rect.h > 10)
        .collect();
    let Some(first) = windows.first() else {
        return Check {
            name: "vision".to_owned(),
            status: CheckStatus::Missing,
            detail: Some(format!(
                "vision: {app} has no X11 window to read pixels from"
            )),
            fix: Some(
                "a native Wayland window cannot be captured alone: run the application \
                 under XWayland (QT_QPA_PLATFORM=xcb, GDK_BACKEND=x11)"
                    .to_owned(),
            ),
        };
    };
    let tree = others
        .iter()
        .any(|check| check.name == format!("app:{app}") && check.status == CheckStatus::Ok);
    let probe = others.iter().any(|check| {
        check.name == "probe"
            && check
                .detail
                .as_deref()
                .is_some_and(|detail| detail.starts_with("probe: connected"))
    });
    let selector = format!("application[pid=\"{}\"]", first.pid);
    if tree || probe {
        Check {
            name: "vision".to_owned(),
            status: CheckStatus::Ok,
            detail: Some(format!(
                "vision: also readable from pixels (`hangui tree --source vision '{selector}'`)"
            )),
            fix: None,
        }
    } else {
        Check {
            name: "vision".to_owned(),
            status: CheckStatus::Ok,
            detail: Some(format!(
                "vision: {} window(s) of pid {} with no tree and no probe: pixels are the map",
                windows.len(),
                first.pid
            )),
            fix: Some(format!(
                "hangui tree --source vision '{selector}'; act with `hangui do invoke` on its \
                 nodes (clicks at their centre)"
            )),
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn window_check(app: &str, _others: &[Check]) -> Check {
    Check {
        name: "vision".to_owned(),
        status: CheckStatus::Missing,
        detail: Some(format!(
            "vision: windows of {app} are not captured on {} yet (Windows: batch 12)",
            std::env::consts::OS
        )),
        fix: None,
    }
}
