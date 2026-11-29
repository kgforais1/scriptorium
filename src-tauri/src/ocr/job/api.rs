//! The `OcrJobs` API: construction, start, cancel, and the helpers a status query uses.

use super::*;
use crate::commands::session::canonical_key;
use crate::library::load::load_book;
use crate::library::BookError;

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
                shutdown: false,
            }),
            work: Condvar::new(),
            engine,
            sink,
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
    pub(crate) fn start(&self, root: &Path) -> Result<BookStatus, BookError> {
        let key = canonical_key(root)?;
        // A join needs no verification: the running job already opened and checked the book.
        // Reading every page and original first would be wasted work on a large book.
        {
            let reg = self.lock();
            if let Some(book) = reg.books.get(&key) {
                if matches!(book.state, JobState::Running | JobState::Cancelling) {
                    return Ok(book.status());
                }
            }
        }
        let loaded = load_book(&key)?;
        let job = ActiveJob::new(&loaded);
        let mut reg = self.lock();
        // Two starts can arrive together. The one that registers first wins; the second
        // joins it without loading a second copy.
        if let Some(book) = reg.books.get(&key) {
            if matches!(book.state, JobState::Running | JobState::Cancelling) {
                return Ok(book.status());
            }
        }
        let root_text = simplified(&key);
        {
            // Keep the seq, mutex, sender, and any events a previous run has not flushed yet.
            // Replacing them would lose a terminal event and let two senders race.
            let book = reg.books.entry(key.clone()).or_insert_with(|| Book {
                root: key.clone(),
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
            book.root = key.clone();
            book.state = JobState::Running;
            book.reason = None;
            book.pages = BTreeMap::new();
            book.with_text = 0;
            book.job = Some(job);
        }
        if !reg.order.contains(&key) {
            reg.order.push(key.clone());
        }
        push_state(&mut reg, &key, JobState::Running, None);
        let sender = reg.books[&key].sender.clone();
        let status = reg.books[&key].status();
        drop(reg);
        flush(&self.shared, &sender, &key);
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
        // `start` does not take the per-book mutex, so a job can appear while the rebuild
        // runs. Returning the rebuilt state then would pair the new `seq` with a stale
        // `idle`/`finished` and the reader would drop `running`.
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
}

impl Drop for OcrJobs {
    fn drop(&mut self) {
        {
            let mut reg = self.lock();
            reg.shutdown = true;
            for book in reg.books.values() {
                if let Some(job) = &book.job {
                    job.stop.store(true, Ordering::SeqCst);
                }
            }
        }
        self.shared.work.notify_all();
        for handle in self.workers.drain(..) {
            let _ = handle.join();
        }
    }
}

/// The pool size an `OcrJobs` was built with, for a test that checks its bound.
pub(crate) fn worker_count(jobs: &OcrJobs) -> usize {
    jobs.workers.len()
}
