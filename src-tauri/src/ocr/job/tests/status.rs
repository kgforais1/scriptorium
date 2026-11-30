//! The no-job status query and its races with a local start.

use super::*;

#[test]
fn book_status_is_idle_then_finished_and_reports_the_pages() {
    let book = TestBook::new("status", 2);
    let (_fake, _events, jobs) = recording(FakeEngine::new("fake 1", Ok(sample_page("ok"))), 1);
    let idle = book_status(&book.0, &jobs).unwrap();
    assert_eq!(idle.state, JobState::Idle);
    assert_eq!(idle.summary.pending, 2);
    jobs.start(&book.0, false).unwrap();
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
    jobs.start(&book.0, false).unwrap();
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
fn hold_unavailable_does_not_replace_a_running_job() {
    let book = TestBook::new("status-race-unavailable", 1);
    let gate = Arc::new(AtomicBool::new(false));
    let mut fake = FakeEngine::new("fake 1", Ok(sample_page("ok")));
    fake.hold = Some(Arc::clone(&gate));
    let (fake, _events, jobs) = recording(fake, 1);
    jobs.start(&book.0, false).unwrap();
    wait_until("the first call", || {
        (!fake.calls().is_empty()).then_some(())
    });
    let status = jobs.hold_unavailable(&book.key(), "late locate failure".into());
    assert_eq!(status.state, JobState::Running);
    gate.store(true, Ordering::SeqCst);
    wait_state(&jobs, &book.key(), JobState::Finished);
}

#[test]
fn rebuilt_status_does_not_replace_a_running_job() {
    let book = TestBook::new("status-race-rebuilt", 1);
    let gate = Arc::new(AtomicBool::new(false));
    let mut fake = FakeEngine::new("fake 1", Ok(sample_page("ok")));
    fake.hold = Some(Arc::clone(&gate));
    let (fake, _events, jobs) = recording(fake, 1);
    jobs.start(&book.0, false).unwrap();
    wait_until("the first call", || {
        (!fake.calls().is_empty()).then_some(())
    });
    let status = jobs.rebuilt_status(&book.key(), JobState::Idle, BTreeMap::new(), 0);
    assert_eq!(status.state, JobState::Running);
    gate.store(true, Ordering::SeqCst);
    wait_state(&jobs, &book.key(), JobState::Finished);
}

#[test]
fn book_status_reports_busy_while_another_handle_holds_the_lock() {
    let book = TestBook::new("busy-status", 1);
    std::fs::create_dir_all(book.ocr_dir()).unwrap();
    let _held = lock_dir(&book.ocr_dir(), JOB_LOCK).unwrap();
    let (_fake, _events, jobs) = recording(FakeEngine::new("fake 1", Ok(sample_page("ok"))), 1);
    let status = book_status(&book.0, &jobs).unwrap();
    assert_eq!(status.state, JobState::Busy);
    assert_eq!(status.seq, 0);
    assert!(status.reason.is_none());
    assert!(status.pages.is_empty());
    assert_eq!(status.summary, Summary::default());
}

#[test]
fn book_status_busy_does_not_load_the_book() {
    let book = TestBook::new("busy-no-load", 1);
    std::fs::create_dir_all(book.ocr_dir()).unwrap();
    let held = lock_dir(&book.ocr_dir(), JOB_LOCK).unwrap();
    std::fs::remove_file(book.0.join("meta.json")).unwrap();
    let (_fake, _events, jobs) = recording(FakeEngine::new("fake 1", Ok(sample_page("ok"))), 1);
    let status = book_status(&book.0, &jobs).unwrap();
    assert_eq!(status.state, JobState::Busy);
    drop(held);
    let error = book_status(&book.0, &jobs).unwrap_err();
    assert!(
        matches!(error, BookError::InvalidPackage { .. }),
        "{error:?}"
    );
}

#[test]
fn start_reports_busy_without_writing() {
    let book = TestBook::new("busy-start", 1);
    std::fs::create_dir_all(book.ocr_dir()).unwrap();
    let _held = lock_dir(&book.ocr_dir(), JOB_LOCK).unwrap();
    let (fake, _events, jobs) = recording(FakeEngine::new("fake 1", Ok(sample_page("ok"))), 1);
    let status = jobs.start(&book.0, false).unwrap();
    assert_eq!(status.state, JobState::Busy);
    assert!(fake.calls().is_empty());
    assert!(!book.page(0).exists());
    assert!(!book.ocr_dir().join("index.json").exists());
}

#[test]
fn a_start_holds_the_lock_until_finish() {
    let book = TestBook::new("start-lock", 1);
    let gate = Arc::new(AtomicBool::new(false));
    let mut fake = FakeEngine::new("fake 1", Ok(sample_page("ok")));
    fake.hold = Some(Arc::clone(&gate));
    let (fake, _events, jobs) = recording(fake, 1);
    jobs.start(&book.0, false).unwrap();
    wait_until("the first call", || {
        (!fake.calls().is_empty()).then_some(())
    });
    assert!(matches!(
        try_lock_dir(&book.ocr_dir(), JOB_LOCK).unwrap(),
        TryLock::Held
    ));
    gate.store(true, Ordering::SeqCst);
    wait_state(&jobs, &book.key(), JobState::Finished);
    assert!(matches!(
        try_lock_dir(&book.ocr_dir(), JOB_LOCK).unwrap(),
        TryLock::Acquired(_)
    ));
}

#[test]
fn an_unavailable_job_releases_the_lock() {
    let book = TestBook::new("unavailable-lock", 1);
    let mut fake = FakeEngine::new("fake 1", Ok(sample_page("ok")));
    fake.precheck = Err(BookError::OcrUnavailable {
        reason: "no engine".into(),
    });
    let (_fake, _events, jobs) = recording(fake, 1);
    jobs.start(&book.0, false).unwrap();
    wait_state(&jobs, &book.key(), JobState::Unavailable);
    assert!(matches!(
        try_lock_dir(&book.ocr_dir(), JOB_LOCK).unwrap(),
        TryLock::Acquired(_)
    ));
}

#[test]
fn book_status_does_not_create_the_ocr_folder() {
    let book = TestBook::new("status-no-create", 1);
    let (_fake, _events, jobs) = recording(FakeEngine::new("fake 1", Ok(sample_page("ok"))), 1);
    let status = book_status(&book.0, &jobs).unwrap();
    assert_eq!(status.state, JobState::Idle);
    assert!(!book.ocr_dir().exists());
}

#[cfg(unix)]
#[test]
fn book_status_reads_a_read_only_ocr_folder() {
    use std::os::unix::fs::PermissionsExt;
    let book = TestBook::new("status-read-only", 1);
    std::fs::create_dir_all(book.ocr_dir()).unwrap();
    let layer = OcrLayer::new(
        &sample_page("old"),
        &EngineId("fake 1".into()),
        "r1",
        &book.sha(0),
    );
    write_ocr_layer(&book.page(0), &layer).unwrap();
    std::fs::set_permissions(book.ocr_dir(), std::fs::Permissions::from_mode(0o500)).unwrap();
    let (_fake, _events, jobs) = recording(FakeEngine::new("fake 1", Ok(sample_page("ok"))), 1);
    let status = book_status(&book.0, &jobs).unwrap();
    assert_eq!(status.state, JobState::Finished);
    assert_eq!(
        status.pages[&0],
        Entry::Done {
            image_sha256: book.sha(0),
            run_id: "r1".into(),
        }
    );
}

#[cfg(unix)]
#[test]
fn book_status_does_not_hide_an_unreadable_existing_lock() {
    use std::os::unix::fs::PermissionsExt;
    // Root bypasses file permissions, so the probe would succeed and the scenario vanish.
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let book = TestBook::new("status-lock-unreadable", 1);
    std::fs::create_dir_all(book.ocr_dir()).unwrap();
    let lock_path = book.ocr_dir().join(JOB_LOCK);
    let held = lock_dir(&book.ocr_dir(), JOB_LOCK).unwrap();
    std::fs::set_permissions(&lock_path, std::fs::Permissions::from_mode(0o000)).unwrap();
    let (_fake, _events, jobs) = recording(FakeEngine::new("fake 1", Ok(sample_page("ok"))), 1);
    let result = book_status(&book.0, &jobs);
    std::fs::set_permissions(&lock_path, std::fs::Permissions::from_mode(0o600)).unwrap();
    drop(held);
    assert!(
        matches!(result, Err(BookError::PermissionDenied { .. })),
        "{result:?}"
    );
}
