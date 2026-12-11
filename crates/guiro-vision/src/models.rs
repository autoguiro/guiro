//! The OCR models (D18, architecture.md «Поставка»): not in the binary, but
//! downloaded at the first `vision` into `<cache>/hangui/models/` and checked
//! against the sha256 sums below. `hangui fetch ocr` does it ahead of time;
//! on a machine without network the files can be put there by hand.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use hangui_core::{Error, Result};
use sha2::{Digest, Sha256};

/// One model file.
#[derive(Debug, Clone, Copy)]
pub struct Model {
    pub file: &'static str,
    pub sha256: &'static str,
    pub size: u64,
}

/// The `ocrs` models (github.com/robertknight/ocrs-models), ONNX format,
/// as served on 2026-12-09.
pub const DETECTION: Model = Model {
    file: "text-detection.onnx",
    sha256: "a917b23dbd9524b465df7e922641b3ff2981623df4ded5a0234004ef2fee7cfe",
    size: 2_499_479,
};
pub const RECOGNITION: Model = Model {
    file: "text-recognition.onnx",
    sha256: "86c145c2edb96c8caed5b1ebb8f44d706408922211451c309c625157dd6061c5",
    size: 9_713_177,
};
pub const MODELS: [Model; 2] = [DETECTION, RECOGNITION];

/// Where the models come from without `HANGUI_DOWNLOAD_URL`.
const HOST: &str = "https://ocrs-models.s3-accelerate.amazonaws.com";

/// `<cache>/hangui/models`: `HANGUI_CACHE_DIR`, else the OS cache directory
/// (architecture.md «Поставка», contracts.md §11.6).
#[must_use]
pub fn dir() -> PathBuf {
    cache_root().join("hangui").join("models")
}

fn cache_root() -> PathBuf {
    if let Some(dir) = env_path("HANGUI_CACHE_DIR") {
        return dir;
    }
    if cfg!(target_os = "windows") {
        if let Some(dir) = env_path("LOCALAPPDATA") {
            return dir;
        }
    } else if cfg!(target_os = "macos") {
        if let Some(home) = env_path("HOME") {
            return home.join("Library").join("Caches");
        }
    } else {
        if let Some(dir) = env_path("XDG_CACHE_HOME") {
            return dir;
        }
        if let Some(home) = env_path("HOME") {
            return home.join(".cache");
        }
    }
    std::env::temp_dir()
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// Where one model is downloaded from: `HANGUI_DOWNLOAD_URL/models/<file>`
/// (a mirror), else the models' own host.
#[must_use]
pub fn url(model: &Model) -> String {
    match std::env::var("HANGUI_DOWNLOAD_URL") {
        Ok(base) if !base.trim().is_empty() => {
            format!(
                "{}/models/{}",
                base.trim().trim_end_matches('/'),
                model.file
            )
        }
        _ => format!("{HOST}/{}", model.file),
    }
}

/// Is every model in the cache with the right sum? (`doctor`.)
#[must_use]
pub fn present() -> bool {
    MODELS
        .iter()
        .all(|model| verify(&dir().join(model.file), model).is_ok())
}

/// Paths of both models, downloading what is missing (with a report on
/// stderr, as contracts.md §11.6 does for the binary).
///
/// # Errors
/// `unsupported` when a model is missing and `HANGUI_DOWNLOAD=0`; `internal`
/// with a `fix` when the download or its sum fails.
pub fn ensure() -> Result<[PathBuf; 2]> {
    let dir = dir();
    let missing: Vec<&Model> = MODELS
        .iter()
        .filter(|model| verify(&dir.join(model.file), model).is_err())
        .collect();
    if !missing.is_empty() {
        download(&dir, &missing)?;
    }
    Ok([dir.join(DETECTION.file), dir.join(RECOGNITION.file)])
}

fn download(dir: &Path, missing: &[&Model]) -> Result<()> {
    let hand = format!(
        "put {} into {} by hand (sha256 is checked), or run `hangui fetch ocr` where there is network",
        missing
            .iter()
            .map(|model| model.file)
            .collect::<Vec<_>>()
            .join(" and "),
        dir.display()
    );
    if matches!(
        std::env::var("HANGUI_DOWNLOAD").as_deref(),
        Ok("0" | "false")
    ) {
        return Err(Error::unsupported(format!(
            "the OCR models are not in {} and HANGUI_DOWNLOAD forbids fetching them",
            dir.display()
        ))
        .with_fix(hand));
    }
    std::fs::create_dir_all(dir).map_err(|err| {
        Error::internal(format!("cannot create {}: {err}", dir.display()))
            .with_fix("set HANGUI_CACHE_DIR to a writable directory")
    })?;
    let total: u64 = missing.iter().map(|model| model.size).sum();
    eprintln!(
        "hangui: OCR models not found in {} — downloading {} file(s), {}",
        dir.display(),
        missing.len(),
        megabytes(total)
    );
    let agent = agent();
    for model in missing {
        let url = url(model);
        let target = dir.join(model.file);
        eprintln!("hangui: {url}");
        eprintln!("hangui:   -> {}", target.display());
        let started = Instant::now();
        fetch_one(&agent, &url, &target, model).map_err(|err| {
            Error::internal(format!("downloading {url} failed: {}", err.message))
                .with_fix(hand.clone())
        })?;
        eprintln!(
            "hangui: {}, sha256 ok, ready in {:.1} s",
            megabytes(model.size),
            started.elapsed().as_secs_f32()
        );
    }
    Ok(())
}

// `ring` is deprecated in rustls 0.23.48 only for lacking post-quantum key
// exchange; the alternative (`aws-lc-rs`) needs cmake and NASM to build on
// Windows, which D18 keeps out. Model files are checked by sha256 anyway.
#[allow(deprecated)]
fn agent() -> ureq::Agent {
    let timeout = std::env::var("HANGUI_DOWNLOAD_TIMEOUT_MS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(120_000);
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::Rustls)
        .root_certs(ureq::tls::RootCerts::PlatformVerifier)
        .unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .build();
    ureq::Agent::config_builder()
        .tls_config(tls)
        .timeout_global(Some(Duration::from_millis(timeout)))
        .build()
        .new_agent()
}

/// Downloads into a temporary file next to `target`, checks the sum and
/// renames it into place: a broken file never sits under the final name,
/// and two processes at once each finish with the same, checked file.
fn fetch_one(agent: &ureq::Agent, url: &str, target: &Path, model: &Model) -> Result<()> {
    let partial = target.with_extension(format!("part{}", std::process::id()));
    let result = (|| {
        let mut response = agent
            .get(url)
            .call()
            .map_err(|err| Error::internal(err.to_string()))?;
        let mut reader = response.body_mut().as_reader();
        let mut file = std::fs::File::create(&partial)
            .map_err(|err| Error::internal(format!("{}: {err}", partial.display())))?;
        let mut hasher = Sha256::new();
        let mut buffer = vec![0u8; 64 * 1024];
        loop {
            let read = reader
                .read(&mut buffer)
                .map_err(|err| Error::internal(err.to_string()))?;
            if read == 0 {
                break;
            }
            hasher.update(&buffer[..read]);
            file.write_all(&buffer[..read])
                .map_err(|err| Error::internal(format!("{}: {err}", partial.display())))?;
        }
        file.sync_all()
            .map_err(|err| Error::internal(err.to_string()))?;
        let sum = hex(&hasher.finalize());
        if sum != model.sha256 {
            return Err(Error::internal(format!(
                "sha256 {sum} is not the expected {}",
                model.sha256
            )));
        }
        std::fs::rename(&partial, target)
            .map_err(|err| Error::internal(format!("{}: {err}", target.display())))
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    result
}

/// `Ok` when the file is there and its sum is the expected one.
fn verify(path: &Path, model: &Model) -> Result<()> {
    let mut file = std::fs::File::open(path)
        .map_err(|err| Error::not_found(format!("{}: {err}", path.display())))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|err| Error::internal(format!("{}: {err}", path.display())))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    let sum = hex(&hasher.finalize());
    if sum == model.sha256 {
        Ok(())
    } else {
        Err(Error::internal(format!(
            "{}: sha256 {sum}, expected {}",
            path.display(),
            model.sha256
        )))
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1_000_000.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wrong_or_missing_file_does_not_verify() {
        let dir = std::env::temp_dir().join(format!("hangui-models-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(DETECTION.file);
        assert_eq!(
            verify(&path, &DETECTION).unwrap_err().code,
            hangui_core::ErrorCode::NotFound
        );
        std::fs::write(&path, b"not a model").unwrap();
        let err = verify(&path, &DETECTION).unwrap_err();
        assert!(err.message.contains("expected"), "{}", err.message);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn sums_are_hex_of_sha256() {
        // sha256("abc")
        assert_eq!(
            hex(&Sha256::digest(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
