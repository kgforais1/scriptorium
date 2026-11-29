//! Job lifecycle tests: run, join, cancel, retries, and page failures.

use super::*;

#[test]
fn a_run_writes_every_page_and_finishes() {
    let book = TestBook::new("all", 3);
    let (fake, _events, jobs) = recording(FakeEngine::new("fake 1", Ok(sample_page("Once"))), 2);
    let started = jobs.start(&book.0).unwrap();
    assert_eq!(started.state, JobState::Running);
    assert_eq!(started.seq, 1, "the running event is the first");
    let done = wait_state(&jobs, &book.key(), JobState::Finished);
    assert_eq!(done.summary.done, 3);
    let mut calls = fake.calls();
    calls.sort();
    assert_eq!(calls, vec![0, 1, 2]);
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
    let gate = Arc::new(AtomicBool::new(false));
    let mut fake = FakeEngine::new("fake 1", Ok(sample_page("ok")));
    fake.hold = Some(Arc::clone(&gate));
    fake.hold_page = Some(0);
    let (fake, _events, jobs) = recording(fake, 2);
    jobs.start(&first.0).unwrap();
    jobs.start(&second.0).unwrap();
    // Both books block in page 0, so the overlap is a readiness handshake, not a delay.
    wait_until("two active pages", || {
        (fake.max_active.load(Ordering::SeqCst) >= 2).then_some(())
    });
    gate.store(true, Ordering::SeqCst);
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
    // The final tick is queued before `finished`, but its sink call can land after the
    // registry state, so wait for the delivered event.
    let progress = wait_until("the final progress tick", || {
        let progress = progress(&events);
        progress
            .iter()
            .any(|event| (event.done, event.failed, event.total) == (7, 1, 8))
            .then_some(progress)
    });
    assert!(
        progress.len() < 8,
        "a tick per page would not be throttled: {progress:?}"
    );
    let last = progress.last().unwrap();
    assert_eq!((last.done, last.failed, last.total), (7, 1, 8));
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
    let (fake, events, jobs) = recording(fake, 1);
    jobs.start(&book.0).unwrap();
    let ended = wait_state(&jobs, &book.key(), JobState::Unavailable);
    // `unavailable` publishes the state before its sender drains the outbox; wait for the
    // delivered event before inspecting the list.
    wait_until("the unavailable event", || {
        events
            .lock()
            .unwrap()
            .iter()
            .any(|event| matches!(event, OcrEvent::State(state) if state.state == JobState::Unavailable))
            .then_some(())
    });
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
    assert!(
        progress(&events).is_empty(),
        "a setup failure must not emit page counts"
    );
    let states = events
        .lock()
        .unwrap()
        .iter()
        .filter_map(|event| match event {
            OcrEvent::State(state) => Some(state.state),
            OcrEvent::Progress(_) => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(states, vec![JobState::Running, JobState::Unavailable]);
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
    let last = wait_until("the final progress tick", || {
        progress(&events)
            .into_iter()
            .find(|event| (event.done, event.failed, event.total) == (1, 0, 2))
    });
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
fn a_join_does_not_reread_the_book() {
    let book = TestBook::new("join-no-load", 1);
    let gate = Arc::new(AtomicBool::new(false));
    let mut fake = FakeEngine::new("fake 1", Ok(sample_page("ok")));
    fake.hold = Some(Arc::clone(&gate));
    let (fake, _events, jobs) = recording(fake, 1);
    jobs.start(&book.0).unwrap();
    wait_until("the first call", || {
        (!fake.calls().is_empty()).then_some(())
    });
    // A second start must join from the registry, not verify the book again.
    std::fs::write(book.0.join("meta.json"), "not json").unwrap();
    let joined = jobs.start(&book.0).unwrap();
    assert_eq!(joined.state, JobState::Running);
    gate.store(true, Ordering::SeqCst);
    wait_state(&jobs, &book.key(), JobState::Finished);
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
