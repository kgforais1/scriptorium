//! The OCR job: a shared worker pool, one job per book, its cross-instance lock, and events.
//!
//! Commands start, stop, and query jobs, and the reader consumes the events. Decisions 4 to 9
//! and 12 in `plans/archive/completed/2026-11-23-m2a-phase4-ocr-job.md` hold the design this module implements.

#[cfg(test)]
mod tests;
mod worker;

use super::engine::{Lang, OcrEngine};
use super::store::{Entry, Summary};
use crate::book_format::BookMeta;
use crate::commands::throttle::EmitThrottle;
use crate::library::load::LoadedBook;
use crate::library::BookError;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Least time between two index writes while pages run.
pub(crate) const INDEX_INTERVAL: Duration = Duration::from_secs(1);
/// Least time between two `ocr-progress` events.
pub(crate) const PROGRESS_INTERVAL: Duration = Duration::from_millis(250);
/// One page's budget for the input step and recognition.
pub(crate) const PAGE_DEADLINE: Duration = Duration::from_secs(120);
/// How long an idle worker waits before rechecking shutdown, even if a wakeup raced it.
const SHUTDOWN_POLL: Duration = Duration::from_millis(250);

/// The language list the job passes to the engine and its pre-check.
pub(crate) fn langs() -> [Lang; 1] {
    [Lang("eng".into())]
}

/// A job's lifecycle. `Idle` and `Busy` come only from a status query.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum JobState {
    /// No job runs and some page is pending.
    Idle,
    /// A job is working.
    Running,
    /// A cancel was requested; pages in flight finish first.
    Cancelling,
    /// No job runs and nothing is pending.
    Finished,
    /// The engine or the disk failed; the reason stays until the next start.
    Unavailable,
    /// Another instance holds the book's job lock.
    Busy,
}

/// A throttled progress event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProgressEvent {
    /// The book, simplified like `BookView.root`.
    pub root: String,
    /// The book's event counter.
    pub seq: u64,
    /// Pages whose layer is current.
    pub done: usize,
    /// Pages whose last attempt failed.
    pub failed: usize,
    /// Every page in the book.
    pub total: usize,
}

/// A state event, sent on every change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StateEvent {
    /// The book, simplified like `BookView.root`.
    pub root: String,
    /// The book's event counter.
    pub seq: u64,
    /// The new state.
    pub state: JobState,
    /// Set only for `unavailable`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// An event the job emits. Chunk 5 forwards these through `app.emit`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum OcrEvent {
    /// Throttled page counts.
    Progress(ProgressEvent),
    /// A lifecycle change.
    State(StateEvent),
}

/// One book's job state and page list.
#[derive(Debug, Clone)]
pub(crate) struct BookStatus {
    /// Canonical package root.
    pub root: PathBuf,
    /// The last event number this process issued for the book.
    pub seq: u64,
    /// The state a reader should show.
    pub state: JobState,
    /// Why OCR is unavailable, when it is.
    pub reason: Option<String>,
    /// Every page's status.
    pub pages: BTreeMap<usize, Entry>,
    /// The rollup of `pages`.
    pub summary: Summary,
}

/// Builds the engine for a job. Tests capture a fake here; production captures the resource
/// directory.
pub(crate) type EngineFactory =
    Box<dyn Fn() -> Result<Arc<dyn OcrEngine>, BookError> + Send + Sync>;
/// Receives every event, in `seq` order.
pub(crate) type EventSink = Arc<dyn Fn(OcrEvent) + Send + Sync>;

/// The shared job registry and its worker pool.
pub(crate) struct OcrJobs {
    shared: Arc<Shared>,
    workers: Vec<JoinHandle<()>>,
}

struct Shared {
    registry: Mutex<Registry>,
    /// Set without the registry lock, so `Drop` cannot miss a shutdown.
    shutdown: AtomicBool,
    work: Condvar,
    engine: EngineFactory,
    sink: EventSink,
    /// Workers still running, and the condvar `stop_all` waits on.
    live: Mutex<usize>,
    exited: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Registry> {
        self.registry
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// The per-book mutex, creating an idle entry when the book is new.
    fn write_lock(&self, key: &Path) -> Arc<Mutex<()>> {
        let mut reg = self.lock();
        if let Some(book) = reg.books.get(key) {
            return Arc::clone(&book.write_lock);
        }
        let lock = Arc::new(Mutex::new(()));
        reg.books.insert(
            key.to_path_buf(),
            Book {
                root: key.to_path_buf(),
                root_text: simplified(key),
                seq: 0,
                state: JobState::Idle,
                reason: None,
                pages: BTreeMap::new(),
                with_text: 0,
                job: None,
                write_lock: Arc::clone(&lock),
                sender: Arc::new(Mutex::new(())),
                outbox: VecDeque::new(),
            },
        );
        lock
    }
}

struct Registry {
    books: HashMap<PathBuf, Book>,
    /// Books in creation order, for round-robin turns.
    order: Vec<PathBuf>,
    /// Where the next turn starts.
    next: usize,
}

struct Book {
    root: PathBuf,
    root_text: String,
    seq: u64,
    state: JobState,
    reason: Option<String>,
    pages: BTreeMap<usize, Entry>,
    with_text: usize,
    job: Option<ActiveJob>,
    write_lock: Arc<Mutex<()>>,
    sender: Arc<Mutex<()>>,
    outbox: VecDeque<OcrEvent>,
}

struct ActiveJob {
    meta: BookMeta,
    page_paths: Vec<PathBuf>,
    run_id: String,
    /// The forced marker id this job has adopted, if any.
    forced_id: Option<String>,
    /// Pages attempted under `forced_id`.
    attempted: HashSet<usize>,
    stop: Arc<AtomicBool>,
    phase: Phase,
    engine: Option<Arc<dyn OcrEngine>>,
    queue: VecDeque<usize>,
    retries: VecDeque<usize>,
    active: Option<ActivePage>,
    last_write: Instant,
    throttle: EmitThrottle,
    /// The counts of the last progress event queued, so a forced final tick can skip a repeat.
    last_progress: Option<(usize, usize, usize)>,
    /// The cross-instance job lock. It is dropped when the job ends.
    lock: Option<File>,
}

#[derive(Clone)]
struct ActivePage {
    index: usize,
    /// True for the retry pass over pages that were `failed` when the run started.
    retry: bool,
    /// The forced id current when the worker claimed this attempt.
    attempt_run_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// Setup has not been claimed.
    Setup,
    /// A worker is sweeping, checking the engine, and rebuilding the index.
    Starting,
    /// Pages and retries may run.
    Pages,
    /// Finalizing, or already finished.
    Done,
}

/// A unit of work a worker claims.
enum Task {
    Setup(PathBuf),
    Page(PathBuf, ActivePage),
    Finish(PathBuf),
}

mod api;

impl ActiveJob {
    fn new(loaded: &LoadedBook) -> Self {
        let page_paths = (0..loaded.meta.pages.len())
            .filter_map(|i| loaded.page_path(i).map(Path::to_path_buf))
            .collect();
        Self {
            meta: loaded.meta.clone(),
            page_paths,
            run_id: run_id(),
            forced_id: None,
            attempted: HashSet::new(),
            stop: Arc::new(AtomicBool::new(false)),
            phase: Phase::Setup,
            engine: None,
            queue: VecDeque::new(),
            retries: VecDeque::new(),
            active: None,
            last_write: Instant::now(),
            throttle: EmitThrottle::new(PROGRESS_INTERVAL),
            last_progress: None,
            lock: None,
        }
    }
}

impl Book {
    fn status(&self) -> BookStatus {
        BookStatus {
            root: self.root.clone(),
            seq: self.seq,
            state: self.state,
            reason: self.reason.clone(),
            summary: Summary::of(&self.pages, self.with_text),
            pages: self.pages.clone(),
        }
    }
}

impl Registry {
    /// Claim the next unit of work, turning the round-robin once.
    fn pick(&mut self) -> Option<Task> {
        let count = self.order.len();
        for offset in 0..count {
            let at = (self.next + offset) % count;
            let key = self.order[at].clone();
            if let Some(task) = self.pick_book(&key) {
                self.next = (at + 1) % count;
                return Some(task);
            }
        }
        None
    }

    /// Claim at most one unit for `key`, or `None` when it has none now.
    fn pick_book(&mut self, key: &Path) -> Option<Task> {
        let book = self.books.get_mut(key)?;
        if !matches!(book.state, JobState::Running | JobState::Cancelling) {
            return None;
        }
        let job = book.job.as_mut()?;
        if job.active.is_some() {
            return None;
        }
        match job.phase {
            Phase::Setup => {
                job.phase = Phase::Starting;
                return Some(Task::Setup(key.to_path_buf()));
            }
            Phase::Starting | Phase::Done => return None,
            Phase::Pages => {}
        }
        if book.state == JobState::Running {
            if let Some(page) = take_page(job) {
                return Some(Task::Page(key.to_path_buf(), page));
            }
        }
        if job.queue.is_empty() && job.retries.is_empty() {
            job.phase = Phase::Done;
            return Some(Task::Finish(key.to_path_buf()));
        }
        None
    }
}

/// Take the next `pending` page, then the next retry, and mark it active.
fn take_page(job: &mut ActiveJob) -> Option<ActivePage> {
    let page = if let Some(index) = job.queue.pop_front() {
        ActivePage {
            index,
            retry: false,
            attempt_run_id: job.forced_id.clone(),
        }
    } else {
        ActivePage {
            index: job.retries.pop_front()?,
            retry: true,
            attempt_run_id: job.forced_id.clone(),
        }
    };
    job.active = Some(page.clone());
    Some(page)
}

/// The process id and the clock's nanoseconds, the same source as `library/create.rs`.
fn run_id() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{}-{}", std::process::id(), nanos)
}

/// The root as `BookView.root` spells it: no Windows verbatim prefix.
fn simplified(path: &Path) -> String {
    dunce::simplified(path)
        .to_str()
        .unwrap_or_default()
        .to_string()
}

/// Append a state event under the registry lock. `seq` rises with every event.
fn push_state(reg: &mut Registry, key: &Path, state: JobState, reason: Option<String>) {
    let Some(book) = reg.books.get_mut(key) else {
        return;
    };
    book.seq += 1;
    let event = OcrEvent::State(StateEvent {
        root: book.root_text.clone(),
        seq: book.seq,
        state,
        reason,
    });
    book.outbox.push_back(event);
}

/// Append a progress event if the throttle allows it, or when `always` is set.
fn push_progress(shared: &Shared, key: &Path, always: bool) {
    let mut reg = shared.lock();
    push_progress_locked(&mut reg, key, always);
}

/// Append a progress event to a registry the caller already holds.
fn push_progress_locked(reg: &mut Registry, key: &Path, always: bool) {
    let Some(book) = reg.books.get_mut(key) else {
        return;
    };
    let summary = Summary::of(&book.pages, book.with_text);
    let total = summary.pages;
    let settled = summary.done + summary.failed;
    let counts = (summary.done, summary.failed, total);
    // A skipped page is not work, so it must not keep the throttle from sending the last
    // tick. The event's `total` still counts every page.
    let actionable_total = total.saturating_sub(summary.skipped);
    let allowed = {
        let Some(job) = book.job.as_mut() else {
            return;
        };
        // The final page's tick and the forced tick in `finish` can carry the same counts.
        if job.last_progress == Some(counts) {
            return;
        }
        // Ask the throttle even when `always` is set, so its clock starts at this event and
        // the next tick is measured from here.
        let allowed =
            job.throttle
                .should_emit(settled as u32, actionable_total as u32, Instant::now());
        if allowed || always {
            job.last_progress = Some(counts);
        }
        allowed
    };
    if !allowed && !always {
        return;
    }
    book.seq += 1;
    let event = OcrEvent::Progress(ProgressEvent {
        root: book.root_text.clone(),
        seq: book.seq,
        done: summary.done,
        failed: summary.failed,
        total,
    });
    book.outbox.push_back(event);
}

/// Send the book's queued events in `seq` order. The sender lock is never taken under the
/// registry lock, and only one thread sends for a book at a time.
fn flush(shared: &Shared, sender: &Arc<Mutex<()>>, key: &Path) {
    let _sending = sender.lock().unwrap_or_else(|poison| poison.into_inner());
    loop {
        let event = {
            let mut reg = shared.lock();
            reg.books
                .get_mut(key)
                .and_then(|book| book.outbox.pop_front())
        };
        match event {
            Some(event) => (shared.sink)(event),
            None => break,
        }
    }
}
