//! One frame of a PipeWire video stream — the ScreenCast portal's monitor —
//! with libpipewire loaded by `dlopen` at the first call (D18: the binary
//! links glibc only; without the library the rest of hangui works and this
//! answers `unsupported` with a `fix`).
//!
//! Only the handful of calls one frame needs are bound: a thread loop, a
//! context on the portal's fd, an input stream that accepts raw 8-bit RGB
//! formats in shared memory (no DMA-BUF modifiers are offered, so the
//! compositor falls back to memfd buffers), and `process` copying the first
//! buffer that has data. The SPA POD for the format is built by hand: it is
//! a few dozen bytes of a stable, documented binary layout.

use std::ffi::{CStr, c_char, c_int, c_void};
use std::os::fd::{IntoRawFd, OwnedFd};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use hangui_core::{Error, Image, Result};
use libloading::Library;

const LIBRARY: &str = "libpipewire-0.3.so.0";

// SPA type ids (spa/utils/type.h) and format keys (spa/param/format.h).
const SPA_TYPE_ID: u32 = 3;
const SPA_TYPE_INT: u32 = 4;
const SPA_TYPE_RECTANGLE: u32 = 10;
const SPA_TYPE_FRACTION: u32 = 11;
const SPA_TYPE_OBJECT: u32 = 15;
const SPA_TYPE_CHOICE: u32 = 19;
const SPA_TYPE_OBJECT_FORMAT: u32 = 0x40003;
const SPA_PARAM_ENUM_FORMAT: u32 = 3;
const SPA_PARAM_FORMAT: u32 = 4;
const SPA_FORMAT_MEDIA_TYPE: u32 = 1;
const SPA_FORMAT_MEDIA_SUBTYPE: u32 = 2;
const SPA_FORMAT_VIDEO_FORMAT: u32 = 0x20001;
const SPA_FORMAT_VIDEO_SIZE: u32 = 0x20003;
const SPA_FORMAT_VIDEO_FRAMERATE: u32 = 0x20004;
const SPA_MEDIA_TYPE_VIDEO: u32 = 2;
const SPA_MEDIA_SUBTYPE_RAW: u32 = 1;
const SPA_CHOICE_RANGE: u32 = 1;
const SPA_CHOICE_ENUM: u32 = 3;

// spa/param/video/raw.h
const FORMAT_RGBX: u32 = 7;
const FORMAT_BGRX: u32 = 8;
const FORMAT_XRGB: u32 = 9;
const FORMAT_XBGR: u32 = 10;
const FORMAT_RGBA: u32 = 11;
const FORMAT_BGRA: u32 = 12;
const FORMAT_ARGB: u32 = 13;
const FORMAT_ABGR: u32 = 14;
const FORMAT_RGB: u32 = 15;
const FORMAT_BGR: u32 = 16;

const PW_DIRECTION_INPUT: c_int = 0;
const PW_STREAM_FLAG_AUTOCONNECT: c_int = 1 << 0;
const PW_STREAM_FLAG_MAP_BUFFERS: c_int = 1 << 2;
const PW_STREAM_STATE_ERROR: c_int = -1;
const PW_VERSION_STREAM_EVENTS: u32 = 2;
const PW_ID_ANY: u32 = 0xffff_ffff;

#[repr(C)]
struct SpaPod {
    size: u32,
    kind: u32,
}

#[repr(C)]
struct SpaChunk {
    offset: u32,
    size: u32,
    stride: i32,
    flags: i32,
}

#[repr(C)]
struct SpaData {
    kind: u32,
    flags: u32,
    fd: i64,
    mapoffset: u32,
    maxsize: u32,
    data: *mut c_void,
    chunk: *mut SpaChunk,
}

#[repr(C)]
struct SpaBuffer {
    n_metas: u32,
    n_datas: u32,
    metas: *mut c_void,
    datas: *mut SpaData,
}

#[repr(C)]
struct PwBuffer {
    buffer: *mut SpaBuffer,
    user_data: *mut c_void,
    size: u64,
}

/// `struct spa_hook`: list link, callbacks, `removed`, `priv` — six
/// pointers, owned by PipeWire once added; zeroed before use.
#[repr(C)]
struct SpaHook {
    words: [usize; 6],
}

type Callback = Option<unsafe extern "C" fn(*mut c_void)>;

/// `struct pw_stream_events`, version 2.
#[repr(C)]
struct StreamEvents {
    version: u32,
    destroy: Callback,
    state_changed: Option<unsafe extern "C" fn(*mut c_void, c_int, c_int, *const c_char)>,
    control_info: Option<unsafe extern "C" fn(*mut c_void, u32, *const c_void)>,
    io_changed: Option<unsafe extern "C" fn(*mut c_void, u32, *mut c_void, u32)>,
    param_changed: Option<unsafe extern "C" fn(*mut c_void, u32, *const SpaPod)>,
    add_buffer: Option<unsafe extern "C" fn(*mut c_void, *mut PwBuffer)>,
    remove_buffer: Option<unsafe extern "C" fn(*mut c_void, *mut PwBuffer)>,
    process: Callback,
    drained: Callback,
    command: Option<unsafe extern "C" fn(*mut c_void, *const c_void)>,
    trigger_done: Callback,
}

/// The libpipewire functions this module calls.
struct Api {
    _library: Library,
    init: unsafe extern "C" fn(*mut c_int, *mut *mut *mut c_char),
    thread_loop_new: unsafe extern "C" fn(*const c_char, *const c_void) -> *mut c_void,
    thread_loop_get_loop: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
    thread_loop_start: unsafe extern "C" fn(*mut c_void) -> c_int,
    thread_loop_stop: unsafe extern "C" fn(*mut c_void),
    thread_loop_lock: unsafe extern "C" fn(*mut c_void),
    thread_loop_unlock: unsafe extern "C" fn(*mut c_void),
    thread_loop_signal: unsafe extern "C" fn(*mut c_void, bool),
    thread_loop_timed_wait: unsafe extern "C" fn(*mut c_void, c_int) -> c_int,
    thread_loop_destroy: unsafe extern "C" fn(*mut c_void),
    context_new: unsafe extern "C" fn(*mut c_void, *mut c_void, usize) -> *mut c_void,
    context_connect: unsafe extern "C" fn(*mut c_void, *mut c_void, usize) -> *mut c_void,
    context_connect_fd: unsafe extern "C" fn(*mut c_void, c_int, *mut c_void, usize) -> *mut c_void,
    context_destroy: unsafe extern "C" fn(*mut c_void),
    core_disconnect: unsafe extern "C" fn(*mut c_void) -> c_int,
    properties_new_string: unsafe extern "C" fn(*const c_char) -> *mut c_void,
    stream_new: unsafe extern "C" fn(*mut c_void, *const c_char, *mut c_void) -> *mut c_void,
    stream_add_listener:
        unsafe extern "C" fn(*mut c_void, *mut SpaHook, *const StreamEvents, *mut c_void),
    stream_connect:
        unsafe extern "C" fn(*mut c_void, c_int, u32, c_int, *mut *const SpaPod, u32) -> c_int,
    stream_disconnect: unsafe extern "C" fn(*mut c_void) -> c_int,
    stream_destroy: unsafe extern "C" fn(*mut c_void),
    stream_dequeue_buffer: unsafe extern "C" fn(*mut c_void) -> *mut PwBuffer,
    stream_queue_buffer: unsafe extern "C" fn(*mut c_void, *mut PwBuffer) -> c_int,
}

macro_rules! sym {
    ($lib:expr, $name:literal) => {
        // SAFETY: the type on the left is the C prototype of `$name` in
        // pipewire 0.3 (pipewire/*.h); a missing symbol is an error.
        *unsafe { $lib.get(concat!($name, "\0").as_bytes()) }
            .map_err(|err| Error::unsupported(format!("{LIBRARY} has no {}: {err}", $name)))?
    };
}

impl Api {
    fn load() -> Result<Self> {
        // SAFETY: loading a system library runs its constructors, which is
        // what every PipeWire client does.
        let library = unsafe { Library::new(LIBRARY) }.map_err(|err| {
            Error::unsupported(format!("cannot load {LIBRARY}: {err}")).with_fix(
                "screen capture on Wayland goes through PipeWire: install the pipewire \
                 library (`libpipewire-0.3-0`); everything else in hangui works without it",
            )
        })?;
        Ok(Self {
            init: sym!(library, "pw_init"),
            thread_loop_new: sym!(library, "pw_thread_loop_new"),
            thread_loop_get_loop: sym!(library, "pw_thread_loop_get_loop"),
            thread_loop_start: sym!(library, "pw_thread_loop_start"),
            thread_loop_stop: sym!(library, "pw_thread_loop_stop"),
            thread_loop_lock: sym!(library, "pw_thread_loop_lock"),
            thread_loop_unlock: sym!(library, "pw_thread_loop_unlock"),
            thread_loop_signal: sym!(library, "pw_thread_loop_signal"),
            thread_loop_timed_wait: sym!(library, "pw_thread_loop_timed_wait"),
            thread_loop_destroy: sym!(library, "pw_thread_loop_destroy"),
            context_new: sym!(library, "pw_context_new"),
            context_connect: sym!(library, "pw_context_connect"),
            context_connect_fd: sym!(library, "pw_context_connect_fd"),
            context_destroy: sym!(library, "pw_context_destroy"),
            core_disconnect: sym!(library, "pw_core_disconnect"),
            properties_new_string: sym!(library, "pw_properties_new_string"),
            stream_new: sym!(library, "pw_stream_new"),
            stream_add_listener: sym!(library, "pw_stream_add_listener"),
            stream_connect: sym!(library, "pw_stream_connect"),
            stream_disconnect: sym!(library, "pw_stream_disconnect"),
            stream_destroy: sym!(library, "pw_stream_destroy"),
            stream_dequeue_buffer: sym!(library, "pw_stream_dequeue_buffer"),
            stream_queue_buffer: sym!(library, "pw_stream_queue_buffer"),
            _library: library,
        })
    }
}

fn api() -> Result<&'static Api> {
    static API: OnceLock<std::result::Result<Api, Error>> = OnceLock::new();
    API.get_or_init(|| {
        let api = Api::load()?;
        // SAFETY: `pw_init` accepts null argc/argv and may be called more
        // than once.
        unsafe { (api.init)(std::ptr::null_mut(), std::ptr::null_mut()) };
        Ok(api)
    })
    .as_ref()
    .map_err(Clone::clone)
}

/// Whether libpipewire can be loaded, for `doctor`.
pub(crate) fn available() -> std::result::Result<(), String> {
    api().map(|_| ()).map_err(|err| err.message)
}

/// The negotiated format, read from `param_changed`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Format {
    pub(crate) video: u32,
    pub(crate) width: u32,
    pub(crate) height: u32,
}

#[derive(Default)]
struct Shared {
    format: Format,
    frame: Option<Image>,
    error: Option<String>,
}

/// What the callbacks see: the loop to wake, the stream to dequeue from and
/// the state they fill in.
struct Context {
    api: &'static Api,
    thread_loop: *mut c_void,
    stream: *mut c_void,
    shared: Mutex<Shared>,
}

/// Waits for the first frame of node `node` on the PipeWire remote `fd` (the
/// portal's `OpenPipeWireRemote`), or on the user's own PipeWire daemon when
/// `fd` is `None` (tests).
pub(crate) fn grab(fd: Option<OwnedFd>, node: u32, timeout: Duration) -> Result<Image> {
    let api = api()?;
    // SAFETY: every pointer below comes from libpipewire and is used only
    // between its constructor and destructor; callbacks run on the loop
    // thread with the loop lock held, and this thread touches the stream
    // only while holding the same lock.
    unsafe {
        let thread_loop = (api.thread_loop_new)(c"hangui-capture".as_ptr(), std::ptr::null());
        if thread_loop.is_null() {
            return Err(Error::internal("pw_thread_loop_new failed"));
        }
        let context = (api.context_new)(
            (api.thread_loop_get_loop)(thread_loop),
            std::ptr::null_mut(),
            0,
        );
        if context.is_null() {
            (api.thread_loop_destroy)(thread_loop);
            return Err(Error::internal("pw_context_new failed"));
        }
        if (api.thread_loop_start)(thread_loop) < 0 {
            (api.context_destroy)(context);
            (api.thread_loop_destroy)(thread_loop);
            return Err(Error::internal("pw_thread_loop_start failed"));
        }
        (api.thread_loop_lock)(thread_loop);
        let result = run(api, thread_loop, context, fd, node, timeout);
        (api.thread_loop_unlock)(thread_loop);
        (api.thread_loop_stop)(thread_loop);
        (api.context_destroy)(context);
        (api.thread_loop_destroy)(thread_loop);
        result
    }
}

/// The part of [`grab`] that runs with the loop lock held.
unsafe fn run(
    api: &'static Api,
    thread_loop: *mut c_void,
    context: *mut c_void,
    fd: Option<OwnedFd>,
    node: u32,
    timeout: Duration,
) -> Result<Image> {
    // SAFETY: see `grab`.
    unsafe {
        let core = match fd {
            // `pw_context_connect_fd` owns the fd from here on.
            Some(fd) => {
                (api.context_connect_fd)(context, fd.into_raw_fd(), std::ptr::null_mut(), 0)
            }
            None => (api.context_connect)(context, std::ptr::null_mut(), 0),
        };
        if core.is_null() {
            return Err(Error::unsupported(
                "cannot connect to PipeWire: the portal's remote refused the connection",
            ));
        }
        let props = (api.properties_new_string)(
            c"media.type=Video media.category=Capture media.role=Screen".as_ptr(),
        );
        let stream = (api.stream_new)(core, c"hangui-screenshot".as_ptr(), props);
        if stream.is_null() {
            (api.core_disconnect)(core);
            return Err(Error::internal("pw_stream_new failed"));
        }
        let state = Box::new(Context {
            api,
            thread_loop,
            stream,
            shared: Mutex::new(Shared::default()),
        });
        let state_ptr = std::ptr::from_ref(state.as_ref())
            .cast_mut()
            .cast::<c_void>();
        let events = Box::new(StreamEvents {
            version: PW_VERSION_STREAM_EVENTS,
            destroy: None,
            state_changed: Some(on_state_changed),
            control_info: None,
            io_changed: None,
            param_changed: Some(on_param_changed),
            add_buffer: None,
            remove_buffer: None,
            process: Some(on_process),
            drained: None,
            command: None,
            trigger_done: None,
        });
        let mut hook = Box::new(SpaHook { words: [0; 6] });
        (api.stream_add_listener)(stream, hook.as_mut(), events.as_ref(), state_ptr);

        let pod = enum_format_pod();
        let mut params = [pod.as_ptr().cast::<SpaPod>()];
        let target = if node == 0 { PW_ID_ANY } else { node };
        let connected = (api.stream_connect)(
            stream,
            PW_DIRECTION_INPUT,
            target,
            PW_STREAM_FLAG_AUTOCONNECT | PW_STREAM_FLAG_MAP_BUFFERS,
            params.as_mut_ptr(),
            1,
        );

        let result = if connected < 0 {
            Err(Error::internal(format!(
                "pw_stream_connect failed ({connected})"
            )))
        } else {
            wait(api, thread_loop, &state, timeout)
        };

        (api.stream_disconnect)(stream);
        (api.stream_destroy)(stream);
        (api.core_disconnect)(core);
        drop(hook);
        drop(events);
        drop(state);
        result
    }
}

/// Waits on the loop until `process` delivered a frame, the stream failed,
/// or `timeout` passed.
unsafe fn wait(
    api: &Api,
    thread_loop: *mut c_void,
    state: &Context,
    timeout: Duration,
) -> Result<Image> {
    let deadline = Instant::now() + timeout;
    loop {
        {
            let mut shared = state
                .shared
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(frame) = shared.frame.take() {
                return Ok(frame);
            }
            if let Some(error) = shared.error.take() {
                return Err(Error::unsupported(format!(
                    "the PipeWire stream failed: {error}"
                )));
            }
        }
        if Instant::now() >= deadline {
            return Err(Error::new(
                hangui_core::ErrorCode::Timeout,
                format!(
                    "no frame from the screen-cast stream in {} ms",
                    timeout.as_millis()
                ),
            ));
        }
        // SAFETY: called with the loop lock held, as the API requires.
        unsafe { (api.thread_loop_timed_wait)(thread_loop, 1) };
    }
}

unsafe extern "C" fn on_state_changed(
    data: *mut c_void,
    _old: c_int,
    new: c_int,
    error: *const c_char,
) {
    // SAFETY: `data` is the `Context` registered with the listener, alive
    // until the stream is destroyed.
    let state = unsafe { &*data.cast::<Context>() };
    if new == PW_STREAM_STATE_ERROR {
        let text = if error.is_null() {
            "unknown error".to_owned()
        } else {
            // SAFETY: PipeWire passes a NUL-terminated message.
            unsafe { CStr::from_ptr(error) }
                .to_string_lossy()
                .into_owned()
        };
        if let Ok(mut shared) = state.shared.lock() {
            shared.error = Some(text);
        }
        // SAFETY: callbacks run on the loop thread with the lock held.
        unsafe { (state.api.thread_loop_signal)(state.thread_loop, false) };
    }
}

unsafe extern "C" fn on_param_changed(data: *mut c_void, id: u32, param: *const SpaPod) {
    if id != SPA_PARAM_FORMAT || param.is_null() {
        return;
    }
    // SAFETY: as in `on_state_changed`; `param` points at a whole POD of
    // `size + 8` bytes.
    let state = unsafe { &*data.cast::<Context>() };
    let bytes = unsafe {
        let size = (*param).size as usize + 8;
        std::slice::from_raw_parts(param.cast::<u8>(), size)
    };
    if let Some(format) = parse_format(bytes)
        && let Ok(mut shared) = state.shared.lock()
    {
        shared.format = format;
    }
}

unsafe extern "C" fn on_process(data: *mut c_void) {
    // SAFETY: as in `on_state_changed`; the buffer is ours between dequeue
    // and queue, and its `data` is mapped (`MAP_BUFFERS`).
    let state = unsafe { &*data.cast::<Context>() };
    let buffer = unsafe { (state.api.stream_dequeue_buffer)(state.stream) };
    if buffer.is_null() {
        return;
    }
    let frame = unsafe { read_buffer(buffer, &state.shared) };
    unsafe { (state.api.stream_queue_buffer)(state.stream, buffer) };
    if let Some(result) = frame
        && let Ok(mut shared) = state.shared.lock()
        && shared.frame.is_none()
    {
        match result {
            Ok(image) => shared.frame = Some(image),
            Err(error) => shared.error = Some(error),
        }
        // SAFETY: on the loop thread with the lock held.
        unsafe { (state.api.thread_loop_signal)(state.thread_loop, false) };
    }
}

/// The frame in a dequeued buffer, `None` for an empty one (compositors send
/// a few before the first picture).
unsafe fn read_buffer(
    buffer: *mut PwBuffer,
    shared: &Mutex<Shared>,
) -> Option<std::result::Result<Image, String>> {
    // SAFETY: see `on_process`.
    unsafe {
        let spa = (*buffer).buffer;
        if spa.is_null() || (*spa).n_datas == 0 || (*spa).datas.is_null() {
            return None;
        }
        let first = &*(*spa).datas;
        if first.chunk.is_null() || (*first.chunk).size == 0 {
            return None;
        }
        if first.data.is_null() {
            return Some(Err(
                "the compositor sent GPU (DMA-BUF) buffers that cannot be mapped".to_owned(),
            ));
        }
        let format = shared.lock().ok()?.format;
        let chunk = &*first.chunk;
        let start = first
            .data
            .cast::<u8>()
            .add(chunk.offset as usize % first.maxsize.max(1) as usize);
        let bytes = std::slice::from_raw_parts(start, chunk.size as usize);
        let stride = usize::try_from(chunk.stride).ok().filter(|s| *s > 0);
        Some(convert(bytes, format, stride))
    }
}

/// Raw video to RGBA.
pub(crate) fn convert(
    bytes: &[u8],
    format: Format,
    stride: Option<usize>,
) -> std::result::Result<Image, String> {
    // (bytes per pixel, index of R, G, B)
    let (bpp, r, g, b) = match format.video {
        FORMAT_RGBX | FORMAT_RGBA => (4, 0, 1, 2),
        FORMAT_BGRX | FORMAT_BGRA => (4, 2, 1, 0),
        FORMAT_XRGB | FORMAT_ARGB => (4, 1, 2, 3),
        FORMAT_XBGR | FORMAT_ABGR => (4, 3, 2, 1),
        FORMAT_RGB => (3, 0, 1, 2),
        FORMAT_BGR => (3, 2, 1, 0),
        other => return Err(format!("video format {other} was not negotiated")),
    };
    let width = format.width as usize;
    let height = format.height as usize;
    if width == 0 || height == 0 {
        return Err("the stream announced no picture size".to_owned());
    }
    let stride = stride.unwrap_or(width * bpp);
    if stride < width * bpp || bytes.len() < stride * (height - 1) + width * bpp {
        return Err(format!(
            "a {width}x{height} frame does not fit {} bytes (stride {stride})",
            bytes.len()
        ));
    }
    let mut rgba = Vec::with_capacity(width * height * 4);
    for row in 0..height {
        let line = &bytes[row * stride..row * stride + width * bpp];
        for px in line.chunks_exact(bpp) {
            rgba.extend_from_slice(&[px[r], px[g], px[b], 255]);
        }
    }
    Image::new(format.width, format.height, rgba).map_err(|err| err.message)
}

/// The `EnumFormat` POD: video/raw, any of the RGB formats [`convert`]
/// reads, any size, any frame rate.
pub(crate) fn enum_format_pod() -> Vec<u64> {
    let mut body: Vec<u8> = Vec::new();
    push_u32(&mut body, SPA_TYPE_OBJECT_FORMAT);
    push_u32(&mut body, SPA_PARAM_ENUM_FORMAT);
    prop_id(&mut body, SPA_FORMAT_MEDIA_TYPE, SPA_MEDIA_TYPE_VIDEO);
    prop_id(&mut body, SPA_FORMAT_MEDIA_SUBTYPE, SPA_MEDIA_SUBTYPE_RAW);
    let formats = [
        FORMAT_BGRX,
        FORMAT_BGRX,
        FORMAT_BGRA,
        FORMAT_RGBX,
        FORMAT_RGBA,
        FORMAT_XRGB,
        FORMAT_XBGR,
        FORMAT_ARGB,
        FORMAT_ABGR,
        FORMAT_RGB,
        FORMAT_BGR,
    ];
    let values: Vec<u8> = formats.iter().flat_map(|f| f.to_ne_bytes()).collect();
    prop_choice(
        &mut body,
        SPA_FORMAT_VIDEO_FORMAT,
        SPA_CHOICE_ENUM,
        SPA_TYPE_ID,
        4,
        &values,
    );
    let sizes: Vec<u8> = [(1920u32, 1080u32), (1, 1), (16384, 16384)]
        .iter()
        .flat_map(|(w, h)| [w.to_ne_bytes(), h.to_ne_bytes()].concat())
        .collect();
    prop_choice(
        &mut body,
        SPA_FORMAT_VIDEO_SIZE,
        SPA_CHOICE_RANGE,
        SPA_TYPE_RECTANGLE,
        8,
        &sizes,
    );
    let rates: Vec<u8> = [(30u32, 1u32), (0, 1), (1000, 1)]
        .iter()
        .flat_map(|(n, d)| [n.to_ne_bytes(), d.to_ne_bytes()].concat())
        .collect();
    prop_choice(
        &mut body,
        SPA_FORMAT_VIDEO_FRAMERATE,
        SPA_CHOICE_RANGE,
        SPA_TYPE_FRACTION,
        8,
        &rates,
    );
    let mut pod = Vec::new();
    push_u32(&mut pod, u32::try_from(body.len()).unwrap_or(0));
    push_u32(&mut pod, SPA_TYPE_OBJECT);
    pod.extend_from_slice(&body);
    // u64 storage: a POD must be 8-byte aligned.
    pod.chunks(8)
        .map(|chunk| {
            let mut word = [0u8; 8];
            word[..chunk.len()].copy_from_slice(chunk);
            u64::from_ne_bytes(word)
        })
        .collect()
}

fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_ne_bytes());
}

fn pad8(out: &mut Vec<u8>) {
    while !out.len().is_multiple_of(8) {
        out.push(0);
    }
}

fn prop_id(out: &mut Vec<u8>, key: u32, value: u32) {
    push_u32(out, key);
    push_u32(out, 0); // flags
    push_u32(out, 4);
    push_u32(out, SPA_TYPE_ID);
    push_u32(out, value);
    pad8(out);
}

/// `{key, flags, Choice{kind, flags, child{size, type}, values…}}`; the first
/// value is the default.
fn prop_choice(out: &mut Vec<u8>, key: u32, kind: u32, child: u32, size: u32, values: &[u8]) {
    push_u32(out, key);
    push_u32(out, 0);
    push_u32(out, 16 + u32::try_from(values.len()).unwrap_or(0));
    push_u32(out, SPA_TYPE_CHOICE);
    push_u32(out, kind);
    push_u32(out, 0);
    push_u32(out, size);
    push_u32(out, child);
    out.extend_from_slice(values);
    pad8(out);
}

fn read_u32(bytes: &[u8], at: usize) -> Option<u32> {
    let word = bytes.get(at..at + 4)?;
    Some(u32::from_ne_bytes([word[0], word[1], word[2], word[3]]))
}

/// Video format and size of a negotiated `Format` object. A value may come
/// wrapped in a `Choice` of kind `None`; its first value is the value.
pub(crate) fn parse_format(pod: &[u8]) -> Option<Format> {
    let size = read_u32(pod, 0)? as usize;
    if read_u32(pod, 4)? != SPA_TYPE_OBJECT || pod.len() < size + 8 {
        return None;
    }
    let end = size + 8;
    let mut at = 16; // header + object type + id
    let mut format = Format::default();
    while at + 16 <= end {
        let key = read_u32(pod, at)?;
        let value_size = read_u32(pod, at + 8)? as usize;
        let mut kind = read_u32(pod, at + 12)?;
        let mut value_at = at + 16;
        if kind == SPA_TYPE_CHOICE {
            kind = read_u32(pod, at + 28)?;
            value_at = at + 32;
        }
        match (key, kind) {
            (SPA_FORMAT_VIDEO_FORMAT, SPA_TYPE_ID | SPA_TYPE_INT) => {
                format.video = read_u32(pod, value_at)?;
            }
            (SPA_FORMAT_VIDEO_SIZE, SPA_TYPE_RECTANGLE) => {
                format.width = read_u32(pod, value_at)?;
                format.height = read_u32(pod, value_at + 4)?;
            }
            _ => {}
        }
        at += 16 + value_size.div_ceil(8) * 8;
    }
    Some(format)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(pod: &[u64]) -> Vec<u8> {
        pod.iter().flat_map(|word| word.to_ne_bytes()).collect()
    }

    #[test]
    fn the_enum_format_pod_is_a_well_formed_object() {
        let pod = bytes(&enum_format_pod());
        let size = read_u32(&pod, 0).unwrap() as usize;
        assert_eq!(size + 8, pod.len());
        assert_eq!(pod.len() % 8, 0);
        assert_eq!(read_u32(&pod, 4), Some(SPA_TYPE_OBJECT));
        assert_eq!(read_u32(&pod, 8), Some(SPA_TYPE_OBJECT_FORMAT));
        // The same walker that reads a negotiated format finds the defaults.
        let format = parse_format(&pod).unwrap();
        assert_eq!(format.video, FORMAT_BGRX);
        assert_eq!((format.width, format.height), (1920, 1080));
    }

    /// Live: one frame from a PipeWire video source of the user's daemon,
    /// e.g. `gst-launch-1.0 videotestsrc ! pipewiresink mode=provide
    /// stream-properties="p,media.class=Video/Source"`, then
    /// `HANGUI_TEST_PW_NODE=<id> cargo test -p hangui-linux -- --ignored`.
    #[test]
    #[ignore = "needs a running PipeWire video source (HANGUI_TEST_PW_NODE)"]
    fn grabs_a_frame_from_a_live_node() {
        let node: u32 = std::env::var("HANGUI_TEST_PW_NODE")
            .expect("HANGUI_TEST_PW_NODE")
            .parse()
            .unwrap();
        let image = grab(None, node, Duration::from_secs(5)).unwrap();
        assert!(image.width > 0 && image.height > 0);
        assert!(image.distinct_colors(64) > 4, "{image:?}");
        eprintln!(
            "frame {}x{}, {} colours",
            image.width,
            image.height,
            image.distinct_colors(1000)
        );
    }

    #[test]
    fn frames_convert_with_their_stride() {
        let format = Format {
            video: FORMAT_BGRX,
            width: 2,
            height: 2,
        };
        // stride 12: two BGRX pixels and 4 bytes of padding per row
        let data = [
            0, 0, 255, 0, 0, 255, 0, 0, 9, 9, 9, 9, //
            255, 0, 0, 0, 1, 2, 3, 0, 9, 9, 9, 9,
        ];
        let image = convert(&data, format, Some(12)).unwrap();
        assert_eq!(
            image.rgba,
            [255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 3, 2, 1, 255]
        );
        let short = convert(&data[..10], format, Some(12));
        assert!(short.is_err());
        let rgb = Format {
            video: FORMAT_RGB,
            width: 1,
            height: 1,
        };
        assert_eq!(convert(&[1, 2, 3], rgb, None).unwrap().rgba, [1, 2, 3, 255]);
    }
}
