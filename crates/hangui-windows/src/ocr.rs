//! The OCR of the OS (`Windows.Media.Ocr`) for the vision rung (batch 12
//! task 4): on Windows no model is downloaded (architecture.md «Поставка»).
//!
//! The engine reads the languages of the user's profile. A picture larger
//! than `OcrEngine::MaxImageDimension` is read in overlapping tiles; a line
//! read twice on a seam is kept once.

use std::sync::OnceLock;

use hangui_core::{Bounds, Error, Image, Result};
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Storage::Streams::DataWriter;

/// One line of text and where it is in the picture.
#[derive(Debug, Clone, PartialEq)]
pub struct OcrLine {
    pub text: String,
    pub rect: Bounds,
}

/// Tiles overlap by this much, so a line on a seam is whole in one of them.
const OVERLAP: u32 = 64;

/// The engine, created once: `None` when the profile has no language with
/// an installed OCR pack.
fn engine() -> Result<&'static OcrEngine> {
    static ENGINE: OnceLock<std::result::Result<SendEngine, String>> = OnceLock::new();
    match ENGINE.get_or_init(|| {
        OcrEngine::TryCreateFromUserProfileLanguages()
            .map(SendEngine)
            .map_err(|err| err.message())
    }) {
        Ok(engine) => Ok(&engine.0),
        Err(message) => Err(Error::unsupported(format!(
            "Windows OCR is not available: {message}"
        ))
        .with_fix(
            "add an OCR language: Settings > Time & language > Language & region > a \
             language > Language options > Optical character recognition",
        )),
    }
}

/// SAFETY: `OcrEngine` is an agile WinRT object (it can be called from any
/// thread); the wrapper only lets it live in a static.
struct SendEngine(OcrEngine);
unsafe impl Send for SendEngine {}
unsafe impl Sync for SendEngine {}

/// Is the OCR of the OS usable here (a language pack for the profile)?
#[must_use]
pub fn available() -> bool {
    engine().is_ok()
}

/// Lines of text in `image`, in its coordinates.
///
/// # Errors
/// `unsupported` without an OCR language; `internal` when WinRT fails.
pub fn read(image: &Image) -> Result<Vec<OcrLine>> {
    let engine = engine()?;
    let max = OcrEngine::MaxImageDimension().unwrap_or(2600).max(OVERLAP * 4);
    let mut out: Vec<OcrLine> = Vec::new();
    for tile in tiles(image.width, image.height, max) {
        let part = if tile.x == 0 && tile.y == 0 && tile.w as u32 == image.width && tile.h as u32 == image.height {
            image.clone()
        } else {
            image.crop(tile)?
        };
        for mut line in read_one(engine, &part)? {
            line.rect.x += tile.x;
            line.rect.y += tile.y;
            if !out.iter().any(|seen| seen.text == line.text && overlaps(seen.rect, line.rect)) {
                out.push(line);
            }
        }
    }
    Ok(out)
}

fn read_one(engine: &OcrEngine, image: &Image) -> Result<Vec<OcrLine>> {
    let fail = |what: &str, err: windows::core::Error| {
        Error::internal(format!("Windows OCR: {what}: {}", err.message()))
    };
    let mut bgra = image.rgba.clone();
    for pixel in bgra.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let writer = DataWriter::new().map_err(|err| fail("a buffer", err))?;
    writer
        .WriteBytes(&bgra)
        .map_err(|err| fail("filling the buffer", err))?;
    let buffer = writer
        .DetachBuffer()
        .map_err(|err| fail("the buffer", err))?;
    let width = i32::try_from(image.width).unwrap_or(i32::MAX);
    let height = i32::try_from(image.height).unwrap_or(i32::MAX);
    let bitmap = SoftwareBitmap::CreateCopyFromBuffer(&buffer, BitmapPixelFormat::Bgra8, width, height)
        .map_err(|err| fail("the bitmap", err))?;
    let result = engine
        .RecognizeAsync(&bitmap)
        .and_then(|operation| operation.join())
        .map_err(|err| fail("recognizing", err))?;
    let mut out = Vec::new();
    for line in result.Lines().map_err(|err| fail("the lines", err))? {
        let text = line
            .Text()
            .map_err(|err| fail("a line", err))?
            .to_string_lossy();
        let mut rect: Option<(f32, f32, f32, f32)> = None;
        for word in line.Words().map_err(|err| fail("the words", err))? {
            let r = word.BoundingRect().map_err(|err| fail("a word", err))?;
            let (x0, y0, x1, y1) = (r.X, r.Y, r.X + r.Width, r.Y + r.Height);
            rect = Some(match rect {
                None => (x0, y0, x1, y1),
                Some((a, b, c, d)) => (a.min(x0), b.min(y0), c.max(x1), d.max(y1)),
            });
        }
        let Some((x0, y0, x1, y1)) = rect else {
            continue;
        };
        if text.trim().is_empty() {
            continue;
        }
        // Whole pixels around the words.
        #[allow(clippy::cast_possible_truncation)]
        let rect = Bounds {
            x: x0.floor() as i32,
            y: y0.floor() as i32,
            w: (x1.ceil() - x0.floor()) as i32,
            h: (y1.ceil() - y0.floor()) as i32,
        };
        out.push(OcrLine { text, rect });
    }
    Ok(out)
}

/// Tiles of at most `max`×`max` that cover `width`×`height`, overlapping.
fn tiles(width: u32, height: u32, max: u32) -> Vec<Bounds> {
    let starts = |size: u32| -> Vec<u32> {
        if size <= max {
            return vec![0];
        }
        let step = max - OVERLAP;
        let mut out: Vec<u32> = (0..size - OVERLAP).step_by(step as usize).collect();
        if let Some(&last) = out.last()
            && last + max < size
        {
            out.push(size - max);
        }
        out
    };
    let mut out = Vec::new();
    for y in starts(height) {
        for x in starts(width) {
            let w = max.min(width - x);
            let h = max.min(height - y);
            out.push(Bounds {
                x: i32::try_from(x).unwrap_or(0),
                y: i32::try_from(y).unwrap_or(0),
                w: i32::try_from(w).unwrap_or(0),
                h: i32::try_from(h).unwrap_or(0),
            });
        }
    }
    out
}

fn overlaps(a: Bounds, b: Bounds) -> bool {
    a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiles_cover_the_picture() {
        assert_eq!(tiles(100, 50, 2600).len(), 1);
        let many = tiles(6000, 3000, 2600);
        for x in [0, 2599, 4000, 5999] {
            for y in [0, 1500, 2999] {
                assert!(
                    many.iter()
                        .any(|t| x >= t.x && y >= t.y && x < t.x + t.w && y < t.y + t.h),
                    "{x},{y}"
                );
            }
        }
        assert!(many.iter().all(|t| t.w <= 2600 && t.h <= 2600));
    }
}
