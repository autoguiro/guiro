//! Frames for screen recording from ScreenCaptureKit's `SCStream` (batch 27
//! task 1, contracts.md §8 `frames`). **Opt-in** (`GUIRO_FRAMES=stream`):
//! it has not run on a Mac with a GPU, and on the one Mac guiro is tested on
//! (a VM without Metal) the window server aborted 28 ms after its first start.
//!
//! Polling `screenshot` costs a window listing and a one-shot capture per
//! frame (measured on that VM, 4 cores: 4.7 fps of 10 asked for the screen,
//! 3.2 for a window, and `act` slowed down by 100–200 ms). A stream is set up
//! once; the window server then pushes a picture whenever the content
//! changes, at most one per `minimumFrameInterval`.
//!
//! On a Mac without a Metal device the window server composites in software
//! and aborts (`CompositorSW`, "transient surface not found": the user is
//! logged out, every app dies; lumepeer ADR 0181 found it for a YUV stream).
//! Batch 27 saw it 28 ms after the first BGRA stream started; two later
//! aborts that day came from other work, so the stream is neither shown nor
//! cleared as the cause. [`open`] refuses such a Mac and the recording polls.
//!
//! The stream is asked for what `screenshot` asks for: BGRA (a Mac without
//! Metal aborts its window server on a YUV stream, ADR 0181), no cursor,
//! sized in points (one pixel per point: the coordinates of AX and `bounds`,
//! so the marks fit on Retina too). A static screen sends nothing, so the
//! recorder's own clock ([`guiro_core::Ticker`]) takes the newest picture on
//! each tick and gives the last one again when nothing came.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchQueueAttr, DispatchRetained};
use guiro_core::{Bounds, Error, Frame, FrameSource, Image, Result, Ticker, marks};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{AnyThread, DefinedClass, define_class, msg_send};
use objc2_core_foundation::CGSize;
use objc2_core_media::{CMSampleBuffer, CMTime};
use objc2_core_video::{
    CVPixelBuffer, CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow,
    CVPixelBufferGetHeight, CVPixelBufferGetPixelFormatType, CVPixelBufferGetWidth,
    CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
};
use objc2_foundation::{NSError, NSObject, NSObjectProtocol};
use objc2_screen_capture_kit::{
    SCStream, SCStreamConfiguration, SCStreamOutput, SCStreamOutputType,
};

use crate::capture::{self, Handoff};

/// How long the stream may take to give its first picture.
const FIRST_FRAME: Duration = Duration::from_secs(3);

/// How often a window stream looks whether its window is still there and
/// still the size the stream was set up for.
const WATCH_EVERY: Duration = Duration::from_secs(1);

/// What to capture.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Target {
    /// The main display.
    Screen,
    /// A window (`CGWindowID`); `crop` (in the window's points) cuts one
    /// element out of it.
    Window { id: u64, crop: Option<Bounds> },
}

/// What the output object receives on ScreenCaptureKit's queue and the
/// recorder's thread takes: the newest picture and when it came.
#[derive(Default)]
struct Slot {
    newest: Mutex<Option<(Image, u64)>>,
    /// Why a picture could not be read, once.
    broken: Mutex<Option<String>>,
    /// Set once any picture was read.
    seen: AtomicBool,
}

impl Slot {
    fn deliver(&self, sample: &CMSampleBuffer) {
        // SAFETY: plain getters of a live sample buffer.
        let buffer = unsafe {
            if !sample.data_is_ready() {
                return;
            }
            // An idle or blank frame has no picture: skipped.
            let Some(buffer) = sample.image_buffer() else {
                return;
            };
            buffer
        };
        match read(&buffer) {
            Ok(image) => {
                if let Ok(mut newest) = self.newest.lock() {
                    *newest = Some((image, marks::now_ms()));
                }
                self.seen.store(true, Ordering::Release);
            }
            Err(err) => {
                if let Ok(mut broken) = self.broken.lock() {
                    *broken = Some(err.message);
                }
            }
        }
    }
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements and `Output` has no
    // `Drop`.
    #[unsafe(super(NSObject))]
    #[name = "GuiroStreamOutput"]
    #[ivars = Arc<Slot>]
    struct Output;

    unsafe impl NSObjectProtocol for Output {}

    unsafe impl SCStreamOutput for Output {
        #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
        #[allow(non_snake_case)]
        fn stream_didOutputSampleBuffer_ofType(
            &self,
            _stream: &SCStream,
            sample_buffer: &CMSampleBuffer,
            r#type: SCStreamOutputType,
        ) {
            if r#type == SCStreamOutputType::Screen {
                self.ivars().deliver(sample_buffer);
            }
        }
    }
);

/// A BGRA pixel buffer as an RGBA picture, rows without padding.
fn read(buffer: &CVPixelBuffer) -> Result<Image> {
    if CVPixelBufferGetPixelFormatType(buffer) != capture::PIXEL_FORMAT_BGRA {
        return Err(Error::unsupported(
            "ScreenCaptureKit sent a non-BGRA picture",
        ));
    }
    let width = CVPixelBufferGetWidth(buffer);
    let height = CVPixelBufferGetHeight(buffer);
    if width == 0 || height == 0 {
        return Err(Error::unsupported("the captured area is empty"));
    }
    let flags = CVPixelBufferLockFlags::ReadOnly;
    // SAFETY: the buffer is alive; it is locked for the reads below and
    // unlocked after them.
    if unsafe { CVPixelBufferLockBaseAddress(buffer, flags) } != 0 {
        return Err(Error::internal("cannot lock the captured picture"));
    }
    let base = CVPixelBufferGetBaseAddress(buffer).cast::<u8>();
    let pitch = CVPixelBufferGetBytesPerRow(buffer);
    let row = width * 4;
    let image = if base.is_null() || pitch < row {
        Err(Error::internal("the captured picture has no pixels"))
    } else {
        let mut rgba = Vec::with_capacity(row * height);
        for y in 0..height {
            // SAFETY: `height` rows of `pitch` bytes lie behind `base`
            // while the buffer is locked; `row <= pitch`.
            let line = unsafe { std::slice::from_raw_parts(base.add(y * pitch), row) };
            rgba.extend_from_slice(line);
        }
        // BGRA → RGBA, opaque.
        for pixel in rgba.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
            pixel[3] = 255;
        }
        match (u32::try_from(width), u32::try_from(height)) {
            (Ok(width), Ok(height)) => Image::new(width, height, rgba),
            _ => Err(Error::internal("the captured picture is too large")),
        }
    };
    // SAFETY: locked above.
    unsafe { CVPixelBufferUnlockBaseAddress(buffer, flags) };
    image
}

/// The stream's configuration: the capture's, a frame at most every
/// `1/fps` s, a short queue (a held picture starves the stream). The size
/// is the source's own, so nothing is scaled (a scaling pass is one more
/// surface for a software compositor).
fn configure(size: CGSize, fps: i32) -> Retained<SCStreamConfiguration> {
    let config = capture::configuration(size);
    // SAFETY: set before the configuration is used.
    unsafe {
        config.setScalesToFit(false);
        config.setMinimumFrameInterval(CMTime::new(1, fps));
        config.setQueueDepth(3);
    }
    config
}

#[link(name = "Metal", kind = "framework")]
unsafe extern "C" {
    /// A retained `id<MTLDevice>`, or null on a Mac without Metal.
    fn MTLCreateSystemDefaultDevice() -> *mut std::ffi::c_void;
}

/// Whether this Mac has a Metal device: without one its window server
/// composites in software and has aborted under captures. Asked once; the
/// device is kept (the process is short-lived).
fn has_metal() -> bool {
    static METAL: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *METAL.get_or_init(|| {
        // SAFETY: a plain call; the returned device is never used.
        !unsafe { MTLCreateSystemDefaultDevice() }.is_null()
    })
}

/// The ScreenCaptureKit objects; they are used by one thread at a time.
struct Inner {
    stream: Retained<SCStream>,
    output: Retained<Output>,
    _queue: DispatchRetained<DispatchQueue>,
    slot: Arc<Slot>,
    target: Target,
    fps: i32,
    /// The size the stream delivers, in points.
    size: (i32, i32),
    watched: Instant,
    last: Option<Image>,
}

impl Inner {
    fn output(&self) -> &ProtocolObject<dyn SCStreamOutput> {
        ProtocolObject::from_ref(&*self.output)
    }

    /// Looks whether the window is still on screen and still the size the
    /// stream was set up for; a new size gets a new configuration.
    fn watch(&mut self) -> Result<()> {
        let Target::Window { id, .. } = self.target else {
            return Ok(());
        };
        if self.watched.elapsed() < WATCH_EVERY {
            return Ok(());
        }
        self.watched = Instant::now();
        let window = capture::top_windows()
            .into_iter()
            .find(|window| window.id == id)
            .ok_or_else(|| Error::stale(format!("window {id} is not on screen any more")))?;
        let now = (window.rect.w, window.rect.h);
        if now != self.size && now.0 > 0 && now.1 > 0 {
            let config = configure(CGSize::new(f64::from(now.0), f64::from(now.1)), self.fps);
            // SAFETY: the configuration lives across the call; no answer
            // is awaited, the next pictures come in the new size.
            unsafe {
                self.stream
                    .updateConfiguration_completionHandler(&config, None);
            }
            self.size = now;
        }
        Ok(())
    }

    fn close(&mut self) {
        let (tx, rx) = mpsc::sync_channel::<()>(1);
        let handler = RcBlock::new(move |_error: *mut NSError| {
            let _ = tx.try_send(());
        });
        // SAFETY: the framework retains the handler until it is called.
        unsafe { self.stream.stopCaptureWithCompletionHandler(Some(&handler)) };
        let _ = rx.recv_timeout(Duration::from_secs(3));
        // SAFETY: the output was added in `open`.
        let _ = unsafe {
            self.stream
                .removeStreamOutput_type_error(self.output(), SCStreamOutputType::Screen)
        };
    }
}

/// The recorder's end of a capture ([`FrameSource`]).
pub(crate) struct Stream {
    ticker: Ticker,
    inner: Handoff<Inner>,
}

/// A running stream of `target` at `fps`.
///
/// # Errors
/// `permission_denied` without Screen Recording; `unsupported` on a Mac
/// without Metal; `unsupported` or `internal` when the stream does not start
/// or gives no picture within 3 s (the caller then polls).
pub(crate) fn open(target: Target, fps: u32) -> Result<Stream> {
    if !has_metal() {
        return Err(Error::unsupported(
            "this Mac has no Metal device: its software window server has aborted \
             under ScreenCaptureKit captures",
        ));
    }
    let content = capture::shareable()?;
    let subject = match target {
        Target::Screen => capture::screen_subject(&content)?,
        Target::Window { id, .. } => capture::window_subject(&content, id)?,
    };
    let fps_i = i32::try_from(fps.clamp(1, 60)).unwrap_or(10);
    let config = configure(subject.size, fps_i);
    let slot = Arc::new(Slot::default());
    let output: Retained<Output> = {
        let this = Output::alloc().set_ivars(Arc::clone(&slot));
        // SAFETY: `init` of NSObject.
        unsafe { msg_send![super(this), init] }
    };
    let queue = DispatchQueue::new("dev.guiro.screen-stream", DispatchQueueAttr::SERIAL);
    // SAFETY: the filter and the configuration live across the call; no
    // delegate: a stream that stops is noticed by the missing window.
    let stream = unsafe {
        SCStream::initWithFilter_configuration_delegate(
            SCStream::alloc(),
            &subject.filter,
            &config,
            None,
        )
    };
    let mut inner = Inner {
        stream,
        output,
        _queue: queue,
        slot: Arc::clone(&slot),
        target,
        fps: fps_i,
        #[allow(clippy::cast_possible_truncation)]
        size: (
            subject.size.width.round() as i32,
            subject.size.height.round() as i32,
        ),
        watched: Instant::now(),
        last: None,
    };
    // SAFETY: the output and the queue live as long as the stream (`Inner`).
    unsafe {
        inner.stream.addStreamOutput_type_sampleHandlerQueue_error(
            inner.output(),
            SCStreamOutputType::Screen,
            Some(&inner._queue),
        )
    }
    .map_err(|err| capture::sc_error("adding the stream output", &err))?;
    let (tx, rx) = mpsc::sync_channel::<Handoff<Option<Retained<NSError>>>>(1);
    let handler = RcBlock::new(move |error: *mut NSError| {
        // SAFETY: the framework passes a live error or null.
        let _ = tx.try_send(Handoff(unsafe { Retained::retain(error) }));
    });
    // SAFETY: the framework retains the handler until it is called.
    unsafe {
        inner
            .stream
            .startCaptureWithCompletionHandler(Some(&handler))
    };
    match rx.recv_timeout(Duration::from_secs(10)) {
        Ok(Handoff(None)) => {}
        Ok(Handoff(Some(error))) => {
            return Err(capture::sc_error("starting the capture stream", &error));
        }
        Err(_) => {
            return Err(Error::internal(
                "ScreenCaptureKit did not start the stream in time",
            ));
        }
    }
    let until = Instant::now() + FIRST_FRAME;
    while !slot.seen.load(Ordering::Acquire) {
        if Instant::now() >= until {
            inner.close();
            return Err(Error::unsupported(
                "ScreenCaptureKit's stream gave no picture within 3 s",
            ));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(Stream {
        ticker: Ticker::new(fps),
        inner: Handoff(inner),
    })
}

impl FrameSource for Stream {
    fn next_frame(&mut self) -> Result<Frame> {
        self.ticker.wait();
        let before = marks::now_ms();
        let inner = &mut self.inner.0;
        inner.watch()?;
        let mut arrived = None;
        if let Ok(mut newest) = inner.slot.newest.lock()
            && let Some((image, at)) = newest.take()
        {
            inner.last = Some(image);
            arrived = Some(at);
        }
        if let Ok(mut broken) = inner.slot.broken.lock()
            && let Some(message) = broken.take()
            && inner.last.is_none()
        {
            return Err(Error::internal(message));
        }
        let image = inner
            .last
            .clone()
            .ok_or_else(|| Error::internal("no picture yet"))?;
        let image = match inner.target {
            Target::Window {
                crop: Some(crop), ..
            } => image.crop(inside(crop, image.width, image.height))?,
            _ => image,
        };
        let now = marks::now_ms();
        // A new picture is stamped when it came; the last one again is
        // still true now.
        let t = arrived.map_or(before + now.saturating_sub(before) / 2, |at| at.min(now));
        Ok(Frame {
            image,
            t,
            origin: None,
        })
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.inner.0.close();
    }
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
