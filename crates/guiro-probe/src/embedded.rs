//! Probe builds inside the guiro binary (architecture.md «Поставка», batch
//! 15): compressed by `build.rs` from `GUIRO_EMBED_PROBES` at build time,
//! unpacked on first use into `<cache>/guiro/<version>/probes/`, each file
//! checked against its sha256. A file already there with the right sum is
//! kept; any other is replaced (written to a temporary file, then renamed).

use std::path::{Path, PathBuf};

use guiro_core::{Error, Result};
use sha2::{Digest, Sha256};

/// One embedded probe build.
#[derive(Debug)]
pub struct Embedded {
    /// Relative to the probe directory: `qt5/5.9/libguiro_qt5_probe.so`.
    pub path: &'static str,
    /// Bytes unpacked.
    pub size: u64,
    /// Of the unpacked bytes, hex.
    pub sha256: &'static str,
    /// Deflate (raw, no zlib header).
    pub data: &'static [u8],
}

include!(concat!(env!("OUT_DIR"), "/embedded_probes.rs"));

/// The probe builds this binary carries (none in a development build).
#[must_use]
pub fn probes() -> &'static [Embedded] {
    PROBES
}

/// `<cache>/guiro/<version>/probes`, where [`unpack`] puts them.
#[must_use]
pub fn dir() -> Option<PathBuf> {
    crate::builds::cache_dir().map(|cache| {
        cache
            .join("guiro")
            .join(env!("CARGO_PKG_VERSION"))
            .join("probes")
    })
}

/// Unpacks the embedded probes into [`dir`], once per file.
///
/// # Errors
/// `internal` when the cache cannot be written; the `fix` names
/// `GUIRO_CACHE_DIR`.
pub fn unpack() -> Result<()> {
    if PROBES.is_empty() {
        return Ok(());
    }
    let dir = dir().ok_or_else(|| {
        Error::internal("no cache directory for the embedded probes")
            .with_fix("set GUIRO_CACHE_DIR to a writable directory")
    })?;
    unpack_into(&dir, PROBES)
}

fn sha256_hex(data: &[u8]) -> String {
    Sha256::digest(data).iter().fold(String::new(), |mut s, b| {
        use std::fmt::Write as _;
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// Writes every probe of `probes` under `dir` unless a file with its sum is
/// there already.
///
/// # Errors
/// `internal` on a write that fails or a build whose sum does not match
/// (a damaged binary).
pub fn unpack_into(dir: &Path, probes: &[Embedded]) -> Result<()> {
    for probe in probes {
        let target = dir.join(probe.path);
        if std::fs::read(&target).is_ok_and(|have| sha256_hex(&have) == probe.sha256) {
            continue;
        }
        let data = miniz_oxide::inflate::decompress_to_vec(probe.data)
            .map_err(|err| Error::internal(format!("embedded probe {}: {err:?}", probe.path)))?;
        if data.len() as u64 != probe.size || sha256_hex(&data) != probe.sha256 {
            return Err(Error::internal(format!(
                "embedded probe {}: unpacked bytes do not match their sha256",
                probe.path
            ))
            .with_fix("download guiro again: this binary is damaged"));
        }
        let cannot = |err: std::io::Error| {
            Error::internal(format!("cannot write {}: {err}", target.display()))
                .with_fix("set GUIRO_CACHE_DIR to a writable directory")
        };
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(cannot)?;
        }
        let part = target.with_extension(format!("part{}", std::process::id()));
        std::fs::write(&part, &data).map_err(cannot)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let _ = std::fs::set_permissions(&part, std::fs::Permissions::from_mode(0o755));
        }
        if let Err(err) = std::fs::rename(&part, &target) {
            let _ = std::fs::remove_file(&part);
            // Another guiro may have put the same file there meanwhile.
            if !std::fs::read(&target).is_ok_and(|have| sha256_hex(&have) == probe.sha256) {
                return Err(cannot(err));
            }
        }
        eprintln!(
            "guiro: unpacked the probe {} into {}",
            probe.path,
            dir.display()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("guiro-embedded-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn probes_unpack_once_and_damaged_files_are_replaced() {
        let bytes = b"not really a shared library, but bytes all the same".repeat(20);
        let packed: &'static [u8] =
            Box::leak(miniz_oxide::deflate::compress_to_vec(&bytes, 10).into_boxed_slice());
        let sum: &'static str = Box::leak(sha256_hex(&bytes).into_boxed_str());
        let probes = [Embedded {
            path: "qt5/5.9/libguiro_qt5_probe.so",
            size: bytes.len() as u64,
            sha256: sum,
            data: packed,
        }];
        let dir = temp_dir("unpack");
        unpack_into(&dir, &probes).unwrap();
        let file = dir.join("qt5/5.9/libguiro_qt5_probe.so");
        assert_eq!(std::fs::read(&file).unwrap(), bytes);
        // Damaged on disk: written again.
        std::fs::write(&file, b"junk").unwrap();
        unpack_into(&dir, &probes).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), bytes);
        // A build whose sum does not match its bytes is refused.
        let bad = [Embedded {
            sha256: "00",
            path: "qt5/5.15/libguiro_qt5_probe.so",
            ..probes[0]
        }];
        let err = unpack_into(&dir, &bad).unwrap_err();
        assert!(err.to_string().contains("do not match"), "{err}");
        assert!(!dir.join("qt5/5.15/libguiro_qt5_probe.so").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_directory_is_per_version() {
        if let Some(dir) = dir() {
            assert!(dir.ends_with(Path::new(env!("CARGO_PKG_VERSION")).join("probes")));
        }
    }
}
