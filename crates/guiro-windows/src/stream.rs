//! Frames for screen recording from `Windows.Graphics.Capture` (batch 26
//! task 1, contracts.md §8 `frames`): the compositor hands over a window or
//! the monitor as it changes, instead of guiro finding the window and
//! printing it every frame (`PrintWindow` of a 4K window takes ~100 ms).
//!
//! The capture objects live on a thread of their own; the recorder's
//! capture thread asks it for the newest picture on its own clock
//! ([`guiro_core::Ticker`]). The compositor sends a frame only when
//! something changed, so between changes the last picture is given again.
//! The capture border is turned off where Windows allows it, and the
//! mouse cursor is not captured (the marks are drawn instead, D23).

use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use guiro_core::{Bounds, Error, Frame, FrameSource, Image, Result, Ticker, marks};
use windows::Graphics::Capture::{
    Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{HMODULE, HWND, POINT};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BOX, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, HMONITOR, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, IsWindow, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
    SM_YVIRTUALSCREEN,
};
use windows::core::Interface;

use crate::capture;

/// What to capture.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Target {
    /// A top-level window (`HWND` as `u64`); `crop` (in the window's
    /// pixels) cuts one element out of it.
    Window { id: u64, crop: Option<Bounds> },
    /// The one monitor of a single-monitor desktop.
    Monitor { id: isize, rect: Bounds },
}

/// The whole desktop when it is one monitor (`--screen`); with several,
/// `None`: the recording then polls the virtual screen, which spans them all.
pub(crate) fn single_monitor() -> Option<Target> {
    // SAFETY: plain metric and monitor queries.
    unsafe {
        let screen = Bounds {
            x: GetSystemMetrics(SM_XVIRTUALSCREEN),
            y: GetSystemMetrics(SM_YVIRTUALSCREEN),
            w: GetSystemMetrics(SM_CXVIRTUALSCREEN),
            h: GetSystemMetrics(SM_CYVIRTUALSCREEN),
        };
        let monitor = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO {
            cbSize: u32::try_from(std::mem::size_of::<MONITORINFO>()).unwrap_or(40),
            ..Default::default()
        };
        if !GetMonitorInfoW(monitor, &raw mut info).as_bool() {
            return None;
        }
        let r = info.rcMonitor;
        let rect = crate::map::bounds(r.left, r.top, r.right, r.bottom)?;
        (rect == screen).then_some(Target::Monitor {
            id: monitor.0 as isize,
            rect,
        })
    }
}

/// A running capture of `target` at `fps`.
///
/// # Errors
/// `unsupported` when this Windows has no `Windows.Graphics.Capture` or the
/// capture gives no first frame within a second; the caller then polls.
pub(crate) fn open(target: Target, fps: u32) -> Result<Stream> {
    let (ready_tx, ready_rx) = mpsc::channel();
    let (ask_tx, ask_rx) = mpsc::channel::<()>();
    let (answer_tx, answer_rx) = mpsc::channel();
    let worker = std::thread::Builder::new()
        .name("guiro-capture".into())
        .spawn(move || {
            let mut capture = match Capture::open(target) {
                Ok(capture) => capture,
                Err(err) => {
                    let _ = ready_tx.send(Err(err));
                    return;
                }
            };
            let _ = ready_tx.send(capture.first());
            while ask_rx.recv().is_ok() {
                if answer_tx.send(capture.grab()).is_err() {
                    break;
                }
            }
            capture.close();
        })
        .map_err(|err| Error::internal(format!("cannot start the capture thread: {err}")))?;
    let stream = Stream {
        ticker: Ticker::new(fps),
        ask: Some(ask_tx),
        answer: answer_rx,
        worker: Some(worker),
    };
    match ready_rx.recv() {
        Ok(Ok(())) => Ok(stream),
        Ok(Err(err)) => Err(err),
        Err(_) => Err(Error::internal("the capture thread ended")),
    }
}

/// The recorder's end of a capture ([`FrameSource`]).
pub(crate) struct Stream {
    ticker: Ticker,
    ask: Option<mpsc::Sender<()>>,
    answer: mpsc::Receiver<Result<(Image, (i32, i32))>>,
    worker: Option<JoinHandle<()>>,
}

impl FrameSource for Stream {
    fn next_frame(&mut self) -> Result<Frame> {
        self.ticker.wait();
        let before = marks::now_ms();
        let ask = self
            .ask
            .as_ref()
            .ok_or_else(|| Error::internal("the capture is closed"))?;
        ask.send(())
            .map_err(|_| Error::internal("the capture thread ended"))?;
        let (image, origin) = self
            .answer
            .recv()
            .map_err(|_| Error::internal("the capture thread ended"))??;
        let t = before + marks::now_ms().saturating_sub(before) / 2;
        Ok(Frame {
            image,
            t,
            origin: Some(origin),
        })
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        // The worker ends when the asking side goes away.
        self.ask = None;
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

const FORMAT: DirectXPixelFormat = DirectXPixelFormat::B8G8R8A8UIntNormalized;

/// The capture objects; they stay on the worker thread.
struct Capture {
    target: Target,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    rt_device: IDirect3DDevice,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    pool_size: SizeInt32,
    staging: Option<(ID3D11Texture2D, u32, u32)>,
    last: Option<Image>,
}

fn unsupported(what: &str, err: &windows::core::Error) -> Error {
    Error::unsupported(format!(
        "Windows.Graphics.Capture: {what}: {}",
        err.message()
    ))
}

impl Capture {
    fn open(target: Target) -> Result<Self> {
        if !GraphicsCaptureSession::IsSupported().unwrap_or(false) {
            return Err(Error::unsupported(
                "this Windows has no Windows.Graphics.Capture",
            ));
        }
        let (device, context) = device()?;
        let dxgi: IDXGIDevice = device
            .cast()
            .map_err(|err| unsupported("the DXGI device", &err))?;
        // SAFETY: `dxgi` is a live DXGI device.
        let rt_device: IDirect3DDevice = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi) }
            .and_then(|inspectable| inspectable.cast())
            .map_err(|err| unsupported("the WinRT device", &err))?;
        let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
            .map_err(|err| unsupported("the capture item factory", &err))?;
        // SAFETY: the handles were alive a moment ago; a dead one is an error.
        let item: GraphicsCaptureItem = match target {
            Target::Window { id, .. } => unsafe {
                interop.CreateForWindow(HWND(id as *mut core::ffi::c_void))
            },
            Target::Monitor { id, .. } => unsafe {
                interop.CreateForMonitor(HMONITOR(id as *mut core::ffi::c_void))
            },
        }
        .map_err(|err| unsupported("the capture item", &err))?;
        let size = item
            .Size()
            .map_err(|err| unsupported("the item's size", &err))?;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&rt_device, FORMAT, 2, size)
            .map_err(|err| unsupported("the frame pool", &err))?;
        let session = pool
            .CreateCaptureSession(&item)
            .map_err(|err| unsupported("the session", &err))?;
        // Neither exists before Windows 10 2004/11; the capture works without.
        let _ = session.SetIsBorderRequired(false);
        let _ = session.SetIsCursorCaptureEnabled(false);
        session
            .StartCapture()
            .map_err(|err| unsupported("starting the capture", &err))?;
        Ok(Self {
            target,
            device,
            context,
            rt_device,
            pool,
            session,
            pool_size: size,
            staging: None,
            last: None,
        })
    }

    /// Waits up to a second for the first picture.
    fn first(&mut self) -> Result<()> {
        let until = Instant::now() + Duration::from_secs(1);
        loop {
            self.take_newest()?;
            if self.last.is_some() {
                return Ok(());
            }
            if Instant::now() >= until {
                return Err(Error::unsupported(
                    "Windows.Graphics.Capture gave no frame within a second",
                ));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// The newest picture and the screen position of its top-left pixel.
    fn grab(&mut self) -> Result<(Image, (i32, i32))> {
        let origin = match self.target {
            Target::Window { id, crop } => {
                let hwnd = HWND(id as *mut core::ffi::c_void);
                // SAFETY: a plain query on a handle that may be dead.
                if !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
                    return Err(Error::stale(format!("window {id:#x} is gone")));
                }
                let frame = capture::frame(hwnd)
                    .ok_or_else(|| Error::stale(format!("window {id:#x} is gone")))?;
                let (dx, dy) = crop.map_or((0, 0), |crop| (crop.x, crop.y));
                (frame.x + dx, frame.y + dy)
            }
            Target::Monitor { rect, .. } => (rect.x, rect.y),
        };
        self.take_newest()?;
        let image = self
            .last
            .clone()
            .ok_or_else(|| Error::internal("no frame yet"))?;
        Ok((image, origin))
    }

    /// Reads the newest frame the compositor sent, if any, into `last`.
    fn take_newest(&mut self) -> Result<()> {
        let mut newest = None;
        // Older frames are dropped: only the newest is worth the copy.
        while let Ok(frame) = self.pool.TryGetNextFrame() {
            if let Some(old) = newest.replace(frame) {
                let _ = old.Close();
            }
        }
        let Some(frame) = newest else {
            return Ok(());
        };
        let read = self.read(&frame);
        let size = frame.ContentSize();
        let _ = frame.Close();
        if let Ok(size) = size
            && size != self.pool_size
            && size.Width > 0
            && size.Height > 0
        {
            // The window was resized: the next frames come in the new size.
            self.pool
                .Recreate(&self.rt_device, FORMAT, 2, size)
                .map_err(|err| Error::internal(format!("capture resize: {}", err.message())))?;
            self.pool_size = size;
        }
        let image = read?;
        self.last = Some(match self.target {
            Target::Window {
                crop: Some(crop), ..
            } => image.crop(inside(crop, image.width, image.height))?,
            _ => image,
        });
        Ok(())
    }

    fn read(
        &mut self,
        frame: &windows::Graphics::Capture::Direct3D11CaptureFrame,
    ) -> Result<Image> {
        let failed = |what: &str, err: windows::core::Error| {
            Error::internal(format!("capture {what}: {}", err.message()))
        };
        let size = frame.ContentSize().map_err(|err| failed("size", err))?;
        let surface = frame.Surface().map_err(|err| failed("surface", err))?;
        let access: IDirect3DDxgiInterfaceAccess = surface
            .cast()
            .map_err(|err| failed("surface access", err))?;
        // SAFETY: the surface of a live frame is a D3D11 texture.
        let texture: ID3D11Texture2D =
            unsafe { access.GetInterface() }.map_err(|err| failed("texture", err))?;
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: `desc` is written by the call.
        unsafe { texture.GetDesc(&raw mut desc) };
        let w = u32::try_from(size.Width).unwrap_or(0).min(desc.Width);
        let h = u32::try_from(size.Height).unwrap_or(0).min(desc.Height);
        if w == 0 || h == 0 {
            return Err(Error::unsupported("the captured area is empty"));
        }
        let staging = self.staging(w, h, desc.Format)?;
        let region = D3D11_BOX {
            left: 0,
            top: 0,
            front: 0,
            right: w,
            bottom: h,
            back: 1,
        };
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        // SAFETY: both textures are alive and have the format; the region is
        // inside both; the mapping is read within its row pitch and undone.
        unsafe {
            self.context.CopySubresourceRegion(
                &staging,
                0,
                0,
                0,
                0,
                &texture,
                0,
                Some(&raw const region),
            );
            self.context
                .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&raw mut mapped))
                .map_err(|err| failed("map", err))?;
            let pitch = mapped.RowPitch as usize;
            let row = w as usize * 4;
            let base = mapped.pData.cast::<u8>();
            let mut rgba = Vec::with_capacity(row * h as usize);
            for y in 0..h as usize {
                let line = std::slice::from_raw_parts(base.add(y * pitch), row);
                rgba.extend_from_slice(line);
            }
            self.context.Unmap(&staging, 0);
            // BGRA → RGBA, opaque.
            for pixel in rgba.as_chunks_mut::<4>().0 {
                pixel.swap(0, 2);
                pixel[3] = 255;
            }
            Image::new(w, h, rgba)
        }
    }

    /// A CPU-readable texture of `w`×`h`, kept between frames.
    fn staging(
        &mut self,
        w: u32,
        h: u32,
        format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT,
    ) -> Result<ID3D11Texture2D> {
        if let Some((texture, sw, sh)) = &self.staging
            && (*sw, *sh) == (w, h)
        {
            return Ok(texture.clone());
        }
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };
        let mut texture = None;
        // SAFETY: `desc` describes a plain staging texture; no initial data.
        unsafe {
            self.device
                .CreateTexture2D(&raw const desc, None, Some(&raw mut texture))
        }
        .map_err(|err| Error::internal(format!("capture texture: {}", err.message())))?;
        let texture = texture.ok_or_else(|| Error::internal("capture texture: none"))?;
        self.staging = Some((texture.clone(), w, h));
        Ok(texture)
    }

    fn close(self) {
        let _ = self.session.Close();
        let _ = self.pool.Close();
    }
}

/// A Direct3D 11 device for the capture: the GPU's, else WARP (software,
/// a VM without a GPU).
fn device() -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let create = |kind: D3D_DRIVER_TYPE| {
        let mut device = None;
        let mut context = None;
        // SAFETY: out-parameters only; no adapter, no software module.
        unsafe {
            D3D11CreateDevice(
                None,
                kind,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&raw mut device),
                None,
                Some(&raw mut context),
            )
        }
        .ok()
        .and(device.zip(context))
    };
    create(D3D_DRIVER_TYPE_HARDWARE)
        .or_else(|| create(D3D_DRIVER_TYPE_WARP))
        .ok_or_else(|| Error::unsupported("no Direct3D 11 device for Windows.Graphics.Capture"))
}

/// `crop` cut down to a `w`×`h` picture (the window shrank under it).
fn inside(crop: Bounds, w: u32, h: u32) -> Bounds {
    let w = i32::try_from(w).unwrap_or(i32::MAX);
    let h = i32::try_from(h).unwrap_or(i32::MAX);
    let x = crop.x.clamp(0, w - 1);
    let y = crop.y.clamp(0, h - 1);
    Bounds {
        x,
        y,
        w: crop.w.min(w - x).max(1),
        h: crop.h.min(h - y).max(1),
    }
}
