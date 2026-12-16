//! The few facts of a Windows executable (PE) that `guiro launch` needs
//! (batch 12 task 5): the DLLs it imports — `Qt5Core.dll` says which probe —
//! and the machine it was built for: the probe goes in with `LoadLibraryW`
//! through a remote thread, which works only between processes of one
//! architecture.
//!
//! Plain parsing of bytes, tested on every OS.

use guiro_core::{Error, Result};

// `IMAGE_FILE_MACHINE_*`; only the Windows launcher compares them.
#[cfg_attr(not(windows), allow(dead_code))]
pub const MACHINE_AMD64: u16 = 0x8664;
#[cfg_attr(not(windows), allow(dead_code))]
pub const MACHINE_I386: u16 = 0x014c;
#[cfg_attr(not(windows), allow(dead_code))]
pub const MACHINE_ARM64: u16 = 0xaa64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeInfo {
    pub machine: u16,
    /// Imported DLL names as written (`Qt5Core.dll`, `KERNEL32.dll`).
    pub imports: Vec<String>,
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

/// `Ok(None)` for anything that is not a PE image (a script, an ELF file).
///
/// # Errors
/// `usage` for a PE image too damaged to read.
pub fn read_pe(bytes: &[u8]) -> Result<Option<PeInfo>> {
    if bytes.get(..2) != Some(b"MZ") {
        return Ok(None);
    }
    let damaged = || Error::usage("the executable is a damaged PE image");
    let pe = u32_at(bytes, 0x3c).ok_or_else(damaged)? as usize;
    if bytes.get(pe..pe + 4) != Some(b"PE\0\0") {
        return Ok(None);
    }
    let coff = pe + 4;
    let machine = u16_at(bytes, coff).ok_or_else(damaged)?;
    let sections = usize::from(u16_at(bytes, coff + 2).ok_or_else(damaged)?);
    let optional_size = usize::from(u16_at(bytes, coff + 16).ok_or_else(damaged)?);
    let optional = coff + 20;
    let directories = match u16_at(bytes, optional).ok_or_else(damaged)? {
        0x10b => optional + 96,  // PE32
        0x20b => optional + 112, // PE32+
        _ => return Err(damaged()),
    };
    // Data directory 1: the import table.
    let import_rva = u32_at(bytes, directories + 8).ok_or_else(damaged)?;
    let table = optional + optional_size;
    let section = |index: usize| -> Option<(u32, u32, u32)> {
        let at = table + index * 40;
        let size = u32_at(bytes, at + 8)?.max(u32_at(bytes, at + 16)?);
        Some((u32_at(bytes, at + 12)?, size, u32_at(bytes, at + 20)?))
    };
    let offset = |rva: u32| -> Option<usize> {
        (0..sections).find_map(|index| {
            let (start, size, raw) = section(index)?;
            let within = rva.checked_sub(start).filter(|within| *within < size)?;
            Some(raw.checked_add(within)? as usize)
        })
    };
    let mut imports = Vec::new();
    if import_rva != 0 {
        let mut at = offset(import_rva).ok_or_else(damaged)?;
        // Import descriptors of 20 bytes, ended by one of zeros.
        for _ in 0..1024 {
            let name_rva = u32_at(bytes, at + 12).ok_or_else(damaged)?;
            if name_rva == 0 {
                break;
            }
            let name_at = offset(name_rva).ok_or_else(damaged)?;
            let name: Vec<u8> = bytes
                .get(name_at..)
                .ok_or_else(damaged)?
                .iter()
                .take_while(|&&b| b != 0)
                .copied()
                .collect();
            imports.push(String::from_utf8_lossy(&name).into_owned());
            at += 20;
        }
    }
    Ok(Some(PeInfo { machine, imports }))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A minimal PE32+ image importing `dlls`, built the way the format lays
    /// it out: one section holding the import descriptors and the names.
    pub(crate) fn tiny_pe(dlls: &[&str]) -> Vec<u8> {
        let mut image = vec![0u8; 0x400];
        image[..2].copy_from_slice(b"MZ");
        image[0x3c..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        image[0x80..0x84].copy_from_slice(b"PE\0\0");
        let coff = 0x84;
        image[coff..coff + 2].copy_from_slice(&MACHINE_AMD64.to_le_bytes());
        image[coff + 2..coff + 4].copy_from_slice(&1u16.to_le_bytes());
        let optional_size: u16 = 240;
        image[coff + 16..coff + 18].copy_from_slice(&optional_size.to_le_bytes());
        let optional = coff + 20;
        image[optional..optional + 2].copy_from_slice(&0x20bu16.to_le_bytes());
        let section_rva: u32 = 0x1000;
        let raw: u32 = 0x200;
        // Import directory at the start of the section.
        image[optional + 120..optional + 124].copy_from_slice(&section_rva.to_le_bytes());
        let table = optional + usize::from(optional_size);
        image[table..table + 6].copy_from_slice(b".idata");
        image[table + 8..table + 12].copy_from_slice(&0x200u32.to_le_bytes());
        image[table + 12..table + 16].copy_from_slice(&section_rva.to_le_bytes());
        image[table + 16..table + 20].copy_from_slice(&0x200u32.to_le_bytes());
        image[table + 20..table + 24].copy_from_slice(&raw.to_le_bytes());
        let mut name_at = 20 * (dlls.len() + 1);
        for (index, dll) in dlls.iter().enumerate() {
            let descriptor = raw as usize + index * 20;
            let rva = section_rva + u32::try_from(name_at).unwrap();
            image[descriptor + 12..descriptor + 16].copy_from_slice(&rva.to_le_bytes());
            let at = raw as usize + name_at;
            image[at..at + dll.len()].copy_from_slice(dll.as_bytes());
            name_at += dll.len() + 1;
        }
        image
    }

    #[test]
    fn imports_and_machine() {
        let info = read_pe(&tiny_pe(&["Qt5Core.dll", "KERNEL32.dll"]))
            .unwrap()
            .unwrap();
        assert_eq!(info.machine, MACHINE_AMD64);
        assert_eq!(info.imports, ["Qt5Core.dll", "KERNEL32.dll"]);
        assert_eq!(read_pe(b"#!/bin/sh\n").unwrap(), None);
        assert_eq!(read_pe(b"\x7fELF").unwrap(), None);
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn a_real_executable() {
        let bytes = std::fs::read(r"C:\Windows\System32\cmd.exe").unwrap();
        let info = read_pe(&bytes).unwrap().unwrap();
        assert_eq!(info.machine, MACHINE_AMD64);
        assert!(!info.imports.is_empty());
    }
}
