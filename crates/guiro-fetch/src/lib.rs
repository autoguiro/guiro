//! Heavy data guiro does not carry in the binary (D18, architecture.md
//! «Поставка»): downloaded at first use into `<cache>/guiro/<kind>/`,
//! checked against sha256 sums built into the binary, written to a
//! temporary file and renamed into place. The OCR models (batch 07) and the
//! OpenH264 codec (batch 23) are its two users.
//!
//! Messages go to stderr with the `guiro:` prefix; `GUIRO_DOWNLOAD=0`
//! forbids downloading and `GUIRO_DOWNLOAD_TIMEOUT_MS` bounds it, as for the
//! binary itself (contracts.md §11.6).

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use guiro_core::{Error, Result};
use sha2::{Digest, Sha256};

/// One file to have in the cache.
#[derive(Debug, Clone)]
pub struct Item {
    /// Its name in the cache directory.
    pub file: String,
    /// Where it is downloaded from.
    pub url: String,
    /// sha256 of the file as it is stored (after unpacking), lowercase hex.
    pub sha256: String,
    /// Bytes of the stored file.
    pub size: u64,
    /// Bytes on the wire (the `.bz2` when packed), for the report.
    pub download_size: u64,
    /// The download is bzip2-compressed and is unpacked on the way.
    pub bzip2: bool,
}

/// `<cache>/guiro`: `GUIRO_CACHE_DIR`, else the OS cache directory
/// (`$XDG_CACHE_HOME` or `~/.cache`, `%LOCALAPPDATA%`, `~/Library/Caches`).
#[must_use]
pub fn cache_dir() -> PathBuf {
    cache_root().join("guiro")
}

/// Never the shared temp directory: the codec is loaded from here, and there
/// another user could swap it after its sum was checked.
fn cache_root() -> PathBuf {
    if let Some(dir) = env_path("GUIRO_CACHE_DIR") {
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
    // No home directory (a service account). When the private directory is
    // not to be had either, a path that cannot be created: `ensure` then says
    // to set GUIRO_CACHE_DIR.
    guiro_core::run_dir().unwrap_or_else(|_| std::env::temp_dir().join("guiro-none").join("\0"))
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// `GUIRO_DOWNLOAD=0` (or `false`): nothing may be downloaded.
#[must_use]
pub fn forbidden() -> bool {
    matches!(
        std::env::var("GUIRO_DOWNLOAD").as_deref(),
        Ok("0" | "false")
    )
}

/// Is every item in `dir` with the right sum?
#[must_use]
pub fn present(dir: &Path, items: &[Item]) -> bool {
    items
        .iter()
        .all(|item| verify(&dir.join(&item.file), &item.sha256).is_ok())
}

/// Downloads into `dir` what of `items` is missing or broken, with a report
/// on stderr. `what` names the set in messages (`OCR models`); `hand` is
/// the `fix` of every error: how to put the files there without guiro.
///
/// # Errors
/// `unsupported` when something is missing and `GUIRO_DOWNLOAD=0`;
/// `internal` (with `hand`) when the network, the HTTP status or a sum fails.
pub fn ensure(what: &str, dir: &Path, items: &[Item], hand: &str) -> Result<()> {
    let missing: Vec<&Item> = items
        .iter()
        .filter(|item| verify(&dir.join(&item.file), &item.sha256).is_err())
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    if forbidden() {
        return Err(Error::unsupported(format!(
            "the {what} {} not in {} and GUIRO_DOWNLOAD forbids fetching {}",
            if missing.len() == 1 { "is" } else { "are" },
            dir.display(),
            if missing.len() == 1 { "it" } else { "them" },
        ))
        .with_fix(hand));
    }
    std::fs::create_dir_all(dir).map_err(|err| {
        Error::internal(format!("cannot create {}: {err}", dir.display()))
            .with_fix("set GUIRO_CACHE_DIR to a writable directory")
    })?;
    let total: u64 = missing.iter().map(|item| item.download_size).sum();
    eprintln!(
        "guiro: {what} not found in {} — downloading {} file(s), {}",
        dir.display(),
        missing.len(),
        megabytes(total)
    );
    let agent = agent();
    for item in missing {
        let target = dir.join(&item.file);
        eprintln!("guiro: {}", item.url);
        eprintln!("guiro:   -> {}", target.display());
        let started = Instant::now();
        fetch_one(&agent, item, &target).map_err(|err| {
            Error::internal(format!("downloading {} failed: {}", item.url, err.message))
                .with_fix(hand)
        })?;
        eprintln!(
            "guiro: {}, sha256 ok, ready in {:.1} s",
            megabytes(item.download_size),
            started.elapsed().as_secs_f32()
        );
    }
    Ok(())
}

// `ring` is deprecated in rustls 0.23.48 only for lacking post-quantum key
// exchange; the alternative (`aws-lc-rs`) needs cmake and NASM to build on
// Windows, which D18 keeps out. Every file is checked by sha256 anyway.
#[allow(deprecated)]
fn agent() -> ureq::Agent {
    let timeout = std::env::var("GUIRO_DOWNLOAD_TIMEOUT_MS")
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

/// Downloads into a temporary file next to `target` (unpacking bzip2 on the
/// way), checks the sum and renames it into place: a broken file never sits
/// under the final name, and two processes at once each finish with the
/// same, checked file.
fn fetch_one(agent: &ureq::Agent, item: &Item, target: &Path) -> Result<()> {
    let partial = target.with_extension(format!("part{}", std::process::id()));
    let result = (|| {
        let mut response = agent
            .get(&item.url)
            .call()
            .map_err(|err| Error::internal(err.to_string()))?;
        // Both sizes are known: one byte more is already a wrong file, and
        // reading on would let the other side fill the disk.
        let raw = response.body_mut().as_reader().take(item.download_size + 1);
        let reader: Box<dyn Read> = if item.bzip2 {
            Box::new(bzip2::read::BzDecoder::new(raw))
        } else {
            Box::new(raw)
        };
        let mut reader = reader.take(item.size + 1);
        let mut file = std::fs::File::create(&partial)
            .map_err(|err| Error::internal(format!("{}: {err}", partial.display())))?;
        let sum = copy_hashing(&mut reader, &mut file)?;
        file.sync_all()
            .map_err(|err| Error::internal(err.to_string()))?;
        drop(file);
        if sum != item.sha256 {
            return Err(Error::internal(format!(
                "sha256 {sum} is not the expected {}",
                item.sha256
            )));
        }
        std::fs::rename(&partial, target)
            .map_err(|err| Error::internal(format!("{}: {err}", target.display())))
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&partial);
        // Windows does not replace a library that another process has loaded:
        // that process was first with the same file.
        if verify(target, &item.sha256).is_ok() {
            return Ok(());
        }
    }
    result
}

fn copy_hashing(reader: &mut dyn Read, out: &mut dyn Write) -> Result<String> {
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
        out.write_all(&buffer[..read])
            .map_err(|err| Error::internal(err.to_string()))?;
    }
    Ok(hex(&hasher.finalize()))
}

/// `Ok` when the file is there and its sum is `sha256`.
///
/// # Errors
/// `not_found` without the file, `internal` with another sum.
pub fn verify(path: &Path, sha256: &str) -> Result<()> {
    let mut file = std::fs::File::open(path)
        .map_err(|err| Error::not_found(format!("{}: {err}", path.display())))?;
    let sum = copy_hashing(&mut file, &mut std::io::sink())
        .map_err(|err| Error::internal(format!("{}: {}", path.display(), err.message)))?;
    if sum == sha256 {
        Ok(())
    } else {
        Err(Error::internal(format!(
            "{}: sha256 {sum}, expected {sha256}",
            path.display()
        )))
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// `6.2 MB`.
#[must_use]
pub fn megabytes(bytes: u64) -> String {
    #[allow(clippy::cast_precision_loss)]
    let value = bytes as f64 / 1_000_000.0;
    format!("{value:.1} MB")
}

#[cfg(test)]
mod tests {
    use super::*;

    const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("guiro-fetch-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_wrong_or_missing_file_does_not_verify() {
        let dir = scratch("verify");
        let path = dir.join("model.onnx");
        assert_eq!(
            verify(&path, ABC).unwrap_err().code,
            guiro_core::ErrorCode::NotFound
        );
        std::fs::write(&path, b"not abc").unwrap();
        let err = verify(&path, ABC).unwrap_err();
        assert!(err.message.contains("expected"), "{}", err.message);
        std::fs::write(&path, b"abc").unwrap();
        assert!(verify(&path, ABC).is_ok());
        let item = Item {
            file: "model.onnx".into(),
            url: String::new(),
            sha256: ABC.into(),
            size: 3,
            download_size: 3,
            bzip2: false,
        };
        assert!(present(&dir, std::slice::from_ref(&item)));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn bzip2_is_unpacked_while_it_is_hashed() {
        let mut packed = Vec::new();
        {
            let mut encoder =
                bzip2::write::BzEncoder::new(&mut packed, bzip2::Compression::default());
            encoder.write_all(b"abc").unwrap();
            encoder.finish().unwrap();
        }
        let mut reader = bzip2::read::BzDecoder::new(packed.as_slice());
        let mut out = Vec::new();
        assert_eq!(copy_hashing(&mut reader, &mut out).unwrap(), ABC);
        assert_eq!(out, b"abc");
        assert_eq!(megabytes(6_200_000), "6.2 MB");
    }

    /// Answers every request with `abc`, after `before` has run.
    fn serve_abc(before: impl Fn() + Send + 'static) -> Item {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/codec.dll", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut request = Vec::new();
                let mut byte = [0u8; 1];
                while !request.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap() == 1 {
                    request.push(byte[0]);
                }
                before();
                stream
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nabc",
                    )
                    .unwrap();
            }
        });
        Item {
            file: "codec.dll".into(),
            url,
            sha256: ABC.into(),
            size: 3,
            download_size: 3,
            bzip2: false,
        }
    }

    /// Another process finishes the same download first and loads the
    /// library; Windows then refuses to replace the file.
    #[test]
    fn a_file_another_process_put_there_and_holds_is_used() {
        let dir = scratch("held");
        let target = dir.join("codec.dll");
        let held = Arc::new(std::sync::Mutex::new(None));
        let item = serve_abc({
            let (target, held) = (target.clone(), Arc::clone(&held));
            move || {
                std::fs::write(&target, b"abc").unwrap();
                let mut options = std::fs::OpenOptions::new();
                options.read(true);
                #[cfg(windows)]
                {
                    use std::os::windows::fs::OpenOptionsExt;
                    const FILE_SHARE_READ: u32 = 1;
                    options.share_mode(FILE_SHARE_READ);
                }
                *held.lock().unwrap() = Some(options.open(&target).unwrap());
            }
        });
        ensure("codec", &dir, std::slice::from_ref(&item), "by hand").unwrap();
        assert!(
            held.lock().unwrap().take().is_some(),
            "nothing was downloaded"
        );
        assert!(present(&dir, &[item]));
        let files = std::fs::read_dir(&dir).unwrap().count();
        assert_eq!(files, 1, "a .part file is left");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
