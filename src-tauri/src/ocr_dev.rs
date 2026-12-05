//! Dev-only OCR entry points for `ocr_page`.
//!
//! This module is compiled only with the `dev-tools` feature. It runs one image through the
//! same input step and Tesseract engine the job uses, so a development script sees the app's
//! real OCR path rather than a separate Tesseract invocation.

use crate::ocr::engine::{OcrEngine, OcrError, PageOcr};
use crate::ocr::input::prepare;
use crate::ocr::job::{langs, PAGE_DEADLINE};
use crate::ocr::run_dir::RunDir;
use crate::ocr::tesseract::TesseractEngine;
use serde::Serialize;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

/// One recognised word, with its pixel box on the image the engine read.
#[derive(Debug, Serialize)]
pub struct DevWord {
    /// The word's text.
    pub text: String,
    /// Confidence from 0 to 1.
    pub conf: f64,
    /// Pixel box as `[x, y, w, h]`, origin top-left.
    pub bbox: [u32; 4],
    /// Zero-based line index.
    pub line: usize,
    /// The line's paragraph number.
    pub paragraph: u32,
}

/// One page's recognised words.
#[derive(Debug, Serialize)]
pub struct DevPage {
    /// Pixel width of the image the engine read.
    pub width: u32,
    /// Pixel height of the image the engine read.
    pub height: u32,
    /// Words in reading order.
    pub words: Vec<DevWord>,
}

/// Run one image through the input step and the bundled Tesseract engine.
///
/// The error is a display string because this is a development entry point, not a command the
/// app maps to a user-facing [`crate::library::BookError`].
pub fn recognize_page(image: &Path) -> Result<DevPage, String> {
    let run = RunDir::new().map_err(|error| error.to_string())?;
    let stop = AtomicBool::new(false);
    let deadline = Instant::now() + PAGE_DEADLINE;
    let prepared = prepare(image, &run, 0, &stop, deadline).map_err(|error| error.to_string())?;
    let engine = TesseractEngine::locate(None).map_err(|error| error.to_string())?;
    let page = engine
        .recognize(&prepared.path, &langs(), &stop, deadline)
        .map_err(ocr_error)?;
    Ok(dev_page(page))
}

/// Flatten the engine result into the dev JSON shape.
fn dev_page(page: PageOcr) -> DevPage {
    let mut words = Vec::new();
    for (line, source) in page.lines.iter().enumerate() {
        for word in &source.words {
            words.push(DevWord {
                text: word.text.clone(),
                conf: if word.conf.is_nan() {
                    0.0
                } else {
                    f64::from(word.conf.clamp(0.0, 1.0))
                },
                bbox: [word.bbox.x, word.bbox.y, word.bbox.w, word.bbox.h],
                line,
                paragraph: source.paragraph,
            });
        }
    }
    DevPage {
        width: page.width,
        height: page.height,
        words,
    }
}

/// A readable message for an engine failure.
fn ocr_error(error: OcrError) -> String {
    match error {
        OcrError::NoLanguage => "no OCR language was requested".into(),
        OcrError::Cancelled => "the OCR input step was cancelled".into(),
        OcrError::Timeout => "the OCR page deadline passed".into(),
        OcrError::Engine(message) => message,
    }
}
