//! The no-job status query: read the page files and rebuild the index in memory.
//!
//! Chunk 5's `ocr_status` command calls [`book_status`]. The query never writes the index and
//! never deletes `ocr/forced.json`; the next job's pre-run write records the index, and only a
//! job that holds `ocr/.job.lock` may remove a damaged marker.

use super::job::{BookStatus, JobState, OcrJobs};
use super::store::rebuild_index;
use crate::commands::session::canonical_key;
use crate::library::load::load_book;
use crate::library::BookError;
use std::path::Path;

/// What a reader should show for `root`.
///
/// A local job, a held `unavailable`, or a failed engine locate returns the registry snapshot.
/// Otherwise the query opens and verifies the book, rebuilds the index under the per-book
/// mutex, and reports `finished` when nothing is pending, `idle` when something is.
#[cfg_attr(not(test), allow(dead_code))] // Phase 4 Chunk 5's `ocr_status` is the caller.
pub(crate) fn book_status(root: &Path, jobs: &OcrJobs) -> Result<BookStatus, BookError> {
    let key = canonical_key(root)?;
    if let Some(status) = jobs.live_status(&key) {
        return Ok(status);
    }
    let loaded = load_book(&key)?;
    let write_lock = jobs.write_lock(&key);
    let _guard = write_lock
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    // A job may have started while the book was loaded. Its snapshot wins, as it does for a
    // query that arrived after the job began.
    if let Some(status) = jobs.live_status(&key) {
        return Ok(status);
    }
    let engine = match jobs.engine() {
        Ok(engine) => engine,
        Err(error) => return Ok(jobs.hold_unavailable(&key, error.to_string())),
    };
    let index = rebuild_index(&loaded.root, &loaded.meta, &engine.id())?;
    let state = if index.summary.pending == 0 {
        JobState::Finished
    } else {
        JobState::Idle
    };
    Ok(jobs.rebuilt_status(&key, state, index.pages, index.summary.with_text))
}
