//! The OCR of macOS for the vision rung (batch 14 task 4): Vision's
//! `VNRecognizeTextRequest`, accurate level, English and Russian. Nothing to
//! download (architecture.md «Поставка»): the models ship with the OS.

use hangui_core::{Bounds, Error, Image, Result};
use objc2::AnyThread;
use objc2::rc::Retained;
use objc2_core_foundation::CFRetained;
use objc2_core_graphics::{
    CGBitmapContextCreate, CGBitmapContextCreateImage, CGColorSpace, CGImage, CGImageAlphaInfo,
};
use objc2_foundation::{NSArray, NSDictionary, NSString};
use objc2_vision::{
    VNImageRequestHandler, VNRecognizeTextRequest, VNRequest, VNRequestTextRecognitionLevel,
};

/// One line Vision read: its text, where it is in the image (pixels, origin
/// top-left) and how sure Vision is (0..1).
#[derive(Debug, Clone)]
pub struct Line {
    pub text: String,
    pub rect: Bounds,
    pub confidence: f32,
}

/// An RGBA image as a `CGImage` (copied).
fn cg_image(image: &Image) -> Result<CFRetained<CGImage>> {
    let width = image.width as usize;
    let height = image.height as usize;
    let mut rgba = image.rgba.clone();
    let space =
        CGColorSpace::new_device_rgb().ok_or_else(|| Error::internal("no RGB colour space"))?;
    // SAFETY: `rgba` is `width * 4 * height` bytes and outlives the context;
    // the image made from it below is a copy.
    let context = unsafe {
        CGBitmapContextCreate(
            rgba.as_mut_ptr().cast(),
            width,
            height,
            8,
            width * 4,
            Some(&space),
            CGImageAlphaInfo::PremultipliedLast.0,
        )
    }
    .ok_or_else(|| Error::internal("CGBitmapContextCreate failed"))?;
    CGBitmapContextCreateImage(Some(&context))
        .ok_or_else(|| Error::internal("CGBitmapContextCreateImage failed"))
}

/// Reads every line of text in `image`.
///
/// # Errors
/// `internal` when Vision refuses the request.
pub fn read(image: &Image) -> Result<Vec<Line>> {
    if image.width == 0 || image.height == 0 {
        return Ok(Vec::new());
    }
    let cg = cg_image(image)?;
    let request = VNRecognizeTextRequest::new();
    request.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
    // Labels are words and numbers, not prose: correction turns "7" into "T".
    request.setUsesLanguageCorrection(false);
    let languages =
        NSArray::from_retained_slice(&[NSString::from_str("en-US"), NSString::from_str("ru-RU")]);
    request.setRecognitionLanguages(&languages);
    let options = NSDictionary::<NSString, objc2::runtime::AnyObject>::new();
    // SAFETY: a valid image and an empty option dictionary.
    let handler = unsafe {
        VNImageRequestHandler::initWithCGImage_options(
            VNImageRequestHandler::alloc(),
            &cg,
            &options,
        )
    };
    // VNRecognizeTextRequest → VNImageBasedRequest → VNRequest.
    let as_request: Retained<VNRequest> =
        Retained::into_super(Retained::into_super(request.clone()));
    let requests = NSArray::from_retained_slice(&[as_request]);
    handler
        .performRequests_error(&requests)
        .map_err(|err| Error::internal(format!("Vision OCR: {}", err.localizedDescription())))?;
    let Some(results) = request.results() else {
        return Ok(Vec::new());
    };
    let (w, h) = (f64::from(image.width), f64::from(image.height));
    Ok(results
        .iter()
        .filter_map(|observation| {
            let best = observation.topCandidates(1).iter().next()?;
            let text = best.string().to_string();
            if text.trim().is_empty() {
                return None;
            }
            // SAFETY: a plain getter; normalised, origin bottom-left.
            let b = unsafe { observation.boundingBox() };
            #[allow(clippy::cast_possible_truncation)]
            let rect = Bounds {
                x: (b.origin.x * w).round() as i32,
                y: ((1.0 - b.origin.y - b.size.height) * h).round() as i32,
                w: (b.size.width * w).round() as i32,
                h: (b.size.height * h).round() as i32,
            };
            Some(Line {
                text,
                rect,
                confidence: best.confidence(),
            })
        })
        .collect())
}
