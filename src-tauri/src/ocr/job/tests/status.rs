//! The no-job status query and its races with a local start.

use super::*;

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
