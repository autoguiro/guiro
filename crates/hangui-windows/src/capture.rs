//! Pixels on Windows (batch 12 task 4): one window with `PrintWindow`
//! (`PW_RENDERFULLCONTENT`, so DirectComposition and UWP content render
//! too, and a covered window is still whole), the screen with `BitBlt`, and
//! the list of top-level windows the vision rung reads.
//!
//! All rectangles are physical pixels (Per-Monitor-V2, §1). A window's
//! rectangle is its visible frame (`DWMWA_EXTENDED_FRAME_BOUNDS`), not
//! `GetWindowRect`, which on Windows 10+ includes the invisible resize border.

use hangui_core::{Bounds, Error, Image, Result};
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleBitmap,
    CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, HBITMAP, HDC,
    HGDIOBJ, ReleaseDC, SRCCOPY, SelectObject,
};
use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetSystemMetrics, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId,
    IsIconic, IsWindow, IsWindowVisible, PW_RENDERFULLCONTENT, SM_CXVIRTUALSCREEN,
    SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};
use windows::core::BOOL;

use crate::process;

/// A top-level window the vision rung can read (`hangui_vision::ScreenWindow`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TopWindow {
    /// The `HWND`.
    pub id: u64,
    /// The application's process (for a UWP frame, the app inside it).
    pub pid: u32,
    /// The executable's name.
    pub app: String,
    pub title: String,
    /// The visible frame on the screen.
    pub rect: Bounds,
}

/// Visible, titled, not cloaked top-level windows in z-order (front first).
/// Cloaked windows are the suspended UWP frames and the windows of other
/// virtual desktops: they are "visible" to Win32 but show nothing.
#[must_use]
pub fn top_windows() -> Vec<TopWindow> {
    let mut handles: Vec<HWND> = Vec::new();
    // SAFETY: the callback writes only `handles`, which outlives the
    // synchronous enumeration.
    unsafe {
        let _ = EnumWindows(
            Some(collect),
            LPARAM(std::ptr::addr_of_mut!(handles) as isize),
        );
    }
    handles
        .into_iter()
        .filter_map(|hwnd| {
            // SAFETY: plain queries on a window handle that may have died
            // since; each answers a failure then.
            unsafe {
                if !IsWindowVisible(hwnd).as_bool() || cloaked(hwnd) {
                    return None;
                }
                let mut buffer = [0u16; 512];
                let len = usize::try_from(GetWindowTextW(hwnd, &mut buffer)).unwrap_or(0);
                if len == 0 {
                    return None;
                }
                let rect = frame(hwnd)?;
                if rect.w <= 10 || rect.h <= 10 {
                    return None;
                }
                let mut pid = 0u32;
                GetWindowThreadProcessId(hwnd, Some(&raw mut pid));
                if pid == 0 {
                    return None;
                }
                let mut app = process::exe_name(pid).unwrap_or_default();
                if app == "ApplicationFrameHost"
                    && let Some(inner) = process::uwp_app(hwnd, pid)
                {
                    app = process::exe_name(inner).unwrap_or(app);
                    pid = inner;
                }
                Some(TopWindow {
                    id: hwnd.0 as u64,
                    pid,
                    app,
                    title: String::from_utf16_lossy(&buffer[..len]),
                    rect,
                })
            }
        })
        .collect()
}

unsafe extern "system" fn collect(hwnd: HWND, data: LPARAM) -> BOOL {
    // SAFETY: `data` is the vector `top_windows` passed.
    let found = unsafe { &mut *(data.0 as *mut Vec<HWND>) };
    found.push(hwnd);
    BOOL(1)
}

fn cloaked(hwnd: HWND) -> bool {
    let mut value = 0u32;
    // SAFETY: `value` is a u32, the size DWMWA_CLOAKED writes.
    unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            std::ptr::addr_of_mut!(value).cast(),
            4,
        )
    }
    .is_ok_and(|()| value != 0)
}

/// The visible frame of a window; `GetWindowRect` where DWM has none.
pub(crate) fn frame(hwnd: HWND) -> Option<Bounds> {
    let mut rect = RECT::default();
    // SAFETY: `rect` is a RECT, the size passed.
    let dwm = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            std::ptr::addr_of_mut!(rect).cast(),
            u32::try_from(std::mem::size_of::<RECT>()).unwrap_or(16),
        )
    };
    if dwm.is_err() {
        // SAFETY: `rect` is written by the call.
        unsafe { GetWindowRect(hwnd, &raw mut rect) }.ok()?;
    }
    crate::map::bounds(rect.left, rect.top, rect.right, rect.bottom)
}

/// The pixels of one top-level window (its visible frame), even where other
/// windows cover it.
///
/// # Errors
/// `stale` when the window is gone, `unsupported` when it is minimised.
pub fn capture_window(id: u64) -> Result<Image> {
    let hwnd = HWND(id as *mut core::ffi::c_void);
    // SAFETY: plain queries on a handle that may be dead.
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() {
            return Err(Error::stale(format!("window {id:#x} is gone")));
        }
        if IsIconic(hwnd).as_bool() {
            return Err(Error::unsupported(format!(
                "window {id:#x} is minimised: it shows nothing to capture"
            ))
            .with_fix("restore the window first"));
        }
    }
    let mut outer = RECT::default();
    // SAFETY: `outer` is written by the call.
    unsafe { GetWindowRect(hwnd, &raw mut outer) }
        .map_err(|err| Error::stale(format!("window {id:#x}: {}", err.message())))?;
    let visible = frame(hwnd).ok_or_else(|| Error::unsupported("the window has no area"))?;
    let width = outer.right - outer.left;
    let height = outer.bottom - outer.top;
    let printed = grab(width, height, |dc| {
        // SAFETY: `dc` is a memory DC with a bitmap of the window's size.
        unsafe { PrintWindow(hwnd, dc, PRINT_WINDOW_FLAGS(PW_RENDERFULLCONTENT)) }.as_bool()
    });
    let inner = Bounds {
        x: visible.x - outer.left,
        y: visible.y - outer.top,
        ..visible
    };
    match printed {
        Ok(image) if image.distinct_colors(2) > 1 => image.crop(inner),
        // Some windows render nothing for PrintWindow (a game, a video
        // surface): what the screen shows there is the next best thing.
        _ => capture_rect(visible),
    }
}

/// `screenshot --screen`: the whole virtual screen (every monitor).
///
/// # Errors
/// `internal` when GDI fails.
pub fn capture_screen() -> Result<Image> {
    // SAFETY: plain metric queries.
    let rect = unsafe {
        Bounds {
            x: GetSystemMetrics(SM_XVIRTUALSCREEN),
            y: GetSystemMetrics(SM_YVIRTUALSCREEN),
            w: GetSystemMetrics(SM_CXVIRTUALSCREEN),
            h: GetSystemMetrics(SM_CYVIRTUALSCREEN),
        }
    };
    capture_rect(rect)
}

/// What the screen shows in `rect` (screen coordinates).
fn capture_rect(rect: Bounds) -> Result<Image> {
    grab(rect.w, rect.h, |dc| {
        // SAFETY: the screen DC is released below; `dc` is a memory DC with
        // a bitmap of `rect`'s size.
        unsafe {
            let screen = GetDC(None);
            let done = BitBlt(
                dc,
                0,
                0,
                rect.w,
                rect.h,
                Some(screen),
                rect.x,
                rect.y,
                SRCCOPY | CAPTUREBLT,
            )
            .is_ok();
            ReleaseDC(None, screen);
            done
        }
    })
}

/// Draws into a `width`×`height` memory bitmap with `draw` and reads it back
/// as RGBA.
fn grab(width: i32, height: i32, draw: impl FnOnce(HDC) -> bool) -> Result<Image> {
    if width <= 0 || height <= 0 {
        return Err(Error::unsupported("nothing to capture: the area is empty"));
    }
    let gdi = |what: &str| Error::internal(format!("GDI: {what} failed"));
    // SAFETY: every GDI object created here is selected out and deleted
    // before returning; the pixel buffer has the size GetDIBits writes.
    unsafe {
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let bitmap: HBITMAP = CreateCompatibleBitmap(screen, width, height);
        ReleaseDC(None, screen);
        if dc.is_invalid() || bitmap.is_invalid() {
            let _ = DeleteDC(dc);
            let _ = DeleteObject(HGDIOBJ(bitmap.0));
            return Err(gdi("a bitmap for the capture"));
        }
        let old = SelectObject(dc, HGDIOBJ(bitmap.0));
        let drawn = draw(dc);
        SelectObject(dc, old);
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: u32::try_from(std::mem::size_of::<BITMAPINFOHEADER>()).unwrap_or(40),
                biWidth: width,
                biHeight: -height, // top-down rows
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let len = usize::try_from(width).unwrap_or(0) * usize::try_from(height).unwrap_or(0) * 4;
        let mut pixels = vec![0u8; len];
        let rows = GetDIBits(
            dc,
            bitmap,
            0,
            u32::try_from(height).unwrap_or(0),
            Some(pixels.as_mut_ptr().cast()),
            &raw mut info,
            DIB_RGB_COLORS,
        );
        let _ = DeleteObject(HGDIOBJ(bitmap.0));
        let _ = DeleteDC(dc);
        if !drawn {
            return Err(gdi("drawing the window"));
        }
        if rows == 0 {
            return Err(gdi("reading the pixels"));
        }
        // BGRA (alpha undefined) → RGBA, opaque.
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
            pixel[3] = 255;
        }
        Image::new(
            u32::try_from(width).unwrap_or(0),
            u32::try_from(height).unwrap_or(0),
            pixels,
        )
    }
}
