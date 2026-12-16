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

/// Write a PDF-only page: the published text is the `pdf` layer's.
fn write_pdf_only_page(book: &TextBook, text: &str) {
    let page = json!({ "schema": 1, "layers": { "pdf": { "text": text } } });
    std::fs::write(book.page(0), serde_json::to_string(&page).unwrap()).unwrap();
}

/// Replace only a page's `pdf` layer, keeping every other layer as read.
fn write_pdf_page(book: &TextBook, text: &str) {
    let stored: Value =
        serde_json::from_str(&std::fs::read_to_string(book.page(0)).unwrap()).unwrap();
    let mut layers = stored["layers"].clone();
    layers["pdf"] = json!({ "text": text });
    let page = json!({ "schema": 1, "layers": layers });
    std::fs::write(book.page(0), serde_json::to_string(&page).unwrap()).unwrap();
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

#[test]
fn a_history_snapshot_records_the_effective_reviewed_state() {
    let book = TextBook::new("reviewed-history-effective", 2);
    write_status(&book, 0, Entry::Pending);
    // The mark was set on OCR run 1, which run 2 has since replaced: the page is no longer
    // effectively reviewed, while the stored flag stays as it was (OCR never rewrites curator).
    write_reviewed_page(
        &book,
        "2026-12-14T02:00:00Z",
        "run-2",
        "new text",
        json!({
            "format": "curator-v1",
            "updatedAt": "2026-12-14T01:00:00Z",
            "reviewed": true,
            "reviewedAt": "2026-12-14T01:00:00Z",
            "reviewedRunId": "run-1",
            "lastChangeId": "c-review",
        }),
    );
    let read = read_text_core(&book.0, 0).unwrap();
    assert!(
        !read.curator.as_ref().is_some_and(|layer| layer.reviewed),
        "the replacement run cleared the effective mark"
    );
    let jobs = test_jobs();
    let saved = save_text_core(
        &jobs,
        &book.0,
        0,
        &save_req(
            CuratorSourceBase::None,
            &read.base_revision,
            "c-edit",
            vec![vec![("edited", None)]],
        ),
    )
    .unwrap();
    let history = &saved.view.curator.as_ref().unwrap().history;
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].text, "", "the previous state had no text");
    assert_eq!(
        history[0].reviewed,
        Some(false),
        "the snapshot records the effective state, not the stale stored flag"
    );
}

#[test]
fn a_history_snapshot_preserves_an_explicit_unreviewed_flag() {
    let book = TextBook::new("reviewed-history-explicit-false", 2);
    write_status(&book, 0, Entry::Pending);
    // A layer that was explicitly stored as unreviewed snapshots as Some(false), not None.
    write_reviewed_page(
        &book,
        "2026-12-14T02:00:00Z",
        "run-2",
        "old text",
        json!({
            "format": "curator-v1",
            "updatedAt": "2026-12-14T01:00:00Z",
            "reviewed": false,
            "lastChangeId": "c-review",
        }),
    );
    let read = read_text_core(&book.0, 0).unwrap();
    assert!(
        !read.curator.as_ref().is_some_and(|layer| layer.reviewed),
        "the stored flag already reads as unreviewed"
    );
    let jobs = test_jobs();
    let saved = save_text_core(
        &jobs,
        &book.0,
        0,
        &save_req(
            CuratorSourceBase::None,
            &read.base_revision,
            "c-edit",
            vec![vec![("edited", None)]],
        ),
    )
    .unwrap();
    let history = &saved.view.curator.as_ref().unwrap().history;
    assert_eq!(history.len(), 1);
    assert_eq!(
        history[0].reviewed,
        Some(false),
        "an explicit unreviewed flag snapshots as Some(false), not None"
    );
}

#[test]
fn a_history_snapshot_keeps_a_reviewed_state_the_mark_still_covers() {
    let book = TextBook::new("reviewed-history-effective-kept", 2);
    write_status(&book, 0, Entry::Pending);
    // The mark was set on the OCR run the page still publishes.
    write_reviewed_page(
        &book,
        "2026-12-14T02:00:00Z",
        "run-2",
        "old text",
        json!({
            "format": "curator-v1",
            "updatedAt": "2026-12-14T03:00:00Z",
            "reviewed": true,
            "reviewedAt": "2026-12-14T03:00:00Z",
            "reviewedRunId": "run-2",
            "lastChangeId": "c-review",
        }),
    );
    let read = read_text_core(&book.0, 0).unwrap();
    assert!(
        read.curator.as_ref().is_some_and(|layer| layer.reviewed),
        "no OCR run has replaced the transcript since the review"
    );
    let jobs = test_jobs();
    let saved = save_text_core(
        &jobs,
        &book.0,
        0,
        &save_req(
            CuratorSourceBase::None,
            &read.base_revision,
            "c-edit",
            vec![vec![("edited", None)]],
        ),
    )
    .unwrap();
    let history = &saved.view.curator.as_ref().unwrap().history;
    assert_eq!(history.len(), 1);
    assert_eq!(
        history[0].reviewed,
        Some(true),
        "a mark that still covers the transcript stays reviewed in the snapshot"
    );
}

#[test]
fn a_first_ocr_run_clears_a_mark_on_reviewed_pdf_text() {
    let book = TextBook::new("reviewed-pdf-replace", 2);
    write_pdf_only_page(&book, "PDF text");
    let review = set_curator_reviewed(&book.page(0), true, &mutation("", "c1")).unwrap();
    assert!(
        review.layer.reviewed_pdf_sha256.is_some(),
        "the mark records the PDF text it covers"
    );
    assert_eq!(
        review.layer.reviewed_run_id, None,
        "no OCR run was recorded on a PDF-only page"
    );
    let before = read_text_core(&book.0, 0).unwrap();
    assert_eq!(before.published_text.as_deref(), Some("PDF text"));
    assert!(
        before.curator.as_ref().is_some_and(|layer| layer.reviewed),
        "the mark covers the PDF text that was reviewed"
    );
    // A first OCR run lands, stamped *before* the review (a clock that moved backward):
    // the new transcript still replaces the PDF text, so the mark falls.
    write_ocr_page(&book, "2026-12-13T00:00:00Z", "run-1", "new OCR text");
    let after = read_text_core(&book.0, 0).unwrap();
    assert_eq!(after.published_text.as_deref(), Some("new OCR text"));
    assert!(
        !after.curator.as_ref().is_some_and(|layer| layer.reviewed),
        "the OCR transcript is not the PDF text the curator reviewed"
    );
    // The stored mark is not rewritten by OCR.
    let stored: Value =
        serde_json::from_str(&std::fs::read_to_string(book.page(0)).unwrap()).unwrap();
    assert_eq!(stored["layers"]["curator"]["reviewed"], json!(true));
    assert_eq!(
        stored["layers"]["curator"]["reviewedPdfSha256"],
        json!(review.layer.reviewed_pdf_sha256),
        "the recorded identity is left as it was"
    );
}

#[test]
fn replaced_pdf_text_clears_the_mark_it_recorded() {
    let book = TextBook::new("reviewed-pdf-text-replace", 2);
    write_pdf_only_page(&book, "PDF text");
    set_curator_reviewed(&book.page(0), true, &mutation("", "c1")).unwrap();
    // The PDF text is replaced with different text and no OCR run: the reviewed transcript
    // is gone, so the mark falls.
    write_pdf_page(&book, "Different text");
    let after = read_text_core(&book.0, 0).unwrap();
    assert_eq!(after.published_text.as_deref(), Some("Different text"));
    assert!(
        !after.curator.as_ref().is_some_and(|layer| layer.reviewed),
        "the reviewed PDF text was replaced"
    );
}

#[test]
fn the_same_pdf_text_keeps_the_reviewed_mark() {
    let book = TextBook::new("reviewed-pdf-same", 2);
    write_pdf_only_page(&book, "PDF text");
    set_curator_reviewed(&book.page(0), true, &mutation("", "c1")).unwrap();
    // A re-ingest rewrites the byte-identical PDF text: the reviewed transcript is unchanged.
    write_pdf_page(&book, "PDF text");
    let after = read_text_core(&book.0, 0).unwrap();
    assert!(
        after.curator.as_ref().is_some_and(|layer| layer.reviewed),
        "the recorded identity still matches the published transcript"
    );
}

#[test]
fn a_mark_set_before_any_page_file_covers_the_empty_transcript() {
    let book = TextBook::new("reviewed-missing-page", 2);
    // No page file exists yet: the review still records an identity, the empty transcript,
    // matching what the same review on an existing metadata-only page would record.
    let review = set_curator_reviewed(&book.page(0), true, &mutation("", "c1")).unwrap();
    assert_eq!(
        review.layer.reviewed_pdf_sha256,
        Some(crate::library::sha256_bytes(&[])),
        "a missing page records the empty transcript like a metadata-only page does"
    );
    assert_eq!(review.layer.reviewed_run_id, None);
    let read = read_text_core(&book.0, 0).unwrap();
    assert!(
        read.curator.as_ref().is_some_and(|layer| layer.reviewed),
        "the empty page still publishes the reviewed transcript"
    );
    // PDF text appearing later is a new transcript, so the mark falls.
    write_pdf_page(&book, "PDF text");
    let after = read_text_core(&book.0, 0).unwrap();
    assert_eq!(after.published_text.as_deref(), Some("PDF text"));
    assert!(
        !after.curator.as_ref().is_some_and(|layer| layer.reviewed),
        "the recorded empty transcript was replaced"
    );
}

#[test]
fn a_removed_ocr_layer_clears_a_mark_recorded_against_its_run() {
    let book = TextBook::new("reviewed-ocr-removed", 2);
    write_ocr_page(&book, "2026-12-14T00:00:00Z", "run-1", "old text");
    set_curator_reviewed(&book.page(0), true, &mutation("", "c1")).unwrap();
    let before = read_text_core(&book.0, 0).unwrap();
    assert!(
        before.curator.as_ref().is_some_and(|layer| layer.reviewed),
        "the mark covers the OCR run it was set on"
    );
    // The OCR layer the mark names is removed while the curator layer is kept: the
    // transcript is gone, so a missing layer must not validate the mark.
    let stored: Value =
        serde_json::from_str(&std::fs::read_to_string(book.page(0)).unwrap()).unwrap();
    let mut layers = stored["layers"].clone();
    layers.as_object_mut().unwrap().remove("ocr");
    let page = json!({ "schema": 1, "layers": layers });
    std::fs::write(book.page(0), serde_json::to_string(&page).unwrap()).unwrap();
    let after = read_text_core(&book.0, 0).unwrap();
    assert!(
        !after.curator.as_ref().is_some_and(|layer| layer.reviewed),
        "no OCR layer means no recorded transcript to cover"
    );
    let stored: Value =
        serde_json::from_str(&std::fs::read_to_string(book.page(0)).unwrap()).unwrap();
    assert_eq!(
        stored["layers"]["curator"]["reviewed"],
        json!(true),
        "the stored mark itself is untouched"
    );
}
