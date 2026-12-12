//! Text lines of a window from its pixels: `ocrs` (batch 07 task 2).
//!
//! `ocrs` shrinks any picture to the detection model's fixed input before
//! looking for text, which loses the small print of a user interface on a
//! large window. So the detection runs here, tile by tile at full (or
//! doubled) resolution, and its probability map is turned into word boxes
//! with a smaller minimum than `ocrs` uses for documents: a lone «7» on a
//! calculator key is a word too. Layout and recognition are `ocrs`'s own.

use std::sync::{Arc, Mutex};
use std::time::Instant;

use guiro_core::{Bounds, Error, Image, Result};
use ocrs::{ImageSource, OcrEngine, OcrEngineParams};
use rten_imageproc::{RetrievalMode, RotatedRect, find_contours, min_area_rect, simplify_polygon};
use rten_tensor::NdTensor;
use rten_tensor::prelude::*;

use crate::detect::TextLine;
use crate::models;

/// What reads text off a picture. The provider takes any, so its tests run
/// without models.
pub trait TextReader: Send + Sync {
    /// Lines of text in `image`, in its coordinates.
    ///
    /// # Errors
    /// Whatever stops the reader: missing models, a failed download.
    fn read(&self, image: &Image) -> Result<Vec<TextLine>>;

    /// The text inside each of `regions` (image coordinates), read as one
    /// line each without looking for it first: the label of a key the
    /// detector passed over («=» on a calculator). `None` where there is none.
    ///
    /// # Errors
    /// As [`TextReader::read`].
    fn read_regions(&self, image: &Image, regions: &[Bounds]) -> Result<Vec<Option<TextLine>>> {
        let _ = image;
        Ok(vec![None; regions.len()])
    }
}

/// What a label read by [`TextReader::read_regions`] is worth: nothing said
/// it was text before it was read.
pub const REGION_CONFIDENCE: f32 = 0.5;

/// Pixels of a tile overlap the next one by this much, so a word on the
/// seam is whole in one of them.
const OVERLAP: usize = 48;
/// Word boxes smaller than this (in detection pixels) are noise.
const MIN_AREA: f32 = 40.0;
/// How far a word box is grown around the pixels the model marked (the
/// model is trained to mark a slightly smaller area than the word).
const EXPAND: f32 = 3.0;

/// `ocrs` with the models from the cache (downloaded at first use).
pub struct Ocr {
    engine: Mutex<Option<Arc<Engine>>>,
    /// Enlargement of the picture the detector looks for text in.
    scale: u32,
    /// Enlargement of the picture the recogniser reads the lines from.
    recognize: u32,
}

struct Engine {
    ocr: OcrEngine,
    /// The detection model's input, `(width, height)`.
    tile: (usize, usize),
}

impl Default for Ocr {
    fn default() -> Self {
        Self::new()
    }
}

impl Ocr {
    /// The picture is read at its own size: on GTK3 interface print that
    /// found more labels than doubling it (26 lines against 21, «7», «+»
    /// and «C» only at 1x) in a third of the time (batch 07, WSLg).
    /// `GUIRO_OCR_SCALE=2..4` enlarges it first, for measurements.
    #[must_use]
    pub fn new() -> Self {
        let factor = |name: &str, default: u32| {
            std::env::var(name)
                .ok()
                .and_then(|value| value.parse::<u32>().ok())
                .filter(|scale| (1..=4).contains(scale))
                .unwrap_or(default)
        };
        Self {
            engine: Mutex::new(None),
            scale: factor("GUIRO_OCR_SCALE", 1),
            recognize: factor("GUIRO_OCR_RECOGNIZE_SCALE", RECOGNIZE_SCALE),
        }
    }

    fn engine(&self) -> Result<Arc<Engine>> {
        let mut slot = self
            .engine
            .lock()
            .map_err(|_| Error::internal("the OCR engine lock is poisoned"))?;
        if let Some(engine) = slot.as_ref() {
            return Ok(engine.clone());
        }
        let [detection, recognition] = models::ensure()?;
        let load = |path: &std::path::Path| {
            rten::Model::load_file(path).map_err(|err| {
                Error::internal(format!("cannot load {}: {err}", path.display())).with_fix(format!(
                    "delete {} and run `guiro fetch ocr` again",
                    models::dir().display()
                ))
            })
        };
        let detection = load(&detection)?;
        let recognition = load(&recognition)?;
        let tile = input_size(&detection).unwrap_or((800, 600));
        let ocr = OcrEngine::new(OcrEngineParams {
            detection_model: Some(detection),
            recognition_model: Some(recognition),
            ..Default::default()
        })
        .map_err(|err| Error::internal(format!("OCR engine: {err}")))?;
        let engine = Arc::new(Engine { ocr, tile });
        *slot = Some(engine.clone());
        Ok(engine)
    }
}

/// The recogniser reads lines from the picture enlarged this much: see
/// [`Ocr::new`].
const RECOGNIZE_SCALE: u32 = 1;

/// `(width, height)` of a model whose input is `[batch, channels, H, W]`.
fn input_size(model: &rten::Model) -> Option<(usize, usize)> {
    let id = *model.input_ids().first()?;
    let shape = model.node_info(id)?.shape()?;
    match shape[..] {
        [_, _, rten::Dimension::Fixed(h), rten::Dimension::Fixed(w)] => Some((w, h)),
        _ => None,
    }
}

impl TextReader for Ocr {
    fn read(&self, image: &Image) -> Result<Vec<TextLine>> {
        let engine = self.engine()?;
        let started = Instant::now();
        let scaled = upscale(image, self.scale);
        let lines = engine.read(&scaled, self.recognize)?;
        let k = self.scale as i32;
        let out = lines
            .into_iter()
            .map(|line| TextLine {
                rect: Bounds {
                    x: line.rect.x / k,
                    y: line.rect.y / k,
                    w: (line.rect.w + k - 1) / k,
                    h: (line.rect.h + k - 1) / k,
                },
                ..line
            })
            .collect();
        let out = merge_neighbours(out);
        if std::env::var_os("GUIRO_OCR_DEBUG").is_some() {
            eprintln!(
                "guiro: OCR of {}x{} (x{}) in {} ms",
                image.width,
                image.height,
                self.scale,
                started.elapsed().as_millis()
            );
        }
        Ok(out)
    }

    fn read_regions(&self, image: &Image, regions: &[Bounds]) -> Result<Vec<Option<TextLine>>> {
        if regions.is_empty() {
            return Ok(Vec::new());
        }
        let engine = self.engine()?;
        let lines: Vec<Vec<RotatedRect>> = regions
            .iter()
            .map(|r| {
                vec![RotatedRect::from_rect(rten_imageproc::Rect::from_tlhw(
                    r.y as f32, r.x as f32, r.h as f32, r.w as f32,
                ))]
            })
            .collect();
        let texts = engine.recognize(image, &lines, self.recognize)?;
        Ok(regions
            .iter()
            .zip(texts)
            .map(|(rect, text)| {
                // The recogniser reads a lone «=» as «E» or «D» however it is
                // cropped; two equal bars, one above the other, are «=».
                let text = match symbol(image, *rect) {
                    Some(symbol) => symbol.to_owned(),
                    None => text?.to_string().trim().to_owned(),
                };
                (!text.is_empty()).then_some(TextLine {
                    text,
                    rect: *rect,
                    confidence: REGION_CONFIDENCE,
                })
            })
            .collect())
    }
}

/// How much of its height a line of one word gets above and below before
/// recognition. Measured on gtk3-sample: 0.1 reads «7» as «A», 0.2 and 0.3
/// read every label, 0.5 loses «5».
const SINGLE_WORD_PAD: f32 = 0.2;

/// How many times a line of one word is enlarged before recognition, at
/// least (see `Engine::recognize`).
const SINGLE_WORD_SCALE: u32 = 2;

/// A sign the recogniser misreads, told by its shape: `=` is two bars of
/// the same width, one above the other, `-` one bar, and nothing else is
/// drawn in `r`.
#[must_use]
pub fn symbol(image: &Image, r: Bounds) -> Option<&'static str> {
    let x0 = r.x.max(0);
    let y0 = r.y.max(0);
    let x1 = (r.x + r.w).min(image.width as i32);
    let y1 = (r.y + r.h).min(image.height as i32);
    if x1 - x0 < 3 || y1 - y0 < 3 {
        return None;
    }
    let (w, h) = ((x1 - x0) as usize, (y1 - y0) as usize);
    let luminance = |x: usize, y: usize| -> f32 {
        let i = ((y0 as usize + y) * image.width as usize + x0 as usize + x) * 4;
        let p = &image.rgba[i..i + 3];
        0.299 * f32::from(p[0]) + 0.587 * f32::from(p[1]) + 0.114 * f32::from(p[2])
    };
    let mut values: Vec<f32> = (0..h)
        .flat_map(|y| (0..w).map(move |x| (x, y)))
        .map(|(x, y)| luminance(x, y))
        .collect();
    values.sort_by(f32::total_cmp);
    let median = values[values.len() / 2];
    let ink: Vec<bool> = (0..h)
        .flat_map(|y| (0..w).map(move |x| (x, y)))
        .map(|(x, y)| (luminance(x, y) - median).abs() > 60.0)
        .collect();
    // Connected pieces of ink (4-neighbours) as (x0, y0, x1, y1, pixels).
    let mut seen = vec![false; w * h];
    let mut pieces: Vec<(usize, usize, usize, usize, usize)> = Vec::new();
    for start in 0..w * h {
        if !ink[start] || seen[start] {
            continue;
        }
        let mut stack = vec![start];
        seen[start] = true;
        let mut piece = (w, h, 0, 0, 0);
        while let Some(i) = stack.pop() {
            let (x, y) = (i % w, i / w);
            piece = (
                piece.0.min(x),
                piece.1.min(y),
                piece.2.max(x),
                piece.3.max(y),
                piece.4 + 1,
            );
            let mut near = Vec::with_capacity(4);
            if x > 0 {
                near.push(i - 1);
            }
            if x + 1 < w {
                near.push(i + 1);
            }
            if y > 0 {
                near.push(i - w);
            }
            if y + 1 < h {
                near.push(i + w);
            }
            for j in near {
                if ink[j] && !seen[j] {
                    seen[j] = true;
                    stack.push(j);
                }
            }
        }
        if piece.4 >= 3 {
            pieces.push(piece);
        }
    }
    let width = |p: (usize, usize, usize, usize, usize)| p.2 - p.0 + 1;
    let height = |p: (usize, usize, usize, usize, usize)| p.3 - p.1 + 1;
    let bar =
        |p| width(p) >= 4 && height(p) * 3 <= width(p) && p.4 * 10 >= width(p) * height(p) * 7;
    let (top, bottom) = match pieces[..] {
        [one] => return bar(one).then_some("-"),
        [a, b] if a.1 <= b.1 => (a, b),
        [a, b] => (b, a),
        _ => return None,
    };
    let overlap = top.2.min(bottom.2) as i64 - top.0.max(bottom.0) as i64 + 1;
    let same = overlap * 10 >= width(top).max(width(bottom)) as i64 * 8;
    (bar(top) && bar(bottom) && same && bottom.1 > top.3 + 1).then_some("=")
}

/// Words of one row that `ocrs` left as separate lines («Full» and «scan»
/// of one check box label) are joined when the gap between them is no
/// wider than a space or two (half the text height).
#[must_use]
pub fn merge_neighbours(mut lines: Vec<TextLine>) -> Vec<TextLine> {
    // Left to right, so a word is met after the one before it even when it
    // sits a pixel higher («Detailed» then «report»).
    lines.sort_by_key(|line| (line.rect.x, line.rect.y));
    let mut out: Vec<TextLine> = Vec::new();
    'next: for line in lines {
        for prev in out.iter_mut().rev() {
            let (a, b) = (prev.rect, line.rect);
            let top = a.y.max(b.y);
            let bottom = (a.y + a.h).min(b.y + b.h);
            let same_row = bottom - top >= a.h.min(b.h) / 2;
            let gap = b.x - (a.x + a.w);
            if same_row && gap >= -2 && gap <= a.h.max(b.h) / 2 {
                prev.text = format!("{} {}", prev.text, line.text);
                let x1 = (a.x + a.w).max(b.x + b.w);
                let y1 = (a.y + a.h).max(b.y + b.h);
                prev.rect = Bounds {
                    x: a.x.min(b.x),
                    y: a.y.min(b.y),
                    w: x1 - a.x.min(b.x),
                    h: y1 - a.y.min(b.y),
                };
                prev.confidence = prev.confidence.min(line.confidence);
                continue 'next;
            }
        }
        out.push(line);
    }
    out.sort_by_key(|line| (line.rect.y, line.rect.x));
    out
}

impl Engine {
    /// The text of `lines` (boxes in `image`), read from `image` enlarged
    /// `k` times; a line of one word at least [`SINGLE_WORD_SCALE`] times:
    /// the glyph of a lone «9», «0» or «%» in 9-point print is too small to
    /// tell from «g», «O» or nothing. Lines of several words stay at `k`:
    /// enlarged, a radio button's circle runs into its label («OQuick»).
    fn recognize(
        &self,
        image: &Image,
        lines: &[Vec<RotatedRect>],
        k: u32,
    ) -> Result<Vec<Option<ocrs::TextLine>>> {
        let single = k.max(SINGLE_WORD_SCALE);
        if single == k {
            return self.recognize_at(image, lines, k);
        }
        let (ones, many): (Vec<usize>, Vec<usize>) =
            (0..lines.len()).partition(|&i| lines[i].len() == 1);
        let pick = |indices: &[usize]| -> Vec<Vec<RotatedRect>> {
            indices.iter().map(|&i| lines[i].clone()).collect()
        };
        let mut out: Vec<Option<ocrs::TextLine>> = vec![None; lines.len()];
        for (indices, scale) in [(ones, single), (many, k)] {
            if indices.is_empty() {
                continue;
            }
            let texts = self.recognize_at(image, &pick(&indices), scale)?;
            for (i, text) in indices.into_iter().zip(texts) {
                out[i] = text;
            }
        }
        Ok(out)
    }

    fn recognize_at(
        &self,
        image: &Image,
        lines: &[Vec<RotatedRect>],
        k: u32,
    ) -> Result<Vec<Option<ocrs::TextLine>>> {
        let fail = |err: ocrs::OcrError| Error::internal(format!("OCR: {err}"));
        let big = upscale(image, k);
        let source = ImageSource::from_bytes(&big.rgba, (big.width, big.height))
            .map_err(|err| Error::internal(format!("OCR input: {err}")))?;
        let input = self.ocr.prepare_input(source).map_err(fail)?;
        let f = k as f32;
        let scaled: Vec<Vec<RotatedRect>> = lines
            .iter()
            .map(|line| {
                // A line of one word gets room above and below: cropped
                // tight, a lone «7» reads «T» (gtk3-sample, batch 07).
                let pad = if line.len() == 1 {
                    SINGLE_WORD_PAD
                } else {
                    0.0
                };
                line.iter()
                    .map(|rect| {
                        let c = rect.center();
                        RotatedRect::new(
                            rten_imageproc::PointF::from_yx(c.y * f, c.x * f),
                            rect.up_axis(),
                            rect.width() * f,
                            rect.height() * (1.0 + 2.0 * pad) * f,
                        )
                    })
                    .collect()
            })
            .collect();
        self.ocr.recognize_text(&input, &scaled).map_err(fail)
    }

    fn read(&self, image: &Image, recognize: u32) -> Result<Vec<TextLine>> {
        let fail = |err: ocrs::OcrError| Error::internal(format!("OCR: {err}"));
        let source = ImageSource::from_bytes(&image.rgba, (image.width, image.height))
            .map_err(|err| Error::internal(format!("OCR input: {err}")))?;
        let input = self.ocr.prepare_input(source).map_err(fail)?;
        let probability = self.text_pixels(image)?;
        let threshold = std::env::var("GUIRO_OCR_THRESHOLD")
            .ok()
            .and_then(|value| value.parse::<f32>().ok())
            .unwrap_or_else(|| self.ocr.detection_threshold());
        let mask = probability.map(|p| *p > threshold);
        let words: Vec<RotatedRect> = find_contours(mask.view(), RetrievalMode::External)
            .iter()
            .filter_map(|polygon| {
                let points: Vec<_> = polygon.iter().map(|p| p.to_f32()).collect();
                let simplified = simplify_polygon(&points, 2.0);
                min_area_rect(&simplified).map(|mut rect| {
                    rect.resize(rect.width() + 2.0 * EXPAND, rect.height() + 2.0 * EXPAND);
                    rect
                })
            })
            .filter(|rect| rect.area() >= MIN_AREA)
            .collect();
        let lines: Vec<Vec<RotatedRect>> = self
            .ocr
            .find_text_lines(&input, &words)
            .into_iter()
            .flat_map(split_at_gaps)
            .collect();
        let texts = self.recognize(image, &lines, recognize)?;
        if std::env::var_os("GUIRO_OCR_DEBUG").is_some() {
            eprintln!(
                "guiro: OCR found {} word boxes, {} lines",
                words.len(),
                lines.len()
            );
            for (boxes, text) in lines.iter().zip(&texts) {
                let rect = union(boxes, image.width, image.height);
                eprintln!(
                    "guiro:   {:?} at {},{} {}x{} ({} words)",
                    text.as_ref().map(ToString::to_string),
                    rect.x,
                    rect.y,
                    rect.w,
                    rect.h,
                    boxes.len()
                );
            }
        }
        let mut out = Vec::new();
        for (boxes, text) in lines.iter().zip(texts) {
            let Some(text) = text else { continue };
            let text = text.to_string().trim().to_owned();
            if text.is_empty() {
                continue;
            }
            let rect = union(boxes, image.width, image.height);
            out.push(TextLine {
                confidence: confidence(&probability, rect, threshold),
                text,
                rect,
            });
        }
        Ok(out)
    }

    /// The detection model's text probability for every pixel, tile by tile.
    fn text_pixels(&self, image: &Image) -> Result<NdTensor<f32, 2>> {
        let (width, height) = (image.width as usize, image.height as usize);
        let (tile_w, tile_h) = self.tile;
        let mut map = NdTensor::<f32, 2>::zeros([height, width]);
        for y0 in starts(height, tile_h) {
            for x0 in starts(width, tile_w) {
                let w = tile_w.min(width - x0);
                let h = tile_h.min(height - y0);
                let mut bytes = Vec::with_capacity(w * h * 4);
                for y in y0..y0 + h {
                    let row = (y * width + x0) * 4;
                    bytes.extend_from_slice(&image.rgba[row..row + w * 4]);
                }
                let source = ImageSource::from_bytes(&bytes, (w as u32, h as u32))
                    .map_err(|err| Error::internal(format!("OCR input: {err}")))?;
                let input = self
                    .ocr
                    .prepare_input(source)
                    .map_err(|err| Error::internal(format!("OCR: {err}")))?;
                let part = self
                    .ocr
                    .detect_text_pixels(&input)
                    .map_err(|err| Error::internal(format!("OCR: {err}")))?;
                for y in 0..h {
                    for x in 0..w {
                        let value = part[[y, x]];
                        let cell = &mut map[[y0 + y, x0 + x]];
                        if value > *cell {
                            *cell = value;
                        }
                    }
                }
            }
        }
        Ok(map)
    }
}

/// `ocrs` groups every word of a row into one line, as in a document; in a
/// window a wide gap separates controls («Scan» and «Reports» side by side).
/// A line is cut where the gap between two words is wider than the text is
/// high (a space is about a third of it).
fn split_at_gaps(line: Vec<RotatedRect>) -> Vec<Vec<RotatedRect>> {
    let mut boxes: Vec<(f32, f32, f32, RotatedRect)> = line
        .into_iter()
        .map(|rect| {
            let (mut x0, mut x1, mut y0, mut y1) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
            for corner in rect.corners() {
                x0 = x0.min(corner.x);
                x1 = x1.max(corner.x);
                y0 = y0.min(corner.y);
                y1 = y1.max(corner.y);
            }
            (x0, x1, y1 - y0, rect)
        })
        .collect();
    boxes.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<Vec<RotatedRect>> = Vec::new();
    let mut right = f32::MIN;
    let mut tallest = 0.0f32;
    for (x0, x1, height, rect) in boxes {
        // Boxes are grown by `EXPAND` on each side: that much of the gap is
        // not really there.
        let gap = x0 - right + 2.0 * EXPAND;
        let text_height = (height - 2.0 * EXPAND).max(1.0);
        match out.last_mut() {
            Some(current) if gap <= tallest.max(text_height) * 1.2 => {
                current.push(rect);
                tallest = tallest.max(text_height);
            }
            _ => {
                out.push(vec![rect]);
                tallest = text_height;
            }
        }
        right = right.max(x1);
    }
    out
}

/// Tile origins along one side: the last tile ends at the edge.
fn starts(length: usize, tile: usize) -> Vec<usize> {
    if length <= tile {
        return vec![0];
    }
    let step = tile.saturating_sub(OVERLAP).max(1);
    let mut out: Vec<usize> = (0..length - tile).step_by(step).collect();
    out.push(length - tile);
    out
}

/// The axis-aligned box around a line's word boxes, inside the image.
fn union(boxes: &[RotatedRect], width: u32, height: u32) -> Bounds {
    let mut x0 = f32::MAX;
    let mut y0 = f32::MAX;
    let mut x1 = f32::MIN;
    let mut y1 = f32::MIN;
    for rect in boxes {
        for corner in rect.corners() {
            x0 = x0.min(corner.x);
            y0 = y0.min(corner.y);
            x1 = x1.max(corner.x);
            y1 = y1.max(corner.y);
        }
    }
    let x0 = (x0.floor() as i32).clamp(0, width as i32);
    let y0 = (y0.floor() as i32).clamp(0, height as i32);
    let x1 = (x1.ceil() as i32).clamp(0, width as i32);
    let y1 = (y1.ceil() as i32).clamp(0, height as i32);
    Bounds {
        x: x0,
        y: y0,
        w: (x1 - x0).max(1),
        h: (y1 - y0).max(1),
    }
}

/// Mean text probability of the pixels the detector counted as text inside
/// `rect`: how sure it was about this line.
fn confidence(map: &NdTensor<f32, 2>, rect: Bounds, threshold: f32) -> f32 {
    let [height, width] = map.shape();
    let mut sum = 0.0f64;
    let mut count = 0u32;
    for y in rect.y.max(0) as usize..((rect.y + rect.h) as usize).min(height) {
        for x in rect.x.max(0) as usize..((rect.x + rect.w) as usize).min(width) {
            let p = map[[y, x]];
            if p > threshold {
                sum += f64::from(p);
                count += 1;
            }
        }
    }
    if count == 0 {
        0.0
    } else {
        ((sum / f64::from(count)) as f32 * 100.0).round() / 100.0
    }
}

/// The picture `k` times larger, bilinear: detection and recognition were
/// trained on text larger than interface print.
#[must_use]
pub fn upscale(image: &Image, k: u32) -> Image {
    if k <= 1 {
        return image.clone();
    }
    let (w, h) = (image.width as usize, image.height as usize);
    let (nw, nh) = (w * k as usize, h * k as usize);
    let mut out = vec![0u8; nw * nh * 4];
    let kf = k as f32;
    for y in 0..nh {
        let sy = ((y as f32 + 0.5) / kf - 0.5).clamp(0.0, (h - 1) as f32);
        let y0 = sy.floor() as usize;
        let y1 = (y0 + 1).min(h - 1);
        let fy = sy - y0 as f32;
        for x in 0..nw {
            let sx = ((x as f32 + 0.5) / kf - 0.5).clamp(0.0, (w - 1) as f32);
            let x0 = sx.floor() as usize;
            let x1 = (x0 + 1).min(w - 1);
            let fx = sx - x0 as f32;
            for c in 0..4 {
                let at = |xx: usize, yy: usize| f32::from(image.rgba[(yy * w + xx) * 4 + c]);
                let top = at(x0, y0) * (1.0 - fx) + at(x1, y0) * fx;
                let bottom = at(x0, y1) * (1.0 - fx) + at(x1, y1) * fx;
                out[(y * nw + x) * 4 + c] = (top * (1.0 - fy) + bottom * fy).round() as u8;
            }
        }
    }
    Image {
        width: nw as u32,
        height: nh as u32,
        rgba: out,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiles_cover_the_side_and_end_at_the_edge() {
        assert_eq!(starts(500, 800), [0]);
        let tiles = starts(2000, 800);
        assert_eq!(tiles.first(), Some(&0));
        assert_eq!(tiles.last(), Some(&1200));
        for pair in tiles.windows(2) {
            assert!(pair[1] - pair[0] <= 800 - OVERLAP);
        }
    }

    #[test]
    fn words_of_one_row_join_and_separate_controls_do_not() {
        let line = |text: &str, x, y, w, h| TextLine {
            text: text.to_owned(),
            rect: Bounds { x, y, w, h },
            confidence: 0.8,
        };
        let merged = merge_neighbours(vec![
            line("scan", 64, 216, 30, 11),
            line("Full", 36, 212, 23, 16),
            line("Detailed", 171, 214, 56, 12),
            line("Next row", 36, 240, 60, 14),
            // A word a pixel above the one before it (WinForms, 96 dpi).
            line("report", 73, 269, 32, 14),
            line("O", 12, 270, 14, 13),
            line("Detailed", 30, 270, 42, 11),
        ]);
        let texts: Vec<&str> = merged.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(
            texts,
            ["Full scan", "Detailed", "Next row", "O Detailed report"]
        );
        assert_eq!(
            merged[0].rect,
            Bounds {
                x: 36,
                y: 212,
                w: 58,
                h: 16
            }
        );
    }

    #[test]
    fn upscaling_keeps_flat_colours_and_doubles_the_size() {
        let image = Image::new(2, 1, vec![10, 20, 30, 255, 10, 20, 30, 255]).unwrap();
        let big = upscale(&image, 2);
        assert_eq!((big.width, big.height), (4, 2));
        assert!(big.rgba.chunks(4).all(|p| p == [10, 20, 30, 255]));
    }
}
