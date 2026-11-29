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

mod events;
mod job;
mod status;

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
        let _release = ReleaseOnDrop(Arc::clone(&gate));
        let query = scope.spawn(|| book_status(&book.0, &jobs));
        gate.wait_entered();
        jobs.start(&book.0).unwrap();
        gate.release();
        query.join().unwrap().unwrap()
    });
    wait_state(&jobs, &book.key(), JobState::Finished);
    status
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

fn flush_now(jobs: &OcrJobs, key: &Path) {
    super::worker::flush_final_index(&jobs.shared, key);
}
