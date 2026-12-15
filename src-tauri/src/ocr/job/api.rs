//! The `OcrJobs` API: construction, start, cancel, and the helpers a status query uses.

// policy:file-size allow=650 reason=OCR job API and registry helpers share one lock/status contract
use super::*;
use crate::commands::session::canonical_key;
use crate::library::load::load_book;
use crate::library::sweep::{try_lock_dir, TryLock, JOB_LOCK};
use crate::library::BookError;
use crate::ocr::store::{delete_forced, read_forced, read_index, write_forced};
use std::sync::TryLockError;

/// A job-lock probe that either found the lock free or found another holder.
enum Locked {
    Busy(BookStatus),
    File(std::fs::File),
}

impl OcrJobs {
    /// Start the production pool: half the logical cores, at least 1 and at most 4.
    pub(crate) fn new(engine: EngineFactory, sink: EventSink) -> Self {
        let half = std::thread::available_parallelism()
            .map(|n| n.get() / 2)
            .unwrap_or(1);
        Self::with_workers(engine, sink, half.clamp(1, 4))
    }

    /// Start a pool with an explicit size, so tests do not depend on the machine.
    pub(crate) fn with_workers(engine: EngineFactory, sink: EventSink, workers: usize) -> Self {
        let shared = Arc::new(Shared {
            registry: Mutex::new(Registry {
                books: HashMap::new(),
                order: Vec::new(),
                next: 0,
            }),
            shutdown: AtomicBool::new(false),
            work: Condvar::new(),
            engine,
            sink,
            live: Mutex::new(workers.max(1)),
            exited: Condvar::new(),
        });
        let mut handles = Vec::with_capacity(workers.max(1));
        for n in 0..workers.max(1) {
            let shared = Arc::clone(&shared);
            let handle = std::thread::Builder::new()
                .name(format!("ocr-worker-{n}"))
                .spawn(move || worker::run(shared))
                .expect("spawn an OCR worker");
            handles.push(handle);
        }
        Self {
            shared,
            workers: handles,
        }
    }

    /// Open `root`, then start a job. A book already running returns its live job, so a second
    /// request joins it instead of starting another.
    pub(crate) fn start(&self, root: &Path, force: bool) -> Result<BookStatus, BookError> {
        let key = canonical_key(root)?;
        if let Some(result) = self.join_or_upgrade(&key, force) {
            return result;
        }
        let loaded = load_book(&key)?;
        ensure_ocr_dir(&key)?;
        let mut job = ActiveJob::new(&loaded);
        // All writers take ocr/.job.lock before the per-book mutex, so the text command layer
        // and the job cannot deadlock with each other.
        let file = match self.take_lock(&key)? {
            Locked::Busy(status) => {
                if let Some(result) = self.join_or_upgrade(&key, force) {
                    return result;
                }
                return Ok(status);
            }
            Locked::File(file) => file,
        };
        let per_book = self.shared.write_lock(&key);
        let guard = per_book.lock().unwrap_or_else(|poison| poison.into_inner());
        // Another start may have registered while this one loaded the book.
        {
            let reg = self.lock();
            if let Some(book) = reg.books.get(&key) {
                if matches!(book.state, JobState::Running | JobState::Cancelling) {
                    if !force {
                        return Ok(book.status());
                    }
                    drop(reg);
                    drop(guard);
                    drop(file);
                    return self.upgrade(&key);
                }
            }
        }
        job.lock = Some(file);
        self.prepare_marker(&key, force, &mut job)?;
        let (pages, with_text) = self.initial_counts(&key, &job, force);
        let status = self.register_job(&key, job, pages, with_text);
        drop(guard);
        self.finish_start(&key, status)
    }

    /// Return a running snapshot, start an upgrade, or `None` for a fresh run.
    fn join_or_upgrade(&self, key: &Path, force: bool) -> Option<Result<BookStatus, BookError>> {
        let reg = self.lock();
        let book = reg.books.get(key)?;
        if !matches!(book.state, JobState::Running | JobState::Cancelling) {
            return None;
        }
        if force {
            drop(reg);
            return Some(self.upgrade(key));
        }
        Some(Ok(book.status()))
    }

    /// Probe `ocr/.job.lock`; `Busy` carries the pre-probe `seq`.
    fn take_lock(&self, key: &Path) -> Result<Locked, BookError> {
        let seq = self.seq(key);
        let ocr = key.join("ocr");
        match try_lock_dir(&ocr, JOB_LOCK)? {
            TryLock::Held => Ok(Locked::Busy(self.busy_status(key, seq))),
            TryLock::Absent => Err(BookError::OcrStorage {
                path: ocr,
                error: "the ocr directory disappeared".into(),
            }),
            TryLock::Acquired(file) => Ok(Locked::File(file)),
        }
    }

    /// Adopt or delete the existing marker, then write a new one for a forced start.
    fn prepare_marker(
        &self,
        key: &Path,
        force: bool,
        job: &mut ActiveJob,
    ) -> Result<(), BookError> {
        let existing = read_forced(key)?;
        if existing.invalid {
            delete_forced(key)?;
            eprintln!(
                "{} is invalid; deleting it",
                key.join("ocr/forced.json").display()
            );
        }
        if force {
            let id = run_id();
            write_forced(key, &id)?;
            job.run_id = id.clone();
            job.forced_id = Some(id);
        } else if let Some(id) = existing.run_id {
            job.run_id = id.clone();
            job.forced_id = Some(id);
        }
        Ok(())
    }

    /// The page counts a job starts with. Keeping them until the rebuild means an engine
    /// pre-check failure still reports a valid total and leaves Resume available.
    fn initial_counts(
        &self,
        key: &Path,
        job: &ActiveJob,
        force: bool,
    ) -> (BTreeMap<usize, Entry>, usize) {
        let (mut pages, with_text) = self.existing_counts(key);
        let count = job.meta.pages.len();
        for index in 0..count {
            pages.entry(index).or_insert(Entry::Pending);
        }
        pages.retain(|index, _| *index < count);
        let with_text = adjust_for_run(&mut pages, job, force, with_text);
        (pages, with_text)
    }

    /// The counts already known for `key`, from the registry or the saved index.
    fn existing_counts(&self, key: &Path) -> (BTreeMap<usize, Entry>, usize) {
        let existing = {
            let reg = self.lock();
            reg.books
                .get(key)
                .map(|book| (book.pages.clone(), book.with_text))
                .filter(|(pages, _)| !pages.is_empty())
        };
        existing.unwrap_or_else(|| {
            read_index(key).map_or_else(
                || (BTreeMap::new(), 0),
                |index| (index.pages, index.summary.with_text),
            )
        })
    }

    /// Insert the job as `Running`, preserving its seq, sender, and queued events.
    fn register_job(
        &self,
        key: &Path,
        job: ActiveJob,
        pages: BTreeMap<usize, Entry>,
        with_text: usize,
    ) -> BookStatus {
        let mut reg = self.lock();
        let root_text = simplified(key);
        {
            let book = reg.books.entry(key.to_path_buf()).or_insert_with(|| Book {
                root: key.to_path_buf(),
                root_text,
                seq: 0,
                state: JobState::Idle,
                reason: None,
                pages: BTreeMap::new(),
                with_text: 0,
                job: None,
                write_lock: Arc::new(Mutex::new(())),
                sender: Arc::new(Mutex::new(())),
                outbox: VecDeque::new(),
            });
            book.root = key.to_path_buf();
            book.state = JobState::Running;
            book.reason = None;
            book.pages = pages;
            book.with_text = with_text;
            book.job = Some(job);
        }
        if !reg.order.contains(&key.to_path_buf()) {
            reg.order.push(key.to_path_buf());
        }
        push_state(&mut reg, key, JobState::Running, None);
        reg.books[key].status()
    }

    /// Flush the running event and wake the workers.
    fn finish_start(&self, key: &Path, status: BookStatus) -> Result<BookStatus, BookError> {
        let sender = {
            let reg = self.lock();
            reg.books[key].sender.clone()
        };
        flush(&self.shared, &sender, key);
        self.shared.work.notify_all();
        Ok(status)
    }

    /// Write a new forced marker for a running job and reopen its pages.
    ///
    /// A forced request while cancelling changes nothing; the menu disables it until the
    /// cancel finishes, so there is no marker or reopened page left behind.
    fn upgrade(&self, key: &Path) -> Result<BookStatus, BookError> {
        let per_book = self.shared.write_lock(key);
        let guard = per_book.lock().unwrap_or_else(|poison| poison.into_inner());
        let mut reg = self.lock();
        let Some(book) = reg.books.get_mut(key) else {
            drop(reg);
            drop(guard);
            return Ok(self.busy_status(key, 0));
        };
        if book.state == JobState::Cancelling {
            let status = book.status();
            drop(reg);
            drop(guard);
            return Ok(status);
        }
        if book.state != JobState::Running {
            drop(reg);
            drop(guard);
            return self.start(key, true);
        }
        let id = run_id();
        // Hold the registry through the marker write so a cancel cannot interleave and
        // leave a marker for a request that was never accepted.
        if let Err(error) = write_forced(key, &id) {
            drop(reg);
            drop(guard);
            return Err(error);
        }
        let published = book
            .job
            .as_ref()
            .is_some_and(|job| matches!(job.phase, Phase::Pages | Phase::Done));
        let before = Summary::of(&book.pages, book.with_text);
        if let Some(job) = book.job.as_mut() {
            job.run_id = id.clone();
            job.forced_id = Some(id.clone());
            job.attempted.clear();
        }
        for entry in book.pages.values_mut() {
            if matches!(entry, Entry::Done { .. }) {
                *entry = Entry::Pending;
            }
        }
        let after = Summary::of(&book.pages, book.with_text);
        let changed =
            (before.done, before.failed, before.pages) != (after.done, after.failed, after.pages);
        if published && changed {
            push_progress_locked(&mut reg, key, true);
        }
        let status = reg.books[key].status();
        let sender = reg.books[key].sender.clone();
        drop(reg);
        drop(guard);
        flush(&self.shared, &sender, key);
        self.shared.work.notify_all();
        Ok(status)
    }

    /// Ask the book's job to stop. With no job, this changes nothing.
    pub(crate) fn cancel(&self, root: &Path) -> Result<BookStatus, BookError> {
        let key = canonical_key(root)?;
        let mut reg = self.lock();
        let Some(book) = reg.books.get_mut(&key) else {
            return Ok(BookStatus {
                root: key.clone(),
                seq: 0,
                state: JobState::Idle,
                reason: None,
                pages: BTreeMap::new(),
                summary: Summary::default(),
            });
        };
        if book.state == JobState::Running {
            if let Some(job) = &book.job {
                job.stop.store(true, Ordering::SeqCst);
            }
            book.state = JobState::Cancelling;
            if let Some(job) = book.job.as_mut() {
                // Pages already queued were never attempted, so they stay pending.
                job.queue.clear();
                job.retries.clear();
            }
            push_state(&mut reg, &key, JobState::Cancelling, None);
        }
        let sender = reg.books[&key].sender.clone();
        let status = reg.books[&key].status();
        drop(reg);
        flush(&self.shared, &sender, &key);
        self.shared.work.notify_all();
        Ok(status)
    }

    /// The live status when a job runs or `unavailable` is held. `None` means a query must
    /// rebuild from the page files.
    pub(crate) fn live_status(&self, key: &Path) -> Option<BookStatus> {
        let reg = self.lock();
        let book = reg.books.get(key)?;
        matches!(
            book.state,
            JobState::Running | JobState::Cancelling | JobState::Unavailable
        )
        .then(|| book.status())
    }

    /// Any recorded state, for a test that waits out a run. A production query uses
    /// [`book_status`](super::status::book_status) instead.
    #[cfg(test)]
    pub(crate) fn snapshot(&self, key: &Path) -> Option<BookStatus> {
        self.lock().books.get(key).map(Book::status)
    }

    /// The per-book mutex, creating an idle entry when the book is new.
    pub(crate) fn write_lock(&self, key: &Path) -> Arc<Mutex<()>> {
        self.shared.write_lock(key)
    }

    /// The engine the status query would use, or its locate error.
    pub(crate) fn engine(&self) -> Result<Arc<dyn OcrEngine>, BookError> {
        (self.shared.engine)()
    }

    /// Hold `unavailable` with `reason`, as a failed status locate does, and return it.
    ///
    /// This is a query-derived state, like `idle` and `busy`: the plan keeps `ocr-state`
    /// events job-driven, so no event is emitted here. The reader that asked receives the
    /// snapshot; any other reader sees it on its next `ocr_status`.
    pub(crate) fn hold_unavailable(&self, key: &Path, reason: String) -> BookStatus {
        let mut reg = self.lock();
        // A job may have started after the query's last check. Its state wins; overwriting it
        // would replace `running` with `unavailable` at the same `seq`.
        if let Some(book) = reg.books.get(key) {
            if matches!(
                book.state,
                JobState::Running | JobState::Cancelling | JobState::Unavailable
            ) {
                return book.status();
            }
        }
        let book = reg.books.entry(key.to_path_buf()).or_insert_with(|| Book {
            root: key.to_path_buf(),
            root_text: simplified(key),
            seq: 0,
            state: JobState::Idle,
            reason: None,
            pages: BTreeMap::new(),
            with_text: 0,
            job: None,
            write_lock: Arc::new(Mutex::new(())),
            sender: Arc::new(Mutex::new(())),
            outbox: VecDeque::new(),
        });
        book.state = JobState::Unavailable;
        book.reason = Some(reason);
        book.status()
    }

    /// A query-derived `busy` snapshot: no pages, no reason, and the pre-probe `seq`.
    pub(crate) fn busy_status(&self, key: &Path, seq: u64) -> BookStatus {
        BookStatus {
            root: key.to_path_buf(),
            seq,
            state: JobState::Busy,
            reason: None,
            pages: BTreeMap::new(),
            summary: Summary::default(),
        }
    }

    /// The last `seq` this process issued for `key`, or 0.
    pub(crate) fn seq(&self, key: &Path) -> u64 {
        self.lock().books.get(key).map_or(0, |b| b.seq)
    }

    /// A snapshot after a no-job rebuild, carrying `key`'s last `seq`.
    pub(crate) fn rebuilt_status(
        &self,
        key: &Path,
        state: JobState,
        pages: BTreeMap<usize, Entry>,
        with_text: usize,
    ) -> BookStatus {
        let reg = self.lock();
        // Belt and braces: a job registered before this rebuild is caught by the earlier
        // checks. Re-check anyway so a snapshot can never pair a new `seq` with `idle`.
        if let Some(book) = reg.books.get(key) {
            if matches!(
                book.state,
                JobState::Running | JobState::Cancelling | JobState::Unavailable
            ) {
                return book.status();
            }
        }
        BookStatus {
            root: key.to_path_buf(),
            seq: reg.books.get(key).map_or(0, |b| b.seq),
            state,
            reason: None,
            summary: Summary::of(&pages, with_text),
            pages,
        }
    }

    fn lock(&self) -> MutexGuard<'_, Registry> {
        self.shared
            .registry
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// Try the registry once, without waiting.
    fn try_lock(&self) -> Option<MutexGuard<'_, Registry>> {
        match self.shared.registry.try_lock() {
            Ok(guard) => Some(guard),
            Err(TryLockError::Poisoned(poison)) => Some(poison.into_inner()),
            Err(TryLockError::WouldBlock) => None,
        }
    }

    /// Try the registry until `deadline`; `None` means the deadline passed first.
    fn lock_until(&self, deadline: Instant) -> Option<MutexGuard<'_, Registry>> {
        loop {
            if let Some(guard) = self.try_lock() {
                return Some(guard);
            }
            let now = Instant::now();
            if now >= deadline {
                return None;
            }
            std::thread::sleep((deadline - now).min(Duration::from_millis(5)));
        }
    }
}

/// Apply the run's forced marker to the provisional counts, returning `with_text`.
fn adjust_for_run(
    pages: &mut BTreeMap<usize, Entry>,
    job: &ActiveJob,
    force: bool,
    with_text: usize,
) -> usize {
    if force {
        mark_all_pending(pages);
        // The pages are pending, but any published text they already hold still counts.
        return with_text;
    }
    if let Some(id) = job.forced_id.as_deref() {
        mark_other_runs_pending(pages, id);
    }
    with_text
}

/// A forced run re-runs every page the curator did not skip.
fn mark_all_pending(pages: &mut BTreeMap<usize, Entry>) {
    for entry in pages.values_mut() {
        if !matches!(entry, Entry::Skipped) {
            *entry = Entry::Pending;
        }
    }
}

/// An adopted marker re-runs every page whose layer came from another run.
fn mark_other_runs_pending(pages: &mut BTreeMap<usize, Entry>, id: &str) {
    for entry in pages.values_mut() {
        if let Entry::Done { run_id, .. } = entry {
            if run_id != id {
                *entry = Entry::Pending;
            }
        }
    }
}

/// Create `ocr/` when it is missing. An existing directory is fine; a file at that path is a
/// storage failure.
fn ensure_ocr_dir(root: &Path) -> Result<(), BookError> {
    let path = root.join("ocr");
    match std::fs::create_dir(&path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists && path.is_dir() => Ok(()),
        Err(error) => Err(BookError::OcrStorage {
            path,
            error: error.to_string(),
        }),
    }
}

impl OcrJobs {
    /// Stop every job and wait up to `timeout` for the workers to exit.
    ///
    /// Once the pool is idle, any remaining job is dropped so its cross-instance lock is
    /// released in this process. A timeout leaves the holders alone: process exit releases
    /// them, and the next instance takes over.
    pub(crate) fn stop_all(&self, timeout: Duration) {
        // The deadline covers the registry wait too, not only the worker wait.
        let deadline = Instant::now() + timeout;
        self.request_stop(Some(deadline));
        let mut live = self
            .shared
            .live
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        while *live > 0 {
            let now = Instant::now();
            if now >= deadline {
                return;
            }
            let (guard, result) = self
                .shared
                .exited
                .wait_timeout(live, deadline - now)
                .unwrap_or_else(|poison| poison.into_inner());
            live = guard;
            // The last worker can exit exactly as the deadline passes; check before giving up
            // so its job is still cleared and its lock released.
            if result.timed_out() && *live > 0 {
                return;
            }
        }
        drop(live);
        if let Some(mut reg) = self.lock_until(deadline) {
            for book in reg.books.values_mut() {
                let pending = Summary::of(&book.pages, book.with_text).pending;
                book.state = if pending == 0 {
                    JobState::Finished
                } else {
                    JobState::Idle
                };
                book.reason = None;
                book.job = None;
            }
        }
    }

    /// Signal every worker. `Some(deadline)` waits for the registry only until then;
    /// `None` tries once, so `Drop` never blocks.
    fn request_stop(&self, deadline: Option<Instant>) {
        self.shared.shutdown.store(true, Ordering::SeqCst);
        let guard = match deadline {
            Some(deadline) => self.lock_until(deadline),
            None => self.try_lock(),
        };
        if let Some(reg) = guard {
            for book in reg.books.values() {
                if let Some(job) = &book.job {
                    job.stop.store(true, Ordering::SeqCst);
                }
            }
        }
        self.shared.work.notify_all();
    }
}

impl Drop for OcrJobs {
    fn drop(&mut self) {
        self.request_stop(None);
        let live = *self
            .shared
            .live
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if live == 0 {
            for handle in self.workers.drain(..) {
                let _ = handle.join();
            }
        } else {
            // The process is going away; detaching must not block on a decode.
            self.workers.clear();
        }
    }
}

/// The pool size an `OcrJobs` was built with, for a test that checks its bound.
#[cfg(test)]
pub(crate) fn worker_count(jobs: &OcrJobs) -> usize {
    jobs.workers.len()
}
