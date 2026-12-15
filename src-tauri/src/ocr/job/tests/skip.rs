//! The OCR job rechecks a skip marker under its write lock before recording Done.

use super::*;

#[test]
fn a_skip_marker_present_at_the_write_is_honored() {
    let book = TestBook::new("skip-recheck", 2);
    let gate = Arc::new(AtomicBool::new(false));
    let mut fake = FakeEngine::new("fake 1", Ok(sample_page("late")));
    fake.hold = Some(Arc::clone(&gate));
    fake.hold_page = Some(0);
    let (fake, _events, jobs) = recording(fake, 1);
    jobs.start(&book.0, false).unwrap();
    wait_until("page 0 in flight", || {
        (fake.calls() == vec![0]).then_some(())
    });
    std::fs::create_dir_all(book.ocr_dir()).unwrap();
    let page = serde_json::json!({
        "schema": 1,
        "layers": {
            "curator": {
                "format": "curator-v1",
                "updatedAt": "2026-12-14T00:00:00Z",
                "skipped": true
            }
        }
    });
    std::fs::write(book.page(0), serde_json::to_string(&page).unwrap()).unwrap();
    gate.store(true, Ordering::SeqCst);
    let done = wait_state(&jobs, &book.key(), JobState::Finished);
    assert_eq!(done.pages[&0], Entry::Skipped);
    assert_eq!(done.summary.done, 1, "page 1 still completes");
    let PageRead::Valid(written) = read_page(&book.page(0)).unwrap() else {
        panic!("the page file is valid");
    };
    assert!(
        ocr_layer(&written).is_none(),
        "the OCR result was discarded"
    );
}

#[test]
fn a_skipped_false_marker_at_write_still_records_the_ocr() {
    let book = TestBook::new("unskip-recheck", 1);
    let gate = Arc::new(AtomicBool::new(false));
    let mut fake = FakeEngine::new("fake 1", Ok(sample_page("fresh")));
    fake.hold = Some(Arc::clone(&gate));
    fake.hold_page = Some(0);
    let (fake, _events, jobs) = recording(fake, 1);
    jobs.start(&book.0, false).unwrap();
    wait_until("page 0 in flight", || {
        (fake.calls() == vec![0]).then_some(())
    });
    std::fs::create_dir_all(book.ocr_dir()).unwrap();
    let page = serde_json::json!({
        "schema": 1,
        "layers": {
            "curator": {
                "format": "curator-v1",
                "updatedAt": "2026-12-14T00:00:00Z",
                "skipped": false
            }
        }
    });
    std::fs::write(book.page(0), serde_json::to_string(&page).unwrap()).unwrap();
    gate.store(true, Ordering::SeqCst);
    let done = wait_state(&jobs, &book.key(), JobState::Finished);
    assert!(matches!(done.pages[&0], Entry::Done { .. }));
    let PageRead::Valid(written) = read_page(&book.page(0)).unwrap() else {
        panic!("the page file is valid");
    };
    assert!(
        ocr_layer(&written).is_some(),
        "skipped false does not discard OCR"
    );
    assert_eq!(
        written["layers"]["curator"]["skipped"],
        serde_json::json!(false),
        "the curator layer is preserved"
    );
}
