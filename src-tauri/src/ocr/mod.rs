//! OCR: the engine interface and the `ocr/` store (M2a, `docs/book-format.md`).
//!
//! Phase 3 adds the Tesseract engine and Phase 4 the job and commands, which are the main
//! consumers of what is here.

// Phase 3's Tesseract engine and Phase 4's job are the consumers of the engine interface.
pub(crate) mod curator;
#[cfg(test)]
mod curator_tests;
pub(crate) mod engine;
#[cfg(test)]
pub(crate) mod fake;
// Phase 4 Chunk 3's job is the consumer (decision 12).
pub(crate) mod input;
#[cfg(test)]
mod input_tests;
// Phase 4 Chunk 5's `ocr_status` is the consumer.
pub(crate) mod job;
// M2b's search and text layer read the published layer.
pub(crate) mod published;
// M2b's search index and text layer share the capped page read.
pub(crate) mod search;
pub(crate) mod store;
// Phase 4's job is the consumer.
pub(crate) mod tesseract;
// Phase 4 Chunk 3's job creates the run directory; startup sweeps stale ones.
pub(crate) mod run_dir;
// Phase 4 Chunk 5's `ocr_status` is the consumer.
pub(crate) mod status;

#[cfg(test)]
mod tests;
