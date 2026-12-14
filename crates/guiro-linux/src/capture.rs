//! Pixels of X11 and XWayland windows: `GetImage` by window id (batch 06
//! task 2). Needs no consent, also on a Wayland session (batch 00: the
//! kesl-gui window). Which window belongs to which application is decided
//! by `_NET_WM_PID`. Places and pictures come out in screen coordinates
//! (`scale`), whatever unit the X server counts in.

use guiro_core::{Bounds, Error, Image, Result};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt as _, ImageFormat, ImageOrder, Window};
use x11rb::rust_connection::RustConnection;

use crate::{scale, x11};

/// A top-level window with where it is, in screen coordinates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Placed {
    pub(crate) id: Window,
    pub(crate) pid: u32,
    pub(crate) name: String,
    pub(crate) class: String,
    pub(crate) rect: Bounds,
}

pub(crate) struct X11Capture {
    connection: RustConnection,
    root: Window,
    /// X11 pixels per screen unit.
    scale: i32,
}

impl X11Capture {
    /// # Errors
    /// `unsupported` without an X server.
    pub(crate) fn connect() -> Result<Self> {
        let (connection, screen) = RustConnection::connect(None).map_err(|err| {
            Error::unsupported(format!("no X server to capture from: {err}")).with_fix(
                "windows of X11 and XWayland clients are captured through the X server: \
                 set DISPLAY (`DISPLAY=:0`)",
            )
        })?;
        let root = connection
            .setup()
            .roots
            .get(screen)
            .map(|screen| screen.root)
            .ok_or_else(|| Error::internal("the X server reported no screen"))?;
        Ok(Self {
            connection,
            root,
            scale: scale::x11(),
        })
    }

    /// Top-level windows that carry a pid, with their place on the screen.
    pub(crate) fn windows(&self) -> Vec<Placed> {
        let Some(windows) = x11::windows() else {
            return Vec::new();
        };
        windows
            .into_iter()
            .filter_map(|window| {
                let rect = self.rect(window.id)?;
                Some(Placed {
                    id: window.id,
                    pid: window.pid,
                    name: window.name,
                    class: window.class,
                    rect,
                })
            })
            .collect()
    }

    /// Where a window is, in screen coordinates.
    fn rect(&self, window: Window) -> Option<Bounds> {
        let geometry = self.connection.get_geometry(window).ok()?.reply().ok()?;
        let origin = self
            .connection
            .translate_coordinates(window, self.root, 0, 0)
            .ok()?
            .reply()
            .ok()?;
        let rect = Bounds {
            x: i32::from(origin.dst_x),
            y: i32::from(origin.dst_y),
            w: i32::from(geometry.width),
            h: i32::from(geometry.height),
        };
        Some(scale::from_x11(rect, self.scale))
    }

    /// The client-side shadow around a window's content (`_GTK_FRAME_EXTENTS`),
    /// `[left, right, top, bottom]`; zero for a window without one.
    pub(crate) fn frame_extents(&self, window: Window) -> [i32; 4] {
        x11::frame_extents(&self.connection, window).map_or([0; 4], |extents| {
            extents.map(|v| i32::try_from(v).unwrap_or(0) / self.scale)
        })
    }

    /// The whole root window: the screen on an X11 session.
    pub(crate) fn screen(&self) -> Result<Image> {
        self.window(self.root)
    }

    /// The pixels of one window, one for each screen unit: a picture the X
    /// server holds at 200 % is halved, so that positions in it are screen
    /// positions.
    pub(crate) fn window(&self, window: Window) -> Result<Image> {
        let geometry = self
            .connection
            .get_geometry(window)
            .map_err(x_error)?
            .reply()
            .map_err(|err| Error::stale(format!("the window is gone: {err}")))?;
        let reply = self
            .connection
            .get_image(
                ImageFormat::Z_PIXMAP,
                window,
                0,
                0,
                geometry.width,
                geometry.height,
                u32::MAX,
            )
            .map_err(x_error)?
            .reply()
            .map_err(|err| {
                Error::unsupported(format!("the X server refused GetImage: {err}")).with_fix(
                    "a window that is not shown (minimised, on another workspace) has no \
                     pixels to read: show it and run again",
                )
            })?;
        let setup = self.connection.setup();
        let bits = setup
            .pixmap_formats
            .iter()
            .find(|format| format.depth == reply.depth)
            .map_or(32, |format| format.bits_per_pixel);
        let visual = setup
            .roots
            .iter()
            .flat_map(|screen| &screen.allowed_depths)
            .flat_map(|depth| &depth.visuals)
            .find(|visual| visual.visual_id == reply.visual)
            .map(|visual| (visual.red_mask, visual.green_mask, visual.blue_mask));
        let masks = visual.unwrap_or((0x00ff_0000, 0x0000_ff00, 0x0000_00ff));
        let rgba = to_rgba(
            &reply.data,
            u32::from(geometry.width),
            u32::from(geometry.height),
            bits,
            setup.image_byte_order == ImageOrder::MSB_FIRST,
            masks,
        )?;
        let image = Image::new(u32::from(geometry.width), u32::from(geometry.height), rgba)?;
        let factor = u32::try_from(self.scale).unwrap_or(1).max(1);
        image.shrink(
            (image.width / factor).max(1),
            (image.height / factor).max(1),
        )
    }
}

fn x_error(err: impl std::fmt::Display) -> Error {
    Error::internal(format!("X server: {err}"))
}

/// Z-pixmap data to straight RGBA. Rows are padded to 32 bits (X11 core
/// default scanline pad); 24- and 32-bit pixels are supported, which is what
/// every TrueColor desktop of the last twenty years uses.
pub(crate) fn to_rgba(
    data: &[u8],
    width: u32,
    height: u32,
    bits_per_pixel: u8,
    msb_first: bool,
    (red, green, blue): (u32, u32, u32),
) -> Result<Vec<u8>> {
    let bytes = match bits_per_pixel {
        32 => 4,
        24 => 3,
        other => {
            return Err(Error::unsupported(format!(
                "{other}-bit pixels are not supported; a 24- or 32-bit display is needed"
            )));
        }
    };
    let width = usize::try_from(width).unwrap_or(0);
    let height = usize::try_from(height).unwrap_or(0);
    let stride = (width * bytes).div_ceil(4) * 4;
    if data.len() < stride * height {
        return Err(Error::internal(format!(
            "GetImage returned {} bytes for {width}x{height}",
            data.len()
        )));
    }
    let channel = |pixel: u32, mask: u32| -> u8 {
        if mask == 0 {
            return 0;
        }
        let value = (pixel & mask) >> mask.trailing_zeros();
        let width = (mask >> mask.trailing_zeros()).count_ones();
        let scaled = if width >= 8 {
            value >> (width - 8)
        } else {
            value * 255 / ((1 << width) - 1)
        };
        u8::try_from(scaled).unwrap_or(u8::MAX)
    };
    let mut out = Vec::with_capacity(width * height * 4);
    for row in data.chunks(stride).take(height) {
        for px in row[..width * bytes].chunks_exact(bytes) {
            let pixel = match (bytes, msb_first) {
                (4, false) => u32::from_le_bytes([px[0], px[1], px[2], px[3]]),
                (4, true) => u32::from_be_bytes([px[0], px[1], px[2], px[3]]),
                (_, false) => u32::from_le_bytes([px[0], px[1], px[2], 0]),
                (_, true) => u32::from_be_bytes([0, px[0], px[1], px[2]]),
            };
            out.extend_from_slice(&[
                channel(pixel, red),
                channel(pixel, green),
                channel(pixel, blue),
                255,
            ]);
        }
    }
    Ok(out)
}

/// The window of an application: the largest of those its pids own (GTK
/// also gives its 1x1 client-leader window a `_NET_WM_PID`).
pub(crate) fn main_window(windows: &[Placed], pids: &[u32]) -> Option<Placed> {
    windows
        .iter()
        .filter(|window| pids.contains(&window.pid))
        .filter(|window| window.rect.w > 1 && window.rect.h > 1)
        .max_by_key(|window| i64::from(window.rect.w) * i64::from(window.rect.h))
        .cloned()
}

/// The window of `pids` that contains `rect` (screen coordinates), else the
/// main one.
pub(crate) fn window_with(windows: &[Placed], pids: &[u32], rect: Bounds) -> Option<Placed> {
    let (cx, cy) = (rect.x + rect.w / 2, rect.y + rect.h / 2);
    windows
        .iter()
        .filter(|window| pids.contains(&window.pid))
        .filter(|window| {
            let r = window.rect;
            cx >= r.x && cy >= r.y && cx < r.x + r.w && cy < r.y + r.h
        })
        .min_by_key(|window| i64::from(window.rect.w) * i64::from(window.rect.h))
        .cloned()
        .or_else(|| main_window(windows, pids))
}

/// Pids of X11 windows whose class, title or process name is `name`.
pub(crate) fn pids_named(windows: &[Placed], name: &str) -> Vec<u32> {
    let mut pids: Vec<u32> = windows
        .iter()
        .filter(|window| {
            window.class.eq_ignore_ascii_case(name)
                || window.name.eq_ignore_ascii_case(name)
                || process_name(window.pid).is_some_and(|comm| comm.eq_ignore_ascii_case(name))
        })
        .map(|window| window.pid)
        .collect();
    pids.sort_unstable();
    pids.dedup();
    pids
}

/// `/proc/<pid>/comm`: what `ps` shows (15 characters at most).
pub(crate) fn process_name(pid: u32) -> Option<String> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
    Some(text.trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn placed(id: Window, pid: u32, rect: (i32, i32, i32, i32)) -> Placed {
        Placed {
            id,
            pid,
            name: String::new(),
            class: String::new(),
            rect: Bounds {
                x: rect.0,
                y: rect.1,
                w: rect.2,
                h: rect.3,
            },
        }
    }

    #[test]
    fn bgrx_little_endian_becomes_rgba() {
        // two pixels, 32 bpp, BGRX in memory: red then blue
        let data = [0, 0, 255, 0, 255, 0, 0, 0];
        let rgba = to_rgba(&data, 2, 1, 32, false, (0xff0000, 0xff00, 0xff)).unwrap();
        assert_eq!(rgba, [255, 0, 0, 255, 0, 0, 255, 255]);
        // 24 bpp rows are padded to 4 bytes: 1 pixel = 3 bytes + 1 pad
        let data = [0, 255, 0, 9, 255, 0, 0, 9];
        let rgba = to_rgba(&data, 1, 2, 24, false, (0xff0000, 0xff00, 0xff)).unwrap();
        assert_eq!(rgba, [0, 255, 0, 255, 0, 0, 255, 255]);
        assert!(to_rgba(&data, 1, 2, 16, false, (0xf800, 0x7e0, 0x1f)).is_err());
    }

    #[test]
    fn the_main_window_is_the_largest_and_leaders_are_skipped() {
        let windows = [
            placed(1, 7, (0, 0, 1, 1)),
            placed(2, 7, (10, 10, 300, 200)),
            placed(3, 7, (50, 50, 100, 80)),
            placed(4, 8, (0, 0, 1000, 1000)),
        ];
        assert_eq!(main_window(&windows, &[7]).unwrap().id, 2);
        let dialog = Bounds {
            x: 60,
            y: 60,
            w: 10,
            h: 10,
        };
        assert_eq!(window_with(&windows, &[7], dialog).unwrap().id, 3);
        assert!(main_window(&windows, &[9]).is_none());
    }
}
