//! Fragmented MP4 with one H.264 track (D21): `ftyp` and `moov` first, then
//! a `moof` + `mdat` per second of video, so a recording cut short (kill,
//! panic, power) plays up to its last fragment. Durations are per sample in
//! milliseconds (variable frame rate). On a clean finish the `moov` is
//! written again with the total duration (same size, same place).
//!
//! The reader half parses what the writer writes: tests, and frame
//! extraction for the acceptance scripts (`guiro frame`).

use std::io::{Seek, SeekFrom, Write};

/// Track time base: milliseconds.
pub const TIMESCALE: u32 = 1000;

/// One encoded picture: the NAL units without start codes, each prefixed
/// by its length (`avcC` with 4-byte lengths), parameter sets left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sample {
    pub data: Vec<u8>,
    /// Milliseconds from the start of the video.
    pub time: u64,
    pub duration: u32,
    /// An IDR picture: playback may start here.
    pub sync: bool,
}

/// Writes the boxes into `out`.
pub struct Muxer<W: Write + Seek> {
    out: W,
    width: u16,
    height: u16,
    sps: Vec<u8>,
    pps: Vec<u8>,
    moov_at: u64,
    sequence: u32,
    pending: Vec<Sample>,
    end: u64,
}

impl<W: Write + Seek> Muxer<W> {
    /// Writes `ftyp` and `moov` for a `width`×`height` video whose sequence
    /// and picture parameter sets are `sps` and `pps`.
    ///
    /// # Errors
    /// What writing to `out` returns.
    pub fn new(
        mut out: W,
        width: u16,
        height: u16,
        sps: &[u8],
        pps: &[u8],
    ) -> std::io::Result<Self> {
        let ftyp = boxed(b"ftyp", |b| {
            b.extend_from_slice(b"isom");
            put32(b, 0x200);
            for brand in [b"isom", b"iso2", b"iso6", b"avc1", b"mp41"] {
                b.extend_from_slice(brand);
            }
        });
        out.write_all(&ftyp)?;
        let moov_at = ftyp.len() as u64;
        let mut muxer = Self {
            out,
            width,
            height,
            sps: sps.to_vec(),
            pps: pps.to_vec(),
            moov_at,
            sequence: 0,
            pending: Vec::new(),
            end: 0,
        };
        let moov = muxer.moov(0);
        muxer.out.write_all(&moov)?;
        muxer.out.flush()?;
        Ok(muxer)
    }

    /// Queues a sample for the next fragment.
    pub fn push(&mut self, sample: Sample) {
        self.end = self.end.max(sample.time + u64::from(sample.duration));
        self.pending.push(sample);
    }

    /// Milliseconds of video queued and not yet written.
    #[must_use]
    pub fn pending_ms(&self) -> u64 {
        self.pending
            .first()
            .map_or(0, |first| self.end.saturating_sub(first.time))
    }

    /// Writes the queued samples as one `moof` + `mdat`.
    ///
    /// # Errors
    /// What writing to `out` returns.
    pub fn flush_fragment(&mut self) -> std::io::Result<()> {
        if self.pending.is_empty() {
            return Ok(());
        }
        self.sequence += 1;
        let samples = std::mem::take(&mut self.pending);
        let moof = |data_offset: u32| {
            boxed(b"moof", |b| {
                b.extend(full(b"mfhd", 0, 0, |b| put32(b, self.sequence)));
                b.extend(boxed(b"traf", |b| {
                    // default-base-is-moof
                    b.extend(full(b"tfhd", 0, 0x02_0000, |b| put32(b, 1)));
                    b.extend(full(b"tfdt", 1, 0, |b| put64(b, samples[0].time)));
                    // data offset, sample durations, sizes and flags
                    b.extend(full(b"trun", 0, 0x0701, |b| {
                        put32(b, u32::try_from(samples.len()).unwrap_or(u32::MAX));
                        put32(b, data_offset);
                        for sample in &samples {
                            put32(b, sample.duration);
                            put32(b, u32::try_from(sample.data.len()).unwrap_or(u32::MAX));
                            put32(
                                b,
                                if sample.sync {
                                    0x0200_0000
                                } else {
                                    0x0101_0000
                                },
                            );
                        }
                    }));
                }));
            })
        };
        let size = moof(0).len();
        let header = u32::try_from(size + 8).unwrap_or(u32::MAX);
        let moof = moof(header);
        let payload: usize = samples.iter().map(|sample| sample.data.len()).sum();
        let mut out = Vec::with_capacity(moof.len() + 8 + payload);
        out.extend(moof);
        put32(&mut out, u32::try_from(payload + 8).unwrap_or(u32::MAX));
        out.extend_from_slice(b"mdat");
        for sample in &samples {
            out.extend_from_slice(&sample.data);
        }
        self.out.write_all(&out)?;
        self.out.flush()
    }

    /// Writes what is queued and the total duration; returns the writer.
    ///
    /// # Errors
    /// What writing to `out` returns.
    pub fn finish(mut self) -> std::io::Result<W> {
        self.flush_fragment()?;
        let moov = self.moov(self.end);
        let at = self.out.stream_position()?;
        self.out.seek(SeekFrom::Start(self.moov_at))?;
        self.out.write_all(&moov)?;
        self.out.seek(SeekFrom::Start(at))?;
        self.out.flush()?;
        Ok(self.out)
    }

    /// The `moov` for a video of `duration` ms; its size does not depend on it.
    fn moov(&self, duration: u64) -> Vec<u8> {
        let short = u32::try_from(duration).unwrap_or(u32::MAX);
        let (width, height) = (self.width, self.height);
        boxed(b"moov", |b| {
            b.extend(full(b"mvhd", 0, 0, |b| {
                put32(b, 0);
                put32(b, 0);
                put32(b, TIMESCALE);
                put32(b, short);
                put32(b, 0x0001_0000); // rate 1.0
                put16(b, 0x0100); // volume 1.0
                b.extend_from_slice(&[0; 10]);
                matrix(b);
                b.extend_from_slice(&[0; 24]);
                put32(b, 2); // next track id
            }));
            b.extend(boxed(b"trak", |b| {
                b.extend(full(b"tkhd", 0, 3, |b| {
                    put32(b, 0);
                    put32(b, 0);
                    put32(b, 1); // track id
                    put32(b, 0);
                    put32(b, short);
                    b.extend_from_slice(&[0; 8]);
                    put16(b, 0); // layer
                    put16(b, 0); // alternate group
                    put16(b, 0); // volume
                    put16(b, 0);
                    matrix(b);
                    put32(b, u32::from(width) << 16);
                    put32(b, u32::from(height) << 16);
                }));
                b.extend(boxed(b"mdia", |b| {
                    b.extend(full(b"mdhd", 0, 0, |b| {
                        put32(b, 0);
                        put32(b, 0);
                        put32(b, TIMESCALE);
                        put32(b, short);
                        put16(b, 0x55C4); // `und`
                        put16(b, 0);
                    }));
                    b.extend(full(b"hdlr", 0, 0, |b| {
                        put32(b, 0);
                        b.extend_from_slice(b"vide");
                        b.extend_from_slice(&[0; 12]);
                        b.extend_from_slice(b"guiro video\0");
                    }));
                    b.extend(boxed(b"minf", |b| {
                        b.extend(full(b"vmhd", 0, 1, |b| b.extend_from_slice(&[0; 8])));
                        b.extend(boxed(b"dinf", |b| {
                            b.extend(full(b"dref", 0, 0, |b| {
                                put32(b, 1);
                                b.extend(full(b"url ", 0, 1, |_| {}));
                            }));
                        }));
                        b.extend(boxed(b"stbl", |b| {
                            b.extend(full(b"stsd", 0, 0, |b| {
                                put32(b, 1);
                                b.extend(self.avc1());
                            }));
                            b.extend(full(b"stts", 0, 0, |b| put32(b, 0)));
                            b.extend(full(b"stsc", 0, 0, |b| put32(b, 0)));
                            b.extend(full(b"stsz", 0, 0, |b| {
                                put32(b, 0);
                                put32(b, 0);
                            }));
                            b.extend(full(b"stco", 0, 0, |b| put32(b, 0)));
                        }));
                    }));
                }));
            }));
            b.extend(boxed(b"mvex", |b| {
                b.extend(full(b"mehd", 1, 0, |b| put64(b, duration)));
                b.extend(full(b"trex", 0, 0, |b| {
                    put32(b, 1); // track id
                    put32(b, 1); // sample description
                    put32(b, 0);
                    put32(b, 0);
                    put32(b, 0);
                }));
            }));
        })
    }

    fn avc1(&self) -> Vec<u8> {
        boxed(b"avc1", |b| {
            b.extend_from_slice(&[0; 6]);
            put16(b, 1); // data reference index
            b.extend_from_slice(&[0; 16]);
            put16(b, self.width);
            put16(b, self.height);
            put32(b, 0x0048_0000); // 72 dpi
            put32(b, 0x0048_0000);
            put32(b, 0);
            put16(b, 1); // frames per sample
            let mut name = [0u8; 32];
            let label = b"OpenH264";
            name[0] = u8::try_from(label.len()).unwrap_or(0);
            name[1..=label.len()].copy_from_slice(label);
            b.extend_from_slice(&name);
            put16(b, 0x18); // depth
            put16(b, 0xFFFF);
            b.extend(boxed(b"avcC", |b| {
                b.push(1);
                b.push(self.sps.get(1).copied().unwrap_or(66)); // profile
                b.push(self.sps.get(2).copied().unwrap_or(0)); // compatibility
                b.push(self.sps.get(3).copied().unwrap_or(31)); // level
                b.push(0xFF); // 4-byte NAL lengths
                b.push(0xE1); // one SPS
                put16(b, u16::try_from(self.sps.len()).unwrap_or(0));
                b.extend_from_slice(&self.sps);
                b.push(1); // one PPS
                put16(b, u16::try_from(self.pps.len()).unwrap_or(0));
                b.extend_from_slice(&self.pps);
            }));
        })
    }
}

fn matrix(b: &mut Vec<u8>) {
    for value in [0x0001_0000, 0, 0, 0, 0x0001_0000, 0, 0, 0, 0x4000_0000] {
        put32(b, value);
    }
}

fn put16(b: &mut Vec<u8>, value: u16) {
    b.extend_from_slice(&value.to_be_bytes());
}

fn put32(b: &mut Vec<u8>, value: u32) {
    b.extend_from_slice(&value.to_be_bytes());
}

fn put64(b: &mut Vec<u8>, value: u64) {
    b.extend_from_slice(&value.to_be_bytes());
}

fn boxed(kind: &[u8; 4], body: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
    let mut b = vec![0; 4];
    b.extend_from_slice(kind);
    body(&mut b);
    let size = u32::try_from(b.len()).unwrap_or(u32::MAX);
    b[..4].copy_from_slice(&size.to_be_bytes());
    b
}

fn full(kind: &[u8; 4], version: u8, flags: u32, body: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
    boxed(kind, |b| {
        put32(b, (u32::from(version) << 24) | (flags & 0x00FF_FFFF));
        body(b);
    })
}

// ---- NAL units -------------------------------------------------------------------

/// The NAL units of an Annex B stream (start codes `00 00 01` / `00 00 00 01`).
#[must_use]
pub fn nal_units(stream: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= stream.len() {
        if stream[i] == 0 && stream[i + 1] == 0 && stream[i + 2] == 1 {
            starts.push(i + 3);
            i += 3;
        } else {
            i += 1;
        }
    }
    let mut units = Vec::new();
    for (n, &start) in starts.iter().enumerate() {
        let mut end = starts.get(n + 1).map_or(stream.len(), |next| next - 3);
        // A 4-byte start code leaves its leading zero on the unit before.
        while end > start && stream[end - 1] == 0 && n + 1 < starts.len() {
            end -= 1;
        }
        if end > start {
            units.push(&stream[start..end]);
        }
    }
    units
}

/// NAL unit types (H.264 Table 7-1).
pub const NAL_IDR: u8 = 5;
pub const NAL_SPS: u8 = 7;
pub const NAL_PPS: u8 = 8;

#[must_use]
pub fn nal_type(unit: &[u8]) -> u8 {
    unit.first().map_or(0, |byte| byte & 0x1F)
}

// ---- reading ---------------------------------------------------------------------

/// What [`read`] finds in a file this muxer wrote.
#[derive(Debug, Clone, Default)]
pub struct Parsed {
    pub width: u16,
    pub height: u16,
    /// `mvhd` duration in ms (0 when the recording was cut short).
    pub duration: u64,
    pub sps: Vec<u8>,
    pub pps: Vec<u8>,
    pub samples: Vec<Sample>,
    /// Top-level box types in order.
    pub boxes: Vec<String>,
}

/// Parses `bytes` as written by [`Muxer`]; a truncated tail is ignored.
///
/// # Errors
/// A text saying what is missing or malformed.
pub fn read(bytes: &[u8]) -> Result<Parsed, String> {
    let mut parsed = Parsed::default();
    let mut at = 0;
    while let Some((kind, body, next)) = next_box(bytes, at) {
        parsed
            .boxes
            .push(String::from_utf8_lossy(kind).into_owned());
        match kind {
            b"moov" => read_moov(body, &mut parsed)?,
            b"moof" => read_moof(bytes, at, body, &mut parsed)?,
            _ => {}
        }
        at = next;
    }
    if parsed.sps.is_empty() {
        return Err("no `moov` with an `avcC`".to_owned());
    }
    Ok(parsed)
}

/// The box at `at`: its type, body and where the next one starts. `None`
/// at the end or on a box cut short.
fn next_box(bytes: &[u8], at: usize) -> Option<(&[u8; 4], &[u8], usize)> {
    let header = bytes.get(at..at + 8)?;
    let size = u32::from_be_bytes(header[..4].try_into().ok()?) as usize;
    let kind: &[u8; 4] = header[4..8].try_into().ok()?;
    if size < 8 {
        return None;
    }
    let body = bytes.get(at + 8..at + size)?;
    Some((kind, body, at + size))
}

fn children(body: &[u8]) -> Vec<(&[u8; 4], &[u8])> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some((kind, inner, next)) = next_box(body, at) {
        out.push((kind, inner));
        at = next;
    }
    out
}

fn child<'a>(body: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> {
    children(body)
        .into_iter()
        .find(|(found, _)| *found == kind)
        .map(|(_, inner)| inner)
}

fn be32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn be16(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn read_moov(moov: &[u8], parsed: &mut Parsed) -> Result<(), String> {
    let mvhd = child(moov, b"mvhd").ok_or("no `mvhd`")?;
    parsed.duration = u64::from(be32(mvhd, 16).ok_or("short `mvhd`")?);
    let stsd = child(moov, b"trak")
        .and_then(|b| child(b, b"mdia"))
        .and_then(|b| child(b, b"minf"))
        .and_then(|b| child(b, b"stbl"))
        .and_then(|b| child(b, b"stsd"))
        .ok_or("no `stsd`")?;
    let (kind, avc1, _) = next_box(stsd, 8).ok_or("empty `stsd`")?;
    if kind != b"avc1" {
        return Err(format!(
            "sample entry `{}`, not `avc1`",
            String::from_utf8_lossy(kind)
        ));
    }
    parsed.width = be16(avc1, 24).ok_or("short `avc1`")?;
    parsed.height = be16(avc1, 26).ok_or("short `avc1`")?;
    let avcc = child(avc1.get(78..).ok_or("short `avc1`")?, b"avcC").ok_or("no `avcC`")?;
    let sps_len = usize::from(be16(avcc, 6).ok_or("short `avcC`")?);
    parsed.sps = avcc.get(8..8 + sps_len).ok_or("short `avcC`")?.to_vec();
    let at = 8 + sps_len + 1;
    let pps_len = usize::from(be16(avcc, at).ok_or("short `avcC`")?);
    parsed.pps = avcc
        .get(at + 2..at + 2 + pps_len)
        .ok_or("short `avcC`")?
        .to_vec();
    Ok(())
}

fn read_moof(file: &[u8], moof_at: usize, moof: &[u8], parsed: &mut Parsed) -> Result<(), String> {
    let traf = child(moof, b"traf").ok_or("no `traf`")?;
    let tfdt = child(traf, b"tfdt").ok_or("no `tfdt`")?;
    let mut time = if tfdt.first() == Some(&1) {
        (u64::from(be32(tfdt, 4).ok_or("short `tfdt`")?) << 32)
            | u64::from(be32(tfdt, 8).ok_or("short `tfdt`")?)
    } else {
        u64::from(be32(tfdt, 4).ok_or("short `tfdt`")?)
    };
    let trun = child(traf, b"trun").ok_or("no `trun`")?;
    let count = be32(trun, 4).ok_or("short `trun`")? as usize;
    let offset = be32(trun, 8).ok_or("short `trun`")? as usize;
    let mut data = moof_at + offset;
    for n in 0..count {
        let entry = 12 + n * 12;
        let duration = be32(trun, entry).ok_or("short `trun`")?;
        let size = be32(trun, entry + 4).ok_or("short `trun`")? as usize;
        let flags = be32(trun, entry + 8).ok_or("short `trun`")?;
        // A fragment cut short: its samples are not there.
        let Some(bytes) = file.get(data..data + size) else {
            break;
        };
        parsed.samples.push(Sample {
            data: bytes.to_vec(),
            time,
            duration,
            sync: flags & 0x0001_0000 == 0,
        });
        data += size;
        time += u64::from(duration);
    }
    Ok(())
}

/// A sample's units in Annex B form, for a decoder.
#[must_use]
pub fn annex_b(sample: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(sample.len() + 16);
    let mut at = 0;
    while let Some(len) = be32(sample, at) {
        let Some(unit) = sample.get(at + 4..at + 4 + len as usize) else {
            break;
        };
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(unit);
        at += 4 + len as usize;
    }
    out
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    fn sample(time: u64, duration: u32, sync: bool, byte: u8) -> Sample {
        Sample {
            data: vec![0, 0, 0, 2, 0x65, byte],
            time,
            duration,
            sync,
        }
    }

    #[test]
    fn fragments_carry_variable_durations_and_survive_a_cut() {
        let sps = [0x67, 0x42, 0xC0, 0x1F, 0xAA];
        let pps = [0x68, 0xCE];
        let mut muxer = Muxer::new(Cursor::new(Vec::new()), 640, 360, &sps, &pps).unwrap();
        muxer.push(sample(0, 100, true, 1));
        muxer.push(sample(100, 250, false, 2));
        assert_eq!(muxer.pending_ms(), 350);
        muxer.flush_fragment().unwrap();
        muxer.push(sample(350, 1000, false, 3));
        // What a killed recorder leaves: the second fragment never written.
        let cut = muxer.out.get_ref().clone();
        let bytes = muxer.finish().unwrap().into_inner();

        let parsed = read(&bytes).unwrap();
        assert_eq!(
            parsed.boxes,
            ["ftyp", "moov", "moof", "mdat", "moof", "mdat"]
        );
        assert_eq!((parsed.width, parsed.height), (640, 360));
        assert_eq!(parsed.duration, 1350);
        assert_eq!(parsed.sps, sps);
        assert_eq!(parsed.pps, pps);
        let times: Vec<_> = parsed
            .samples
            .iter()
            .map(|s| (s.time, s.duration, s.sync))
            .collect();
        assert_eq!(
            times,
            [(0, 100, true), (100, 250, false), (350, 1000, false)]
        );
        assert_eq!(parsed.samples[1].data, [0, 0, 0, 2, 0x65, 2]);
        assert_eq!(annex_b(&parsed.samples[2].data), [0, 0, 0, 1, 0x65, 3]);

        let parsed = read(&cut).unwrap();
        assert_eq!(parsed.duration, 0);
        assert_eq!(parsed.samples.len(), 2);
        // A half-written fragment adds nothing.
        let parsed = read(&bytes[..bytes.len() - 3]).unwrap();
        assert_eq!(parsed.samples.len(), 2);
    }

    #[test]
    fn annex_b_streams_split_into_units() {
        let stream = [
            0, 0, 0, 1, 0x67, 1, 2, 0, 0, 1, 0x68, 3, 0, 0, 0, 1, 0x65, 4, 0,
        ];
        let units = nal_units(&stream);
        assert_eq!(units, [&[0x67, 1, 2][..], &[0x68, 3], &[0x65, 4, 0]]);
        assert_eq!(nal_type(units[0]), NAL_SPS);
        assert_eq!(nal_type(units[2]), NAL_IDR);
    }
}
