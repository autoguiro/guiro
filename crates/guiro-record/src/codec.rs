//! The H.264 encoder: Cisco's OpenH264 library (D21), downloaded from
//! `ciscobinary.openh264.org` at the first recording into
//! `<cache>/guiro/codecs/`, checked against the sums below and loaded with
//! `dlopen`. Cisco's patent licence for H.264 covers only its own binary
//! fetched from Cisco, so there is no mirror (`GUIRO_DOWNLOAD_URL` does not
//! apply): without network the file is put there by hand.

use std::path::PathBuf;

use guiro_core::{Check, CheckStatus, Error, Result};
use guiro_fetch::Item;
use openh264::OpenH264API;

/// The notice Cisco's licence asks for wherever the codec is offered.
pub const NOTICE: &str = "OpenH264 Video Codec provided by Cisco Systems, Inc.";

/// The OpenH264 release whose ABI the `openh264` crate expects.
pub const VERSION: &str = "2.7.0";

const HOST: &str = "https://ciscobinary.openh264.org";

/// One Cisco build: the unpacked file name, its sum and sizes (checked on
/// 2026-12-14; the sums are those the `openh264` crate accepts).
#[derive(Debug, Clone, Copy)]
pub struct Build {
    pub file: &'static str,
    pub sha256: &'static str,
    pub size: u64,
    /// The `.bz2` Cisco serves.
    pub download_size: u64,
}

const BUILDS: [(&str, &str, Build); 6] = [
    (
        "linux",
        "x86_64",
        Build {
            file: "libopenh264-2.7.0-linux64.8.so",
            sha256: "1522f873a482923c5ec018a4415e1866898197528828c50f90fd300c94620df3",
            size: 1_701_040,
            download_size: 628_667,
        },
    ),
    (
        "linux",
        "aarch64",
        Build {
            file: "libopenh264-2.7.0-linux-arm64.8.so",
            sha256: "9ac664b0154fd0868491c2a904397b8a05779874c0603b8b1f16ad15de1ffd82",
            size: 1_505_912,
            download_size: 629_040,
        },
    ),
    (
        "windows",
        "x86_64",
        Build {
            file: "openh264-2.7.0-win64.dll",
            sha256: "0ef5e7f3b38753b15c13afa0418d4d7805fa228e6adfd3e425bbf758cff1c288",
            size: 975_352,
            download_size: 456_237,
        },
    ),
    (
        "windows",
        "aarch64",
        Build {
            file: "openh264-2.7.0-win-arm64.dll",
            sha256: "2f8f11a40d1450fd5c7afc1c5e38b9f6ba6c95c47582845b16c0bfe154ed75a4",
            size: 795_128,
            download_size: 366_313,
        },
    ),
    (
        "macos",
        "x86_64",
        Build {
            file: "libopenh264-2.7.0-mac-x64.dylib",
            sha256: "31d38bcbe9348e9b44ca38dd08fa1e2af79ffce6521276449ef05e3cd39136f4",
            size: 1_398_128,
            download_size: 545_598,
        },
    ),
    (
        "macos",
        "aarch64",
        Build {
            file: "libopenh264-2.7.0-mac-arm64.dylib",
            sha256: "2e1ae3cd10c08328ca03a1f304fd2a1a2a7e5658c6d5a8582101a963f7995ef0",
            size: 1_208_304,
            download_size: 467_536,
        },
    ),
];

/// Cisco's build for this OS and architecture, if there is one.
#[must_use]
pub fn build() -> Option<Build> {
    BUILDS
        .iter()
        .find(|(os, arch, _)| *os == std::env::consts::OS && *arch == std::env::consts::ARCH)
        .map(|(_, _, build)| *build)
}

/// `<cache>/guiro/codecs`.
#[must_use]
pub fn dir() -> PathBuf {
    guiro_fetch::cache_dir().join("codecs")
}

/// Where Cisco serves `build`.
#[must_use]
pub fn url(build: &Build) -> String {
    format!("{HOST}/{}.bz2", build.file)
}

fn item(build: &Build) -> Item {
    Item {
        file: build.file.to_owned(),
        url: url(build),
        sha256: build.sha256.to_owned(),
        size: build.size,
        download_size: build.download_size,
        bzip2: true,
    }
}

fn by_hand(build: &Build) -> String {
    format!(
        "download {} (Cisco only: its H.264 patent licence covers that binary), \
         unpack it and put {} in {} — or run `guiro fetch video` with network",
        url(build),
        build.file,
        dir().display()
    )
}

fn no_build() -> Error {
    let known: Vec<String> = BUILDS
        .iter()
        .map(|(os, arch, _)| format!("{os}-{arch}"))
        .collect();
    Error::unsupported(format!(
        "Cisco publishes no OpenH264 {VERSION} build for {}-{}",
        std::env::consts::OS,
        std::env::consts::ARCH
    ))
    .with_fix(format!("recording works on {}", known.join(", ")))
}

/// The codec library in the cache, downloading it first when missing.
///
/// # Errors
/// `unsupported` without a build for this machine or when the file is
/// missing and `GUIRO_DOWNLOAD=0`; `internal` when the download or its sum
/// fails — each with a `fix` that names Cisco's URL and the directory.
pub fn ensure() -> Result<PathBuf> {
    let build = build().ok_or_else(no_build)?;
    let dir = dir();
    guiro_fetch::ensure(
        &format!("OpenH264 {VERSION} codec"),
        &dir,
        &[item(&build)],
        &by_hand(&build),
    )?;
    Ok(dir.join(build.file))
}

/// Is the codec in the cache with the right sum?
#[must_use]
pub fn present() -> bool {
    build().is_some_and(|build| guiro_fetch::present(&dir(), &[item(&build)]))
}

/// The loaded library.
///
/// # Errors
/// What [`ensure`] returns, or `internal` when the library does not load.
pub fn api() -> Result<OpenH264API> {
    let path = ensure()?;
    OpenH264API::from_blob_path(&path).map_err(|err| {
        Error::internal(format!("cannot load {}: {err}", path.display())).with_fix(format!(
            "delete {} so that guiro downloads it again",
            path.display()
        ))
    })
}

/// `doctor`'s `video_encoder` line (batch 23 task 8).
#[must_use]
pub fn check() -> Check {
    let (status, detail, fix) = match build() {
        None => (
            CheckStatus::Missing,
            no_build().message,
            Some("record on Linux, Windows or macOS, x86_64 or arm64".to_owned()),
        ),
        Some(build) if present() => (
            CheckStatus::Ok,
            format!("OpenH264 {VERSION} — {}", dir().join(build.file).display()),
            None,
        ),
        Some(build) => (
            CheckStatus::Warning,
            format!(
                "OpenH264 {VERSION} is downloaded from Cisco at the first recording ({})",
                guiro_fetch::megabytes(build.download_size)
            ),
            Some(format!(
                "or ahead of time: `guiro fetch video`; offline: {}",
                by_hand(&build)
            )),
        ),
    };
    Check {
        name: "video_encoder".to_owned(),
        status,
        detail: Some(detail),
        fix,
    }
}
