//! Just enough of ELF64 (little-endian) to read an executable's dynamic
//! section: `DT_NEEDED`, `DT_RPATH` and `DT_RUNPATH` (batch 05 task 3).

use hangui_core::{Error, Result};

const PT_LOAD: u32 = 1;
const PT_DYNAMIC: u32 = 2;
const DT_NULL: u64 = 0;
const DT_NEEDED: u64 = 1;
const DT_STRTAB: u64 = 5;
const DT_STRSZ: u64 = 10;
const DT_RPATH: u64 = 15;
const DT_RUNPATH: u64 = 29;

/// The dynamic section of an executable or library.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DynamicInfo {
    /// Libraries it links, as written (`libQt5Core.so.5`).
    pub needed: Vec<String>,
    /// `DT_RPATH` entries, `$ORIGIN` not expanded.
    pub rpath: Vec<String>,
    /// `DT_RUNPATH` entries, `$ORIGIN` not expanded.
    pub runpath: Vec<String>,
}

fn malformed(what: &str) -> Error {
    Error::internal(format!("malformed ELF file: {what}"))
}

fn u16_at(bytes: &[u8], at: usize) -> Result<u16> {
    let raw = bytes
        .get(at..at + 2)
        .ok_or_else(|| malformed("truncated"))?;
    Ok(u16::from_le_bytes([raw[0], raw[1]]))
}

fn u32_at(bytes: &[u8], at: usize) -> Result<u32> {
    let raw = bytes
        .get(at..at + 4)
        .ok_or_else(|| malformed("truncated"))?;
    Ok(u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]))
}

fn u64_at(bytes: &[u8], at: usize) -> Result<u64> {
    let raw = bytes
        .get(at..at + 8)
        .ok_or_else(|| malformed("truncated"))?;
    let mut buf = [0u8; 8];
    buf.copy_from_slice(raw);
    Ok(u64::from_le_bytes(buf))
}

fn index(value: u64) -> Result<usize> {
    usize::try_from(value).map_err(|_| malformed("offset out of range"))
}

struct Segment {
    kind: u32,
    offset: u64,
    vaddr: u64,
    filesz: u64,
}

/// Reads the dynamic section. `None` when `bytes` is not an ELF64
/// little-endian file at all (a shell script, a 32-bit binary); a static
/// executable gives an empty `DynamicInfo`.
pub fn read_dynamic(bytes: &[u8]) -> Result<Option<DynamicInfo>> {
    if bytes.len() < 64 || &bytes[..4] != b"\x7fELF" || bytes[4] != 2 || bytes[5] != 1 {
        return Ok(None);
    }
    let phoff = index(u64_at(bytes, 0x20)?)?;
    let phentsize = usize::from(u16_at(bytes, 0x36)?);
    let phnum = usize::from(u16_at(bytes, 0x38)?);
    if phentsize < 56 {
        return Err(malformed("program header entries are too small"));
    }
    let mut segments = Vec::with_capacity(phnum);
    for n in 0..phnum {
        let at = phoff + n * phentsize;
        segments.push(Segment {
            kind: u32_at(bytes, at)?,
            offset: u64_at(bytes, at + 8)?,
            vaddr: u64_at(bytes, at + 16)?,
            filesz: u64_at(bytes, at + 32)?,
        });
    }
    let Some(dynamic) = segments.iter().find(|s| s.kind == PT_DYNAMIC) else {
        return Ok(Some(DynamicInfo::default()));
    };

    let mut entries = Vec::new();
    let start = index(dynamic.offset)?;
    let end = start + index(dynamic.filesz)?;
    let mut at = start;
    while at + 16 <= end {
        let tag = u64_at(bytes, at)?;
        let value = u64_at(bytes, at + 8)?;
        if tag == DT_NULL {
            break;
        }
        entries.push((tag, value));
        at += 16;
    }
    let find = |wanted: u64| entries.iter().find(|(tag, _)| *tag == wanted).map(|e| e.1);
    let strtab_addr = find(DT_STRTAB).ok_or_else(|| malformed("no DT_STRTAB"))?;
    let strsz = index(find(DT_STRSZ).unwrap_or(0))?;
    // DT_STRTAB is an address; the loadable segment that holds it says
    // where that is in the file.
    let strtab = segments
        .iter()
        .filter(|s| s.kind == PT_LOAD)
        .find(|s| strtab_addr >= s.vaddr && strtab_addr < s.vaddr + s.filesz)
        .map(|s| s.offset + (strtab_addr - s.vaddr))
        .ok_or_else(|| malformed("DT_STRTAB is outside every loadable segment"))?;
    let strtab = index(strtab)?;
    let table = bytes
        .get(strtab..strtab + strsz)
        .ok_or_else(|| malformed("string table is truncated"))?;
    let string = |offset: u64| -> Result<String> {
        let from = index(offset)?;
        let rest = table
            .get(from..)
            .ok_or_else(|| malformed("string offset"))?;
        let len = rest.iter().position(|b| *b == 0).unwrap_or(rest.len());
        Ok(String::from_utf8_lossy(&rest[..len]).into_owned())
    };
    let paths = |text: String| -> Vec<String> {
        text.split(':')
            .filter(|path| !path.is_empty())
            .map(str::to_owned)
            .collect()
    };

    let mut info = DynamicInfo::default();
    for (tag, value) in &entries {
        match *tag {
            DT_NEEDED => info.needed.push(string(*value)?),
            DT_RPATH => info.rpath.extend(paths(string(*value)?)),
            DT_RUNPATH => info.runpath.extend(paths(string(*value)?)),
            _ => {}
        }
    }
    Ok(Some(info))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A minimal ELF64: header, a PT_LOAD over the whole file at vaddr
    /// 0x400000, a PT_DYNAMIC, the dynamic entries and the string table.
    pub(crate) fn tiny_elf(needed: &[&str], runpath: Option<&str>) -> Vec<u8> {
        let base = 0x40_0000u64;
        let mut strtab = vec![0u8];
        let mut offsets = Vec::new();
        for name in needed.iter().copied().chain(runpath) {
            offsets.push(strtab.len() as u64);
            strtab.extend_from_slice(name.as_bytes());
            strtab.push(0);
        }
        let phoff = 64u64;
        let dyn_off = phoff + 2 * 56;
        let mut dynamic: Vec<(u64, u64)> = needed
            .iter()
            .enumerate()
            .map(|(n, _)| (DT_NEEDED, offsets[n]))
            .collect();
        if runpath.is_some() {
            dynamic.push((DT_RUNPATH, offsets[needed.len()]));
        }
        let str_off = dyn_off + (dynamic.len() as u64 + 3) * 16;
        dynamic.push((DT_STRTAB, base + str_off));
        dynamic.push((DT_STRSZ, strtab.len() as u64));
        dynamic.push((DT_NULL, 0));
        let total = str_off + strtab.len() as u64;

        let mut out = vec![0u8; 64];
        out[..4].copy_from_slice(b"\x7fELF");
        out[4] = 2;
        out[5] = 1;
        out[0x20..0x28].copy_from_slice(&phoff.to_le_bytes());
        out[0x36..0x38].copy_from_slice(&56u16.to_le_bytes());
        out[0x38..0x3a].copy_from_slice(&2u16.to_le_bytes());
        for (kind, offset, size) in [
            (PT_LOAD, 0, total),
            (PT_DYNAMIC, dyn_off, str_off - dyn_off),
        ] {
            let mut ph = vec![0u8; 56];
            ph[..4].copy_from_slice(&kind.to_le_bytes());
            ph[8..16].copy_from_slice(&offset.to_le_bytes());
            ph[16..24].copy_from_slice(&(base + offset).to_le_bytes());
            ph[32..40].copy_from_slice(&size.to_le_bytes());
            out.extend_from_slice(&ph);
        }
        for (tag, value) in dynamic {
            out.extend_from_slice(&tag.to_le_bytes());
            out.extend_from_slice(&value.to_le_bytes());
        }
        while (out.len() as u64) < str_off {
            out.push(0);
        }
        out.extend_from_slice(&strtab);
        out
    }

    #[test]
    fn reads_needed_and_runpath() {
        let bytes = tiny_elf(
            &["libQt5Core.so.5", "libc.so.6"],
            Some("$ORIGIN/../lib64/gui:/opt/x"),
        );
        let info = read_dynamic(&bytes).unwrap().unwrap();
        assert_eq!(info.needed, ["libQt5Core.so.5", "libc.so.6"]);
        assert_eq!(info.runpath, ["$ORIGIN/../lib64/gui", "/opt/x"]);
        assert!(info.rpath.is_empty());
    }

    #[test]
    fn a_script_is_not_elf() {
        assert_eq!(read_dynamic(b"#!/bin/sh\nexec kesl-gui\n").unwrap(), None);
    }

    #[test]
    fn truncation_is_an_error_not_a_panic() {
        let bytes = tiny_elf(&["libQt5Core.so.5"], None);
        for cut in [70, 130, bytes.len() - 3] {
            let _ = read_dynamic(&bytes[..cut]);
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn this_test_binary_links_libc() {
        let bytes = std::fs::read("/proc/self/exe").unwrap();
        let info = read_dynamic(&bytes).unwrap().unwrap();
        assert!(
            info.needed.iter().any(|lib| lib.starts_with("libc.so")),
            "{info:?}"
        );
    }
}
