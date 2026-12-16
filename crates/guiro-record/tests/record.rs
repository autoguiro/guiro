//! A recording of the fixture (batch 23 task 10). It needs Cisco's codec,
//! downloaded on first use, so it is `#[ignore]`d: CI runs it in a step that
//! caches `<cache>/guiro/codecs` (`cargo test -p guiro-record -- --ignored`).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use guiro_core::marks::{self, Mark};
use guiro_core::{
    Action, ActionKind, ActionOutcome, Check, ErrorCode, Event, EventKind, FixtureProvider, Handle,
    Image, Node, Provider, Result, Shot,
};
use guiro_record::{Options, mp4, record, reserve};

/// The journal of marks is one per process: a test that records with marks
/// holds this, or it films the marks of the test beside it.
static MARKS: Mutex<()> = Mutex::new(());

fn fixture() -> FixtureProvider {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/sample-app.json");
    FixtureProvider::from_file(&path).unwrap()
}

fn scratch(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("guiro-record-{name}-{}.mp4", std::process::id()))
}

/// The video's codec, duration and frame count as `ffprobe` sees them,
/// where it is installed (developer machines, CI) — never in the binary.
fn ffprobe(path: &Path) -> Option<(String, f64, u64)> {
    let output = std::process::Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-count_frames",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=codec_name,nb_read_frames:format=duration",
            "-of",
            "default=noprint_wrappers=1",
        ])
        .arg(path)
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let field = |name: &str| {
        text.lines()
            .find_map(|line| line.strip_prefix(&format!("{name}=")))
            .map(str::to_owned)
    };
    Some((
        field("codec_name")?,
        field("duration")?.parse().ok()?,
        field("nb_read_frames")?.parse().ok()?,
    ))
}

#[test]
#[ignore = "downloads Cisco's OpenH264 at the first run"]
fn three_seconds_of_the_fixture_with_a_click_mark() {
    let _alone = MARKS.lock().unwrap_or_else(PoisonError::into_inner);
    let provider = fixture();
    let out = scratch("fixture");
    let stop = AtomicBool::new(false);
    let began = AtomicBool::new(false);
    let options = Options {
        fps: 10,
        marks: true,
        max: Some(Duration::from_secs(3)),
    };
    let summary = std::thread::scope(|scope| {
        scope.spawn(|| {
            while !began.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
            std::thread::sleep(Duration::from_millis(1000));
            // The "Scan" button's centre, as `click --at` would mark it.
            marks::record(Mark::for_input(
                &Action::new(ActionKind::Click),
                Some((160, 492)),
                None,
            ));
        });
        record(
            &provider,
            &Shot::App("sample-app".into()),
            &out,
            &options,
            &stop,
            &mut |started| {
                assert_eq!((started.width, started.height), (800, 600));
                began.store(true, Ordering::SeqCst);
            },
        )
        .unwrap()
    });
    assert!(summary.truncated);
    assert_eq!((summary.width, summary.height), (800, 600));
    // The last frame may begin one tick after the limit and lasts a tick:
    // 200 ms at 10 fps, and the jitter of the clock.
    assert!(
        summary.duration_ms.abs_diff(3000) <= 250,
        "{}",
        summary.duration_ms
    );

    let bytes = std::fs::read(&out).unwrap();
    let parsed = mp4::read(&bytes).unwrap();
    assert_eq!(&parsed.boxes[..2], ["ftyp", "moov"]);
    assert_eq!(parsed.duration, summary.duration_ms);
    assert!(parsed.samples[0].sync);
    let total: u64 = parsed.samples.iter().map(|s| u64::from(s.duration)).sum();
    assert_eq!(total, summary.duration_ms);
    assert_eq!(parsed.samples.len() as u64, summary.frames);
    assert!(summary.frames >= 25, "{} frames", summary.frames);

    if let Some((codec, duration, frames)) = ffprobe(&out) {
        assert_eq!(codec, "h264");
        assert!((duration - 3.0).abs() <= 0.25, "{duration}");
        assert_eq!(frames, summary.frames);
    }

    // A frame after the click shows the red circle at the clicked point:
    // (160, 492) on the screen is (60, 392) in the 800×600 window at
    // (100, 100); the grey elsewhere stays grey. Unchanged frames are not
    // encoded, so the samples are the keep-alives and the click's fade.
    let pixel = |frame: &guiro_core::Image, x: u32, y: u32| {
        let i = ((y * frame.width + x) * 4) as usize;
        [frame.rgba[i], frame.rgba[i + 1], frame.rgba[i + 2]]
    };
    let red = |[r, g, b]: [u8; 3]| r > 150 && g < 150 && b < 150;
    let frame = parsed
        .samples
        .iter()
        .filter(|sample| (1000..2600).contains(&sample.time))
        .map(|sample| guiro_record::frame_at(&out, sample.time).unwrap())
        .find(|frame| red(pixel(frame, 60, 392)))
        .expect("no frame shows the click");
    let [r, g, b] = pixel(&frame, 700, 100);
    assert!(
        r.abs_diff(g) < 20 && g.abs_diff(b) < 20,
        "not grey away from it: {r},{g},{b}"
    );
    // Before the click there is no mark.
    let first = guiro_record::frame_at(&out, 0).unwrap();
    assert!(!red(pixel(&first, 60, 392)), "a mark before the click");
    std::fs::remove_file(&out).unwrap();
}

/// The fixture on a desktop whose applications answer slowly once the
/// recording runs, with a capture that knows where the picture is.
struct Busy {
    inner: FixtureProvider,
    asked: AtomicUsize,
}

impl Provider for Busy {
    fn apps(&self) -> Result<Vec<(Handle, Node)>> {
        if self.asked.fetch_add(1, Ordering::SeqCst) > 0 {
            std::thread::sleep(Duration::from_millis(1500));
        }
        self.inner.apps()
    }
    fn screenshot_at(&self, _shot: &Shot) -> Result<(Image, Option<(i32, i32)>)> {
        let image = Image::new(800, 600, vec![0x80; 800 * 600 * 4])?;
        Ok((image, Some((100, 100))))
    }
    fn children(&self, of: &Handle) -> Result<Vec<(Handle, Node)>> {
        self.inner.children(of)
    }
    fn node(&self, handle: &Handle) -> Result<Node> {
        self.inner.node(handle)
    }
    fn at_point(&self, x: i32, y: i32) -> Result<Option<(Handle, Node)>> {
        self.inner.at_point(x, y)
    }
    fn focused(&self) -> Result<Option<(Handle, Node)>> {
        self.inner.focused()
    }
    fn parent(&self, handle: &Handle) -> Result<Option<Handle>> {
        self.inner.parent(handle)
    }
    fn perform(&self, handle: &Handle, action: &Action) -> Result<ActionOutcome> {
        self.inner.perform(handle, action)
    }
    fn subscribe(&self, kinds: &[EventKind]) -> Result<()> {
        self.inner.subscribe(kinds)
    }
    fn next_event(&self, timeout: Duration) -> Result<Option<Event>> {
        self.inner.next_event(timeout)
    }
    fn pointer(&self) -> Result<(i32, i32)> {
        self.inner.pointer()
    }
    fn doctor(&self) -> Vec<Check> {
        self.inner.doctor()
    }
}

/// A click used to make the recorder read the tree for as long as its mark
/// was kept, and the video stood still until a busy application answered.
#[test]
#[ignore = "downloads Cisco's OpenH264 at the first run"]
fn a_slow_tree_does_not_stop_a_recording_with_marks() {
    let _alone = MARKS.lock().unwrap_or_else(PoisonError::into_inner);
    let provider = Busy {
        inner: fixture(),
        asked: AtomicUsize::new(0),
    };
    let out = scratch("busy");
    let stop = AtomicBool::new(false);
    let options = Options {
        fps: 10,
        marks: true,
        max: Some(Duration::from_secs(3)),
    };
    let summary = record(
        &provider,
        &Shot::App("sample-app".into()),
        &out,
        &options,
        &stop,
        &mut |_| {
            marks::record(Mark::for_input(
                &Action::new(ActionKind::Click),
                Some((160, 492)),
                None,
            ));
        },
    )
    .unwrap();
    std::fs::remove_file(&out).unwrap();
    assert_eq!(provider.asked.load(Ordering::SeqCst), 1);
    assert!(summary.dropped <= 3, "{} dropped", summary.dropped);
}

#[test]
fn a_frame_rate_out_of_range_is_usage() {
    let provider = fixture();
    let stop = AtomicBool::new(false);
    for fps in [0, 31] {
        let err = record(
            &provider,
            &Shot::App("sample-app".into()),
            &scratch("fps"),
            &Options {
                fps,
                ..Options::default()
            },
            &stop,
            &mut |_| {},
        )
        .unwrap_err();
        assert_eq!(err.code, guiro_core::ErrorCode::Usage, "{fps}");
    }
}

/// Batch 30: a client of a server names a new `.mp4` where the owner of the
/// machine lets it, and nothing else.
#[test]
fn a_client_names_a_new_mp4_in_an_allowed_directory() {
    let free = scratch("reserve");
    let _ = std::fs::remove_file(&free);
    assert_eq!(reserve(&free, &[]).unwrap(), free);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&free).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    // The name is taken now, and what is there stays.
    std::fs::write(&free, "kept").unwrap();
    let err = reserve(&free, &[]).unwrap_err();
    assert_eq!(err.code, ErrorCode::Usage);
    assert!(err.message.contains("exists"), "{}", err.message);
    assert_eq!(std::fs::read_to_string(&free).unwrap(), "kept");
    std::fs::remove_file(&free).unwrap();

    let err = reserve(&free.with_extension("bashrc"), &[]).unwrap_err();
    assert!(err.message.contains(".mp4"), "{}", err.message);
}

#[test]
fn a_path_outside_the_allowed_directories_needs_out_dir() {
    // Next to the working directory of the test (the crate), not inside it.
    let outside = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join(format!("guiro-outside-{}", std::process::id()));
    let video = outside.join("sub/a.mp4");
    for path in [
        video.clone(),
        PathBuf::from(format!(
            "../{}/a.mp4",
            outside.file_name().unwrap().display()
        )),
        std::env::temp_dir().join("no-such-dir/../../a.mp4"),
    ] {
        let err = reserve(&path, &[]).unwrap_err();
        assert_eq!(err.code, ErrorCode::Usage, "{}", path.display());
        assert!(err.fix.unwrap().contains("--out-dir"), "{}", path.display());
    }
    assert!(!outside.exists(), "a refused path created a directory");

    std::fs::create_dir(&outside).unwrap();
    assert_eq!(
        reserve(&video, std::slice::from_ref(&outside)).unwrap(),
        video
    );

    // A link inside an allowed directory does not lead out of it.
    #[cfg(unix)]
    {
        let link = std::env::temp_dir().join(format!("guiro-link-{}", std::process::id()));
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        assert!(reserve(&link.join("b.mp4"), &[]).is_err());
        std::fs::remove_file(&link).unwrap();
    }
    std::fs::remove_dir_all(&outside).unwrap();
}
