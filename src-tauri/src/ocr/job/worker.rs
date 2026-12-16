//! The worker loop: claim one unit of work, run it, and tell the registry.

// policy:file-size allow=850 reason=OCR worker, page write, skip recheck, retry, and index logic share one job state machine
use super::*;
use crate::library::now_rfc3339;
use crate::ocr::engine::OcrError;
use crate::ocr::input::{prepare, InputError};
use crate::ocr::run_dir::{sweep_stale, RunDir, RUN_ORPHAN_AGE};
use crate::ocr::store::{
    delete_forced, ocr_layer, page_path, published_text, read_forced, read_page, rebuild_index,
    write_index, write_ocr_layer, Entry, OcrIndex, OcrWrite, PageRead,
};

/// One worker: take turns over the running books until the pool shuts down.
pub(super) fn run(shared: Arc<Shared>) {
    let _live = LiveGuard(Arc::clone(&shared));
    let mut reg = shared.lock();
    loop {
        let task = loop {
            if shared.shutdown.load(Ordering::SeqCst) {
                return;
            }
            if let Some(task) = reg.pick() {
                break task;
            }
            // The timeout covers a shutdown notification that races this wait.
            reg = shared
                .work
                .wait_timeout(reg, SHUTDOWN_POLL)
                .unwrap_or_else(|poison| poison.into_inner())
                .0;
        };
        drop(reg);
        match task {
            Task::Setup(key) => setup(&shared, &key),
            Task::Page(key, active) => page(&shared, &key, active),
            Task::Finish(key) => finish(&shared, &key),
        }
        reg = shared.lock();
    }
}

/// Decrement the live-worker count on every exit path, including a panic.
struct LiveGuard(Arc<Shared>);

impl Drop for LiveGuard {
    fn drop(&mut self) {
        let mut live = self
            .0
            .live
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        *live = live.saturating_sub(1);
        self.0.exited.notify_all();
    }
}

/// Everything a page attempt needs, copied out so no lock is held across I/O or recognition.
struct PageContext {
    root: PathBuf,
    page_path: PathBuf,
    sha256: String,
    engine: Arc<dyn OcrEngine>,
    stop: Arc<AtomicBool>,
    run_id: String,
    page_count: usize,
    write_lock: Arc<Mutex<()>>,
}

/// Sweep stale run directories, check the engine, rebuild the index, and write it once.
/// No page is attempted when any of these fails.
fn setup(shared: &Shared, key: &Path) {
    let Some((root, meta)) = job_facts(shared, key) else {
        return;
    };
    let engine = match (shared.engine)() {
        Ok(engine) => engine,
        Err(error) => return unavailable(shared, key, error.to_string()),
    };
    sweep_stale(&std::env::temp_dir(), RUN_ORPHAN_AGE);
    if let Err(error) = engine.precheck(&langs()) {
        // The engine exists even though its pre-check failed. Rebuild read-only so the
        // unavailable snapshot reflects this engine and the current page checksums.
        return unavailable_after_rebuild(shared, key, &root, &meta, &engine, error.to_string());
    }
    // Hold the per-book mutex from the rebuild through publication, so a forced upgrade
    // cannot publish stale statuses underneath the rebuild.
    let write_lock = shared.write_lock(key);
    let guard = write_lock
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let index = match rebuild_index(&root, &meta, &engine.id()) {
        Ok(index) => index,
        Err(error) => {
            drop(guard);
            return unavailable(shared, key, error.to_string());
        }
    };
    if let Err(error) = write_index(&root, &index) {
        drop(guard);
        return unavailable(shared, key, error.to_string());
    }
    let queue: VecDeque<usize> = index
        .pages
        .iter()
        .filter(|(_, entry)| matches!(entry, Entry::Pending))
        .map(|(index, _)| *index)
        .collect();
    let retries: VecDeque<usize> = index
        .pages
        .iter()
        .filter(|(_, entry)| matches!(entry, Entry::Failed { .. }))
        .map(|(index, _)| *index)
        .collect();
    {
        let mut reg = shared.lock();
        {
            let Some(book) = reg.books.get_mut(key) else {
                return;
            };
            let forced_id = book.job.as_ref().and_then(|job| job.forced_id.clone());
            let attempted = forced_id.map_or_else(std::collections::HashSet::new, |id| {
                index
                    .pages
                    .iter()
                    .filter_map(|(index, entry)| match entry {
                        Entry::Done { run_id, .. } if run_id == &id => Some(*index),
                        _ => None,
                    })
                    .collect()
            });
            book.pages = index.pages;
            book.with_text = index.summary.with_text;
            let cancelled = book.state == JobState::Cancelling;
            if let Some(job) = book.job.as_mut() {
                job.engine = Some(engine);
                job.attempted = attempted;
                // A cancel during setup leaves every page pending and never queues it.
                if !cancelled {
                    job.queue = queue;
                    job.retries = retries;
                }
                job.phase = Phase::Pages;
                job.last_write = Instant::now();
            }
        }
        // Queue the first counts under the same guard that makes the book claimable, so
        // `Finish` cannot queue `Finished` ahead of this tick.
        push_progress_locked(&mut reg, key, true);
    }
    drop(guard);
    send(shared, key);
    // Idle workers can take the first page now instead of waiting for a page to clear.
    shared.work.notify_all();
}

/// The root and meta of a running job.
fn job_facts(shared: &Shared, key: &Path) -> Option<(PathBuf, BookMeta)> {
    let reg = shared.lock();
    let book = reg.books.get(key)?;
    let job = book.job.as_ref()?;
    Some((book.root.clone(), job.meta.clone()))
}

/// Run one page attempt: the input step, recognition, and the write.
fn page(shared: &Shared, key: &Path, active: ActivePage) {
    let context = {
        let reg = shared.lock();
        let Some(book) = reg.books.get(key) else {
            return;
        };
        let Some(job) = book.job.as_ref() else {
            return;
        };
        let Some(engine) = job.engine.as_ref().cloned() else {
            return;
        };
        let Some(path) = job.page_paths.get(active.index).cloned() else {
            return;
        };
        let Some(page) = job.meta.pages.get(active.index) else {
            return;
        };
        PageContext {
            root: book.root.clone(),
            page_path: path,
            sha256: page.sha256.clone(),
            engine,
            stop: Arc::clone(&job.stop),
            run_id: job.run_id.clone(),
            page_count: job.meta.pages.len(),
            write_lock: Arc::clone(&book.write_lock),
        }
    };
    let deadline = Instant::now() + PAGE_DEADLINE;
    let run = match RunDir::new() {
        Ok(run) => run,
        Err(error) => return unavailable(shared, key, error.to_string()),
    };
    let prepared = match prepare(
        &context.page_path,
        &run,
        index_u32(active.index),
        &context.stop,
        deadline,
    ) {
        Ok(prepared) => prepared,
        Err(InputError::Cancelled) => return cancel_page(shared, key, active),
        Err(InputError::Timeout) => {
            return fail_page(shared, key, active, &context, "the page timed out")
        }
        Err(InputError::Failed(error)) => {
            return fail_page(shared, key, active, &context, &error.to_string())
        }
    };
    let page = match context
        .engine
        .recognize(&prepared.path, &langs(), &context.stop, deadline)
    {
        Ok(page) => page,
        Err(OcrError::Cancelled) => return cancel_page(shared, key, active),
        Err(OcrError::Timeout) => {
            return fail_page(shared, key, active, &context, "the page timed out")
        }
        Err(OcrError::NoLanguage) => {
            return fail_page(
                shared,
                key,
                active,
                &context,
                "no OCR language was requested",
            )
        }
        Err(OcrError::Engine(message)) => {
            return fail_page(shared, key, active, &context, &message)
        }
    };
    let layer = crate::ocr::store::OcrLayer::new(
        &page,
        &context.engine.id(),
        &context.run_id,
        &context.sha256,
    );
    write_page(shared, key, active, &context, &layer);
}

fn index_u32(index: usize) -> u32 {
    u32::try_from(index).unwrap_or(u32::MAX)
}

/// Write a successful layer and update the in-memory entry and `withText`.
fn write_page(
    shared: &Shared,
    key: &Path,
    active: ActivePage,
    context: &PageContext,
    layer: &crate::ocr::store::OcrLayer,
) {
    let path = page_path(&context.root, active.index, context.page_count);
    let _guard = context
        .write_lock
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let old_page = read_page(&path).ok().and_then(|read| match read {
        PageRead::Valid(page) => Some(page),
        _ => None,
    });
    let old_text = old_page
        .as_ref()
        .and_then(|page| published_text(page).map(str::to_string));
    let marker_id = match current_marker(&context.root) {
        Ok(marker) => marker,
        Err(error) => {
            drop(_guard);
            return unavailable(shared, key, error.to_string());
        }
    };
    let (run_id, adopted) = resolve_run_id(shared, key, &context.run_id, &marker_id);
    if old_page
        .as_ref()
        .and_then(crate::ocr::curator::skipped_marker)
        == Some(true)
    {
        let pending_write = record_skipped(shared, key, active.index, adopted, &run_id, &marker_id);
        if let Some((pages, with_text)) = pending_write {
            let index = OcrIndex::new(&context.engine.id().0, pages, with_text);
            if let Err(error) = write_index(&context.root, &index) {
                drop(_guard);
                return unavailable(shared, key, error.to_string());
            }
        }
        drop(_guard);
        push_progress(shared, key, false);
        clear_active(shared, key);
        send(shared, key);
        return;
    }
    let mut layer = layer.clone();
    layer.run_id = run_id.clone();
    let merged = match write_ocr_layer(&path, &layer) {
        Ok(OcrWrite::Written(merged)) => merged,
        Ok(OcrWrite::Refused(reason)) => {
            drop(_guard);
            return fail_page(
                shared,
                key,
                active,
                context,
                &format!("invalid page file: {reason}"),
            );
        }
        Err(error) => {
            drop(_guard);
            return unavailable(shared, key, error.to_string());
        }
    };
    let new_text = published_text(&merged).map(str::to_string);
    let pending_write = record_success(
        shared,
        key,
        active.index,
        adopted,
        &run_id,
        &marker_id,
        &layer,
        old_text.as_deref(),
        new_text.as_deref(),
    );
    if let Some((pages, with_text)) = pending_write {
        let index = OcrIndex::new(&context.engine.id().0, pages, with_text);
        if let Err(error) = write_index(&context.root, &index) {
            drop(_guard);
            return unavailable(shared, key, error.to_string());
        }
    }
    drop(_guard);
    // Queue the progress before releasing the slot: another worker may otherwise pick
    // `Finish`, drop the job, and make this tick disappear before it is queued.
    push_progress(shared, key, false);
    clear_active(shared, key);
    send(shared, key);
}

/// Choose the run id for this write, adopting a marker that changed under the job.
fn resolve_run_id(
    shared: &Shared,
    key: &Path,
    fallback: &str,
    marker_id: &Option<String>,
) -> (String, bool) {
    let current = {
        let reg = shared.lock();
        reg.books
            .get(key)
            .and_then(|book| book.job.as_ref())
            .map(|job| (job.run_id.clone(), job.forced_id.clone()))
    };
    match current {
        Some((run_id, forced_id)) => {
            if marker_id == &forced_id {
                (run_id, false)
            } else {
                (marker_id.clone().unwrap_or(run_id), true)
            }
        }
        None => (
            marker_id.clone().unwrap_or_else(|| fallback.to_string()),
            false,
        ),
    }
}

/// Record a skipped page when a preexisting or external marker appears at write time.
fn record_skipped(
    shared: &Shared,
    key: &Path,
    index: usize,
    adopted: bool,
    run_id: &str,
    marker_id: &Option<String>,
) -> Option<(BTreeMap<usize, Entry>, usize)> {
    let mut reg = shared.lock();
    let book = reg.books.get_mut(key)?;
    if adopted {
        if let Some(job) = book.job.as_mut() {
            job.run_id = run_id.to_string();
            job.forced_id = marker_id.clone();
            job.attempted.clear();
        }
    }
    book.pages.insert(index, Entry::Skipped);
    let attempted = marker_id.is_some();
    let due = book.job.as_mut().is_some_and(|job| {
        if attempted {
            job.attempted.insert(index);
        }
        let due = job.last_write.elapsed() >= INDEX_INTERVAL;
        if due {
            job.last_write = Instant::now();
        }
        due
    });
    if due {
        Some((book.pages.clone(), book.with_text))
    } else {
        None
    }
}

/// Update the registry after a successful write and say whether the index is due.
#[allow(clippy::too_many_arguments)] // The inputs are the page facts the write just produced.
fn record_success(
    shared: &Shared,
    key: &Path,
    index: usize,
    adopted: bool,
    run_id: &str,
    marker_id: &Option<String>,
    layer: &crate::ocr::store::OcrLayer,
    old_text: Option<&str>,
    new_text: Option<&str>,
) -> Option<(BTreeMap<usize, Entry>, usize)> {
    let mut reg = shared.lock();
    let book = reg.books.get_mut(key)?;
    if adopted {
        if let Some(job) = book.job.as_mut() {
            job.run_id = run_id.to_string();
            job.forced_id = marker_id.clone();
            job.attempted.clear();
        }
    }
    book.pages.insert(
        index,
        Entry::Done {
            image_sha256: layer.image_sha256.clone(),
            run_id: layer.run_id.clone(),
        },
    );
    book.with_text = adjusted(book.with_text, old_text, new_text);
    let attempted = marker_id.is_some();
    let due = book.job.as_mut().is_some_and(|job| {
        if attempted {
            job.attempted.insert(index);
        }
        let due = job.last_write.elapsed() >= INDEX_INTERVAL;
        if due {
            job.last_write = Instant::now();
        }
        due
    });
    // Clone only when an index write follows: the map is O(pages) under a shared lock.
    due.then(|| (book.pages.clone(), book.with_text))
}

/// Record a page failure. The index is written at once, outside the throttle.
fn fail_page(shared: &Shared, key: &Path, active: ActivePage, context: &PageContext, error: &str) {
    let path = page_path(&context.root, active.index, context.page_count);
    let _guard = context
        .write_lock
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let after = read_page(&path).ok().and_then(|read| match read {
        PageRead::Valid(page) => ocr_layer(&page).map(|layer| layer.run_id),
        _ => None,
    });
    let (pages, with_text) = {
        let mut reg = shared.lock();
        let Some(book) = reg.books.get_mut(key) else {
            return;
        };
        book.pages.insert(
            active.index,
            Entry::Failed {
                error: error.to_string(),
                failed_at: now_rfc3339(),
                after_run_id: after,
            },
        );
        if let Some(job) = book.job.as_mut() {
            // Count the attempt only if it began under the forced id that is still current.
            if job.forced_id.is_some() && job.forced_id == active.attempt_run_id {
                job.attempted.insert(active.index);
            }
            job.last_write = Instant::now();
        }
        (book.pages.clone(), book.with_text)
    };
    let index = OcrIndex::new(&context.engine.id().0, pages, with_text);
    if let Err(write_error) = write_index(&context.root, &index) {
        drop(_guard);
        return unavailable(shared, key, write_error.to_string());
    }
    drop(_guard);
    push_progress(shared, key, false);
    clear_active(shared, key);
    send(shared, key);
}

/// Leave a cancelled page `pending`, except a retry that was already `failed` when the run
/// started, which keeps its recorded state.
fn cancel_page(shared: &Shared, key: &Path, active: ActivePage) {
    let mut reg = shared.lock();
    if let Some(book) = reg.books.get_mut(key) {
        if !active.retry {
            book.pages.insert(active.index, Entry::Pending);
        }
        if let Some(job) = book.job.as_mut() {
            job.active = None;
        }
    }
    drop(reg);
    shared.work.notify_all();
}

/// Write the final index, then either `finished` or `unavailable`.
///
/// A forced marker may schedule one more pass instead of finishing.
fn finish(shared: &Shared, key: &Path) {
    let lock = shared.write_lock(key);
    let guard = lock.lock().unwrap_or_else(|poison| poison.into_inner());
    let Some(root) = book_root(shared, key) else {
        return;
    };
    let marker = match current_marker(&root) {
        Ok(marker) => marker,
        Err(error) => {
            drop(guard);
            return unavailable(shared, key, error.to_string());
        }
    };
    if let Some(id) = marker.as_deref() {
        if schedule_forced_pass(shared, key, id) {
            drop(guard);
            send(shared, key);
            shared.work.notify_all();
            return;
        }
    }
    let Some(facts) = finish_facts(shared, key) else {
        return;
    };
    let engine = facts.engine;
    let index = OcrIndex::new(&engine.id().0, facts.pages, facts.with_text);
    if let Err(error) = write_index(&root, &index) {
        drop(guard);
        return unavailable(shared, key, error.to_string());
    }
    // Re-read the state inside the terminal registry section: `cancel` does not take the
    // per-book mutex, so anything captured earlier could be stale. Holding the registry
    // across the deletion also prevents a cancel from racing it.
    {
        let mut reg = shared.lock();
        let running = reg
            .books
            .get(key)
            .is_some_and(|book| book.state == JobState::Running);
        if running && marker.is_some() {
            if let Err(error) = delete_forced(&root) {
                drop(reg);
                drop(guard);
                return unavailable(shared, key, error.to_string());
            }
        }
        push_progress_locked(&mut reg, key, true);
        {
            let Some(book) = reg.books.get_mut(key) else {
                return;
            };
            book.state = JobState::Finished;
            book.reason = None;
            book.job = None;
        }
        push_state(&mut reg, key, JobState::Finished, None);
    }
    drop(guard);
    send(shared, key);
}

/// Queue every non-skipped page not yet attempted under `id`, then return `true` when at
/// least one page is claimable. The caller holds the per-book mutex.
pub(super) fn schedule_forced_pass(shared: &Shared, key: &Path, id: &str) -> bool {
    let mut reg = shared.lock();
    let scheduled = reg
        .books
        .get_mut(key)
        .is_some_and(|book| plan_forced_pass(book, id));
    if scheduled {
        push_progress_locked(&mut reg, key, true);
    }
    scheduled
}

/// Queue one pass for `book` if it is running and has unattempted pages.
fn plan_forced_pass(book: &mut Book, id: &str) -> bool {
    if book.state != JobState::Running {
        return false;
    }
    let Some(job) = book.job.as_mut() else {
        return false;
    };
    if job.forced_id.as_deref() != Some(id) {
        job.run_id = id.to_string();
        job.forced_id = Some(id.to_string());
        job.attempted.clear();
    }
    let mut queue = VecDeque::new();
    let mut retries = VecDeque::new();
    for (index, entry) in book.pages.iter_mut() {
        if matches!(entry, Entry::Skipped) || job.attempted.contains(index) {
            continue;
        }
        if matches!(entry, Entry::Failed { .. }) {
            retries.push_back(*index);
        } else {
            if !matches!(entry, Entry::Pending) {
                *entry = Entry::Pending;
            }
            queue.push_back(*index);
        }
    }
    if queue.is_empty() && retries.is_empty() {
        return false;
    }
    job.queue = queue;
    job.retries = retries;
    job.phase = Phase::Pages;
    true
}

/// The book root recorded in the registry.
fn book_root(shared: &Shared, key: &Path) -> Option<PathBuf> {
    shared.lock().books.get(key).map(|book| book.root.clone())
}

/// Read the forced marker, deleting and logging a damaged one. The caller holds the per-book
/// mutex and the job lock.
fn current_marker(root: &Path) -> Result<Option<String>, BookError> {
    let forced = read_forced(root)?;
    if forced.invalid {
        delete_forced(root)?;
        eprintln!(
            "{} is invalid; deleting it",
            root.join("ocr/forced.json").display()
        );
        Ok(None)
    } else {
        Ok(forced.run_id)
    }
}

struct FinishFacts {
    engine: Arc<dyn OcrEngine>,
    pages: BTreeMap<usize, Entry>,
    with_text: usize,
}

fn finish_facts(shared: &Shared, key: &Path) -> Option<FinishFacts> {
    let reg = shared.lock();
    let book = reg.books.get(key)?;
    let job = book.job.as_ref()?;
    Some(FinishFacts {
        engine: job.engine.as_ref().cloned()?,
        pages: book.pages.clone(),
        with_text: book.with_text,
    })
}

/// Write the latest in-memory index once more before an error ends the job, so the disk is
/// never left behind the counts the registry last published. A failed flush keeps the original
/// reason; the page files remain the truth and the next start rebuilds.
#[cfg(test)]
pub(super) fn flush_final_index(shared: &Shared, key: &Path) {
    let lock = shared.write_lock(key);
    let _guard = lock.lock().unwrap_or_else(|poison| poison.into_inner());
    flush_final_index_locked(shared, key);
}

/// The final index write while the caller already holds the per-book mutex.
fn flush_final_index_locked(shared: &Shared, key: &Path) {
    let facts = {
        let reg = shared.lock();
        let Some(book) = reg.books.get(key) else {
            return;
        };
        let Some(job) = book.job.as_ref() else {
            return;
        };
        if !matches!(job.phase, Phase::Pages | Phase::Done) {
            return;
        }
        let Some(engine) = job.engine.as_ref().cloned() else {
            return;
        };
        (
            book.root.clone(),
            engine,
            book.pages.clone(),
            book.with_text,
        )
    };
    let (root, engine, pages, with_text) = facts;
    let index = OcrIndex::new(&engine.id().0, pages, with_text);
    if let Err(error) = write_index(&root, &index) {
        eprintln!("could not write the final OCR index: {error}");
    }
}

/// Rebuild the counts with the located engine, then stop the job `unavailable`.
///
/// The rebuilt counts are sent as a progress tick before the terminal state.
fn unavailable_after_rebuild(
    shared: &Shared,
    key: &Path,
    root: &Path,
    meta: &BookMeta,
    engine: &Arc<dyn OcrEngine>,
    reason: String,
) {
    let lock = shared.write_lock(key);
    let guard = lock.lock().unwrap_or_else(|poison| poison.into_inner());
    if let Ok(index) = rebuild_index(root, meta, &engine.id()) {
        let mut reg = shared.lock();
        if let Some(book) = reg.books.get_mut(key) {
            book.pages = index.pages;
            book.with_text = index.summary.with_text;
        }
    }
    unavailable_locked(shared, key, reason, guard, true);
}

/// Stop the book's job with `unavailable` and keep the reason until the next start.
fn unavailable(shared: &Shared, key: &Path, reason: String) {
    let lock = shared.write_lock(key);
    let guard = lock.lock().unwrap_or_else(|poison| poison.into_inner());
    unavailable_locked(shared, key, reason, guard, false);
}

/// The terminal transition; the caller holds the per-book mutex.
///
/// `send_counts` is for a setup failure that rebuilt real counts: the state event has no
/// counts, so a progress tick must deliver them before `unavailable`.
fn unavailable_locked(
    shared: &Shared,
    key: &Path,
    reason: String,
    guard: MutexGuard<'_, ()>,
    send_counts: bool,
) {
    flush_final_index_locked(shared, key);
    let mut reg = shared.lock();
    // Without a real page list, a zero-total progress event would lie about the book.
    let published = reg
        .books
        .get(key)
        .and_then(|book| book.job.as_ref())
        .is_some_and(|job| matches!(job.phase, Phase::Pages | Phase::Done));
    if published || send_counts {
        push_progress_locked(&mut reg, key, true);
    }
    {
        let Some(book) = reg.books.get_mut(key) else {
            return;
        };
        book.state = JobState::Unavailable;
        book.reason = Some(reason.clone());
        book.job = None;
    }
    push_state(&mut reg, key, JobState::Unavailable, Some(reason));
    drop(reg);
    drop(guard);
    send(shared, key);
    shared.work.notify_all();
}

/// Release the active page, so the next turn may take another.
fn clear_active(shared: &Shared, key: &Path) {
    let mut reg = shared.lock();
    if let Some(book) = reg.books.get_mut(key) {
        if let Some(job) = book.job.as_mut() {
            job.active = None;
        }
    }
    drop(reg);
    shared.work.notify_all();
}

/// Flush the book's events with its sender lock.
fn send(shared: &Shared, key: &Path) {
    let sender = {
        let reg = shared.lock();
        reg.books.get(key).map(|book| Arc::clone(&book.sender))
    };
    if let Some(sender) = sender {
        flush(shared, &sender, key);
    }
}

/// The `withText` count after a page's published text changes.
fn adjusted(current: usize, before: Option<&str>, after: Option<&str>) -> usize {
    let had = before.is_some_and(|text| !text.trim().is_empty());
    let has = after.is_some_and(|text| !text.trim().is_empty());
    match (had, has) {
        (false, true) => current + 1,
        (true, false) => current.saturating_sub(1),
        _ => current,
    }
}
