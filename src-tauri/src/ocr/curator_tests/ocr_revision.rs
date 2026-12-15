//! OCR-layer revision conflicts: a re-OCR during editing must conflict, not remap boxes.

use super::*;

/// Replace `layers.ocr` with a fresh run's layer, keeping every other layer as written.
fn re_ocr(book: &Book, run_id: &str, bbox: [f64; 4]) {
    let mut page: Value =
        serde_json::from_str(&std::fs::read_to_string(book.page()).unwrap()).unwrap();
    let layer = OcrLayer {
        engine: ENGINE.into(),
        generated_at: "2026-12-15T00:00:00Z".into(),
        run_id: run_id.into(),
        image_sha256: SHA_A.into(),
        text: "one".into(),
        lines: vec![line(bbox, vec![word("one", bbox)])],
    };
    page["layers"]["ocr"] = serde_json::to_value(&layer).unwrap();
    write_json(&book.page(), &page).unwrap();
}

#[test]
fn re_ocr_during_editing_conflicts_instead_of_remapping_boxes() {
    let book = Book::new("reocr-conflict");
    book.write_ocr(vec![line(
        [0.1, 0.1, 0.2, 0.1],
        vec![word("one", [0.1, 0.1, 0.2, 0.1])],
    )]);
    let stale_draft = save_req_ocr(&book, "", "c1", vec![vec![("one", Some(vec![[0, 0]]))]]);
    let old_token = stale_draft.ocr_revision.clone().unwrap();
    re_ocr(&book, "run-2", [0.5, 0.5, 0.2, 0.1]);
    assert_ne!(ocr_token(&book), old_token);
    let stale = save_curator_text(&book.page(), &stale_draft);
    assert!(
        matches!(stale, Err(CuratorError::Conflict { .. })),
        "a draft saved against a replaced OCR layer must conflict, not remap boxes"
    );
    let unnamed = save_req(
        CuratorSourceBase::Ocr,
        "",
        "c2",
        vec![vec![("one", Some(vec![[0, 0]]))]],
    );
    let unnamed_result = save_curator_text(&book.page(), &unnamed);
    assert!(
        matches!(unnamed_result, Err(CuratorError::Conflict { .. })),
        "a save that does not name the OCR layer it drafted from must conflict"
    );
    let redraft = save_req_ocr(&book, "", "c3", vec![vec![("one", Some(vec![[0, 0]]))]]);
    let saved = save_curator_text(&book.page(), &redraft).unwrap();
    assert_eq!(
        saved.layer.lines.as_ref().unwrap()[0].words[0].bbox,
        Some([0.5, 0.5, 0.2, 0.1]),
        "a redraft against the replacement OCR layer uses its boxes"
    );
    re_ocr(&book, "run-3", [0.2, 0.2, 0.2, 0.1]);
    let retry = save_curator_text(&book.page(), &redraft).unwrap();
    assert_eq!(
        retry.revision, saved.revision,
        "an idempotent retry still succeeds after a later re-OCR"
    );
}
