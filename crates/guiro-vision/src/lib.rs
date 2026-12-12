//! The `vision` rung of the source ladder (architecture.md, batch 07): a map
//! of any window from its pixels — text lines read by OCR (`ocrs`), boxes
//! found by colour, `button`/`edit`/`text`/`group` from how they nest — and
//! actions as OS input at an element's centre (`via: input`).
//!
//! The platform supplies windows, pixels and input through [`Screen`]; this
//! crate is plain Rust and builds on every OS.

mod detect;
pub mod models;
mod ocr;
mod provider;

pub use detect::{
    Element, Layout, Rect, TextLine, arrange, background, boxes, iou, layout, rectangles,
    unread_boxes,
};
pub use ocr::{Ocr, REGION_CONFIDENCE, TextReader, merge_neighbours, symbol, upscale};
pub use provider::{Screen, ScreenWindow, VisionProvider};

use guiro_core::{Check, CheckStatus};

/// `doctor`: are the OCR models in the cache, or will the first `vision`
/// download them.
#[must_use]
pub fn doctor() -> Check {
    let dir = models::dir();
    if models::present() {
        Check {
            name: "ocr_models".to_owned(),
            status: CheckStatus::Ok,
            detail: Some(format!("vision: OCR models in {}", dir.display())),
            fix: None,
        }
    } else {
        let size: u64 = models::MODELS.iter().map(|model| model.size).sum();
        Check {
            name: "ocr_models".to_owned(),
            status: CheckStatus::Warning,
            detail: Some(format!(
                "vision: OCR models are not in {} yet; the first `vision` downloads them ({:.1} MB)",
                dir.display(),
                size as f64 / 1_000_000.0
            )),
            fix: Some(
                "`guiro fetch ocr` now; without network put the files there by hand".to_owned(),
            ),
        }
    }
}
