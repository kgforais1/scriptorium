//! The reviewed mark is bound to the identity of the published transcript: a later OCR run
//! replacing that transcript clears it, while curator text that keeps supplying the published
//! text keeps it.

use super::*;
use serde_json::{json, Value};

/// Write a page with one `ocr` layer and the given curator layer JSON.
fn write_reviewed_page(
    book: &TextBook,
    generated_at: &str,
    run_id: &str,
    text: &str,
    curator: Value,
) {
    let sha = meta_sha(book, 0);
    let layer = OcrLayer {
        engine: ENGINE.into(),
        generated_at: generated_at.into(),
        run_id: run_id.into(),
        image_sha256: sha,
        text: text.into(),
        lines: Vec::new(),
    };
    let page = json!({
        "schema": 1,
        "layers": {
            "ocr": serde_json::to_value(&layer).unwrap(),
            "curator": curator,
        }
    });
    std::fs::write(book.page(0), serde_json::to_string(&page).unwrap()).unwrap();
}

/// A metadata-only curator layer that marked the page reviewed.
fn reviewed_marker(updated_at: &str, reviewed_at: &str) -> Value {
    json!({
        "format": "curator-v1",
        "updatedAt": updated_at,
        "reviewed": true,
        "reviewedAt": reviewed_at,
        "lastChangeId": "c-review",
    })
}

/// Write a page's `ocr` layer, replacing only that layer like a real OCR run does.
fn write_ocr_page(book: &TextBook, generated_at: &str, run_id: &str, text: &str) {
    let sha = meta_sha(book, 0);
    let layer = OcrLayer {
        engine: ENGINE.into(),
        generated_at: generated_at.into(),
        run_id: run_id.into(),
        image_sha256: sha,
        text: text.into(),
        lines: Vec::new(),
    };
    crate::ocr::store::write_ocr_layer(&book.page(0), &layer).unwrap();
}

#[test]
fn a_later_ocr_run_clears_the_reviewed_mark_on_an_ocr_only_page() {
    let book = TextBook::new("reviewed-ocr-replace", 2);
    let marker = reviewed_marker("2026-12-14T01:00:00Z", "2026-12-14T01:00:00Z");
    write_reviewed_page(
        &book,
        "2026-12-14T00:00:00Z",
        "run-1",
        "old text",
        marker.clone(),
    );
    let before = read_text_core(&book.0, 0).unwrap();
    assert_eq!(before.published_text.as_deref(), Some("old text"));
    assert!(
        before.curator.as_ref().is_some_and(|layer| layer.reviewed),
        "the mark covers the transcript that was reviewed"
    );
    // Recognise text again replaces the transcript the mark was bound to.
    write_reviewed_page(&book, "2026-12-14T02:00:00Z", "run-2", "new text", marker);
    let after = read_text_core(&book.0, 0).unwrap();
    assert_eq!(after.published_text.as_deref(), Some("new text"));
    let layer = after.curator.expect("the metadata-only layer is kept");
    assert!(
        !layer.reviewed,
        "replacement OCR text is not the text the curator reviewed"
    );
    assert_eq!(
        layer.reviewed_at.as_deref(),
        Some("2026-12-14T01:00:00Z"),
        "the stored mark is not rewritten by OCR"
    );
}

#[test]
fn curator_text_keeps_the_reviewed_mark_when_ocr_replaces_its_layer() {
    let book = TextBook::new("reviewed-curator-text", 2);
    let marker = json!({
        "format": "curator-v1",
        "updatedAt": "2026-12-14T01:00:00Z",
        "text": "checked",
        "reviewed": true,
        "reviewedAt": "2026-12-14T01:00:00Z",
        "lastChangeId": "c-review",
    });
    write_reviewed_page(&book, "2026-12-14T00:00:00Z", "run-1", "old text", marker);
    let before = read_text_core(&book.0, 0).unwrap();
    assert_eq!(before.published_text.as_deref(), Some("checked"));
    assert!(before.curator.as_ref().is_some_and(|layer| layer.reviewed));
    // A re-OCR writes a newer layer, but the curator text still wins published text.
    write_reviewed_page(
        &book,
        "2026-12-14T02:00:00Z",
        "run-2",
        "replaced text",
        json!({
            "format": "curator-v1",
            "updatedAt": "2026-12-14T01:00:00Z",
            "text": "checked",
            "reviewed": true,
            "reviewedAt": "2026-12-14T01:00:00Z",
            "lastChangeId": "c-review",
        }),
    );
    let after = read_text_core(&book.0, 0).unwrap();
    assert_eq!(after.published_text.as_deref(), Some("checked"));
    assert!(
        after.curator.as_ref().is_some_and(|layer| layer.reviewed),
        "the reviewed curator text is still the published text"
    );
}

#[test]
fn an_ocr_only_page_reviewed_after_the_last_run_keeps_the_mark() {
    let book = TextBook::new("reviewed-ocr-current", 2);
    let marker = reviewed_marker("2026-12-14T03:00:00Z", "2026-12-14T03:00:00Z");
    write_reviewed_page(&book, "2026-12-14T02:00:00Z", "run-2", "old text", marker);
    let read = read_text_core(&book.0, 0).unwrap();
    assert!(
        read.curator.as_ref().is_some_and(|layer| layer.reviewed),
        "no OCR run has replaced the transcript since the review"
    );
}

#[test]
fn a_transcript_stamped_ahead_of_the_local_clock_reads_as_reviewed() {
    let book = TextBook::new("reviewed-clock-skew", 2);
    // A valid package whose OCR stamp is ahead of the local clock.
    write_ocr_page(&book, "2026-12-16T00:00:00Z", "run-1", "old text");
    let review = set_curator_reviewed(&book.page(0), true, &mutation("", "c1")).unwrap();
    assert_eq!(
        review.layer.reviewed_run_id.as_deref(),
        Some("run-1"),
        "the mark records the transcript identity it covers"
    );
    let stored: Value =
        serde_json::from_str(&std::fs::read_to_string(book.page(0)).unwrap()).unwrap();
    assert_eq!(
        stored["layers"]["curator"]["reviewedRunId"],
        json!("run-1"),
        "the identity is stored on the curator layer"
    );
    let read = read_text_core(&book.0, 0).unwrap();
    assert_eq!(read.published_text.as_deref(), Some("old text"));
    assert!(
        read.curator.as_ref().is_some_and(|layer| layer.reviewed),
        "the mark covers the transcript that was reviewed, whatever the clocks say"
    );
}

#[test]
fn the_same_transcript_rewritten_keeps_the_reviewed_mark() {
    let book = TextBook::new("reviewed-same-run", 2);
    write_ocr_page(&book, "2026-12-16T00:00:00Z", "run-1", "old text");
    set_curator_reviewed(&book.page(0), true, &mutation("", "c1")).unwrap();
    // The identical run rewrites its own layer (a later stamp, same transcript): the mark stands.
    write_ocr_page(&book, "2026-12-17T00:00:00Z", "run-1", "old text");
    let read = read_text_core(&book.0, 0).unwrap();
    assert!(
        read.curator.as_ref().is_some_and(|layer| layer.reviewed),
        "the recorded identity still matches the published transcript"
    );
}

#[test]
fn a_replacement_run_clears_the_reviewed_mark_it_recorded() {
    let book = TextBook::new("reviewed-run-replace", 2);
    write_ocr_page(&book, "2026-12-16T00:00:00Z", "run-1", "old text");
    set_curator_reviewed(&book.page(0), true, &mutation("", "c1")).unwrap();
    // A new run replaces the transcript the mark was set on.
    write_ocr_page(&book, "2026-12-17T00:00:00Z", "run-2", "new text");
    let read = read_text_core(&book.0, 0).unwrap();
    assert_eq!(read.published_text.as_deref(), Some("new text"));
    assert!(
        !read.curator.as_ref().is_some_and(|layer| layer.reviewed),
        "replacement OCR text is not the text the curator reviewed"
    );
    // The stored mark is not rewritten by OCR.
    let stored: Value =
        serde_json::from_str(&std::fs::read_to_string(book.page(0)).unwrap()).unwrap();
    assert_eq!(stored["layers"]["curator"]["reviewed"], json!(true));
    assert_eq!(
        stored["layers"]["curator"]["reviewedRunId"],
        json!("run-1"),
        "the recorded identity is left as it was"
    );
}
