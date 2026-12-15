//! Regression tests from the PR #122 review: lightweight reads, OCR-layer revision
//! conflicts, and invalid UTF-8 repair, all end to end through the text commands.

use super::*;
use serde_json::json;

/// Write a valid v1 page holding one current `ocr` layer and nothing else.
fn write_valid_page_with_ocr(book: &TextBook, run_id: &str, image_sha256: &str, text: &str) {
    let layer = OcrLayer {
        engine: ENGINE.into(),
        generated_at: "2026-12-15T00:00:00Z".into(),
        run_id: run_id.into(),
        image_sha256: image_sha256.into(),
        text: text.into(),
        lines: vec![StoredLine {
            bbox: [0.1, 0.1, 0.5, 0.1],
            words: vec![StoredWord {
                text: text.into(),
                bbox: [0.1, 0.1, 0.5, 0.1],
                conf: 0.9,
            }],
        }],
    };
    let page = json!({
        "schema": 1,
        "layers": { "ocr": serde_json::to_value(&layer).unwrap() }
    });
    std::fs::write(book.page(0), serde_json::to_string(&page).unwrap()).unwrap();
}

#[test]
fn read_uses_lightweight_meta_and_keeps_the_page_range_check() {
    let book = TextBook::new("light-read", 2);
    // A corrupted page image fails the full checksum sweep, but the read-only panel polls
    // every 2 seconds and must not re-hash whole books to show one page's text.
    std::fs::write(book.0.join("pages/0000.png"), "corrupted bytes").unwrap();
    let read = read_text_core(&book.0, 1).unwrap();
    assert_eq!(read.page, 1);
    assert_eq!(read_text_core(&book.0, 2).unwrap_err().kind, "Invalid");
    let jobs = test_jobs();
    let err = save_text_core(
        &jobs,
        &book.0,
        1,
        &save_req(CuratorSourceBase::None, "", "c1", vec![vec![("a", None)]]),
    )
    .unwrap_err();
    assert_eq!(
        err.kind, "ChecksumMismatch",
        "writes still fully verify the book"
    );
}

#[test]
fn ocr_based_save_conflicts_when_the_ocr_layer_changes() {
    let book = TextBook::new("ocr-revision", 2);
    let sha = meta_sha(&book, 0);
    write_valid_page_with_ocr(&book, "run-1", &sha, "one");
    let view = read_text_core(&book.0, 0).unwrap();
    assert!(view.ocr_revision.starts_with("ocr:"));
    let mut req = save_req(
        CuratorSourceBase::Ocr,
        &view.base_revision,
        "c1",
        vec![vec![("one", Some(vec![[0, 0]]))]],
    );
    req.ocr_revision = Some(view.ocr_revision.clone());
    // A re-OCR replaces the layer while the curator revision stays empty.
    write_valid_page_with_ocr(&book, "run-2", &sha, "won");
    assert_eq!(
        save_text_core(&test_jobs(), &book.0, 0, &req)
            .unwrap_err()
            .kind,
        "Conflict"
    );
    let unnamed = save_req(
        CuratorSourceBase::Ocr,
        "",
        "c2",
        vec![vec![("one", Some(vec![[0, 0]]))]],
    );
    assert_eq!(
        save_text_core(&test_jobs(), &book.0, 0, &unnamed)
            .unwrap_err()
            .kind,
        "Conflict",
        "a save that does not name the OCR layer it drafted from conflicts"
    );
    let fresh = read_text_core(&book.0, 0).unwrap();
    let mut redraft = save_req(
        CuratorSourceBase::Ocr,
        &fresh.base_revision,
        "c3",
        vec![vec![("won", Some(vec![[0, 0]]))]],
    );
    redraft.ocr_revision = Some(fresh.ocr_revision.clone());
    let saved = save_text_core(&test_jobs(), &book.0, 0, &redraft).unwrap();
    assert_eq!(saved.view.published_text.as_deref(), Some("won"));
}

#[test]
fn invalid_utf8_page_shows_invalid_reason_and_repairs_from_raw_bytes() {
    let book = TextBook::new("utf8-repair", 2);
    let raw: &[u8] = b"{\"schema\": 1, \"layers\": {\"curator\": \"\xff\xfe broken\"}";
    std::fs::write(book.page(0), raw).unwrap();
    assert!(matches!(
        read_page(&book.page(0)).unwrap(),
        PageRead::Invalid(_)
    ));
    let read = read_text_core(&book.0, 0).unwrap();
    assert!(read
        .invalid_reason
        .as_deref()
        .is_some_and(|reason| reason.contains("UTF-8")));
    assert!(read.base_revision.starts_with("invalid:"));
    let jobs = test_jobs();
    let repaired = repair_text_core(&jobs, &book.0, 0, &read.base_revision, "r1").unwrap();
    assert!(repaired.view.invalid_reason.is_none());
    assert!(repaired.view.curator.is_some());
    let backup = repaired
        .view
        .curator
        .as_ref()
        .and_then(|layer| layer.repair.as_ref())
        .map(|repair| repair.backup.clone())
        .unwrap();
    assert_eq!(std::fs::read(book.0.join(backup)).unwrap(), raw);
    assert!(matches!(
        read_page(&book.page(0)).unwrap(),
        PageRead::Valid(_)
    ));
}
