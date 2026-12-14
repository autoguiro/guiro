//! A recording of the fixture (batch 23 task 10). It needs Cisco's codec,
//! downloaded on first use, so it is `#[ignore]`d: CI runs it in a step that
//! caches `<cache>/guiro/codecs` (`cargo test -p guiro-record -- --ignored`).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use guiro_core::marks::{self, Mark};
use guiro_core::{Action, ActionKind, FixtureProvider, Shot};
use guiro_record::{Options, mp4, record};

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
    assert!(
        summary.duration_ms.abs_diff(3000) <= 200,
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
        assert!((duration - 3.0).abs() <= 0.2, "{duration}");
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
