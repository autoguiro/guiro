//! Screen recording to MP4 (batch 23, D21–D23, architecture.md «Запись
//! экрана»): frames of a window, an element or the screen
//! (`guiro_core::frames`), guiro's input marks drawn into each one, fitted
//! into the video's size, encoded by Cisco's OpenH264 and written as
//! fragmented MP4 with variable frame rate.
//!
//! No tokio (D6): capture runs on a thread of its own and hands frames to
//! the encoding thread through a short queue, so a slow encoder drops frames
//! rather than delaying the capture clock — and neither holds the request
//! lock of `guiro serve`.

pub mod canvas;
pub mod codec;
pub mod mp4;
pub mod video;

use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use guiro_core::marks::{self, Mark, Origin, RecordingFlag, SharedMarks};
use guiro_core::{Error, Frame, Image, Provider, Result, Shot};
use openh264::Timestamp;
use openh264::encoder::{
    BitRate, Encoder, EncoderConfig, FrameRate, FrameType, IntraFramePeriod, RateControlMode,
    UsageType,
};
use openh264::formats::{RgbaSliceU8, YUVBuffer};
use serde::Serialize;

pub use codec::NOTICE;
pub use video::frame_at;

/// Frames per second when none is asked for.
pub const DEFAULT_FPS: u32 = 10;
/// The highest frame rate accepted.
pub const MAX_FPS: u32 = 30;
/// A fragment is written once this much video is queued.
const FRAGMENT_MS: u64 = 1000;
/// Marks older than this cannot show in a frame any more.
const MARKS_KEEP_MS: u64 = 10_000;
/// Where the marks are placed is re-read from the tree this often.
const ORIGIN_EVERY: Duration = Duration::from_secs(1);

/// How to record.
#[derive(Debug, Clone)]
pub struct Options {
    /// 1–[`MAX_FPS`].
    pub fps: u32,
    /// Draw guiro's input marks (§12) into the frames.
    pub marks: bool,
    /// Stop on its own after this long (`--duration`, `max_seconds`).
    pub max: Option<Duration>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            fps: DEFAULT_FPS,
            marks: true,
            max: None,
        }
    }
}

/// What a finished recording holds (§5 `record --format json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Summary {
    pub path: PathBuf,
    /// Frames written to the video.
    pub frames: u64,
    /// Captured frames left out: the encoder was busy, or the capture failed
    /// (the window vanished) and the last frame went on showing.
    pub dropped: u64,
    pub duration_ms: u64,
    pub width: u32,
    pub height: u32,
    /// `max` ended the recording.
    #[serde(skip)]
    pub truncated: bool,
}

/// The size of a recording that has started.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Started {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
}

/// Checks `options` before anything is captured.
///
/// # Errors
/// `usage` for a frame rate outside 1–[`MAX_FPS`] or a zero `max`.
pub fn validate(options: &Options) -> Result<()> {
    if !(1..=MAX_FPS).contains(&options.fps) {
        return Err(Error::usage(format!(
            "the frame rate must be 1–{MAX_FPS}, not {}",
            options.fps
        )));
    }
    if options.max.is_some_and(|max| max.is_zero()) {
        return Err(Error::usage("the recording length must be above zero"));
    }
    Ok(())
}

/// Records `shot` into `out` until `stop` is set or `options.max` elapses;
/// `started` is called once the first frame fixed the video's size. Blocks.
///
/// # Errors
/// `usage` for bad options or an unwritable `out`; what [`codec::api`]
/// returns; the first capture's error (nothing to record); `internal` when
/// encoding or writing fails midway (the file then plays up to its last
/// fragment).
pub fn record(
    provider: &dyn Provider,
    shot: &Shot,
    out: &Path,
    options: &Options,
    stop: &AtomicBool,
    started: &mut dyn FnMut(Started),
) -> Result<Summary> {
    validate(options)?;
    let api = codec::api()?;
    let flag = if options.marks {
        Some(RecordingFlag::raise()?)
    } else {
        None
    };
    let journal_at = marks::position();
    let dropped = AtomicU64::new(0);
    let truncated = AtomicBool::new(false);
    let halt = AtomicBool::new(false);
    let (frames_tx, frames_rx) = sync_channel::<Result<Frame>>(2);

    std::thread::scope(|scope| {
        let capture = std::thread::Builder::new()
            .name("guiro-capture".to_owned())
            .spawn_scoped(scope, || {
                capture(
                    provider, shot, options, stop, &halt, &dropped, &truncated, &frames_tx,
                );
                drop(frames_tx);
            })
            .map_err(|err| Error::internal(format!("cannot start the capture thread: {err}")));
        let capture = match capture {
            Ok(handle) => handle,
            Err(err) => return Err(err),
        };
        let mut writer = Writer {
            provider,
            shot,
            options,
            out,
            api: Some(api),
            flag,
            journal_at,
            shared: SharedMarks::open(),
            marks: Vec::new(),
            origin: None,
            video: None,
            last_frame_t: 0,
            frames: 0,
        };
        let result = writer.run(&frames_rx, started);
        if result.is_err() {
            halt.store(true, Ordering::SeqCst);
        }
        // Unblock a capture waiting on a full queue, then let it end.
        drop(frames_rx);
        let _ = capture.join();
        let summary = result?;
        Ok(Summary {
            dropped: dropped.load(Ordering::SeqCst),
            truncated: truncated.load(Ordering::SeqCst),
            ..summary
        })
    })
}

#[allow(clippy::too_many_arguments)]
fn capture(
    provider: &dyn Provider,
    shot: &Shot,
    options: &Options,
    stop: &AtomicBool,
    halt: &AtomicBool,
    dropped: &AtomicU64,
    truncated: &AtomicBool,
    frames: &SyncSender<Result<Frame>>,
) {
    let mut source = match guiro_core::frames(provider, shot, options.fps) {
        Ok(source) => source,
        Err(err) => {
            let _ = frames.send(Err(err));
            return;
        }
    };
    let mut first: Option<Instant> = None;
    while !stop.load(Ordering::SeqCst) && !halt.load(Ordering::SeqCst) {
        if let (Some(first), Some(max)) = (first, options.max)
            && first.elapsed() >= max
        {
            truncated.store(true, Ordering::SeqCst);
            break;
        }
        match source.next_frame() {
            Ok(frame) => {
                first.get_or_insert_with(Instant::now);
                match frames.try_send(Ok(frame)) {
                    Ok(()) => {}
                    Err(TrySendError::Full(_)) => {
                        dropped.fetch_add(1, Ordering::SeqCst);
                    }
                    Err(TrySendError::Disconnected(_)) => return,
                }
            }
            // Nothing captured yet: there is nothing to record.
            Err(err) if first.is_none() => {
                let _ = frames.send(Err(err));
                return;
            }
            // The window vanished or one capture failed: the last frame
            // goes on showing (its duration grows), the recording goes on.
            Err(_) => {
                dropped.fetch_add(1, Ordering::SeqCst);
                std::thread::sleep(Duration::from_secs(1) / options.fps);
            }
        }
    }
}

/// The video once the first frame fixed its size.
struct Video {
    width: u32,
    height: u32,
    t0: u64,
    encoder: Encoder,
    muxer: Option<mp4::Muxer<BufWriter<File>>>,
    file: Option<BufWriter<File>>,
    /// The sample waiting for the next one to know its duration.
    held: Option<mp4::Sample>,
}

struct Writer<'a> {
    provider: &'a dyn Provider,
    shot: &'a Shot,
    options: &'a Options,
    out: &'a Path,
    api: Option<openh264::OpenH264API>,
    flag: Option<RecordingFlag>,
    journal_at: u64,
    shared: SharedMarks,
    marks: Vec<Mark>,
    origin: Option<(Origin, f64, Instant, u32)>,
    video: Option<Video>,
    last_frame_t: u64,
    frames: u64,
}

impl Writer<'_> {
    fn run(
        &mut self,
        frames: &Receiver<Result<Frame>>,
        started: &mut dyn FnMut(Started),
    ) -> Result<Summary> {
        for frame in frames {
            let frame = frame?;
            if self.video.is_none() {
                self.open(&frame)?;
                if let Some(video) = &self.video {
                    started(Started {
                        width: video.width,
                        height: video.height,
                        fps: self.options.fps,
                    });
                }
                // Read now, while nothing is marked yet (see `origin_for`),
                // but after `started`: who waits for it takes it for the
                // beginning of the video.
                if self.options.marks {
                    self.origin_for(&frame.image, frame.origin);
                }
            }
            self.write(frame)?;
            if let Some(flag) = &mut self.flag {
                flag.refresh();
            }
        }
        self.finish()
    }

    fn open(&mut self, first: &Frame) -> Result<()> {
        let (width, height) = canvas::video_size(first.image.width, first.image.height);
        let pixels = f64::from(width) * f64::from(height);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let bitrate = (pixels * 0.6).clamp(200_000.0, 4_000_000.0) as u32;
        #[allow(clippy::cast_precision_loss)]
        let config = EncoderConfig::new()
            .usage_type(UsageType::ScreenContentRealTime)
            .rate_control_mode(RateControlMode::Bitrate)
            .bitrate(BitRate::from_bps(bitrate))
            .max_frame_rate(FrameRate::from_hz(self.options.fps as f32))
            // Without skipping, OpenH264 cannot hold the bit rate; a frame it
            // skips leaves the canvas unchanged, so the next one carries it.
            .skip_frames(true)
            .debug(false)
            .adaptive_quantization(false)
            .background_detection(false)
            .intra_frame_period(IntraFramePeriod::from_num_frames(self.options.fps * 5));
        let api = self
            .api
            .take()
            .ok_or_else(|| Error::internal("the codec was already used"))?;
        let encoder = Encoder::with_api_config(api, config)
            .map_err(|err| Error::internal(format!("cannot start the encoder: {err}")))?;
        let file = create_private(self.out)
            .map_err(|err| Error::usage(format!("cannot write {}: {err}", self.out.display())))?;
        self.video = Some(Video {
            width,
            height,
            t0: first.t,
            encoder,
            muxer: None,
            file: Some(BufWriter::new(file)),
            held: None,
        });
        Ok(())
    }

    fn write(&mut self, frame: Frame) -> Result<()> {
        let Frame {
            mut image,
            t,
            origin,
        } = frame;
        self.last_frame_t = t;
        if self.options.marks {
            self.collect_marks(t);
            if !self.marks.is_empty() {
                let (origin, scale) = self.origin_for(&image, origin);
                marks::draw(&mut image, &self.marks, Some(t), &origin, scale);
            }
        }
        let video = self
            .video
            .as_mut()
            .ok_or_else(|| Error::internal("no video"))?;
        let canvas = canvas::fit(&image, video.width, video.height);
        let time = t.saturating_sub(video.t0);
        let yuv = YUVBuffer::from_rgba8_source(RgbaSliceU8::new(
            &canvas,
            (video.width as usize, video.height as usize),
        ));
        let encoded = video
            .encoder
            .encode_at(&yuv, Timestamp::from_millis(time))
            .map_err(|err| Error::internal(format!("encoding failed: {err}")))?;
        if matches!(encoded.frame_type(), FrameType::Skip | FrameType::Invalid) {
            return Ok(());
        }
        // An unchanged picture comes out as a P frame of skipped blocks, a
        // few bytes: the video keeps one sample per captured frame.
        let stream = encoded.to_vec();
        let mut sps = None;
        let mut pps = None;
        let mut data = Vec::with_capacity(stream.len());
        let mut sync = false;
        for unit in mp4::nal_units(&stream) {
            match mp4::nal_type(unit) {
                mp4::NAL_SPS => sps = Some(unit.to_vec()),
                mp4::NAL_PPS => pps = Some(unit.to_vec()),
                kind => {
                    sync |= kind == mp4::NAL_IDR;
                    data.extend_from_slice(&u32::try_from(unit.len()).unwrap_or(0).to_be_bytes());
                    data.extend_from_slice(unit);
                }
            }
        }
        if data.is_empty() {
            return Ok(());
        }
        if video.muxer.is_none() {
            let (Some(sps), Some(pps), Some(file)) = (sps, pps, video.file.take()) else {
                return Err(Error::internal(
                    "the encoder's first frame carries no SPS/PPS",
                ));
            };
            let muxer = mp4::Muxer::new(
                file,
                u16::try_from(video.width).unwrap_or(u16::MAX),
                u16::try_from(video.height).unwrap_or(u16::MAX),
                &sps,
                &pps,
            )
            .map_err(|err| self::write_error(self.out, &err))?;
            video.muxer = Some(muxer);
        }
        let sample = mp4::Sample {
            data,
            time,
            duration: 0,
            sync,
        };
        if let Some(mut held) = video.held.replace(sample) {
            held.duration =
                u32::try_from(time.saturating_sub(held.time).max(1)).unwrap_or(u32::MAX);
            let muxer = video
                .muxer
                .as_mut()
                .ok_or_else(|| Error::internal("no muxer"))?;
            muxer.push(held);
            if muxer.pending_ms() >= FRAGMENT_MS {
                muxer
                    .flush_fragment()
                    .map_err(|err| write_error(self.out, &err))?;
            }
        }
        self.frames += 1;
        Ok(())
    }

    /// The marks that may show at `t`: this process's journal and what
    /// other processes published.
    fn collect_marks(&mut self, t: u64) {
        let new = marks::since(self.journal_at);
        self.journal_at = if new.len() >= marks::JOURNAL_LEN {
            marks::position()
        } else {
            self.journal_at + new.len() as u64
        };
        self.marks.extend(new);
        self.marks.extend(self.shared.read_new());
        self.marks.retain(|mark| mark.t + MARKS_KEEP_MS > t);
        self.marks.sort_by_key(|mark| mark.t);
    }

    /// Where the picture sits, for placing the marks: the capture's own
    /// screen position when it gave one, else the tree (re-read every second).
    /// Reading the tree blocks the writing of frames for as long as the
    /// applications take to answer, seconds for a busy one, and the frames
    /// lost meanwhile are those with the mark. With a position from the
    /// capture the tree only adds the process, which stays: one reading.
    fn origin_for(&mut self, image: &Image, captured: Option<(i32, i32)>) -> (Origin, f64) {
        let stale = self.origin.as_ref().is_none_or(|(_, _, at, width)| {
            captured.is_none() && (at.elapsed() >= ORIGIN_EVERY || *width != image.width)
        });
        if stale {
            let (origin, scale) = marks::origin_of(self.provider, self.shot, image, None);
            self.origin = Some((origin, scale, Instant::now(), image.width));
        }
        let (origin, scale) = self
            .origin
            .as_ref()
            .map_or((Origin::default(), 1.0), |(origin, scale, _, _)| {
                (*origin, *scale)
            });
        match captured {
            Some(at) => (
                Origin {
                    screen: Some(at),
                    ..origin
                },
                1.0,
            ),
            None => (origin, scale),
        }
    }

    fn finish(&mut self) -> Result<Summary> {
        let Some(video) = self.video.take() else {
            return Err(Error::internal("the capture ended before the first frame"));
        };
        let interval = 1000 / u64::from(self.options.fps);
        let end = self.last_frame_t.saturating_sub(video.t0) + interval;
        let mut muxer = video.muxer;
        if let (Some(mut held), Some(muxer)) = (video.held, muxer.as_mut()) {
            held.duration = u32::try_from(end.saturating_sub(held.time).max(1)).unwrap_or(u32::MAX);
            muxer.push(held);
        }
        let duration_ms = match muxer {
            Some(muxer) => {
                muxer.finish().map_err(|err| write_error(self.out, &err))?;
                end
            }
            None => 0,
        };
        drop(self.flag.take());
        Ok(Summary {
            path: self.out.to_path_buf(),
            frames: self.frames,
            dropped: 0,
            duration_ms,
            width: video.width,
            height: video.height,
            truncated: false,
        })
    }
}

fn write_error(out: &Path, err: &std::io::Error) -> Error {
    Error::internal(format!("cannot write {}: {err}", out.display()))
}

/// Creates a video that only this user reads: it shows the screen.
fn create_private(path: &Path) -> std::io::Result<File> {
    let mut options = File::options();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(path)?;
    // `mode` is for a new file; one that is replaced may be open to all.
    #[cfg(unix)]
    if file.metadata()?.is_file() {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(file)
}

/// `<cache>/guiro/recordings`: where MCP's `stop_recording` puts a video
/// without a `path` (batch 24).
#[must_use]
pub fn recordings_dir() -> PathBuf {
    guiro_fetch::cache_dir().join("recordings")
}

/// The file a server records into until the client says where it goes: in
/// [`recordings_dir`], which is created, not in the shared temp directory.
///
/// # Errors
/// `internal` when the directory cannot be created.
pub fn working_file() -> Result<PathBuf> {
    let dir = recordings_dir();
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder
        .create(&dir)
        .map_err(|err| Error::internal(format!("cannot create {}: {err}", dir.display())))?;
    Ok(dir.join(format!(
        ".recording-{}-{}.mp4",
        std::process::id(),
        marks::now_ms()
    )))
}

/// Takes the path a client of a server (`out` of §10.3, `path` of §7) wants
/// its video at: a new `.mp4` in the working directory, [`recordings_dir`],
/// the temp directory or one of `extra` (`--out-dir`). A client may be an AI
/// that reads foreign text, so it neither replaces a file nor writes
/// elsewhere (batch 30). The file is created empty, which reserves the name;
/// [`move_video`] then fills it.
///
/// # Errors
/// `usage` when the path is not one of those.
pub fn reserve(to: &Path, extra: &[PathBuf]) -> Result<PathBuf> {
    let refuse = |why: String| Error::usage(format!("cannot write {}: {why}", to.display()));
    if !to
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("mp4"))
    {
        return Err(refuse("a recording is an `.mp4` file".to_owned()));
    }
    let to = std::path::absolute(to).map_err(|err| refuse(err.to_string()))?;
    let parent = to
        .parent()
        .ok_or_else(|| refuse("it has no directory".to_owned()))?;
    let mut roots = vec![recordings_dir(), std::env::temp_dir()];
    // A client may start its servers in `/`: that would allow every path.
    roots.extend(
        std::env::current_dir()
            .ok()
            .filter(|dir| dir.parent().is_some()),
    );
    roots.extend_from_slice(extra);
    // Links and `..` are resolved before comparing.
    let inside = real(parent).is_some_and(|parent| {
        roots
            .iter()
            .filter_map(|root| real(root))
            .any(|root| parent.starts_with(root))
    });
    if !inside {
        return Err(
            refuse("it is outside the directories allowed".to_owned()).with_fix(format!(
                "allowed: {}; another one is added with `--out-dir <dir>` when guiro starts",
                roots
                    .iter()
                    .map(|root| root.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            )),
        );
    }
    std::fs::create_dir_all(parent).map_err(|err| refuse(err.to_string()))?;
    let mut options = File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    match options.open(&to) {
        Ok(_) => Ok(to),
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
            Err(refuse("the file exists".to_owned()).with_fix("pass the name of a new file"))
        }
        Err(err) => Err(refuse(err.to_string())),
    }
}

/// `path` with its links and `..` resolved; the part that does not exist yet
/// is kept, unless it holds a `..`.
fn real(path: &Path) -> Option<PathBuf> {
    let mut missing = Vec::new();
    let mut at = path;
    loop {
        if let Ok(found) = at.canonicalize() {
            return Some(missing.iter().rev().fold(found, |dir, part| dir.join(part)));
        }
        // `None` for a path that ends in `..`.
        missing.push(at.file_name()?);
        at = at.parent()?;
    }
}

/// `20261214-183005-r1.mp4`: the UTC date and time now, and the id.
#[must_use]
pub fn file_name(id: &str) -> String {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    let days = i64::try_from(seconds / 86_400).unwrap_or(0);
    let rest = seconds % 86_400;
    // Days since 1970-01-01 to a civil date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}{month:02}{day:02}-{:02}{:02}{:02}-{id}.mp4",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

/// Moves a finished video to `to` (a rename, or a copy across file systems).
///
/// # Errors
/// `usage` when `to` cannot be written.
pub fn move_video(from: &Path, to: &Path) -> Result<()> {
    if let Some(dir) = to.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        let _ = std::fs::create_dir_all(dir);
    }
    if std::fs::rename(from, to).is_ok() {
        return Ok(());
    }
    std::fs::copy(from, to)
        .map_err(|err| Error::usage(format!("cannot write {}: {err}", to.display())))?;
    let _ = std::fs::remove_file(from);
    Ok(())
}

// ---- a recording in the background (HTTP, MCP) --------------------------------------

/// A recording on a thread of its own, for servers that answer other
/// requests meanwhile (`record/start` … `record/stop`, batch 24).
pub struct Recorder {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<Result<Summary>>>,
    started: Started,
    path: PathBuf,
}

impl Recorder {
    /// Starts recording and returns once the first frame is in (or the
    /// recording failed before it).
    ///
    /// # Errors
    /// What [`record`] returns before its first frame.
    pub fn start(
        provider: Arc<dyn Provider>,
        shot: Shot,
        out: PathBuf,
        options: Options,
    ) -> Result<Self> {
        validate(&options)?;
        let stop = Arc::new(AtomicBool::new(false));
        let (started_tx, started_rx) = sync_channel::<Started>(1);
        let path = out.clone();
        let thread_stop = stop.clone();
        let thread = std::thread::Builder::new()
            .name("guiro-record".to_owned())
            .spawn(move || {
                record(
                    &*provider,
                    &shot,
                    &out,
                    &options,
                    &thread_stop,
                    &mut |started| {
                        let _ = started_tx.send(started);
                    },
                )
            })
            .map_err(|err| Error::internal(format!("cannot start the recording thread: {err}")))?;
        match started_rx.recv() {
            Ok(started) => Ok(Self {
                stop,
                thread: Some(thread),
                started,
                path,
            }),
            // The thread ended before its first frame: its error says why.
            Err(_) => Err(match thread.join() {
                Ok(Err(err)) => err,
                Ok(Ok(_)) => Error::internal("the recording ended before its first frame"),
                Err(_) => Error::internal("the recording thread panicked"),
            }),
        }
    }

    #[must_use]
    pub fn started(&self) -> Started {
        self.started
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Has it stopped on its own (`max` reached, or an error)?
    #[must_use]
    pub fn finished(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }

    /// Stops and closes the file.
    ///
    /// # Errors
    /// What the recording ended with.
    pub fn stop(mut self) -> Result<Summary> {
        self.halt()
    }

    fn halt(&mut self) -> Result<Summary> {
        self.stop.store(true, Ordering::SeqCst);
        match self.thread.take() {
            Some(thread) => thread
                .join()
                .unwrap_or_else(|_| Err(Error::internal("the recording thread panicked"))),
            None => Err(Error::internal("the recording was already stopped")),
        }
    }
}

impl Drop for Recorder {
    /// A server that goes away closes the file (batch 24 task 2).
    fn drop(&mut self) {
        if self.thread.is_some() {
            let _ = self.halt();
        }
    }
}

/// The one recording a process may hold at a time, by id (`r1`, `r2`, …),
/// shared by the HTTP API and the MCP server.
pub struct Slot {
    current: Mutex<Option<(String, Recorder)>>,
    counter: AtomicU64,
}

impl Default for Slot {
    fn default() -> Self {
        Self::new()
    }
}

impl Slot {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            current: Mutex::new(None),
            counter: AtomicU64::new(0),
        }
    }

    /// Starts a recording unless one runs; returns its id.
    ///
    /// # Errors
    /// `usage` naming the running recording; what [`Recorder::start`] returns.
    pub fn start(
        &self,
        provider: Arc<dyn Provider>,
        shot: Shot,
        out: PathBuf,
        options: Options,
    ) -> Result<(String, Started)> {
        let mut current = self.current.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((id, _)) = current.as_ref() {
            return Err(Error::usage(format!("recording {id} is running"))
                .with_fix(format!("stop it first (`record/stop` with id {id})")));
        }
        let recorder = Recorder::start(provider, shot, out, options)?;
        let id = format!("r{}", self.counter.fetch_add(1, Ordering::SeqCst) + 1);
        let started = recorder.started();
        *current = Some((id.clone(), recorder));
        Ok((id, started))
    }

    /// Stops the recording `id`.
    ///
    /// # Errors
    /// `not_found` for an id that is not the running recording.
    pub fn stop(&self, id: &str) -> Result<Summary> {
        let mut current = self.current.lock().unwrap_or_else(PoisonError::into_inner);
        match current.take() {
            Some((running, recorder)) if running == id => recorder.stop(),
            other => {
                let known = other.as_ref().map(|(running, _)| running.clone());
                *current = other;
                Err(Error::not_found(match known {
                    Some(running) => format!("no recording {id}: the running one is {running}"),
                    None => format!("no recording {id}: none is running"),
                }))
            }
        }
    }

    /// Stops whatever runs, removes its file and numbers ids from `r1`
    /// again: `fixture/reset` makes a fixture server's ids predictable
    /// (the conformance suite names them).
    pub fn reset(&self) {
        if let Some((_, Ok(summary))) = self.stop_all() {
            let _ = std::fs::remove_file(summary.path);
        }
        self.counter.store(0, Ordering::SeqCst);
    }

    /// Stops whatever runs (a server shutting down) and returns its file.
    pub fn stop_all(&self) -> Option<(String, Result<Summary>)> {
        let taken = self
            .current
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        taken.map(|(id, recorder)| (id, recorder.stop()))
    }
}
