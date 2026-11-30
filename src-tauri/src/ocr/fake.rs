//! A test engine that returns scripted results, so most tests need no engine binary.

use super::engine::{EngineId, Lang, OcrEngine, OcrError, PageOcr};
use crate::library::BookError;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Returns a scripted result for every image, after the same checks a real engine makes.
///
/// `result` answers every page unless `results` names one by page index. `wait_for_stop`
/// holds a call until the stop flag is set, so a cancel test has a page in flight. `hold`
/// is a test-controlled gate: the call spins until the flag is true. `delay` slows a call
/// down without changing its result.
pub struct FakeEngine {
    /// The id it reports.
    pub id: String,
    /// What a page returns when `results` has no entry for it.
    pub result: Result<PageOcr, OcrError>,
    /// A result per page index, used instead of `result` when present.
    pub results: Option<Vec<Result<PageOcr, OcrError>>>,
    /// Wait until the stop flag is set before answering. The answer is then `Cancelled`.
    pub wait_for_stop: bool,
    /// Wait until this flag is true before answering, or until the deadline passes.
    pub hold: Option<Arc<AtomicBool>>,
    /// Restrict `hold` to this page index; `None` holds every page.
    pub hold_page: Option<u32>,
    /// Spin until this flag is true, ignoring the stop flag and deadline (shutdown tests).
    pub ignore_stop_gate: Option<Arc<AtomicBool>>,
    /// Sleep this long before answering.
    pub delay: Option<Duration>,
    /// The page index of each call, in call order.
    pub calls: Mutex<Vec<u32>>,
    /// What the job's pre-check returns.
    pub precheck: Result<(), BookError>,
    /// Calls running now.
    pub active: AtomicUsize,
    /// The most calls that ran at once.
    pub max_active: AtomicUsize,
}

impl FakeEngine {
    /// A fake that answers every page with `result`.
    pub fn new(id: impl Into<String>, result: Result<PageOcr, OcrError>) -> Self {
        Self {
            id: id.into(),
            result,
            results: None,
            wait_for_stop: false,
            hold: None,
            hold_page: None,
            ignore_stop_gate: None,
            delay: None,
            calls: Mutex::new(Vec::new()),
            precheck: Ok(()),
            active: AtomicUsize::new(0),
            max_active: AtomicUsize::new(0),
        }
    }

    /// The page indices it has been asked for, in call order.
    pub fn calls(&self) -> Vec<u32> {
        self.calls.lock().unwrap().clone()
    }

    /// The page index in an engine-input PNG's name (`page-0003.png`), if it has one.
    fn page_index(image: &Path) -> u32 {
        image
            .file_stem()
            .and_then(|stem| stem.to_str())
            .and_then(|stem| stem.rsplit('-').next())
            .and_then(|digits| digits.parse().ok())
            .unwrap_or(0)
    }

    /// Wait for `stop` or `hold`, and report which ended the wait.
    fn wait(&self, page: u32, stop: &AtomicBool, deadline: Instant) -> Result<(), OcrError> {
        let held = self.hold_page.is_none_or(|only| only == page);
        loop {
            if stop.load(Ordering::Relaxed) {
                return Err(OcrError::Cancelled);
            }
            if Instant::now() >= deadline {
                return Err(OcrError::Timeout);
            }
            match &self.hold {
                Some(hold) if held && !hold.load(Ordering::Relaxed) => {}
                _ => return Ok(()),
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Enter and leave one call, keeping the concurrency peak.
    fn enter(&self) {
        let now = self.active.fetch_add(1, Ordering::SeqCst) + 1;
        self.max_active.fetch_max(now, Ordering::SeqCst);
    }

    fn leave(&self) {
        self.active.fetch_sub(1, Ordering::SeqCst);
    }
}

impl OcrEngine for FakeEngine {
    fn id(&self) -> EngineId {
        EngineId(self.id.clone())
    }

    fn precheck(&self, _langs: &[Lang]) -> Result<(), BookError> {
        self.precheck.clone()
    }

    fn recognize(
        &self,
        image: &Path,
        langs: &[Lang],
        stop: &AtomicBool,
        deadline: Instant,
    ) -> Result<PageOcr, OcrError> {
        Self::check_input(langs, stop, deadline)?;
        let page = Self::page_index(image);
        self.calls.lock().unwrap().push(page);
        self.enter();
        let waited = self.await_input(page, stop, deadline);
        self.leave();
        waited?;
        match &self.results {
            Some(results) => results
                .get(page as usize)
                .cloned()
                .unwrap_or_else(|| self.result.clone()),
            None => self.result.clone(),
        }
    }
}

impl FakeEngine {
    /// The checks every engine makes before reading a page.
    fn check_input(langs: &[Lang], stop: &AtomicBool, deadline: Instant) -> Result<(), OcrError> {
        if langs.is_empty() {
            return Err(OcrError::NoLanguage);
        }
        if stop.load(Ordering::Relaxed) {
            return Err(OcrError::Cancelled);
        }
        if Instant::now() >= deadline {
            return Err(OcrError::Timeout);
        }
        Ok(())
    }

    /// The optional delay, test gate, stop wait, and hold wait for one call.
    fn await_input(&self, page: u32, stop: &AtomicBool, deadline: Instant) -> Result<(), OcrError> {
        if let Some(delay) = self.delay {
            std::thread::sleep(delay);
        }
        if let Some(gate) = &self.ignore_stop_gate {
            while !gate.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        if self.wait_for_stop {
            return loop {
                if stop.load(Ordering::Relaxed) {
                    break Err(OcrError::Cancelled);
                }
                if Instant::now() >= deadline {
                    break Err(OcrError::Timeout);
                }
                std::thread::sleep(Duration::from_millis(10));
            };
        }
        self.wait(page, stop, deadline)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn checks_language_stop_and_deadline() {
        let page = PageOcr {
            width: 1,
            height: 1,
            lines: vec![],
        };
        let e = FakeEngine::new("fake 1", Ok(page.clone()));
        let later = Instant::now() + Duration::from_secs(60);
        let go = AtomicBool::new(false);
        let eng = [Lang("eng".into())];
        assert_eq!(e.id(), EngineId("fake 1".into()));
        assert_eq!(
            e.recognize(Path::new("x"), &[], &go, later),
            Err(OcrError::NoLanguage)
        );
        assert_eq!(
            e.recognize(Path::new("x"), &eng, &AtomicBool::new(true), later),
            Err(OcrError::Cancelled)
        );
        assert_eq!(
            e.recognize(Path::new("x"), &eng, &go, Instant::now()),
            Err(OcrError::Timeout)
        );
        assert_eq!(e.recognize(Path::new("x"), &eng, &go, later), Ok(page));
    }

    #[test]
    fn a_page_result_overrides_the_default() {
        let text = |word: &str| PageOcr {
            width: 1,
            height: 1,
            lines: vec![super::super::engine::Line {
                bbox: super::super::engine::PixelBox {
                    x: 0,
                    y: 0,
                    w: 1,
                    h: 1,
                },
                paragraph: 1,
                words: vec![super::super::engine::Word {
                    text: word.into(),
                    bbox: super::super::engine::PixelBox {
                        x: 0,
                        y: 0,
                        w: 1,
                        h: 1,
                    },
                    conf: 1.0,
                }],
            }],
        };
        let mut e = FakeEngine::new("fake", Ok(text("default")));
        e.results = Some(vec![Ok(text("page0")), Err(OcrError::Engine("no".into()))]);
        let stop = AtomicBool::new(false);
        let later = Instant::now() + Duration::from_secs(60);
        let call = |name: &str| e.recognize(Path::new(name), &[Lang("eng".into())], &stop, later);
        assert_eq!(
            call("page-0000.png").unwrap().lines[0].words[0].text,
            "page0"
        );
        assert_eq!(call("page-0001.png"), Err(OcrError::Engine("no".into())));
        assert_eq!(
            call("page-0002.png").unwrap().lines[0].words[0].text,
            "default"
        );
        assert_eq!(e.calls(), vec![0, 1, 2]);
    }
}
