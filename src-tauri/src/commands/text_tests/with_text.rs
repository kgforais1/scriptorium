//! `withText` accounting: the cached count is recounted from the page files, so a repaired page
//! and a retried save each contribute exactly one text-bearing page.

use super::*;
use crate::ocr::engine::EngineId;
use crate::ocr::store::rebuild_index;

/// Write an index whose cached `withText` was taken for a state the page has since left.
fn write_cached_status(book: &TextBook, page: usize, entry: Entry, with_text: usize) {
    let mut pages = BTreeMap::new();
    pages.insert(0, Entry::Pending);
    pages.insert(1, Entry::Pending);
    pages.insert(page, entry);
    write_index(&book.0, &OcrIndex::new(ENGINE, pages, with_text)).unwrap();
}

#[test]
fn repair_recounts_with_text_so_a_salvaged_page_counts_once() {
    let book = TextBook::new("with-text-repair", 2);
    let sha = meta_sha(&book, 0);
    write_invalid_page_with_ocr(&book, ENGINE, &sha);
    // A sibling field was damaged, so the page is invalid, but the cached count still includes
    // the text-bearing page from before the damage.
    write_cached_status(
        &book,
        0,
        Entry::Failed {
            error: "invalid page file".into(),
            failed_at: "2026-12-14T00:00:00Z".into(),
            after_run_id: None,
        },
        1,
    );
    let jobs = test_jobs();
    let read = read_text_core(&book.0, 0).unwrap();
    assert!(read.invalid_reason.is_some());
    let repaired = repair_text_core(&jobs, &book.0, 0, &read.base_revision, "r1").unwrap();
    assert_eq!(
        repaired.view.published_text.as_deref(),
        Some("old"),
        "the OCR text is salvaged"
    );
    let index = read_index(&book.0).unwrap();
    assert_eq!(
        index.summary.with_text, 1,
        "the one repaired page contributes once, not twice"
    );
    assert_eq!(index.summary.pages, 2);
}

#[test]
fn with_text_recovers_on_a_retry_after_the_index_write_failed() {
    let book = TextBook::new("with-text-retry", 2);
    write_status(&book, 0, Entry::Pending);
    let jobs = test_jobs();
    let req = save_req(
        CuratorSourceBase::None,
        "",
        "c1",
        vec![vec![("hello", None)]],
    );
    let saved = save_text_core(&jobs, &book.0, 0, &req).unwrap();
    assert_eq!(read_index(&book.0).unwrap().summary.with_text, 1);
    // The page write landed but the index write failed, leaving the pre-save cache. The user
    // retries the same change id, which the store answers idempotently.
    write_status(&book, 0, Entry::Pending);
    assert_eq!(read_index(&book.0).unwrap().summary.with_text, 0);
    let retry = save_text_core(&jobs, &book.0, 0, &req).unwrap();
    assert_eq!(retry.view.base_revision, saved.view.base_revision);
    assert_eq!(
        read_index(&book.0).unwrap().summary.with_text,
        1,
        "the retry applies the count change the failed index write lost"
    );
}

#[test]
fn with_text_agrees_with_a_full_rebuild_after_a_mutation() {
    let book = TextBook::new("with-text-rebuild", 2);
    write_status(&book, 0, Entry::Pending);
    let jobs = test_jobs();
    let saved = save_text_core(
        &jobs,
        &book.0,
        1,
        &save_req(
            CuratorSourceBase::None,
            "",
            "c1",
            vec![vec![("pagetwo", None)]],
        ),
    )
    .unwrap();
    assert_eq!(saved.view.published_text.as_deref(), Some("pagetwo"));
    let index = read_index(&book.0).unwrap();
    let rebuilt = rebuild_index(&book.0, &meta_of(&book), &EngineId(ENGINE.into())).unwrap();
    assert_eq!(index.summary.with_text, rebuilt.summary.with_text);
    assert_eq!(index.summary.with_text, 1);
}

/// The book's `meta.json`, for a recount or rebuild.
fn meta_of(book: &TextBook) -> BookMeta {
    serde_json::from_str(&std::fs::read_to_string(book.0.join("meta.json")).unwrap()).unwrap()
}
