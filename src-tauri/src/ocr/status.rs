//! The no-job status query: read the page files and rebuild the index in memory.
//!
//! Chunk 5's `ocr_status` command calls [`book_status`]. The query never writes the index and
//! never deletes `ocr/forced.json`; the next job's pre-run write records the index, and only a
//! job that holds `ocr/.job.lock` may remove a damaged marker.

use super::job::{BookStatus, JobState, OcrJobs};
use super::store::rebuild_index;
use crate::commands::session::canonical_key;
use crate::library::load::load_book;
use crate::library::sweep::{try_lock_dir, TryLock, JOB_LOCK};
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
    let seq = jobs.seq(&key);
    let write_lock = jobs.write_lock(&key);
    let guard = write_lock
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    // A local start may have registered while the lock was taken.
    if let Some(status) = jobs.live_status(&key) {
        return Ok(status);
    }
    let ocr = key.join("ocr");
    let lock_path = ocr.join(JOB_LOCK);
    match try_lock_dir(&ocr, JOB_LOCK) {
        Ok(TryLock::Held) => {
            let status = jobs
                .live_status(&key)
                .unwrap_or_else(|| jobs.busy_status(&key, seq));
            return Ok(status);
        }
        Ok(TryLock::Absent) => {}
        Ok(TryLock::Acquired(file)) => drop(file),
        // A read-only package with no lock file cannot have a live holder there. Any
        // existing lock that cannot be probed is not proof of no holder, so that error and
        // every non-permission error propagate.
        Err(BookError::PermissionDenied { .. })
            if matches!(
                std::fs::symlink_metadata(&lock_path),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound
            ) => {}
        Err(error) => return Err(error),
    }
    drop(guard);
    let loaded = load_book(&key)?;
    let _guard = write_lock
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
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
