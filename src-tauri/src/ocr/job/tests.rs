//! The OCR job tests: the pool, cancel and resume, retries, events, and the status query.

use super::api::worker_count;
use super::*;
use crate::book_format::{BookMeta, PageEntry, StorageMode};
use crate::library::sha256_file;
use crate::ocr::engine::{EngineId, Line, OcrEngine, OcrError, PageOcr, PixelBox, Word};
use crate::ocr::fake::FakeEngine;
use crate::ocr::status::book_status;
use crate::ocr::store::{
    page_path, read_index, read_page, write_index, write_ocr_layer, Entry, OcrIndex, OcrLayer,
    PageRead, Summary,
};
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// A real book package with `pages` copies of the smoke image, no `ocr/` folder yet.
struct TestBook(PathBuf);

impl TestBook {
    fn new(name: &str, pages: usize) -> Self {
        let dir =
            std::env::temp_dir().join(format!("scriptorium-ocr-job-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("pages")).unwrap();
        let mut book = Self(dir);
        let smoke = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/ocr/smoke.png");
        let bytes = std::fs::read(&smoke).unwrap();
        let mut meta = BookMeta::sample();
        meta.id = "job-test-book".into();
        meta.pages.clear();
        for index in 0..pages {
            book.push_page(&mut meta, index, &bytes);
        }
        book.write_meta(&meta);
        book
    }

    fn push_page(&mut self, meta: &mut BookMeta, index: usize, bytes: &[u8]) {
        let file = format!("pages/{index:04}.png");
        let path = self.0.join(&file);
        std::fs::write(&path, bytes).unwrap();
        let (sha256, byte_size) = sha256_file(&path).unwrap();
        meta.pages.push(PageEntry {
            index: index as u32,
            file,
            width: 900,
            height: 160,
            byte_size,
            sha256,
            page_label: None,
            storage: StorageMode::Copied,
            source: None,
        });
    }

    fn write_meta(&self, meta: &BookMeta) {
        std::fs::write(
            self.0.join("meta.json"),
            serde_json::to_string(meta).unwrap(),
        )
        .unwrap();
    }

    /// Replace page `index` with `bytes` and update `meta.json` to match.
    fn replace_page(&mut self, index: usize, bytes: &[u8]) {
        let file = format!("pages/{index:04}.png");
        let path = self.0.join(&file);
        std::fs::write(&path, bytes).unwrap();
        let (sha256, byte_size) = sha256_file(&path).unwrap();
        let text = std::fs::read_to_string(self.0.join("meta.json")).unwrap();
        let mut meta: BookMeta = serde_json::from_str(&text).unwrap();
        let page = &mut meta.pages[index];
        page.sha256 = sha256;
        page.byte_size = byte_size;
        self.write_meta(&meta);
    }

    fn key(&self) -> PathBuf {
        self.0.canonicalize().unwrap()
    }

    fn page(&self, index: usize) -> PathBuf {
        page_path(&self.key(), index, self.page_count())
    }

    fn page_count(&self) -> usize {
        let text = std::fs::read_to_string(self.0.join("meta.json")).unwrap();
        serde_json::from_str::<BookMeta>(&text).unwrap().pages.len()
    }

    fn sha(&self, index: usize) -> String {
        let text = std::fs::read_to_string(self.0.join("meta.json")).unwrap();
        serde_json::from_str::<BookMeta>(&text).unwrap().pages[index]
            .sha256
            .clone()
    }

    fn ocr_dir(&self) -> PathBuf {
        self.0.join("ocr")
    }
}

impl Drop for TestBook {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let ocr = self.0.join("ocr");
            if ocr.is_dir() {
                let _ = std::fs::set_permissions(&ocr, std::fs::Permissions::from_mode(0o700));
            }
        }
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn sample_page(text: &str) -> PageOcr {
    let bbox = PixelBox {
        x: 10,
        y: 20,
        w: 50,
        h: 10,
    };
    PageOcr {
        width: 100,
        height: 100,
        lines: vec![Line {
            bbox,
            paragraph: 1,
            words: vec![Word {
                text: text.into(),
                bbox,
                conf: 0.96,
            }],
        }],
    }
}

fn jobs(fake: Arc<FakeEngine>, workers: usize, events: Arc<Mutex<Vec<OcrEvent>>>) -> OcrJobs {
    let factory: EngineFactory = Box::new(move || Ok(Arc::clone(&fake) as Arc<dyn OcrEngine>));
    let sink: EventSink = Arc::new(move |event| events.lock().unwrap().push(event));
    OcrJobs::with_workers(factory, sink, workers)
}

fn recording(
    fake: FakeEngine,
    workers: usize,
) -> (Arc<FakeEngine>, Arc<Mutex<Vec<OcrEvent>>>, OcrJobs) {
    let fake = Arc::new(fake);
    let events = Arc::new(Mutex::new(Vec::new()));
    let jobs = jobs(Arc::clone(&fake), workers, Arc::clone(&events));
    (fake, events, jobs)
}

fn wait_state(jobs: &OcrJobs, key: &Path, want: JobState) -> BookStatus {
    let start = Instant::now();
    loop {
        if let Some(status) = jobs.snapshot(key) {
            if status.state == want {
                return status;
            }
        }
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "timed out waiting for {want:?}; last={:?}",
            jobs.snapshot(key)
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn wait_until<T>(what: &str, mut probe: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(value) = probe() {
            return value;
        }
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "timed out waiting for {what}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn progress(events: &Arc<Mutex<Vec<OcrEvent>>>) -> Vec<ProgressEvent> {
    events
        .lock()
        .unwrap()
        .iter()
        .filter_map(|event| match event {
            OcrEvent::Progress(progress) => Some(progress.clone()),
            OcrEvent::State(_) => None,
        })
        .collect()
}

#[test]
fn a_run_writes_every_page_and_finishes() {
    let book = TestBook::new("all", 3);
    let (fake, _events, jobs) = recording(FakeEngine::new("fake 1", Ok(sample_page("Once"))), 2);
    let started = jobs.start(&book.0).unwrap();
    assert_eq!(started.state, JobState::Running);
    assert_eq!(started.seq, 1, "the running event is the first");
    let done = wait_state(&jobs, &book.key(), JobState::Finished);
    assert_eq!(done.summary.done, 3);
    assert_eq!(fake.calls(), vec![0, 1, 2]);
    let index = read_index(&book.0).unwrap();
    assert_eq!(index.summary.done, 3);
    for page in 0..3 {
        assert!(matches!(
            read_page(&book.page(page)).unwrap(),
            PageRead::Valid(_)
        ));
    }
}

#[test]
fn a_second_request_joins_the_running_job() {
    let book = TestBook::new("join", 2);
    let gate = Arc::new(AtomicBool::new(false));
    let mut fake = FakeEngine::new("fake 1", Ok(sample_page("Once")));
    fake.hold = Some(Arc::clone(&gate));
    let (fake, _events, jobs) = recording(fake, 1);
    let first = jobs.start(&book.0).unwrap();
    wait_until("the first page", || {
        (!fake.calls().is_empty()).then_some(())
    });
    let second = jobs.start(&book.0).unwrap();
    assert_eq!(second.state, JobState::Running);
    assert!(second.seq >= first.seq);
    gate.store(true, Ordering::SeqCst);
    wait_state(&jobs, &book.key(), JobState::Finished);
    assert_eq!(fake.calls(), vec![0, 1], "each page ran once");
}

#[test]
fn cancel_leaves_the_page_pending_and_a_later_run_resumes() {
    let book = TestBook::new("resume", 3);
    let mut fake = FakeEngine::new("fake 1", Ok(sample_page("Once")));
    fake.wait_for_stop = true;
    let (fake, _events, jobs) = recording(fake, 1);
    jobs.start(&book.0).unwrap();
    wait_until("the first call", || {
        (!fake.calls().is_empty()).then_some(())
    });
    let cancelling = jobs.cancel(&book.key()).unwrap();
    assert_eq!(cancelling.state, JobState::Cancelling);
    let stopped = wait_state(&jobs, &book.key(), JobState::Finished);
    assert_eq!(stopped.summary.pending, 3);
    assert_eq!(fake.calls(), vec![0], "only the page in flight ran");
    drop(jobs);

    let resumed = FakeEngine::new("fake 1", Ok(sample_page("Once")));
    let (_fake2, _events2, jobs2) = recording(resumed, 1);
    jobs2.start(&book.0).unwrap();
    let done = wait_state(&jobs2, &book.key(), JobState::Finished);
    assert_eq!(done.summary.done, 3);
}

#[test]
fn cancel_returns_within_a_second_with_a_page_in_flight() {
    let book = TestBook::new("cancel-fast", 2);
    let mut fake = FakeEngine::new("fake 1", Ok(sample_page("Once")));
    fake.wait_for_stop = true;
    let (fake, _events, jobs) = recording(fake, 1);
    jobs.start(&book.0).unwrap();
    wait_until("the first call", || {
        (!fake.calls().is_empty()).then_some(())
    });
    let start = Instant::now();
    jobs.cancel(&book.key()).unwrap();
    wait_state(&jobs, &book.key(), JobState::Finished);
    assert!(
        start.elapsed() < Duration::from_secs(1),
        "cancel took {:?}",
        start.elapsed()
    );
}

#[test]
fn a_cancelled_retry_stays_failed() {
    let mut book = TestBook::new("retry-cancel", 1);
    std::fs::create_dir_all(book.ocr_dir()).unwrap();
    let layer = OcrLayer::new(
        &sample_page("old"),
        &EngineId("fake 1".into()),
        "r1",
        &book.sha(0),
    );
    write_ocr_layer(&book.page(0), &layer).unwrap();
    let failed = Entry::Failed {
        error: "timeout".into(),
        failed_at: "2026-11-07T12:00:00Z".into(),
        after_run_id: Some("r1".into()),
    };
    let index = OcrIndex::new("fake 1", [(0, failed.clone())].into_iter().collect(), 1);
    write_index(&book.0, &index).unwrap();
    let _ = &mut book;

    let mut fake = FakeEngine::new("fake 1", Ok(sample_page("new")));
    fake.wait_for_stop = true;
    let (fake, _events, jobs) = recording(fake, 1);
    jobs.start(&book.0).unwrap();
    wait_until("the retry call", || {
        (!fake.calls().is_empty()).then_some(())
    });
    jobs.cancel(&book.key()).unwrap();
    let stopped = wait_state(&jobs, &book.key(), JobState::Finished);
    assert_eq!(
        stopped.pages[&0], failed,
        "a cancelled retry keeps its recorded failure"
    );
}

#[test]
fn a_failure_is_not_retried_in_the_same_run_and_is_retried_once_next_time() {
    let book = TestBook::new("retry", 2);
    let mut fake = FakeEngine::new("fake 1", Ok(sample_page("ok")));
    fake.results = Some(vec![
        Err(OcrError::Engine("boom".into())),
        Ok(sample_page("two")),
    ]);
    let (first_fake, _events, jobs) = recording(fake, 1);
    jobs.start(&book.0).unwrap();
    let stopped = wait_state(&jobs, &book.key(), JobState::Finished);
    assert_eq!(first_fake.calls(), vec![0, 1], "page 0 is not retried now");
    assert_eq!(stopped.summary.failed, 1);
    assert_eq!(stopped.summary.done, 1);
    let index = read_index(&book.0).unwrap();
    assert!(
        matches!(&index.pages[&0], Entry::Failed { error, .. } if error.contains("boom")),
        "the failure is on disk at once: {index:?}"
    );

    let (_second_fake, _events2, jobs2) =
        recording(FakeEngine::new("fake 1", Ok(sample_page("fixed"))), 1);
    jobs2.start(&book.0).unwrap();
    let done = wait_state(&jobs2, &book.key(), JobState::Finished);
    assert_eq!(done.summary.done, 2);
    assert_eq!(done.summary.failed, 0);
}

#[test]
fn a_failed_page_with_a_current_layer_is_retried_on_the_next_run() {
    let book = TestBook::new("current-failure", 1);
    std::fs::create_dir_all(book.ocr_dir()).unwrap();
    let layer = OcrLayer::new(
        &sample_page("old"),
        &EngineId("fake 1".into()),
        "r1",
        &book.sha(0),
    );
    write_ocr_layer(&book.page(0), &layer).unwrap();
    let failed = Entry::Failed {
        error: "boom".into(),
        failed_at: "2026-11-07T12:00:00Z".into(),
        after_run_id: Some("r1".into()),
    };
    let index = OcrIndex::new("fake 1", [(0, failed)].into_iter().collect(), 1);
    write_index(&book.0, &index).unwrap();
    let mut fake = FakeEngine::new("fake 1", Err(OcrError::Engine("boom".into())));
    fake.results = Some(vec![Err(OcrError::Engine("boom".into()))]);
    let (_fake, _events, jobs) = recording(fake, 1);
    jobs.start(&book.0).unwrap();
    let stopped = wait_state(&jobs, &book.key(), JobState::Finished);
    assert!(
        matches!(&stopped.pages[&0], Entry::Failed { after_run_id: Some(run), .. } if run == "r1"),
        "{:?}",
        stopped.pages[&0]
    );

    let (retry_fake, _events2, jobs2) =
        recording(FakeEngine::new("fake 1", Ok(sample_page("new"))), 1);
    jobs2.start(&book.0).unwrap();
    let done = wait_state(&jobs2, &book.key(), JobState::Finished);
    assert_eq!(retry_fake.calls(), vec![0], "the carried failure ran again");
    assert_eq!(done.summary.done, 1);
}

#[test]
fn two_books_share_the_pool_without_exceeding_it() {
    let first = TestBook::new("pool-a", 2);
    let second = TestBook::new("pool-b", 2);
    let mut fake = FakeEngine::new("fake 1", Ok(sample_page("ok")));
    fake.delay = Some(Duration::from_millis(120));
    let (fake, _events, jobs) = recording(fake, 2);
    jobs.start(&first.0).unwrap();
    jobs.start(&second.0).unwrap();
    wait_state(&jobs, &first.key(), JobState::Finished);
    wait_state(&jobs, &second.key(), JobState::Finished);
    assert!(
        fake.max_active.load(Ordering::SeqCst) <= 2,
        "two workers ran {} pages at once",
        fake.max_active.load(Ordering::SeqCst)
    );
    assert!(
        fake.max_active.load(Ordering::SeqCst) >= 2,
        "the books overlapped"
    );
    assert_eq!(read_index(&first.0).unwrap().summary.done, 2);
    assert_eq!(read_index(&second.0).unwrap().summary.done, 2);
}

#[test]
fn progress_is_throttled_and_the_last_tick_is_sent() {
    let book = TestBook::new("progress", 8);
    let mut fake = FakeEngine::new("fake 1", Ok(sample_page("ok")));
    fake.delay = Some(Duration::from_millis(60));
    let mut results = vec![Err(OcrError::Engine("boom".into()))];
    for _ in 1..8 {
        results.push(Ok(sample_page("ok")));
    }
    fake.results = Some(results);
    let (_fake, events, jobs) = recording(fake, 1);
    jobs.start(&book.0).unwrap();
    wait_state(&jobs, &book.key(), JobState::Finished);
    let progress = progress(&events);
    assert!(
        progress.len() < 8,
        "a tick per page would not be throttled: {progress:?}"
    );
    let last = progress.last().unwrap();
    assert_eq!((last.done, last.failed, last.total), (7, 1, 8));
}

#[test]
fn a_progress_event_and_the_status_agree_on_counts_and_seq() {
    let book = TestBook::new("snapshot", 3);
    let gate = Arc::new(AtomicBool::new(false));
    let mut fake = FakeEngine::new("fake 1", Ok(sample_page("ok")));
    fake.hold = Some(Arc::clone(&gate));
    fake.hold_page = Some(1);
    fake.delay = Some(Duration::from_millis(300));
    let (_fake, events, jobs) = recording(fake, 1);
    jobs.start(&book.0).unwrap();
    let event = wait_until("a progress tick past page 0", || {
        progress(&events)
            .into_iter()
            .rev()
            .find(|event| event.done + event.failed >= 1)
    });
    let snapshot = book_status(&book.0, &jobs).unwrap();
    assert_eq!(snapshot.state, JobState::Running);
    assert_eq!(snapshot.seq, event.seq);
    assert_eq!(
        (snapshot.summary.done, snapshot.summary.failed),
        (event.done, event.failed)
    );
    gate.store(true, Ordering::SeqCst);
    wait_state(&jobs, &book.key(), JobState::Finished);
}

#[test]
fn a_page_that_finishes_inside_the_window_is_on_disk_when_the_job_ends() {
    let book = TestBook::new("window", 1);
    let (_fake, _events, jobs) = recording(FakeEngine::new("fake 1", Ok(sample_page("text"))), 1);
    jobs.start(&book.0).unwrap();
    wait_state(&jobs, &book.key(), JobState::Finished);
    assert!(matches!(
        read_page(&book.page(0)).unwrap(),
        PageRead::Valid(_)
    ));
    assert_eq!(read_index(&book.0).unwrap().summary.with_text, 1);
}

/// A BMP header claiming 20,000 × 20,000 pixels, with no pixel data.
fn huge_bmp() -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"BM");
    bytes.extend_from_slice(&54u32.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&54u32.to_le_bytes());
    bytes.extend_from_slice(&40u32.to_le_bytes());
    bytes.extend_from_slice(&20_000i32.to_le_bytes());
    bytes.extend_from_slice(&20_000i32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&24u16.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&0i32.to_le_bytes());
    bytes.extend_from_slice(&0i32.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes
}

#[test]
fn a_too_large_input_is_a_page_failure_not_unavailable() {
    let mut book = TestBook::new("too-large", 2);
    book.replace_page(1, &huge_bmp());
    let (_fake, _events, jobs) = recording(FakeEngine::new("fake 1", Ok(sample_page("ok"))), 1);
    jobs.start(&book.0).unwrap();
    let done = wait_state(&jobs, &book.key(), JobState::Finished);
    assert_eq!(done.summary.done, 1);
    assert_eq!(done.summary.failed, 1);
    assert!(
        matches!(&done.pages[&1], Entry::Failed { error, .. } if error.contains("too large")),
        "{:?}",
        done.pages[&1]
    );
}

#[cfg(unix)]
#[test]
fn a_read_only_ocr_folder_mid_run_stops_the_job_with_ocr_storage() {
    use std::os::unix::fs::PermissionsExt;
    let book = TestBook::new("read-only", 2);
    let gate = Arc::new(AtomicBool::new(false));
    let mut fake = FakeEngine::new("fake 1", Ok(sample_page("ok")));
    fake.hold = Some(Arc::clone(&gate));
    let (fake, _events, jobs) = recording(fake, 1);
    jobs.start(&book.0).unwrap();
    wait_until("the first call", || {
        (!fake.calls().is_empty()).then_some(())
    });
    std::fs::set_permissions(book.ocr_dir(), std::fs::Permissions::from_mode(0o500)).unwrap();
    gate.store(true, Ordering::SeqCst);
    let ended = wait_state(&jobs, &book.key(), JobState::Unavailable);
    assert!(
        ended
            .reason
            .as_deref()
            .is_some_and(|reason| reason.contains("save")),
        "{:?}",
        ended.reason
    );
    assert_eq!(fake.calls(), vec![0], "no later page was written");
}

#[test]
fn a_precheck_failure_attempts_no_page() {
    let book = TestBook::new("precheck", 2);
    let mut fake = FakeEngine::new("fake 1", Ok(sample_page("ok")));
    fake.precheck = Err(BookError::OcrUnavailable {
        reason: "the language data is missing".into(),
    });
    let (fake, _events, jobs) = recording(fake, 1);
    jobs.start(&book.0).unwrap();
    let ended = wait_state(&jobs, &book.key(), JobState::Unavailable);
    assert!(
        ended
            .reason
            .as_deref()
            .is_some_and(|reason| reason.contains("language data")),
        "{:?}",
        ended.reason
    );
    assert!(fake.calls().is_empty(), "no page was attempted");
    assert!(!book.page(0).exists(), "no page was marked failed");
}

#[test]
fn an_unavailable_job_keeps_its_reason_for_a_later_query() {
    let book = TestBook::new("reason", 1);
    let mut fake = FakeEngine::new("fake 1", Ok(sample_page("ok")));
    fake.precheck = Err(BookError::OcrUnavailable {
        reason: "missing binary".into(),
    });
    let (_fake, _events, jobs) = recording(fake, 1);
    jobs.start(&book.0).unwrap();
    wait_state(&jobs, &book.key(), JobState::Unavailable);
    let status = book_status(&book.0, &jobs).unwrap();
    assert_eq!(status.state, JobState::Unavailable);
    assert!(status
        .reason
        .as_deref()
        .is_some_and(|reason| reason.contains("missing binary")));
}

#[test]
fn book_status_is_idle_then_finished_and_reports_the_pages() {
    let book = TestBook::new("status", 2);
    let (_fake, _events, jobs) = recording(FakeEngine::new("fake 1", Ok(sample_page("ok"))), 1);
    let idle = book_status(&book.0, &jobs).unwrap();
    assert_eq!(idle.state, JobState::Idle);
    assert_eq!(idle.summary.pending, 2);
    jobs.start(&book.0).unwrap();
    wait_state(&jobs, &book.key(), JobState::Finished);
    let finished = book_status(&book.0, &jobs).unwrap();
    assert_eq!(finished.state, JobState::Finished);
    assert_eq!(finished.summary.done, 2);
}

#[test]
fn book_status_returns_a_running_job_instead_of_rebuilding() {
    let book = TestBook::new("status-running", 1);
    let mut fake = FakeEngine::new("fake 1", Ok(sample_page("ok")));
    fake.wait_for_stop = true;
    let (fake, _events, jobs) = recording(fake, 1);
    jobs.start(&book.0).unwrap();
    wait_until("the first call", || {
        (!fake.calls().is_empty()).then_some(())
    });
    let running = book_status(&book.0, &jobs).unwrap();
    assert_eq!(running.state, JobState::Running);
    jobs.cancel(&book.key()).unwrap();
    wait_state(&jobs, &book.key(), JobState::Finished);
}

#[test]
fn book_status_treats_a_planted_forced_marker_as_pending() {
    let book = TestBook::new("status-forced", 1);
    std::fs::create_dir_all(book.ocr_dir()).unwrap();
    let layer = OcrLayer::new(
        &sample_page("old"),
        &EngineId("fake 1".into()),
        "old",
        &book.sha(0),
    );
    write_ocr_layer(&book.page(0), &layer).unwrap();
    std::fs::write(book.ocr_dir().join("forced.json"), r#"{ "runId": "f1" }"#).unwrap();
    let (_fake, _events, jobs) = recording(FakeEngine::new("fake 1", Ok(sample_page("ok"))), 1);
    let status = book_status(&book.0, &jobs).unwrap();
    assert_eq!(status.state, JobState::Idle);
    assert_eq!(status.pages[&0], Entry::Pending);
}

#[test]
fn book_status_leaves_an_invalid_forced_marker_in_place() {
    let book = TestBook::new("status-invalid-forced", 1);
    let marker = book.ocr_dir().join("forced.json");
    std::fs::create_dir_all(book.ocr_dir()).unwrap();
    std::fs::write(&marker, "{").unwrap();
    let (_fake, _events, jobs) = recording(FakeEngine::new("fake 1", Ok(sample_page("ok"))), 1);
    let status = book_status(&book.0, &jobs).unwrap();
    assert_eq!(status.state, JobState::Idle);
    assert!(marker.exists(), "the query must not delete the marker");
}

#[test]
fn book_status_holds_unavailable_when_the_engine_cannot_be_built() {
    let book = TestBook::new("status-no-engine", 1);
    let factory: EngineFactory = Box::new(|| {
        Err(BookError::OcrUnavailable {
            reason: "no engine here".into(),
        })
    });
    let jobs = OcrJobs::with_workers(factory, Arc::new(|_| {}), 1);
    let status = book_status(&book.0, &jobs).unwrap();
    assert_eq!(status.state, JobState::Unavailable);
    assert!(status
        .reason
        .as_deref()
        .is_some_and(|reason| reason.contains("no engine here")));
}

#[test]
fn book_status_propagates_a_book_error() {
    let dir = std::env::temp_dir().join(format!(
        "scriptorium-ocr-job-missing-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (_fake, _events, jobs) = recording(FakeEngine::new("fake 1", Ok(sample_page("ok"))), 1);
    let error = book_status(&dir, &jobs).unwrap_err();
    assert!(
        matches!(error, BookError::InvalidPackage { .. }),
        "{error:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_book_without_an_ocr_folder_gets_one() {
    let book = TestBook::new("no-ocr-dir", 1);
    assert!(!book.ocr_dir().exists());
    let (_fake, _events, jobs) = recording(FakeEngine::new("fake 1", Ok(sample_page("ok"))), 1);
    jobs.start(&book.0).unwrap();
    wait_state(&jobs, &book.key(), JobState::Finished);
    assert!(book.ocr_dir().is_dir());
}

#[test]
fn the_pool_reports_its_size() {
    let (fake, _events, jobs) = recording(FakeEngine::new("fake 1", Ok(sample_page("ok"))), 3);
    assert_eq!(worker_count(&jobs), 3);
    let _ = fake;
    let _ = Summary::default();
}

/// A gate inside the first engine-factory call, so a test can start a job while a status
/// query is between its last registry check and the rebuild's result.
struct Gate {
    open: Mutex<bool>,
    cv: Condvar,
    entered: AtomicBool,
    calls: AtomicUsize,
}

/// Releases the gate when dropped, so a failed assertion cannot leave the query thread blocked.
struct ReleaseOnDrop(Arc<Gate>);

impl Drop for ReleaseOnDrop {
    fn drop(&mut self) {
        self.0.release();
    }
}

impl Gate {
    fn new() -> Self {
        Self {
            open: Mutex::new(false),
            cv: Condvar::new(),
            entered: AtomicBool::new(false),
            calls: AtomicUsize::new(0),
        }
    }

    fn block_first(&self) -> bool {
        if self.calls.fetch_add(1, Ordering::SeqCst) != 0 {
            return false;
        }
        self.entered.store(true, Ordering::SeqCst);
        let mut open = self.open.lock().unwrap();
        while !*open {
            open = self.cv.wait(open).unwrap();
        }
        true
    }

    fn wait_entered(&self) {
        wait_until("the status factory call", || {
            self.entered.load(Ordering::SeqCst).then_some(())
        });
    }

    fn release(&self) {
        *self.open.lock().unwrap() = true;
        self.cv.notify_all();
    }
}

/// Run `book_status` while a `start` lands after its second registry check. The factory blocks
/// the query, so `start` is assured to insert `running` before the rebuild result exists.
fn status_during_start(name: &str, locate: Result<(), BookError>) -> BookStatus {
    let book = TestBook::new(name, 1);
    let gate = Arc::new(Gate::new());
    let factory: EngineFactory = {
        let gate = Arc::clone(&gate);
        let locate = locate.clone();
        Box::new(move || {
            if gate.block_first() {
                if let Err(error) = &locate {
                    return Err(error.clone());
                }
            }
            Ok(Arc::new(FakeEngine::new("fake 1", Ok(sample_page("ok")))) as Arc<dyn OcrEngine>)
        })
    };
    let jobs = OcrJobs::with_workers(factory, Arc::new(|_| {}), 1);
    let status = std::thread::scope(|scope| {
        let query = scope.spawn(|| book_status(&book.0, &jobs));
        gate.wait_entered();
        let _release = ReleaseOnDrop(Arc::clone(&gate));
        jobs.start(&book.0).unwrap();
        gate.release();
        query.join().unwrap().unwrap()
    });
    wait_state(&jobs, &book.key(), JobState::Finished);
    status
}

#[test]
fn a_status_rebuild_does_not_overwrite_a_job_that_started() {
    let status = status_during_start("status-race-ok", Ok(()));
    assert_eq!(status.state, JobState::Running);
}

#[test]
fn a_failed_status_locate_does_not_overwrite_a_job_that_started() {
    let status = status_during_start(
        "status-race-fail",
        Err(BookError::OcrUnavailable {
            reason: "no engine".into(),
        }),
    );
    assert_eq!(status.state, JobState::Running);
}

/// Opens the sink gate when dropped, so a failed assertion cannot hang the restarted job.
struct OpenOnDrop(Arc<(Mutex<bool>, Condvar)>);

impl OpenOnDrop {
    fn release(&self) {
        *self.0 .0.lock().unwrap() = true;
        self.0 .1.notify_all();
    }
}

impl Drop for OpenOnDrop {
    fn drop(&mut self) {
        self.release();
    }
}

#[test]
fn a_restart_keeps_the_sender_and_queued_events() {
    let book = TestBook::new("restart-events", 1);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let gate = Arc::new((Mutex::new(false), Condvar::new()));
    let entered = Arc::new(AtomicBool::new(false));
    let sink: EventSink = {
        let seen = Arc::clone(&seen);
        let gate = Arc::clone(&gate);
        let entered = Arc::clone(&entered);
        Arc::new(move |event| {
            seen.lock().unwrap().push(event.clone());
            if matches!(&event, OcrEvent::State(state) if state.state == JobState::Finished) {
                entered.store(true, Ordering::SeqCst);
                let (open, cv) = &*gate;
                let mut open = open.lock().unwrap();
                while !*open {
                    open = cv.wait(open).unwrap();
                }
            }
        })
    };
    let factory: EngineFactory = Box::new(|| {
        Ok(Arc::new(FakeEngine::new("fake 1", Ok(sample_page("ok")))) as Arc<dyn OcrEngine>)
    });
    let jobs = OcrJobs::with_workers(factory, sink, 1);
    jobs.start(&book.0).unwrap();
    wait_until("the first finished event", || {
        entered.load(Ordering::SeqCst).then_some(())
    });

    let second = std::thread::scope(|scope| {
        let started = scope.spawn(|| jobs.start(&book.0));
        let release = OpenOnDrop(Arc::clone(&gate));
        wait_until("the restarted state", || {
            jobs.snapshot(&book.key())
                .filter(|status| status.state == JobState::Running)
                .map(|_| ())
        });
        let running = seen
            .lock()
            .unwrap()
            .iter()
            .filter(
                |event| matches!(event, OcrEvent::State(state) if state.state == JobState::Running),
            )
            .count();
        assert_eq!(
            running, 1,
            "the queued running event must wait for the sender"
        );
        release.release();
        started.join().unwrap().unwrap()
    });
    assert_eq!(second.state, JobState::Running);
    wait_state(&jobs, &book.key(), JobState::Finished);
    let events = seen.lock().unwrap().clone();
    let mut last = 0;
    for event in &events {
        let seq = match event {
            OcrEvent::Progress(progress) => progress.seq,
            OcrEvent::State(state) => state.seq,
        };
        assert!(seq > last, "seq {seq} did not follow {last}: {events:?}");
        last = seq;
    }
    assert_eq!(
        events
            .iter()
            .filter(
                |event| matches!(event, OcrEvent::State(state) if state.state == JobState::Running)
            )
            .count(),
        2
    );
    assert!(matches!(
        events.last(),
        Some(OcrEvent::State(state)) if state.state == JobState::Finished
    ));
}

#[test]
fn a_valid_forced_marker_leaves_the_new_layer_pending() {
    let book = TestBook::new("forced-write", 1);
    std::fs::create_dir_all(book.ocr_dir()).unwrap();
    let layer = OcrLayer::new(
        &sample_page("old"),
        &EngineId("fake 1".into()),
        "old",
        &book.sha(0),
    );
    write_ocr_layer(&book.page(0), &layer).unwrap();
    std::fs::write(book.ocr_dir().join("forced.json"), r#"{ "runId": "f1" }"#).unwrap();
    let (_fake, _events, jobs) = recording(FakeEngine::new("fake 1", Ok(sample_page("new"))), 1);
    jobs.start(&book.0).unwrap();
    let done = wait_state(&jobs, &book.key(), JobState::Finished);
    assert_eq!(
        done.pages[&0],
        Entry::Pending,
        "a layer from another forced run is not done"
    );
    assert_eq!(read_index(&book.0).unwrap().pages[&0], Entry::Pending);
    let status = book_status(&book.0, &jobs).unwrap();
    assert_eq!(status.state, JobState::Idle);
    assert_eq!(status.pages[&0], Entry::Pending);
}

#[test]
fn a_skipped_page_does_not_stop_the_last_progress_tick() {
    let book = TestBook::new("progress-skipped", 2);
    std::fs::create_dir_all(book.ocr_dir()).unwrap();
    let mut pages = std::collections::BTreeMap::new();
    pages.insert(0, Entry::Skipped);
    pages.insert(1, Entry::Pending);
    write_index(&book.0, &OcrIndex::new("fake 1", pages, 0)).unwrap();
    let (_fake, events, jobs) = recording(FakeEngine::new("fake 1", Ok(sample_page("ok"))), 1);
    jobs.start(&book.0).unwrap();
    wait_state(&jobs, &book.key(), JobState::Finished);
    let last = progress(&events).pop().expect("a progress tick");
    assert_eq!((last.done, last.failed, last.total), (1, 0, 2));
}

#[test]
fn an_empty_ocr_layer_over_pdf_text_decrements_with_text() {
    let book = TestBook::new("empty-shadow", 1);
    std::fs::create_dir_all(book.ocr_dir()).unwrap();
    std::fs::write(
        book.page(0),
        r#"{ "schema": 1, "layers": { "pdf": { "text": "From PDF" } } }"#,
    )
    .unwrap();
    let empty = PageOcr {
        width: 10,
        height: 10,
        lines: vec![],
    };
    let (_fake, _events, jobs) = recording(FakeEngine::new("fake 1", Ok(empty)), 1);
    jobs.start(&book.0).unwrap();
    let done = wait_state(&jobs, &book.key(), JobState::Finished);
    assert_eq!(done.summary.with_text, 0);
    assert_eq!(read_index(&book.0).unwrap().summary.with_text, 0);
}

#[test]
fn the_final_index_flush_writes_the_latest_in_memory_counts() {
    let book = TestBook::new("final-flush", 1);
    let gate = Arc::new(AtomicBool::new(false));
    let mut fake = FakeEngine::new("fake 1", Ok(sample_page("ok")));
    fake.hold = Some(Arc::clone(&gate));
    let (fake, _events, jobs) = recording(fake, 1);
    jobs.start(&book.0).unwrap();
    wait_until("the first call", || {
        (!fake.calls().is_empty()).then_some(())
    });
    let key = book.key();
    {
        let mut reg = jobs.shared.lock();
        let recorded = reg.books.get_mut(&key).unwrap();
        recorded.pages.insert(
            0,
            Entry::Done {
                image_sha256: book.sha(0),
                run_id: "memory-only".into(),
            },
        );
    }
    flush_now(&jobs, &key);
    let index = read_index(&book.0).unwrap();
    assert_eq!(
        index.pages[&0],
        Entry::Done {
            image_sha256: book.sha(0),
            run_id: "memory-only".into(),
        }
    );
    gate.store(true, Ordering::SeqCst);
    wait_state(&jobs, &key, JobState::Finished);
}

fn flush_now(jobs: &OcrJobs, key: &Path) {
    super::worker::flush_final_index(&jobs.shared, key);
}
