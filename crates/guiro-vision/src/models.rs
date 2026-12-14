//! The OCR models (D18, architecture.md «Поставка»): not in the binary, but
//! downloaded at the first `vision` into `<cache>/guiro/models/` and checked
//! against the sha256 sums below (`guiro_fetch`, shared with the video codec
//! since batch 23). `guiro fetch ocr` does it ahead of time; on a machine
//! without network the files can be put there by hand.

use std::path::PathBuf;

use guiro_core::Result;
use guiro_fetch::Item;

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

/// Where the models come from without `GUIRO_DOWNLOAD_URL`.
const HOST: &str = "https://ocrs-models.s3-accelerate.amazonaws.com";

/// `<cache>/guiro/models`: `GUIRO_CACHE_DIR`, else the OS cache directory
/// (architecture.md «Поставка», contracts.md §11.6).
#[must_use]
pub fn dir() -> PathBuf {
    guiro_fetch::cache_dir().join("models")
}

/// Where one model is downloaded from: `GUIRO_DOWNLOAD_URL/models/<file>`
/// (a mirror), else the models' own host.
#[must_use]
pub fn url(model: &Model) -> String {
    match std::env::var("GUIRO_DOWNLOAD_URL") {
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

fn items() -> Vec<Item> {
    MODELS
        .iter()
        .map(|model| Item {
            file: model.file.to_owned(),
            url: url(model),
            sha256: model.sha256.to_owned(),
            size: model.size,
            download_size: model.size,
            bzip2: false,
        })
        .collect()
}

/// Is every model in the cache with the right sum? (`doctor`.)
#[must_use]
pub fn present() -> bool {
    guiro_fetch::present(&dir(), &items())
}

/// Paths of both models, downloading what is missing (with a report on
/// stderr, as contracts.md §11.6 does for the binary).
///
/// # Errors
/// `unsupported` when a model is missing and `GUIRO_DOWNLOAD=0`; `internal`
/// with a `fix` when the download or its sum fails.
pub fn ensure() -> Result<[PathBuf; 2]> {
    let dir = dir();
    let items = items();
    let hand = format!(
        "put {} into {} by hand (sha256 is checked), or run `guiro fetch ocr` where there is network",
        MODELS
            .iter()
            .map(|model| model.file)
            .collect::<Vec<_>>()
            .join(" and "),
        dir.display()
    );
    guiro_fetch::ensure("OCR models", &dir, &items, &hand)?;
    Ok([dir.join(DETECTION.file), dir.join(RECOGNITION.file)])
}
