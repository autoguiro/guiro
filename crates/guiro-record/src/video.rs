//! One frame out of a recording, decoded by the same OpenH264 (batch 23
//! task 10): tests and the acceptance scripts check what a frame shows.

use std::path::Path;

use guiro_core::{Error, Image, Result};
use openh264::decoder::{Decoder, DecoderConfig};
use openh264::formats::YUVSource;

use crate::{codec, mp4};

/// The picture shown at `ms` milliseconds into the video at `path`.
///
/// # Errors
/// `usage` for a file that is not a guiro MP4 or a time past its end;
/// what [`codec::api`] returns; `internal` when decoding fails.
pub fn frame_at(path: &Path, ms: u64) -> Result<Image> {
    let bytes = std::fs::read(path)
        .map_err(|err| Error::usage(format!("cannot read {}: {err}", path.display())))?;
    let parsed = mp4::read(&bytes)
        .map_err(|err| Error::usage(format!("{} is not a guiro MP4: {err}", path.display())))?;
    let shown = parsed
        .samples
        .iter()
        .rposition(|sample| sample.time <= ms)
        .ok_or_else(|| Error::usage(format!("{} has no frame at {ms} ms", path.display())))?;
    let last = &parsed.samples[shown];
    if ms >= last.time + u64::from(last.duration) {
        return Err(Error::usage(format!(
            "{} ends at {} ms",
            path.display(),
            last.time + u64::from(last.duration)
        )));
    }
    let start = parsed.samples[..=shown]
        .iter()
        .rposition(|sample| sample.sync)
        .unwrap_or(0);

    let mut decoder = Decoder::with_api_config(codec::api()?, DecoderConfig::new())
        .map_err(|err| Error::internal(format!("cannot start the decoder: {err}")))?;
    let mut parameters = Vec::new();
    for unit in [&parsed.sps, &parsed.pps] {
        parameters.extend_from_slice(&[0, 0, 0, 1]);
        parameters.extend_from_slice(unit);
    }
    let mut picture = None;
    for (n, sample) in parsed.samples[start..=shown].iter().enumerate() {
        let mut packet = if n == 0 {
            parameters.clone()
        } else {
            Vec::new()
        };
        packet.extend(mp4::annex_b(&sample.data));
        let decoded = decoder.decode(&packet).map_err(|err| {
            Error::internal(format!("cannot decode at {} ms: {err}", sample.time))
        })?;
        if let Some(yuv) = decoded {
            let (width, height) = yuv.dimensions();
            let mut rgba = vec![0u8; width * height * 4];
            yuv.write_rgba8(&mut rgba);
            picture = Some(Image::new(
                u32::try_from(width).unwrap_or(0),
                u32::try_from(height).unwrap_or(0),
                rgba,
            )?);
        }
    }
    picture.ok_or_else(|| Error::internal(format!("no picture decoded at {ms} ms")))
}
