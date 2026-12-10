//! A Mach-O executable as `hangui launch` needs it on macOS (batch 14 task
//! 5): the libraries it loads (`LC_LOAD_DYLIB`), where `@rpath` points
//! (`LC_RPATH`), and whether dyld will let `DYLD_INSERT_LIBRARIES` in — not
//! for a binary signed with the hardened runtime or as restricted, unless
//! its entitlements allow DYLD variables and foreign libraries.
//!
//! Plain byte parsing, so it builds and is tested on every OS.

use hangui_core::{Error, Result};

const MH_MAGIC_64: u32 = 0xfeed_facf;
const FAT_MAGIC: u32 = 0xcafe_babe;
const FAT_MAGIC_64: u32 = 0xcafe_babf;

const LC_LOAD_DYLIB: u32 = 0xc;
const LC_LOAD_WEAK_DYLIB: u32 = 0x8000_0018;
const LC_REEXPORT_DYLIB: u32 = 0x8000_001f;
const LC_RPATH: u32 = 0x8000_001c;
const LC_CODE_SIGNATURE: u32 = 0x1d;

const CSMAGIC_EMBEDDED_SIGNATURE: u32 = 0xfade_0cc0;
const CSMAGIC_CODEDIRECTORY: u32 = 0xfade_0c02;
const CSMAGIC_EMBEDDED_ENTITLEMENTS: u32 = 0xfade_7171;

/// `CS_RUNTIME`: the hardened runtime.
pub const CS_RUNTIME: u32 = 0x0001_0000;
/// `CS_RESTRICT`: dyld ignores its environment variables.
pub const CS_RESTRICT: u32 = 0x0000_0800;

const CPU_TYPE_X86_64: u32 = 0x0100_0007;
const CPU_TYPE_ARM64: u32 = 0x0100_000c;

/// What one Mach-O slice says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MachInfo {
    /// Install names of the libraries it loads, in order.
    pub dylibs: Vec<String>,
    /// `LC_RPATH` entries, unexpanded (`@executable_path/../Frameworks`).
    pub rpaths: Vec<String>,
    /// `CodeDirectory` flags; `None` without an embedded signature.
    pub code_flags: Option<u32>,
    /// The entitlements plist (XML), empty without one.
    pub entitlements: String,
}

impl MachInfo {
    /// Why dyld will not load an inserted library into it, or `None`.
    #[must_use]
    pub fn injection_blocker(&self) -> Option<String> {
        let flags = self.code_flags?;
        let hardened = flags & CS_RUNTIME != 0;
        let restricted = flags & CS_RESTRICT != 0;
        if !hardened && !restricted {
            return None;
        }
        let allows = |key: &str| self.entitlements.contains(key);
        if !restricted
            && allows("com.apple.security.cs.allow-dyld-environment-variables")
            && allows("com.apple.security.cs.disable-library-validation")
        {
            return None;
        }
        Some(if restricted {
            "it is signed as restricted: dyld ignores DYLD_INSERT_LIBRARIES".to_owned()
        } else {
            "it is signed with the hardened runtime: dyld ignores DYLD_INSERT_LIBRARIES (no \
             allow-dyld-environment-variables + disable-library-validation entitlements)"
                .to_owned()
        })
    }
}

fn u32_at(bytes: &[u8], at: usize, big: bool) -> Option<u32> {
    let raw: [u8; 4] = bytes.get(at..at + 4)?.try_into().ok()?;
    Some(if big {
        u32::from_be_bytes(raw)
    } else {
        u32::from_le_bytes(raw)
    })
}

fn c_string(bytes: &[u8], at: usize, end: usize) -> Option<String> {
    let slice = bytes.get(at..end.min(bytes.len()))?;
    let len = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
    Some(String::from_utf8_lossy(&slice[..len]).into_owned())
}

/// The slice of a universal binary this Mac runs (its own architecture,
/// else the first), or the whole file when it is thin.
fn slice(bytes: &[u8]) -> Option<&[u8]> {
    let magic = u32_at(bytes, 0, true)?;
    if magic != FAT_MAGIC && magic != FAT_MAGIC_64 {
        return Some(bytes);
    }
    let count = u32_at(bytes, 4, true)? as usize;
    let wide = magic == FAT_MAGIC_64;
    let entry = if wide { 32 } else { 20 };
    let own = if cfg!(target_arch = "aarch64") {
        CPU_TYPE_ARM64
    } else {
        CPU_TYPE_X86_64
    };
    let mut first = None;
    for index in 0..count.min(16) {
        let at = 8 + index * entry;
        let cpu = u32_at(bytes, at, true)?;
        let (offset, size) = if wide {
            let off = u64::from(u32_at(bytes, at + 8, true)?) << 32
                | u64::from(u32_at(bytes, at + 12, true)?);
            let len = u64::from(u32_at(bytes, at + 16, true)?) << 32
                | u64::from(u32_at(bytes, at + 20, true)?);
            (usize::try_from(off).ok()?, usize::try_from(len).ok()?)
        } else {
            (
                u32_at(bytes, at + 8, true)? as usize,
                u32_at(bytes, at + 12, true)? as usize,
            )
        };
        let part = bytes.get(offset..offset.checked_add(size)?)?;
        if cpu == own {
            return Some(part);
        }
        first.get_or_insert(part);
    }
    first
}

/// The embedded signature at `data`: `CodeDirectory` flags and the
/// entitlements.
fn signature(data: &[u8]) -> (Option<u32>, String) {
    let mut flags = None;
    let mut entitlements = String::new();
    if u32_at(data, 0, true) != Some(CSMAGIC_EMBEDDED_SIGNATURE) {
        return (flags, entitlements);
    }
    let count = u32_at(data, 8, true).unwrap_or(0) as usize;
    for index in 0..count.min(64) {
        let Some(offset) = u32_at(data, 12 + index * 8 + 4, true) else {
            break;
        };
        let offset = offset as usize;
        match u32_at(data, offset, true) {
            // The first CodeDirectory (slot 0) is the one that counts; the
            // alternates repeat its flags.
            Some(CSMAGIC_CODEDIRECTORY) if flags.is_none() => {
                flags = u32_at(data, offset + 12, true);
            }
            Some(CSMAGIC_EMBEDDED_ENTITLEMENTS) => {
                let len = u32_at(data, offset + 4, true).unwrap_or(0) as usize;
                if let Some(plist) = data.get(offset + 8..offset + len.max(8)) {
                    entitlements = String::from_utf8_lossy(plist).into_owned();
                }
            }
            _ => {}
        }
    }
    (flags, entitlements)
}

/// Reads a Mach-O file; `Ok(None)` when `bytes` is not one.
///
/// # Errors
/// `internal` for a Mach-O whose load commands run past its end.
pub fn read_macho(bytes: &[u8]) -> Result<Option<MachInfo>> {
    let Some(bytes) = slice(bytes) else {
        return Ok(None);
    };
    if u32_at(bytes, 0, false) != Some(MH_MAGIC_64) {
        return Ok(None);
    }
    let broken = || Error::internal("a Mach-O file whose load commands run past its end");
    let ncmds = u32_at(bytes, 16, false).ok_or_else(broken)? as usize;
    let mut info = MachInfo::default();
    let mut at = 32;
    for _ in 0..ncmds {
        let cmd = u32_at(bytes, at, false).ok_or_else(broken)?;
        let size = u32_at(bytes, at + 4, false).ok_or_else(broken)? as usize;
        if size < 8 || at + size > bytes.len() {
            return Err(broken());
        }
        let end = at + size;
        match cmd {
            LC_LOAD_DYLIB | LC_LOAD_WEAK_DYLIB | LC_REEXPORT_DYLIB | LC_RPATH => {
                let name = u32_at(bytes, at + 8, false).ok_or_else(broken)? as usize;
                if let Some(text) = c_string(bytes, at + name, end) {
                    if cmd == LC_RPATH {
                        info.rpaths.push(text);
                    } else {
                        info.dylibs.push(text);
                    }
                }
            }
            LC_CODE_SIGNATURE => {
                let offset = u32_at(bytes, at + 8, false).ok_or_else(broken)? as usize;
                let len = u32_at(bytes, at + 12, false).ok_or_else(broken)? as usize;
                if let Some(data) = bytes.get(offset..offset.saturating_add(len)) {
                    (info.code_flags, info.entitlements) = signature(data);
                }
            }
            _ => {}
        }
        at = end;
    }
    Ok(Some(info))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn le(out: &mut Vec<u8>, value: u32) {
        out.extend_from_slice(&value.to_le_bytes());
    }

    fn be(out: &mut Vec<u8>, value: u32) {
        out.extend_from_slice(&value.to_be_bytes());
    }

    fn name_command(cmd: u32, name: &str) -> Vec<u8> {
        let mut text = name.as_bytes().to_vec();
        text.push(0);
        while !(text.len() + 12).is_multiple_of(8) {
            text.push(0);
        }
        let mut out = Vec::new();
        le(&mut out, cmd);
        le(&mut out, u32::try_from(12 + text.len()).unwrap());
        le(&mut out, 12);
        out.extend(text);
        out
    }

    /// A thin x86_64 Mach-O with the given libraries, rpaths and, when
    /// `flags` is given, an embedded signature with those flags.
    pub(crate) fn fake(
        dylibs: &[&str],
        rpaths: &[&str],
        flags: Option<u32>,
        ents: &str,
    ) -> Vec<u8> {
        let mut commands: Vec<Vec<u8>> = dylibs
            .iter()
            .map(|d| name_command(LC_LOAD_DYLIB, d))
            .chain(rpaths.iter().map(|r| name_command(LC_RPATH, r)))
            .collect();
        let with_signature = flags.is_some();
        if with_signature {
            commands.push(vec![0; 16]);
        }
        let sizeofcmds: usize = commands.iter().map(Vec::len).sum();
        let mut out = Vec::new();
        le(&mut out, MH_MAGIC_64);
        le(&mut out, CPU_TYPE_X86_64);
        le(&mut out, 3);
        le(&mut out, 2); // MH_EXECUTE
        le(&mut out, u32::try_from(commands.len()).unwrap());
        le(&mut out, u32::try_from(sizeofcmds).unwrap());
        le(&mut out, 0);
        le(&mut out, 0);
        let sig_at = 32 + sizeofcmds;
        let mut blob = Vec::new();
        if let Some(flags) = flags {
            // SuperBlob with a CodeDirectory and entitlements.
            let cd_at = 12 + 2 * 8;
            let cd_len = 44;
            let ent_at = cd_at + cd_len;
            be(&mut blob, CSMAGIC_EMBEDDED_SIGNATURE);
            be(&mut blob, 0);
            be(&mut blob, 2);
            be(&mut blob, 0);
            be(&mut blob, u32::try_from(cd_at).unwrap());
            be(&mut blob, 5);
            be(&mut blob, u32::try_from(ent_at).unwrap());
            be(&mut blob, CSMAGIC_CODEDIRECTORY);
            be(&mut blob, u32::try_from(cd_len).unwrap());
            be(&mut blob, 0x0002_0400);
            be(&mut blob, flags);
            blob.resize(ent_at, 0);
            be(&mut blob, CSMAGIC_EMBEDDED_ENTITLEMENTS);
            be(&mut blob, u32::try_from(8 + ents.len()).unwrap());
            blob.extend_from_slice(ents.as_bytes());
        }
        for command in &mut commands {
            if with_signature && command.iter().all(|&b| b == 0) && command.len() == 16 {
                command.clear();
                le(command, LC_CODE_SIGNATURE);
                le(command, 16);
                le(command, u32::try_from(sig_at).unwrap());
                le(command, u32::try_from(blob.len()).unwrap());
            }
            out.extend_from_slice(command);
        }
        out.extend(blob);
        out
    }

    #[test]
    fn libraries_and_rpaths_are_read() {
        let bytes = fake(
            &[
                "@rpath/QtCore.framework/Versions/5/QtCore",
                "/usr/lib/libSystem.B.dylib",
            ],
            &["@executable_path/../Frameworks"],
            None,
            "",
        );
        let info = read_macho(&bytes).unwrap().unwrap();
        assert_eq!(
            info.dylibs,
            [
                "@rpath/QtCore.framework/Versions/5/QtCore",
                "/usr/lib/libSystem.B.dylib"
            ]
        );
        assert_eq!(info.rpaths, ["@executable_path/../Frameworks"]);
        assert_eq!(info.code_flags, None);
        assert_eq!(info.injection_blocker(), None);
    }

    #[test]
    fn the_hardened_runtime_blocks_injection_unless_entitled() {
        let plain = fake(&[], &[], Some(0x2), "");
        assert_eq!(
            read_macho(&plain).unwrap().unwrap().injection_blocker(),
            None
        );
        let hardened = fake(&[], &[], Some(CS_RUNTIME | 0x2), "");
        let info = read_macho(&hardened).unwrap().unwrap();
        assert_eq!(info.code_flags, Some(CS_RUNTIME | 0x2));
        assert!(
            info.injection_blocker()
                .unwrap()
                .contains("hardened runtime")
        );
        let entitled = fake(
            &[],
            &[],
            Some(CS_RUNTIME),
            "<key>com.apple.security.cs.allow-dyld-environment-variables</key><true/>\
             <key>com.apple.security.cs.disable-library-validation</key><true/>",
        );
        assert_eq!(
            read_macho(&entitled).unwrap().unwrap().injection_blocker(),
            None
        );
        let restricted = fake(&[], &[], Some(CS_RESTRICT), "");
        assert!(
            read_macho(&restricted)
                .unwrap()
                .unwrap()
                .injection_blocker()
                .unwrap()
                .contains("restricted")
        );
    }

    #[test]
    fn a_universal_binary_gives_this_architecture() {
        let thin = fake(&["/usr/lib/libSystem.B.dylib"], &[], None, "");
        let mut fat = Vec::new();
        be(&mut fat, FAT_MAGIC);
        be(&mut fat, 1);
        be(&mut fat, CPU_TYPE_X86_64);
        be(&mut fat, 3);
        be(&mut fat, 64);
        be(&mut fat, u32::try_from(thin.len()).unwrap());
        be(&mut fat, 12);
        fat.resize(64, 0);
        fat.extend_from_slice(&thin);
        let info = read_macho(&fat).unwrap().unwrap();
        assert_eq!(info.dylibs, ["/usr/lib/libSystem.B.dylib"]);
    }

    #[test]
    fn other_files_are_not_macho() {
        assert_eq!(read_macho(b"#!/bin/sh\n").unwrap(), None);
        assert_eq!(read_macho(b"\x7fELF").unwrap(), None);
    }
}
