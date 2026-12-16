//! The vision rung in the CLI (batch 07): the platform's windows, pixels and
//! input for `guiro_vision`, `guiro fetch ocr`, and what `doctor` says
//! about reading a window from its pixels.

use guiro_core::{Check, CheckStatus, Result};
use serde_json::json;

use crate::cli::Format;

/// X11/XWayland windows, `GetImage` and the batch 06 input (XTest or the
/// RemoteDesktop portal).
#[cfg(target_os = "linux")]
struct LinuxScreen;

#[cfg(target_os = "linux")]
impl guiro_vision::Screen for LinuxScreen {
    fn windows(&self) -> Result<Vec<guiro_vision::ScreenWindow>> {
        Ok(guiro_linux::top_windows()?
            .into_iter()
            .map(|window| guiro_vision::ScreenWindow {
                id: u64::from(window.id),
                pid: window.pid,
                app: window.app,
                title: window.title,
                rect: window.rect,
            })
            .collect())
    }

    fn capture(&self, window: u64) -> Result<guiro_core::Image> {
        let id = u32::try_from(window)
            .map_err(|_| guiro_core::Error::stale(format!("{window:#x} is not an X11 window")))?;
        guiro_linux::capture_window(id)
    }

    fn input(
        &self,
        action: &guiro_core::Action,
        at: Option<(i32, i32)>,
        focus_at: Option<(i32, i32)>,
    ) -> Result<()> {
        guiro_linux::send_input(action, at, focus_at)
    }

    fn in_front(&self, node: &guiro_core::Node, at: (i32, i32)) -> Result<()> {
        guiro_linux::in_front(node, at)
    }

    fn input_name(&self) -> String {
        guiro_linux::input_backend().to_owned()
    }
}

/// The vision provider of this platform, OCR loaded at its first reading.
#[cfg(target_os = "linux")]
pub fn provider() -> guiro_vision::VisionProvider {
    guiro_vision::VisionProvider::new(Box::new(LinuxScreen), Box::new(guiro_vision::Ocr::new()))
}

/// Top-level windows (`EnumWindows`), `PrintWindow` and `SendInput`
/// (batch 12).
#[cfg(target_os = "windows")]
struct WindowsScreen;

#[cfg(target_os = "windows")]
impl guiro_vision::Screen for WindowsScreen {
    fn windows(&self) -> Result<Vec<guiro_vision::ScreenWindow>> {
        Ok(guiro_windows::top_windows()
            .into_iter()
            .map(|window| guiro_vision::ScreenWindow {
                id: window.id,
                pid: window.pid,
                app: window.app,
                title: window.title,
                rect: window.rect,
            })
            .collect())
    }

    fn capture(&self, window: u64) -> Result<guiro_core::Image> {
        guiro_windows::capture_window(window)
    }

    fn capture_drawn(&self, window: u64) -> Result<(guiro_core::Image, f64)> {
        guiro_windows::capture_window_drawn(window)
    }

    fn input(
        &self,
        action: &guiro_core::Action,
        at: Option<(i32, i32)>,
        focus_at: Option<(i32, i32)>,
    ) -> Result<()> {
        guiro_windows::send_input(action, at, focus_at)
    }

    fn in_front(&self, node: &guiro_core::Node, at: (i32, i32)) -> Result<()> {
        guiro_windows::in_front(node, at)
    }

    fn input_name(&self) -> String {
        guiro_windows::input_backend().to_owned()
    }
}

/// `Windows.Media.Ocr`: the OCR of the OS, no models to download.
#[cfg(target_os = "windows")]
struct WindowsOcr;

/// Windows OCR reports no certainty: a line it returns counts as read.
#[cfg(target_os = "windows")]
const OS_OCR_CONFIDENCE: f32 = 0.9;

#[cfg(target_os = "windows")]
impl guiro_vision::TextReader for WindowsOcr {
    fn read(&self, image: &guiro_core::Image) -> Result<Vec<guiro_vision::TextLine>> {
        Ok(guiro_windows::ocr::read(image)?
            .into_iter()
            .map(|line| guiro_vision::TextLine {
                text: line.text,
                rect: line.rect,
                confidence: OS_OCR_CONFIDENCE,
            })
            .collect())
    }

    fn read_regions(
        &self,
        image: &guiro_core::Image,
        regions: &[guiro_core::Bounds],
    ) -> Result<Vec<Option<guiro_vision::TextLine>>> {
        regions
            .iter()
            .map(|&region| {
                // Small labels (one sign on a key) read better a size up.
                let Ok(part) = image.crop(region) else {
                    return Ok(None);
                };
                let part = guiro_vision::upscale(&part, 2);
                let lines = guiro_windows::ocr::read(&part)?;
                let text: Vec<String> = lines.into_iter().map(|line| line.text).collect();
                let text = text.join(" ");
                Ok((!text.trim().is_empty()).then_some(guiro_vision::TextLine {
                    text,
                    rect: region,
                    confidence: guiro_vision::REGION_CONFIDENCE,
                }))
            })
            .collect()
    }
}

/// Which OCR reads pixels on Windows. Batch 12 task 4 measured both on the
/// same windows (PROGRESS.md): the OS's is 2-4 times faster and reads words
/// as well, but skips one-sign labels (calculator keys, `M+`, `%`), so it is
/// worse and `ocrs` stays the default. `GUIRO_OCR=os` picks the OS's (no
/// models to download), `GUIRO_OCR=ocrs` the default explicitly.
#[cfg(target_os = "windows")]
fn reader() -> Box<dyn guiro_vision::TextReader> {
    match std::env::var("GUIRO_OCR").as_deref() {
        Ok("os") => Box::new(WindowsOcr),
        _ => Box::new(guiro_vision::Ocr::new()),
    }
}

#[cfg(target_os = "windows")]
fn os_ocr_chosen() -> bool {
    std::env::var("GUIRO_OCR").as_deref() == Ok("os")
}

#[cfg(target_os = "windows")]
pub fn provider() -> guiro_vision::VisionProvider {
    guiro_vision::VisionProvider::new(Box::new(WindowsScreen), reader())
}

/// The window server's windows, ScreenCaptureKit pictures and `CGEvent`
/// input (batch 14).
#[cfg(target_os = "macos")]
struct MacScreen;

#[cfg(target_os = "macos")]
impl guiro_vision::Screen for MacScreen {
    fn windows(&self) -> Result<Vec<guiro_vision::ScreenWindow>> {
        Ok(guiro_macos::top_windows()
            .into_iter()
            .map(|window| guiro_vision::ScreenWindow {
                id: window.id,
                pid: window.pid,
                app: window.app,
                title: window.title,
                rect: window.rect,
            })
            .collect())
    }

    fn capture(&self, window: u64) -> Result<guiro_core::Image> {
        guiro_macos::capture_window(window)
    }

    fn input(
        &self,
        action: &guiro_core::Action,
        at: Option<(i32, i32)>,
        focus_at: Option<(i32, i32)>,
    ) -> Result<()> {
        guiro_macos::send_input(action, at, focus_at)
    }

    fn in_front(&self, node: &guiro_core::Node, at: (i32, i32)) -> Result<()> {
        guiro_macos::in_front(node, at)
    }

    fn input_name(&self) -> String {
        guiro_macos::input_backend().to_owned()
    }
}

/// Vision's `VNRecognizeTextRequest`: the OCR of macOS, no models to
/// download.
#[cfg(target_os = "macos")]
struct MacOcr;

#[cfg(target_os = "macos")]
impl guiro_vision::TextReader for MacOcr {
    fn read(&self, image: &guiro_core::Image) -> Result<Vec<guiro_vision::TextLine>> {
        Ok(guiro_macos::ocr::read(image)?
            .into_iter()
            .map(|line| guiro_vision::TextLine {
                text: line.text,
                rect: line.rect,
                confidence: line.confidence,
            })
            .collect())
    }

    fn read_regions(
        &self,
        image: &guiro_core::Image,
        regions: &[guiro_core::Bounds],
    ) -> Result<Vec<Option<guiro_vision::TextLine>>> {
        regions
            .iter()
            .map(|&region| {
                let Ok(part) = image.crop(region) else {
                    return Ok(None);
                };
                // Small labels (one sign on a key) read better a size up.
                let part = guiro_vision::upscale(&part, 2);
                let lines = guiro_macos::ocr::read(&part)?;
                let text: Vec<String> = lines.into_iter().map(|line| line.text).collect();
                let text = text.join(" ");
                Ok((!text.trim().is_empty()).then_some(guiro_vision::TextLine {
                    text,
                    rect: region,
                    confidence: guiro_vision::REGION_CONFIDENCE,
                }))
            })
            .collect()
    }
}

/// Which OCR reads pixels on macOS. Batch 14 task 4 measured both on the
/// same windows (PROGRESS.md): Vision reads at least as well as `ocrs` and
/// ships with the OS, so it is the default; `GUIRO_OCR=ocrs` picks `ocrs`
/// (models downloaded at first use).
#[cfg(target_os = "macos")]
fn os_ocr_chosen() -> bool {
    std::env::var("GUIRO_OCR").as_deref() != Ok("ocrs")
}

#[cfg(target_os = "macos")]
pub fn provider() -> guiro_vision::VisionProvider {
    let reader: Box<dyn guiro_vision::TextReader> = if os_ocr_chosen() {
        Box::new(MacOcr)
    } else {
        Box::new(guiro_vision::Ocr::new())
    };
    guiro_vision::VisionProvider::new(Box::new(MacScreen), reader)
}

/// §5 `guiro fetch ocr`: the models into the cache now (CI, machines that
/// will have no network later).
pub fn fetch(format: Format) -> Result<()> {
    let paths = guiro_vision::models::ensure()?;
    match format {
        Format::Text => {
            for path in &paths {
                println!("{}", path.display());
            }
        }
        Format::Json => println!(
            "{}",
            guiro_core::json(&json!({
                "dir": guiro_vision::models::dir(),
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
    out.push(ocr_check());
    out
}

/// Whether text can be read off pixels: the cached `ocrs` models, or on
/// Windows the OCR of the OS, which needs none (batch 12).
fn ocr_check() -> Check {
    #[cfg(target_os = "windows")]
    if os_ocr_chosen() && guiro_windows::ocr::available() {
        return Check {
            name: "ocr_models".to_owned(),
            status: CheckStatus::Ok,
            detail: Some("vision: Windows OCR (Windows.Media.Ocr), nothing to download".to_owned()),
            fix: None,
        };
    }
    #[cfg(target_os = "macos")]
    if os_ocr_chosen() {
        return Check {
            name: "ocr_models".to_owned(),
            status: CheckStatus::Ok,
            detail: Some("vision: macOS OCR (Vision framework), nothing to download".to_owned()),
            fix: None,
        };
    }
    guiro_vision::doctor()
}

#[cfg(target_os = "linux")]
fn window_check(app: &str, others: &[Check]) -> Check {
    let wanted = app.to_lowercase();
    let all = guiro_linux::top_windows().unwrap_or_default();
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
    let windows: Vec<guiro_linux::TopWindow> = all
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
                "vision: also readable from pixels (`guiro tree --source vision '{selector}'`)"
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
                "guiro tree --source vision '{selector}'; act with `guiro do invoke` on its \
                 nodes (clicks at their centre)"
            )),
        }
    }
}

/// The vision line of `doctor` on Windows: whether `app` has a window to
/// read, and whether its pixels are the only map (no UIA tree).
#[cfg(target_os = "windows")]
fn window_check(app: &str, others: &[Check]) -> Check {
    let wanted = guiro_windows::app_query(app);
    let windows: Vec<guiro_windows::TopWindow> = guiro_windows::top_windows()
        .into_iter()
        .filter(|window| {
            window.app.to_lowercase().contains(&wanted)
                || window.title.to_lowercase().contains(&wanted)
                || window.pid.to_string() == wanted
        })
        .collect();
    let Some(first) = windows.first() else {
        return Check {
            name: "vision".to_owned(),
            status: CheckStatus::Missing,
            detail: Some(format!(
                "vision: {app} has no visible window to read pixels from"
            )),
            fix: Some(
                "restore a minimised window; a window on another virtual desktop is \
                       cloaked and shows nothing"
                    .to_owned(),
            ),
        };
    };
    let tree = others
        .iter()
        .any(|check| check.name == format!("app:{app}") && check.status == CheckStatus::Ok);
    let selector = format!("application[pid=\"{}\"]", first.pid);
    let ocr = if os_ocr_chosen() && guiro_windows::ocr::available() {
        "Windows OCR"
    } else {
        "ocrs"
    };
    Check {
        name: "vision".to_owned(),
        status: CheckStatus::Ok,
        detail: Some(if tree {
            format!(
                "vision: also readable from pixels with {ocr} \
                 (`guiro tree --source vision '{selector}'`)"
            )
        } else {
            format!(
                "vision: {} window(s) of pid {} with no tree: pixels are the map ({ocr})",
                windows.len(),
                first.pid
            )
        }),
        fix: (!tree).then(|| {
            format!(
                "guiro tree --source vision '{selector}'; act with `guiro do invoke` on its \
                 nodes (clicks at their centre)"
            )
        }),
    }
}

/// The vision line of `doctor` on macOS: whether `app` has a window on
/// screen, whether Screen Recording lets it be read, and whether its pixels
/// are the only map (no AX tree).
#[cfg(target_os = "macos")]
fn window_check(app: &str, others: &[Check]) -> Check {
    let wanted = app.to_lowercase();
    let windows: Vec<guiro_macos::TopWindow> = guiro_macos::top_windows()
        .into_iter()
        .filter(|window| {
            window.app.to_lowercase().contains(&wanted)
                || window.title.to_lowercase().contains(&wanted)
                || window.pid.to_string() == wanted
        })
        .collect();
    let Some(first) = windows.first() else {
        return Check {
            name: "vision".to_owned(),
            status: CheckStatus::Missing,
            detail: Some(format!(
                "vision: {app} has no window on screen to read pixels from"
            )),
            fix: Some(
                "un-minimise or un-hide the window; a window in another Space is not on screen"
                    .to_owned(),
            ),
        };
    };
    if !guiro_macos::screen_recording() {
        return Check {
            name: "vision".to_owned(),
            status: CheckStatus::Missing,
            detail: Some(format!(
                "vision: {} window(s) of pid {}, but Screen Recording is not granted",
                windows.len(),
                first.pid
            )),
            fix: Some("see `screen_recording` above".to_owned()),
        };
    }
    let tree = others
        .iter()
        .any(|check| check.name == "app" && check.status == CheckStatus::Ok);
    let selector = format!("application[pid=\"{}\"]", first.pid);
    let ocr = if os_ocr_chosen() { "macOS OCR" } else { "ocrs" };
    Check {
        name: "vision".to_owned(),
        status: CheckStatus::Ok,
        detail: Some(if tree {
            format!(
                "vision: also readable from pixels with {ocr} \
                 (`guiro tree --source vision '{selector}'`)"
            )
        } else {
            format!(
                "vision: {} window(s) of pid {} with no tree: pixels are the map ({ocr})",
                windows.len(),
                first.pid
            )
        }),
        fix: (!tree).then(|| {
            format!(
                "guiro tree --source vision '{selector}'; act with `guiro do invoke` on its \
                 nodes (clicks at their centre)"
            )
        }),
    }
}

#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
fn window_check(app: &str, _others: &[Check]) -> Check {
    Check {
        name: "vision".to_owned(),
        status: CheckStatus::Missing,
        detail: Some(format!(
            "vision: windows of {app} are not captured on {}",
            std::env::consts::OS
        )),
        fix: None,
    }
}
