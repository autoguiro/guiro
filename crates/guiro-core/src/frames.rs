//! Frames for screen recording (batch 23, contracts.md §8 `frames`): a
//! provider may stream frames natively (batches 25–27); otherwise
//! [`frames`] polls `screenshot` at the requested rate.

use std::time::{Duration, Instant};

use crate::error::Result;
use crate::image::Image;
use crate::marks;
use crate::provider::{Provider, Shot};

/// One captured picture with its capture time.
#[derive(Debug, Clone)]
pub struct Frame {
    pub image: Image,
    /// When it was captured, in the marks' time base (`marks::now_ms`):
    /// the middle of the capture call.
    pub t: u64,
    /// The screen position of its top-left pixel, when the capture knows it
    /// (`Provider::screenshot_at`).
    pub origin: Option<(i32, i32)>,
}

/// A stream of frames of one `Shot`.
pub trait FrameSource: Send {
    /// The next frame. Blocks until it is due (a polling source sleeps to
    /// its next tick; a native one waits for the OS). An error is one lost
    /// frame — the window vanished, the capture failed — and the caller may
    /// ask again.
    fn next_frame(&mut self) -> Result<Frame>;
}

/// The frames of `shot` at `fps`: the provider's own stream when it has one
/// (`Provider::frames`), else `screenshot` polled on a fixed clock. Ticks a
/// slow capture missed are skipped, not caught up: frames carry their
/// capture time, so the video does not speed up.
///
/// # Errors
/// What `Provider::frames` returns.
pub fn frames<'a>(
    provider: &'a dyn Provider,
    shot: &Shot,
    fps: u32,
) -> Result<Box<dyn FrameSource + 'a>> {
    if let Some(native) = provider.frames(shot, fps)? {
        return Ok(native);
    }
    Ok(Box::new(Polling {
        provider,
        shot: shot.clone(),
        ticker: Ticker::new(fps),
    }))
}

/// The fixed clock of a frame source: the first tick is now, then one every
/// `1000/fps` ms. Ticks a slow capture missed are dropped, not caught up.
#[derive(Debug, Clone)]
pub struct Ticker {
    interval: Duration,
    next: Option<Instant>,
}

impl Ticker {
    #[must_use]
    pub fn new(fps: u32) -> Self {
        Self {
            interval: Duration::from_secs(1) / fps.max(1),
            next: None,
        }
    }

    /// Sleeps until the next tick.
    pub fn wait(&mut self) {
        let now = Instant::now();
        let due = self.next.unwrap_or(now);
        if due > now {
            std::thread::sleep(due - now);
        }
        // The next tick after this one that is still ahead.
        let mut next = due + self.interval;
        let after = Instant::now();
        while next <= after {
            next += self.interval;
        }
        self.next = Some(next);
    }
}

struct Polling<'a> {
    provider: &'a dyn Provider,
    shot: Shot,
    ticker: Ticker,
}

impl FrameSource for Polling<'_> {
    fn next_frame(&mut self) -> Result<Frame> {
        self.ticker.wait();
        let before = marks::now_ms();
        let (image, origin) = self.provider.screenshot_at(&self.shot)?;
        let t = before + marks::now_ms().saturating_sub(before) / 2;
        Ok(Frame { image, t, origin })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FixtureProvider;

    #[test]
    fn polling_keeps_the_clock_and_times_each_frame() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/sample-app.json");
        let provider = FixtureProvider::from_file(&path).unwrap();
        let mut source = frames(&provider, &Shot::App("sample-app".into()), 20).unwrap();
        let started = Instant::now();
        let first = source.next_frame().unwrap();
        let mut last = first.t;
        for _ in 0..4 {
            let frame = source.next_frame().unwrap();
            assert!(frame.t >= last);
            last = frame.t;
            assert_eq!(frame.image.width, first.image.width);
        }
        // Five frames at 20 fps: four intervals of 50 ms.
        let elapsed = started.elapsed();
        assert!(elapsed >= Duration::from_millis(190), "{elapsed:?}");
        assert!(last - first.t >= 150, "{} ms", last - first.t);
    }
}
