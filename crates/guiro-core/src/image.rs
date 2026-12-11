//! Pixels of a window, an element or the screen (§5 `screenshot`, batch 06),
//! as straight RGBA, and their PNG encoding.

use crate::error::{Error, Result};
use crate::node::Bounds;

/// An RGBA image, rows top to bottom, 4 bytes a pixel, no padding.
#[derive(Clone, PartialEq, Eq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl std::fmt::Debug for Image {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Image({}x{})", self.width, self.height)
    }
}

impl Image {
    /// # Errors
    /// `internal` when `rgba` is not `width * height * 4` bytes.
    pub fn new(width: u32, height: u32, rgba: Vec<u8>) -> Result<Self> {
        let expected = usize::try_from(u64::from(width) * u64::from(height) * 4).unwrap_or(0);
        if rgba.len() != expected || width == 0 || height == 0 {
            return Err(Error::internal(format!(
                "an image of {width}x{height} needs {expected} bytes, got {}",
                rgba.len()
            )));
        }
        Ok(Self {
            width,
            height,
            rgba,
        })
    }

    /// The part of the image inside `rect` (image coordinates), clipped to
    /// the image. `not_found` when nothing of `rect` is inside.
    pub fn crop(&self, rect: Bounds) -> Result<Self> {
        let width = i64::from(self.width);
        let height = i64::from(self.height);
        let x0 = i64::from(rect.x).clamp(0, width);
        let y0 = i64::from(rect.y).clamp(0, height);
        let x1 = (i64::from(rect.x) + i64::from(rect.w)).clamp(0, width);
        let y1 = (i64::from(rect.y) + i64::from(rect.h)).clamp(0, height);
        if x1 <= x0 || y1 <= y0 {
            return Err(Error::not_found(format!(
                "the element ({},{} {}x{}) is outside the captured {}x{} picture",
                rect.x, rect.y, rect.w, rect.h, self.width, self.height
            )));
        }
        let row = usize::try_from(width * 4).unwrap_or(0);
        let mut out = Vec::with_capacity(usize::try_from((x1 - x0) * (y1 - y0) * 4).unwrap_or(0));
        for y in y0..y1 {
            let start =
                usize::try_from(y).unwrap_or(0) * row + usize::try_from(x0 * 4).unwrap_or(0);
            let end = start + usize::try_from((x1 - x0) * 4).unwrap_or(0);
            out.extend_from_slice(&self.rgba[start..end]);
        }
        Self::new(
            u32::try_from(x1 - x0).unwrap_or(0),
            u32::try_from(y1 - y0).unwrap_or(0),
            out,
        )
    }

    /// How many different colours the image has, up to `limit`: batch 00
    /// told a real picture from a black one by this (47 in a sample of
    /// kesl-gui), and so do the tests.
    #[must_use]
    pub fn distinct_colors(&self, limit: usize) -> usize {
        let mut seen = std::collections::HashSet::new();
        for pixel in self.rgba.as_chunks::<4>().0 {
            seen.insert([pixel[0], pixel[1], pixel[2]]);
            if seen.len() >= limit {
                break;
            }
        }
        seen.len()
    }

    /// PNG bytes (8-bit RGBA).
    ///
    /// # Errors
    /// `internal` when the encoder fails, which only a broken image can cause.
    pub fn to_png(&self) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut out, self.width, self.height);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.set_compression(png::Compression::Fast);
            let mut writer = encoder
                .write_header()
                .map_err(|err| Error::internal(format!("PNG header: {err}")))?;
            writer
                .write_image_data(&self.rgba)
                .map_err(|err| Error::internal(format!("PNG data: {err}")))?;
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checker() -> Image {
        // 3x2: red green blue / white black red
        let rgba = vec![
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, //
            255, 255, 255, 255, 0, 0, 0, 255, 255, 0, 0, 255,
        ];
        Image::new(3, 2, rgba).unwrap()
    }

    #[test]
    fn crop_clips_to_the_image() {
        let image = checker();
        let part = image
            .crop(Bounds {
                x: 1,
                y: 1,
                w: 10,
                h: 10,
            })
            .unwrap();
        assert_eq!((part.width, part.height), (2, 1));
        assert_eq!(part.rgba, [0, 0, 0, 255, 255, 0, 0, 255]);
        let outside = image.crop(Bounds {
            x: 5,
            y: 0,
            w: 2,
            h: 2,
        });
        assert_eq!(outside.unwrap_err().code, crate::ErrorCode::NotFound);
    }

    #[test]
    fn png_starts_with_the_signature_and_counts_colors() {
        let image = checker();
        let png = image.to_png().unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!(image.distinct_colors(100), 5);
        assert!(Image::new(2, 2, vec![0; 3]).is_err());
    }
}
