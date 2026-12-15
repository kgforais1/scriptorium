//! The reviewed mark is bound to the identity of the published transcript: a later OCR run
//! replacing that transcript clears it, while curator text that keeps supplying the published
//! text keeps it.

use super::*;
use serde_json::json;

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
