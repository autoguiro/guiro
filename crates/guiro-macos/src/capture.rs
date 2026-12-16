//! Window and screen capture on macOS (batch 14 task 4): the window list of
//! the window server (`CGWindowListCopyWindowInfo`) and one picture through
//! ScreenCaptureKit (`SCScreenshotManager`, macOS 14+).
//!
//! The Screen Recording permission (TCC) is required and never worked
//! around: without it `SCShareableContent` answers an error and capture is
//! `permission_denied` with the way to grant it (`doctor` says so too).
//!
//! The picture is asked for in BGRA, without the cursor, sized in points
//! (one pixel per point, the coordinates of AX and of `bounds`). A Mac
//! without Metal composites in software and its window server aborts on a
//! YUV stream (lumepeer ADR 0181), so no other format is ever requested.

use std::ptr::NonNull;
use std::sync::mpsc;
use std::time::Duration;

use block2::RcBlock;
use guiro_core::{Bounds, Error, ErrorCode, Image, Result};
use objc2::AnyThread;
use objc2::rc::Retained;
use objc2_core_foundation::{
    CFArray, CFDictionary, CFNumber, CFRetained, CFString, CFType, CGPoint, CGRect, CGSize,
};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGColorSpace, CGContext, CGImage, CGImageAlphaInfo,
    CGPreflightScreenCaptureAccess, CGRectMakeWithDictionaryRepresentation,
    CGRequestScreenCaptureAccess, CGWindowListCopyWindowInfo, CGWindowListOption,
};
use objc2_foundation::NSError;
use objc2_screen_capture_kit::{
    SCContentFilter, SCScreenshotManager, SCShareableContent, SCStreamConfiguration, SCWindow,
};

use crate::helper;

/// `kCVPixelFormatType_32BGRA`.
pub(crate) const PIXEL_FORMAT_BGRA: u32 = u32::from_be_bytes(*b"BGRA");

/// How long ScreenCaptureKit may take to answer one request.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(10);

/// A top-level window of the window server, front first.
#[derive(Debug, Clone)]
pub struct TopWindow {
    /// `CGWindowID`.
    pub id: u64,
    pub pid: u32,
    /// The owning application's name.
    pub app: String,
    /// The title; empty without the Screen Recording permission.
    pub title: String,
    /// Where the window is, in points from the top-left of the main display.
    pub rect: Bounds,
}

/// Whether this process may capture the screen (TCC Screen Recording).
#[must_use]
pub fn screen_recording() -> bool {
    CGPreflightScreenCaptureAccess()
}

/// Asks macOS for Screen Recording: the system's prompt, which puts the
/// responsible program in that list. `true` when it is already granted.
#[must_use]
pub fn request_screen_recording() -> bool {
    CGRequestScreenCaptureAccess()
}

/// `permission_denied` with the way to grant Screen Recording (§6).
pub(crate) fn no_screen_recording() -> Error {
    Error::new(
        ErrorCode::PermissionDenied,
        "macOS has not given this process the Screen Recording permission",
    )
    .with_fix(crate::doctor::screen_recording_fix())
}

fn number(dict: &CFDictionary<CFString, CFType>, key: &CFString) -> Option<i64> {
    dict.get(key)?.downcast_ref::<CFNumber>()?.as_i64()
}

fn text(dict: &CFDictionary<CFString, CFType>, key: &CFString) -> Option<String> {
    dict.get(key)?
        .downcast_ref::<CFString>()
        .map(ToString::to_string)
}

#[allow(clippy::cast_possible_truncation)]
fn bounds(rect: CGRect) -> Bounds {
    Bounds {
        x: rect.origin.x.round() as i32,
        y: rect.origin.y.round() as i32,
        w: rect.size.width.round() as i32,
        h: rect.size.height.round() as i32,
    }
}

/// Windows on screen at the normal level (layer 0: no menu bar, Dock or
/// desktop), front first; tiny ones (status items) left out.
#[must_use]
pub fn top_windows() -> Vec<TopWindow> {
    let options =
        CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements;
    let Some(list) = CGWindowListCopyWindowInfo(options, 0) else {
        return Vec::new();
    };
    // SAFETY: the window list is an array of dictionaries with CFString keys.
    let list: CFRetained<CFArray<CFDictionary<CFString, CFType>>> =
        unsafe { CFRetained::cast_unchecked(list) };
    // SAFETY: immutable CF constants.
    let (k_number, k_pid, k_owner, k_name, k_bounds, k_layer) = unsafe {
        (
            objc2_core_graphics::kCGWindowNumber,
            objc2_core_graphics::kCGWindowOwnerPID,
            objc2_core_graphics::kCGWindowOwnerName,
            objc2_core_graphics::kCGWindowName,
            objc2_core_graphics::kCGWindowBounds,
            objc2_core_graphics::kCGWindowLayer,
        )
    };
    list.iter()
        .filter_map(|window| {
            if number(&window, k_layer) != Some(0) {
                return None;
            }
            let id = u64::try_from(number(&window, k_number)?).ok()?;
            let pid = u32::try_from(number(&window, k_pid)?).ok()?;
            let frame = window.get(k_bounds)?;
            let frame = frame.downcast_ref::<CFDictionary>()?;
            let mut rect = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(0.0, 0.0));
            // SAFETY: `rect` is a valid out-pointer.
            let ok = unsafe { CGRectMakeWithDictionaryRepresentation(Some(frame), &mut rect) };
            let rect = bounds(rect);
            (ok && rect.w > 10 && rect.h > 10).then(|| TopWindow {
                id,
                pid,
                app: text(&window, k_owner).unwrap_or_default(),
                title: text(&window, k_name).unwrap_or_default(),
                rect,
            })
        })
        .collect()
}

/// An `SCShareableContent` or a captured picture, carried off the dispatch
/// queue the completion handler runs on. Both are immutable snapshots and
/// their reference counts are atomic; exactly one thread uses each value.
pub(crate) struct Handoff<T>(pub(crate) T);

// SAFETY: see the type's documentation.
unsafe impl<T> Send for Handoff<T> {}

/// An `SCStreamError` as guiro reports it: a refusal of the user or of TCC
/// is `permission_denied`.
pub(crate) fn sc_error(what: &str, error: &NSError) -> Error {
    let code = error.code();
    let message = error.localizedDescription().to_string();
    // SCStreamErrorUserDeclined, SCStreamErrorMissingEntitlements.
    if code == -3801 || code == -3803 || !screen_recording() {
        no_screen_recording()
    } else {
        Error::internal(format!("{what}: {message} ({code})"))
    }
}

/// The on-screen windows and displays ScreenCaptureKit can capture.
pub(crate) fn shareable() -> Result<Retained<SCShareableContent>> {
    if !screen_recording() {
        return Err(no_screen_recording());
    }
    let (tx, rx) = mpsc::sync_channel::<Handoff<Result<Retained<SCShareableContent>>>>(1);
    let handler = RcBlock::new(
        move |content: *mut SCShareableContent, error: *mut NSError| {
            // SAFETY: the framework passes live objects or null.
            let answer = match (unsafe { Retained::retain(content) }, unsafe {
                Retained::retain(error)
            }) {
                (Some(content), _) => Ok(content),
                (None, Some(error)) => Err(sc_error("listing the windows to capture", &error)),
                (None, None) => Err(Error::internal("ScreenCaptureKit answered nothing")),
            };
            let _ = tx.try_send(Handoff(answer));
        },
    );
    // SAFETY: the handler is retained by the framework until it is called.
    unsafe {
        SCShareableContent::getShareableContentExcludingDesktopWindows_onScreenWindowsOnly_completionHandler(
            true, true, &handler,
        );
    }
    rx.recv_timeout(ANSWER_TIMEOUT)
        .map_err(|_| Error::internal("ScreenCaptureKit did not list the windows in time"))?
        .0
}

/// What a capture takes: a content filter and its size in points.
pub(crate) struct Subject {
    pub(crate) filter: Retained<SCContentFilter>,
    pub(crate) size: CGSize,
}

/// The configuration of every capture: BGRA (never YUV, see the module
/// documentation), no cursor, `size` points large, one pixel per point.
pub(crate) fn configuration(size: CGSize) -> Retained<SCStreamConfiguration> {
    // SAFETY: a fresh configuration, set before use.
    unsafe {
        let config = SCStreamConfiguration::new();
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        {
            config.setWidth(size.width.round().max(1.0) as usize);
            config.setHeight(size.height.round().max(1.0) as usize);
        }
        config.setPixelFormat(PIXEL_FORMAT_BGRA);
        config.setShowsCursor(false);
        config.setScalesToFit(true);
        config
    }
}

/// One picture of what `filter` shows, `size` points large.
fn screenshot(filter: &SCContentFilter, size: CGSize) -> Result<Image> {
    let config = configuration(size);
    let (tx, rx) = mpsc::sync_channel::<Handoff<Result<CFRetained<CGImage>>>>(1);
    let handler = RcBlock::new(move |image: *mut CGImage, error: *mut NSError| {
        let answer = match (NonNull::new(image), unsafe { Retained::retain(error) }) {
            // SAFETY: a live image the handler does not own: retain it.
            (Some(image), _) => Ok(unsafe { CFRetained::retain(image) }),
            (None, Some(error)) => Err(sc_error("capturing the window", &error)),
            (None, None) => Err(Error::internal("ScreenCaptureKit returned no picture")),
        };
        let _ = tx.try_send(Handoff(answer));
    });
    // SAFETY: the filter and configuration live across the call; the
    // framework retains the handler until it is called.
    unsafe {
        SCScreenshotManager::captureImageWithFilter_configuration_completionHandler(
            filter,
            &config,
            Some(&handler),
        );
    }
    let image = rx
        .recv_timeout(ANSWER_TIMEOUT)
        .map_err(|_| Error::internal("ScreenCaptureKit did not take the picture in time"))?
        .0?;
    to_rgba(&image)
}

/// Draws a `CGImage` into an RGBA buffer (8 bits a channel, alpha last).
fn to_rgba(image: &CGImage) -> Result<Image> {
    let width = CGImage::width(Some(image));
    let height = CGImage::height(Some(image));
    if width == 0 || height == 0 {
        return Err(Error::unsupported("the window shows nothing to capture"));
    }
    let row = width * 4;
    let mut rgba = vec![0u8; row * height];
    let space =
        CGColorSpace::new_device_rgb().ok_or_else(|| Error::internal("no RGB colour space"))?;
    // SAFETY: `rgba` is `row * height` bytes and outlives the context.
    let context = unsafe {
        CGBitmapContextCreate(
            rgba.as_mut_ptr().cast(),
            width,
            height,
            8,
            row,
            Some(&space),
            CGImageAlphaInfo::PremultipliedLast.0,
        )
    }
    .ok_or_else(|| Error::internal("CGBitmapContextCreate failed"))?;
    #[allow(clippy::cast_precision_loss)]
    let rect = CGRect::new(
        CGPoint::new(0.0, 0.0),
        CGSize::new(width as f64, height as f64),
    );
    CGContext::draw_image(Some(&context), rect, Some(image));
    drop(context);
    let width = u32::try_from(width).map_err(|_| Error::internal("picture too wide"))?;
    let height = u32::try_from(height).map_err(|_| Error::internal("picture too tall"))?;
    Image::new(width, height, rgba)
}

/// The picture of one window (`CGWindowID`), the size of its frame in points.
///
/// # Errors
/// `permission_denied` without Screen Recording, `stale` when the window is
/// gone or off screen.
pub fn capture_window(id: u64) -> Result<Image> {
    helper::ask(&format!("window {id}")).unwrap_or_else(|| take_window(id))
}

/// [`capture_window`] by this process itself.
pub(crate) fn take_window(id: u64) -> Result<Image> {
    let content = shareable()?;
    let subject = window_subject(&content, id)?;
    screenshot(&subject.filter, subject.size)
}

/// The window `id` of `content` and its frame size in points.
pub(crate) fn window_subject(content: &SCShareableContent, id: u64) -> Result<Subject> {
    // SAFETY: plain getters of an immutable snapshot.
    let window: Retained<SCWindow> = unsafe { content.windows() }
        .iter()
        .find(|window| u64::from(unsafe { window.windowID() }) == id)
        .ok_or_else(|| Error::stale(format!("window {id} is not on screen any more")))?;
    // SAFETY: as above.
    let frame = unsafe { window.frame() };
    // SAFETY: a filter of one window, from a live `SCWindow`.
    let filter = unsafe {
        SCContentFilter::initWithDesktopIndependentWindow(SCContentFilter::alloc(), &window)
    };
    Ok(Subject {
        filter,
        size: frame.size,
    })
}

/// The picture of the main display.
///
/// # Errors
/// As [`capture_window`].
pub fn capture_screen() -> Result<Image> {
    helper::ask("screen").unwrap_or_else(take_screen)
}

/// [`capture_screen`] by this process itself.
pub(crate) fn take_screen() -> Result<Image> {
    let content = shareable()?;
    let subject = screen_subject(&content)?;
    screenshot(&subject.filter, subject.size)
}

/// The main display of `content` and its size in points.
pub(crate) fn screen_subject(content: &SCShareableContent) -> Result<Subject> {
    let main = objc2_core_graphics::CGMainDisplayID();
    // SAFETY: plain getters of an immutable snapshot.
    let displays = unsafe { content.displays() };
    let display = displays
        .iter()
        .find(|display| unsafe { display.displayID() } == main)
        .or_else(|| displays.iter().next())
        .ok_or_else(|| Error::unsupported("ScreenCaptureKit lists no display"))?;
    // SAFETY: as above.
    let frame = unsafe { display.frame() };
    let none = objc2_foundation::NSArray::<SCWindow>::new();
    // SAFETY: a filter of one display, from a live `SCDisplay`.
    let filter = unsafe {
        SCContentFilter::initWithDisplay_excludingWindows(SCContentFilter::alloc(), &display, &none)
    };
    Ok(Subject {
        filter,
        size: frame.size,
    })
}

/// The top-level window an element belongs to: the window of `pid` whose
/// frame contains the point `(x, y)` (front first).
#[must_use]
pub fn window_at(pid: u32, x: i32, y: i32) -> Option<TopWindow> {
    top_windows()
        .into_iter()
        .find(|window| window.pid == pid && holds(window, x, y))
}

/// Whether the frame of `window` contains the point `(x, y)`.
pub(crate) fn holds(window: &TopWindow, x: i32, y: i32) -> bool {
    let rect = window.rect;
    x >= rect.x && y >= rect.y && x < rect.x + rect.w && y < rect.y + rect.h
}
