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

/// Top-level windows (`EnumWindows`), `PrintWindow` and `SendInput`
/// (batch 12).
#[cfg(target_os = "windows")]
struct WindowsScreen;

#[cfg(target_os = "windows")]
impl hangui_vision::Screen for WindowsScreen {
    fn windows(&self) -> Result<Vec<hangui_vision::ScreenWindow>> {
        Ok(hangui_windows::top_windows()
            .into_iter()
            .map(|window| hangui_vision::ScreenWindow {
                id: window.id,
                pid: window.pid,
                app: window.app,
                title: window.title,
                rect: window.rect,
            })
            .collect())
    }

    fn capture(&self, window: u64) -> Result<hangui_core::Image> {
        hangui_windows::capture_window(window)
    }

    fn input(
        &self,
        action: &hangui_core::Action,
        at: Option<(i32, i32)>,
        focus_at: Option<(i32, i32)>,
    ) -> Result<()> {
        hangui_windows::send_input(action, at, focus_at)
    }

    fn input_name(&self) -> String {
        hangui_windows::input_backend().to_owned()
    }
}

/// `Windows.Media.Ocr`: the OCR of the OS, no models to download.
#[cfg(target_os = "windows")]
struct WindowsOcr;

/// Windows OCR reports no certainty: a line it returns counts as read.
#[cfg(target_os = "windows")]
const OS_OCR_CONFIDENCE: f32 = 0.9;

#[cfg(target_os = "windows")]
impl hangui_vision::TextReader for WindowsOcr {
    fn read(&self, image: &hangui_core::Image) -> Result<Vec<hangui_vision::TextLine>> {
        Ok(hangui_windows::ocr::read(image)?
            .into_iter()
            .map(|line| hangui_vision::TextLine {
                text: line.text,
                rect: line.rect,
                confidence: OS_OCR_CONFIDENCE,
            })
            .collect())
    }

    fn read_regions(
        &self,
        image: &hangui_core::Image,
        regions: &[hangui_core::Bounds],
    ) -> Result<Vec<Option<hangui_vision::TextLine>>> {
        regions
            .iter()
            .map(|&region| {
                // Small labels (one sign on a key) read better a size up.
                let Ok(part) = image.crop(region) else {
                    return Ok(None);
                };
                let part = hangui_vision::upscale(&part, 2);
                let lines = hangui_windows::ocr::read(&part)?;
                let text: Vec<String> = lines.into_iter().map(|line| line.text).collect();
                let text = text.join(" ");
                Ok(
                    (!text.trim().is_empty()).then_some(hangui_vision::TextLine {
                        text,
                        rect: region,
                        confidence: hangui_vision::REGION_CONFIDENCE,
                    }),
                )
            })
            .collect()
    }
}

/// Which OCR reads pixels on Windows. Batch 12 task 4 measured both on the
/// same windows (PROGRESS.md): the OS's is 2-4 times faster and reads words
/// as well, but skips one-sign labels (calculator keys, `M+`, `%`), so it is
/// worse and `ocrs` stays the default. `HANGUI_OCR=os` picks the OS's (no
/// models to download), `HANGUI_OCR=ocrs` the default explicitly.
#[cfg(target_os = "windows")]
fn reader() -> Box<dyn hangui_vision::TextReader> {
    match std::env::var("HANGUI_OCR").as_deref() {
        Ok("os") => Box::new(WindowsOcr),
        _ => Box::new(hangui_vision::Ocr::new()),
    }
}

#[cfg(target_os = "windows")]
fn os_ocr_chosen() -> bool {
    std::env::var("HANGUI_OCR").as_deref() == Ok("os")
}

#[cfg(target_os = "windows")]
pub fn provider() -> hangui_vision::VisionProvider {
    hangui_vision::VisionProvider::new(Box::new(WindowsScreen), reader())
}

/// The window server's windows, ScreenCaptureKit pictures and `CGEvent`
/// input (batch 14).
#[cfg(target_os = "macos")]
struct MacScreen;

#[cfg(target_os = "macos")]
impl hangui_vision::Screen for MacScreen {
    fn windows(&self) -> Result<Vec<hangui_vision::ScreenWindow>> {
        Ok(hangui_macos::top_windows()
            .into_iter()
            .map(|window| hangui_vision::ScreenWindow {
                id: window.id,
                pid: window.pid,
                app: window.app,
                title: window.title,
                rect: window.rect,
            })
            .collect())
    }

    fn capture(&self, window: u64) -> Result<hangui_core::Image> {
        hangui_macos::capture_window(window)
    }

    fn input(
        &self,
        action: &hangui_core::Action,
        at: Option<(i32, i32)>,
        focus_at: Option<(i32, i32)>,
    ) -> Result<()> {
        hangui_macos::send_input(action, at, focus_at)
    }

    fn input_name(&self) -> String {
        hangui_macos::input_backend().to_owned()
    }
}

/// Vision's `VNRecognizeTextRequest`: the OCR of macOS, no models to
/// download.
#[cfg(target_os = "macos")]
struct MacOcr;

#[cfg(target_os = "macos")]
impl hangui_vision::TextReader for MacOcr {
    fn read(&self, image: &hangui_core::Image) -> Result<Vec<hangui_vision::TextLine>> {
        Ok(hangui_macos::ocr::read(image)?
            .into_iter()
            .map(|line| hangui_vision::TextLine {
                text: line.text,
                rect: line.rect,
                confidence: line.confidence,
            })
            .collect())
    }

    fn read_regions(
        &self,
        image: &hangui_core::Image,
        regions: &[hangui_core::Bounds],
    ) -> Result<Vec<Option<hangui_vision::TextLine>>> {
        regions
            .iter()
            .map(|&region| {
                let Ok(part) = image.crop(region) else {
                    return Ok(None);
                };
                // Small labels (one sign on a key) read better a size up.
                let part = hangui_vision::upscale(&part, 2);
                let lines = hangui_macos::ocr::read(&part)?;
                let text: Vec<String> = lines.into_iter().map(|line| line.text).collect();
                let text = text.join(" ");
                Ok(
                    (!text.trim().is_empty()).then_some(hangui_vision::TextLine {
                        text,
                        rect: region,
                        confidence: hangui_vision::REGION_CONFIDENCE,
                    }),
                )
            })
            .collect()
    }
}

/// Which OCR reads pixels on macOS. Batch 14 task 4 measured both on the
/// same windows (PROGRESS.md): Vision reads at least as well as `ocrs` and
/// ships with the OS, so it is the default; `HANGUI_OCR=ocrs` picks `ocrs`
/// (models downloaded at first use).
#[cfg(target_os = "macos")]
fn os_ocr_chosen() -> bool {
    std::env::var("HANGUI_OCR").as_deref() != Ok("ocrs")
}

#[cfg(target_os = "macos")]
pub fn provider() -> hangui_vision::VisionProvider {
    let reader: Box<dyn hangui_vision::TextReader> = if os_ocr_chosen() {
        Box::new(MacOcr)
    } else {
        Box::new(hangui_vision::Ocr::new())
    };
    hangui_vision::VisionProvider::new(Box::new(MacScreen), reader)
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
    out.push(ocr_check());
    out
}

/// Whether text can be read off pixels: the cached `ocrs` models, or on
/// Windows the OCR of the OS, which needs none (batch 12).
fn ocr_check() -> Check {
    #[cfg(target_os = "windows")]
    if os_ocr_chosen() && hangui_windows::ocr::available() {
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
    hangui_vision::doctor()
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

/// The vision line of `doctor` on Windows: whether `app` has a window to
/// read, and whether its pixels are the only map (no UIA tree).
#[cfg(target_os = "windows")]
fn window_check(app: &str, others: &[Check]) -> Check {
    let wanted = hangui_windows::app_query(app);
    let windows: Vec<hangui_windows::TopWindow> = hangui_windows::top_windows()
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
    let ocr = if os_ocr_chosen() && hangui_windows::ocr::available() {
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
                 (`hangui tree --source vision '{selector}'`)"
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
                "hangui tree --source vision '{selector}'; act with `hangui do invoke` on its \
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
    let windows: Vec<hangui_macos::TopWindow> = hangui_macos::top_windows()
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
    if !hangui_macos::screen_recording() {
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
                 (`hangui tree --source vision '{selector}'`)"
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
                "hangui tree --source vision '{selector}'; act with `hangui do invoke` on its \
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
