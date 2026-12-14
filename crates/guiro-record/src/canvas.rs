//! The video's size (task 3): fixed by the first frame — even sides, at most
//! [`MAX_SIDE`] on the longer one — and every later frame fitted into it
//! with black bars, keeping its proportions.

use guiro_core::Image;

/// The longer side of a video, at most.
pub const MAX_SIDE: u32 = 1920;
/// Either side, at least: one H.264 macroblock.
pub const MIN_SIDE: u32 = 16;

/// The video size for a first frame of `width`×`height`.
#[must_use]
pub fn video_size(width: u32, height: u32) -> (u32, u32) {
    let longer = width.max(height).max(1);
    let (w, h) = if longer > MAX_SIDE {
        let scale = f64::from(MAX_SIDE) / f64::from(longer);
        (scaled(width, scale), scaled(height, scale))
    } else {
        (width, height)
    };
    // OpenH264 encodes nothing below one macroblock: a tiny element gets
    // black bars around it.
    ((w & !1).max(MIN_SIDE), (h & !1).max(MIN_SIDE))
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn scaled(side: u32, scale: f64) -> u32 {
    (f64::from(side) * scale).round() as u32
}

/// `image` fitted into a `width`×`height` RGBA canvas: centred, scaled down
/// (never up) to fit, black around it. A frame one pixel larger than the
/// canvas (an odd side made even) is cropped rather than resampled.
#[must_use]
pub fn fit(image: &Image, width: u32, height: u32) -> Vec<u8> {
    let (cw, ch) = (width as usize, height as usize);
    let mut canvas = vec![0u8; cw * ch * 4];
    for pixel in canvas.as_chunks_mut::<4>().0 {
        pixel[3] = 255;
    }
    let (iw, ih) = (image.width, image.height);
    if iw == 0 || ih == 0 {
        return canvas;
    }
    let near = iw <= width + 1 && ih <= height + 1;
    let scale = if near {
        1.0
    } else {
        (f64::from(width) / f64::from(iw))
            .min(f64::from(height) / f64::from(ih))
            .min(1.0)
    };
    let (dw, dh) = (
        scaled(iw, scale).clamp(1, width) as usize,
        scaled(ih, scale).clamp(1, height) as usize,
    );
    let (ox, oy) = ((cw - dw) / 2, (ch - dh) / 2);
    let src = &image.rgba;
    let stride = iw as usize * 4;
    if (scale - 1.0).abs() < f64::EPSILON {
        for y in 0..dh {
            let from = y * stride;
            let to = ((oy + y) * cw + ox) * 4;
            canvas[to..to + dw * 4].copy_from_slice(&src[from..from + dw * 4]);
        }
        return canvas;
    }
    // Area average over the source pixels each canvas pixel covers: text
    // stays readable when a 4K screen is halved.
    let step_x = f64::from(iw) / dw as f64;
    let step_y = f64::from(ih) / dh as f64;
    for y in 0..dh {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let (y0, y1) = (
            (y as f64 * step_y) as usize,
            (((y + 1) as f64 * step_y).ceil() as usize).min(ih as usize),
        );
        for x in 0..dw {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let (x0, x1) = (
                (x as f64 * step_x) as usize,
                (((x + 1) as f64 * step_x).ceil() as usize).min(iw as usize),
            );
            let mut sum = [0u32; 3];
            let mut count = 0u32;
            for sy in y0..y1.max(y0 + 1) {
                let row = sy * stride;
                for sx in x0..x1.max(x0 + 1) {
                    let at = row + sx * 4;
                    sum[0] += u32::from(src[at]);
                    sum[1] += u32::from(src[at + 1]);
                    sum[2] += u32::from(src[at + 2]);
                    count += 1;
                }
            }
            let to = ((oy + y) * cw + ox + x) * 4;
            for channel in 0..3 {
                canvas[to + channel] = u8::try_from(sum[channel] / count.max(1)).unwrap_or(255);
            }
        }
    }
    canvas
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(width: u32, height: u32, rgb: [u8; 3]) -> Image {
        let mut rgba = Vec::new();
        for _ in 0..width * height {
            rgba.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
        }
        Image::new(width, height, rgba).unwrap()
    }

    #[test]
    fn the_first_frame_fixes_an_even_size_within_the_limit() {
        assert_eq!(video_size(1920, 1080), (1920, 1080));
        assert_eq!(video_size(801, 601), (800, 600));
        assert_eq!(video_size(3840, 2160), (1920, 1080));
        assert_eq!(video_size(1000, 4000), (480, 1920));
        assert_eq!(video_size(1, 1), (16, 16));
        assert_eq!(video_size(80, 24), (80, 24));
    }

    #[test]
    fn a_larger_frame_shrinks_into_the_canvas_with_black_bars() {
        let canvas = fit(&solid(400, 100, [200, 100, 50]), 200, 100);
        // 400×100 into 200×100: 200×50, rows 25..75.
        let at = |x: usize, y: usize| &canvas[(y * 200 + x) * 4..(y * 200 + x) * 4 + 3];
        assert_eq!(at(10, 10), [0, 0, 0]);
        assert_eq!(at(10, 50), [200, 100, 50]);
        assert_eq!(at(199, 74), [200, 100, 50]);
        assert_eq!(at(199, 75), [0, 0, 0]);
        // An odd frame against its even canvas: cropped, not resampled.
        let canvas = fit(&solid(201, 101, [9, 9, 9]), 200, 100);
        assert_eq!(&canvas[..3], [9, 9, 9]);
        // A smaller one: centred, not enlarged.
        let canvas = fit(&solid(100, 50, [9, 9, 9]), 200, 100);
        assert_eq!(&canvas[..3], [0, 0, 0]);
        let middle = (50 * 200 + 100) * 4;
        assert_eq!(&canvas[middle..middle + 3], [9, 9, 9]);
    }
}
