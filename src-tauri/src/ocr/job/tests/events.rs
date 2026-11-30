//! Event ordering, throttling, and the one-sender-per-book guarantee.

use super::*;

#[test]
fn a_progress_event_and_the_status_agree_on_counts_and_seq() {
    let book = TestBook::new("snapshot", 3);
    let gate = Arc::new(AtomicBool::new(false));
    let mut fake = FakeEngine::new("fake 1", Ok(sample_page("ok")));
    fake.hold = Some(Arc::clone(&gate));
    fake.hold_page = Some(1);
    fake.delay = Some(Duration::from_millis(300));
    let (_fake, events, jobs) = recording(fake, 1);
    jobs.start(&book.0, false).unwrap();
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
    jobs.start(&book.0, false).unwrap();
    wait_until("the first finished event", || {
        entered.load(Ordering::SeqCst).then_some(())
    });

    let second = std::thread::scope(|scope| {
        let started = scope.spawn(|| jobs.start(&book.0, false));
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
    // `finish` updates the registry before its event reaches the sink, so wait for the
    // delivered event, not the state.
    let events = wait_until("the second finished event", || {
        let seen = seen.lock().unwrap();
        (seen
            .iter()
            .filter(
                |event| matches!(event, OcrEvent::State(state) if state.state == JobState::Finished),
            )
            .count()
            >= 2)
            .then(|| seen.clone())
    });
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
fn the_final_progress_tick_survives_a_racing_finish() {
    for round in 0..10 {
        let book = TestBook::new(&format!("final-tick-{round}"), 3);
        let (_fake, events, jobs) = recording(FakeEngine::new("fake 1", Ok(sample_page("ok"))), 2);
        jobs.start(&book.0, false).unwrap();
        // Wait for the event itself, not just the registry state: the state changes before
        // the sender has necessarily drained the outbox.
        let seen = wait_until("the finished event", || {
            let seen = events.lock().unwrap();
            seen.iter()
                .any(|event| matches!(event, OcrEvent::State(state) if state.state == JobState::Finished))
                .then(|| seen.clone())
        });
        let last_progress = seen
            .iter()
            .rposition(|event| matches!(event, OcrEvent::Progress(_)))
            .expect("a progress event");
        let finished = seen
            .iter()
            .rposition(|event| matches!(event, OcrEvent::State(state) if state.state == JobState::Finished))
            .expect("a finished event");
        assert!(
            last_progress < finished,
            "round {round}: the last progress followed finished"
        );
        let OcrEvent::Progress(progress) = &seen[last_progress] else {
            unreachable!()
        };
        assert_eq!(
            (progress.done, progress.failed, progress.total),
            (3, 0, 3),
            "round {round}: the final counts were lost"
        );
        let mut previous = None;
        for event in &seen {
            if let OcrEvent::Progress(progress) = event {
                let counts = (progress.done, progress.failed, progress.total);
                assert_ne!(
                    previous,
                    Some(counts),
                    "round {round}: duplicate progress counts {counts:?}"
                );
                previous = Some(counts);
            }
        }
    }
}
