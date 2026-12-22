//! Integration tests for the per-book search index: scanning, invalidation, budgets,
//! revisions, snippets, and the book cache.

use super::*;
use crate::book_format::{BookMeta, PageEntry, StorageMode};
use crate::ocr::published::PublishedSource;
use crate::ocr::search::{SearchIndexes, SearchMark, MAX_HITS};
use crate::ocr::store::page_path;
use serde_json::{json, Value};
use std::path::PathBuf;

const SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

/// A temporary book package with a meta and an `ocr/` folder, removed on drop.
struct TestBook {
    dir: PathBuf,
    pages: usize,
}

impl TestBook {
    fn new(name: &str, pages: usize) -> Self {
        let book = Self::without_ocr(name, pages);
        std::fs::create_dir_all(book.dir.join("ocr")).unwrap();
        book
    }

    fn without_ocr(name: &str, pages: usize) -> Self {
        let dir =
            std::env::temp_dir().join(format!("scriptorium-search-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let book = Self { dir, pages };
        book.write_meta(&book.meta());
        book
    }

    fn meta(&self) -> BookMeta {
        let mut meta = BookMeta::sample();
        meta.pages.clear();
        for index in 0..self.pages {
            meta.pages.push(PageEntry {
                index: index as u32,
                file: format!("pages/{index:04}.jpg"),
                width: 10,
                height: 10,
                byte_size: 1,
                sha256: SHA.into(),
                page_label: None,
                storage: StorageMode::Copied,
                source: None,
            });
        }
        meta
    }

    fn read_meta(&self) -> BookMeta {
        serde_json::from_str(&std::fs::read_to_string(self.dir.join("meta.json")).unwrap()).unwrap()
    }

    fn write_meta(&self, meta: &BookMeta) {
        std::fs::write(
            self.dir.join("meta.json"),
            serde_json::to_string(meta).unwrap(),
        )
        .unwrap();
    }

    /// Rewrite `meta.json` the way a reading-progress save does: no text-relevant change.
    fn rewrite_progress(&self) {
        let mut meta = self.read_meta();
        meta.last_read_page = 0;
        meta.updated_at = "2026-12-21T00:00:00Z".into();
        self.write_meta(&meta);
    }

    /// Swap two pages' image names: same count, different order.
    fn swap_pages(&self) {
        let mut meta = self.read_meta();
        let first = meta.pages[0].file.clone();
        meta.pages[0].file = meta.pages[1].file.clone();
        meta.pages[1].file = first;
        self.write_meta(&meta);
    }

    fn page_path(&self, page: usize) -> PathBuf {
        page_path(&self.dir, page, self.pages)
    }

    fn write_page(&self, page: usize, value: &Value) {
        std::fs::write(self.page_path(page), serde_json::to_vec(value).unwrap()).unwrap();
    }

    fn write_pdf_text(&self, page: usize, text: &str) {
        self.write_page(
            page,
            &json!({ "schema": 1, "layers": { "pdf": { "text": text } } }),
        );
    }

    fn write_ocr(&self, page: usize, lines: &[&[&str]], text: &str) {
        self.write_page(page, &ocr_page(lines, text));
    }
}

impl Drop for TestBook {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A valid v1 OCR page: one line per input slice, every word boxed.
fn ocr_page(lines: &[&[&str]], text: &str) -> Value {
    let lines: Vec<Value> = lines
        .iter()
        .map(|words| {
            json!({
                "bbox": [0.0, 0.1, 1.0, 0.1],
                "words": words.iter().map(|word| json!({
                    "text": word,
                    "bbox": [0.0, 0.1, 0.4, 0.1],
                    "conf": 0.9
                })).collect::<Vec<_>>()
            })
        })
        .collect();
    json!({ "schema": 1, "layers": { "ocr": {
        "engine": "fake 1",
        "generatedAt": "2026-12-20T00:00:00Z",
        "runId": "run-1",
        "imageSha256": SHA,
        "text": text,
        "lines": lines
    } } })
}

fn search(indexes: &SearchIndexes, book: &TestBook, query: &str) -> SearchResponse {
    indexes.search(&book.dir, query).unwrap()
}

fn small_limits(chars: usize) -> Limits {
    Limits {
        chars,
        records: 1000,
        snippet_bytes: 1024 * 1024,
    }
}

#[test]
fn a_phrase_matches_across_a_line_break_with_a_mark_per_line() {
    let book = TestBook::new("line-break", 1);
    book.write_ocr(0, &[&["alpha"], &["beta"]], "alpha\nbeta");
    let indexes = SearchIndexes::new();
    let response = search(&indexes, &book, "alpha beta");
    assert_eq!(response.total, 1);
    assert_eq!(response.hits.len(), 1);
    let hit = &response.hits[0];
    assert_eq!(hit.matched, "alpha\nbeta", "the original separator is kept");
    assert_eq!(hit.marks.len(), 2, "one mark per touched line");
    assert_eq!(hit.marks[0].line, 0);
    assert_eq!(hit.marks[1].line, 1);
}

#[test]
fn a_phrase_matches_across_a_paragraph_break_and_keeps_its_separators() {
    let book = TestBook::new("paragraph", 1);
    book.write_pdf_text(0, "one two\n\nthree four");
    let indexes = SearchIndexes::new();
    let response = search(&indexes, &book, "two three");
    assert_eq!(response.total, 1);
    let hit = &response.hits[0];
    assert_eq!(hit.matched, "two\n\nthree");
    assert_eq!(hit.before, "one ");
    assert_eq!(hit.after, " four");
}

#[test]
fn only_changed_pages_are_read_again() {
    let book = TestBook::new("parses", 3);
    for page in 0..3 {
        book.write_pdf_text(page, "alpha");
    }
    let indexes = SearchIndexes::new();
    search(&indexes, &book, "alpha");
    assert_eq!(indexes.page_reads(&book.dir), 3);
    book.write_pdf_text(1, "beta");
    let response = search(&indexes, &book, "beta");
    assert_eq!(response.total, 1);
    assert_eq!(
        indexes.page_reads(&book.dir),
        4,
        "only page 1 was re-read; page 2 stayed cached"
    );
}

#[test]
fn a_progress_only_meta_rewrite_does_not_move_the_revision() {
    let book = TestBook::new("progress", 2);
    book.write_pdf_text(0, "alpha");
    book.write_pdf_text(1, "beta");
    let indexes = SearchIndexes::new();
    let baseline = search(&indexes, &book, "alpha").book_text_revision;
    book.rewrite_progress();
    assert_eq!(
        indexes.book_text_revision(&book.dir).unwrap(),
        baseline,
        "lastReadPage/updatedAt are not text"
    );
}

#[test]
fn a_cold_revision_is_stable_across_a_progress_only_rewrite() {
    let book = TestBook::new("cold-progress", 2);
    let indexes = SearchIndexes::new();
    let baseline = indexes.book_text_revision(&book.dir).unwrap();
    book.rewrite_progress();
    assert_eq!(indexes.book_text_revision(&book.dir).unwrap(), baseline);
}

#[test]
fn a_page_write_or_reorder_moves_the_revision() {
    let book = TestBook::new("revision", 3);
    for page in 0..3 {
        book.write_pdf_text(page, "alpha");
    }
    let indexes = SearchIndexes::new();
    let baseline = search(&indexes, &book, "alpha").book_text_revision;
    book.write_pdf_text(0, "bravo");
    let after_write = indexes.book_text_revision(&book.dir).unwrap();
    assert_ne!(after_write, baseline, "a page write moves the revision");
    book.swap_pages();
    assert_ne!(
        indexes.book_text_revision(&book.dir).unwrap(),
        after_write,
        "page order is text-relevant"
    );
}

#[test]
fn a_poll_that_sees_a_new_page_count_does_not_hide_the_reset_from_the_next_search() {
    let book = TestBook::new("poll-count", 1);
    book.write_pdf_text(0, "alpha");
    let indexes = SearchIndexes::new();
    assert_eq!(search(&indexes, &book, "alpha").indexed_pages, 1);
    let baseline = indexes.book_text_revision(&book.dir).unwrap();

    // A page is added, and only the poll sees the new meta before the next search.
    let mut meta = book.read_meta();
    let mut entry = meta.pages[0].clone();
    entry.index = 1;
    entry.file = "pages/0001.jpg".into();
    meta.pages.push(entry);
    book.write_meta(&meta);
    book.write_pdf_text(1, "bravo");
    assert_ne!(indexes.book_text_revision(&book.dir).unwrap(), baseline);

    // The search must apply the count change, not trust the poll's cached stamp.
    let response = search(&indexes, &book, "bravo");
    assert_eq!(response.indexed_pages, 2);
    assert_eq!(response.hits.len(), 1);
    assert_eq!(response.hits[0].page, 1);
}

#[test]
fn creating_ocr_moves_the_revision_and_an_ocrless_book_searches_empty() {
    let book = TestBook::without_ocr("ocr-created", 1);
    let indexes = SearchIndexes::new();
    let before = indexes.book_text_revision(&book.dir).unwrap();
    let response = search(&indexes, &book, "anything");
    assert_eq!(response.total, 0);
    assert_eq!(response.text_pages, 0);
    assert!(!response.index_truncated);
    std::fs::create_dir_all(book.dir.join("ocr")).unwrap();
    assert_ne!(
        indexes.book_text_revision(&book.dir).unwrap(),
        before,
        "the first cross-process OCR write moves the revision"
    );
}

#[test]
fn a_same_size_same_mtime_atomic_swap_is_noticed() {
    let book = TestBook::new("swap", 1);
    book.write_ocr(0, &[&["alpha"]], "alpha");
    let indexes = SearchIndexes::new();
    assert_eq!(search(&indexes, &book, "alpha").total, 1);
    let path = book.page_path(0);
    let old = std::fs::metadata(&path).unwrap();
    let replacement = serde_json::to_vec(&ocr_page(&[&["bravo"]], "bravo")).unwrap();
    assert_eq!(replacement.len() as u64, old.len());
    let temporary = book.dir.join("page.tmp");
    std::fs::write(&temporary, &replacement).unwrap();
    let file = std::fs::OpenOptions::new()
        .write(true)
        .open(&temporary)
        .unwrap();
    file.set_times(std::fs::FileTimes::new().set_modified(old.modified().unwrap()))
        .unwrap();
    std::fs::rename(&temporary, &path).unwrap();
    assert_eq!(search(&indexes, &book, "bravo").total, 1);
    assert_eq!(search(&indexes, &book, "alpha").total, 0);
}

#[test]
fn the_budget_stops_at_a_boundary_and_a_shrunk_boundary_is_indexed() {
    let book = TestBook::new("budget", 3);
    for page in 0..3 {
        book.write_pdf_text(page, "abcdefghij");
    }
    let indexes = SearchIndexes::with_limits(8, small_limits(12));
    let response = search(&indexes, &book, "abcdefghij");
    assert_eq!(response.indexed_pages, 1);
    assert!(response.index_truncated);
    assert_eq!(response.text_pages, 1);
    assert_eq!(response.total, 1);
    // Shrink the boundary page: the next query indexes it and stops at the one after.
    book.write_pdf_text(1, "x");
    let response = search(&indexes, &book, "x");
    assert_eq!(response.total, 1);
    assert_eq!(response.indexed_pages, 2);
    assert!(response.index_truncated);
}

#[test]
fn the_record_budget_stops_a_word_dense_page() {
    let book = TestBook::new("record-budget", 2);
    // Four single-char words on page 0, then a page that cannot fit the record budget.
    book.write_pdf_text(0, "a b c d");
    book.write_pdf_text(1, "e f g h");
    let indexes = SearchIndexes::with_limits(
        8,
        Limits {
            chars: 1000,
            records: 5,
            snippet_bytes: 1024,
        },
    );
    let response = search(&indexes, &book, "a");
    assert_eq!(response.total, 1);
    assert_eq!(response.indexed_pages, 1);
    assert!(response.index_truncated);
    // Page 1 alone has 4 records, which is over the remaining 1.
    assert_eq!(search(&indexes, &book, "e").total, 0);
}

#[test]
fn an_oversized_page_is_the_boundary_and_counts_unreadable() {
    let book = TestBook::new("too-large", 2);
    book.write_pdf_text(0, "alpha");
    let file = std::fs::File::create(book.page_path(1)).unwrap();
    file.set_len(crate::ocr::store::PAGE_READ_MAX_BYTES + 1)
        .unwrap();
    drop(file);
    let indexes = SearchIndexes::new();
    let response = search(&indexes, &book, "alpha");
    assert_eq!(response.total, 1);
    assert_eq!(response.indexed_pages, 1);
    assert!(response.index_truncated);
    assert_eq!(response.unreadable_pages, 1);
}

#[test]
fn a_reread_that_hits_the_expansion_limit_counts_the_page_once() {
    let book = TestBook::new("reread-limited", 2);
    book.write_pdf_text(0, "alpha");
    book.write_pdf_text(1, "bravo");
    let mut index = BookIndex::new(Limits::default());
    index.refresh(&book.dir).unwrap();
    // Page 1 changes after the refresh, so its snippet reread sees it first and rebuilds.
    book.write_pdf_text(1, &"\n".repeat(500_001));
    let response = index.search(&book.dir, "bravo", "bravo");
    assert_eq!(
        response.text_pages, 1,
        "page 0 only; the boundary is not a text page"
    );
    assert_eq!(response.unreadable_pages, 1, "the boundary page, once");
    assert!(response.index_truncated);
}

#[test]
fn a_page_too_large_to_expand_is_the_boundary_and_counts_unreadable() {
    let book = TestBook::new("too-expand", 2);
    book.write_pdf_text(0, "alpha");
    book.write_pdf_text(1, &"\n".repeat(500_001));
    let indexes = SearchIndexes::new();
    let response = search(&indexes, &book, "alpha");
    assert_eq!(response.total, 1);
    assert_eq!(response.indexed_pages, 1);
    assert!(response.index_truncated, "coverage is reported, not silent");
    assert_eq!(response.unreadable_pages, 1);
}

#[test]
fn invalid_pages_are_cached_and_not_read_again() {
    let book = TestBook::new("invalid", 2);
    book.write_page(
        0,
        &json!({ "schema": 1, "layers": { "pdf": { "text": "alpha" } } }),
    );
    std::fs::write(book.page_path(1), b"not json").unwrap();
    let indexes = SearchIndexes::new();
    let response = search(&indexes, &book, "alpha");
    assert_eq!(response.total, 1);
    assert_eq!(response.unreadable_pages, 1);
    assert_eq!(indexes.page_reads(&book.dir), 2);
    let response = search(&indexes, &book, "alpha");
    assert_eq!(response.unreadable_pages, 1);
    assert_eq!(
        indexes.page_reads(&book.dir),
        2,
        "an invalid file is cached by stamp"
    );
}

#[cfg(unix)]
#[test]
fn a_read_error_is_counted_and_retried() {
    use std::os::unix::fs::PermissionsExt;
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let book = TestBook::new("read-error", 2);
    book.write_pdf_text(0, "alpha");
    book.write_pdf_text(1, "beta");
    let path = book.page_path(1);
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
    let indexes = SearchIndexes::new();
    let response = search(&indexes, &book, "beta");
    assert_eq!(response.unreadable_pages, 1);
    assert_eq!(response.total, 0, "one page failed, the query is not fatal");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    let response = search(&indexes, &book, "beta");
    assert_eq!(response.total, 1, "the failed page is retried");
    assert_eq!(response.unreadable_pages, 0);
}

#[cfg(unix)]
#[test]
fn a_read_error_retry_that_overflows_the_budget_moves_the_boundary() {
    use std::os::unix::fs::PermissionsExt;
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let book = TestBook::new("retry-budget", 2);
    book.write_pdf_text(0, "abcde");
    book.write_pdf_text(1, "fghij");
    let path = book.page_path(0);
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
    let indexes = SearchIndexes::with_limits(8, small_limits(5));
    let response = search(&indexes, &book, "fghij");
    assert_eq!(response.total, 1, "page 1 indexed while page 0 failed");
    assert_eq!(response.indexed_pages, 2);
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    let response = search(&indexes, &book, "fghij");
    assert_eq!(
        response.total, 0,
        "the retried page used the budget, so page 1 is now the boundary"
    );
    assert_eq!(response.indexed_pages, 1);
    assert!(response.index_truncated);
}

#[test]
fn the_hit_cap_truncates_hits_but_not_the_total() {
    let book = TestBook::new("cap", 1);
    book.write_pdf_text(0, &"x ".repeat(600));
    let indexes = SearchIndexes::new();
    let response = search(&indexes, &book, "x");
    assert_eq!(response.total, 600);
    assert_eq!(response.hits.len(), MAX_HITS);
    assert!(response.truncated);
}

#[test]
fn a_wordless_curator_line_stays_searchable() {
    let book = TestBook::new("wordless", 1);
    book.write_page(
        0,
        &json!({ "schema": 1, "layers": { "curator": {
            "format": "curator-v1",
            "updatedAt": "2026-12-20T00:00:00Z",
            "text": "kept",
            "lines": [{ "text": "kept", "bbox": null, "words": [] }]
        } } }),
    );
    let indexes = SearchIndexes::new();
    let response = search(&indexes, &book, "kept");
    assert_eq!(response.total, 1);
    assert_eq!(response.hits[0].source, PublishedSource::Curator);
}

#[test]
fn a_pdf_hit_has_marks_but_no_word_boxes() {
    let book = TestBook::new("pdf", 1);
    book.write_pdf_text(0, "pdf words");
    let indexes = SearchIndexes::new();
    let response = search(&indexes, &book, "words");
    assert_eq!(response.total, 1);
    let hit = &response.hits[0];
    assert_eq!(hit.source, PublishedSource::Pdf);
    assert_eq!(
        hit.marks,
        [SearchMark {
            line: 0,
            word_start: 1,
            word_end: 1
        }]
    );
}

#[test]
fn the_book_map_evicts_the_least_recently_used_and_close_book_drops_one() {
    let indexes = SearchIndexes::with_limits(2, Limits::default());
    let books: Vec<TestBook> = (0..3)
        .map(|i| TestBook::new(&format!("evict-{i}"), 1))
        .collect();
    for book in &books {
        book.write_pdf_text(0, "alpha");
        search(&indexes, book, "alpha");
    }
    assert_eq!(indexes.cached_books(), 2);
    assert_eq!(
        indexes.page_reads(&books[0].dir),
        0,
        "the oldest book was evicted"
    );
    indexes.evict(&books[2].dir);
    assert_eq!(indexes.cached_books(), 1);
    // A search that was in flight when the book closed must not resurrect it.
    search(&indexes, &books[2], "alpha");
    assert_eq!(indexes.cached_books(), 1);
    // Reopening clears the tombstone, so the book indexes again.
    indexes.reopen(&books[2].dir);
    search(&indexes, &books[2], "alpha");
    assert_eq!(indexes.cached_books(), 2);
}

#[test]
fn a_snippet_read_that_sees_a_new_revision_rebuilds_the_entry() {
    let book = TestBook::new("reread", 1);
    book.write_pdf_text(0, "alpha");
    let mut index = BookIndex::new(Limits::default());
    index.refresh(&book.dir).unwrap();
    // The page changes after the index observed it, before the snippet read.
    book.write_pdf_text(0, "bravo");
    let mut slot = std::mem::replace(&mut index.pages[0], PageSlot::unscanned());
    let outcome = index.page_texts(&book.dir, 0, &mut slot);
    index.pages[0] = slot;
    assert!(matches!(outcome, PageTextsOutcome::Available(_)));
    let entry = match &index.pages[0].state {
        PageState::Indexed(entry) => entry,
        other => panic!("expected an indexed page, got {other:?}"),
    };
    assert_eq!(entry.match_ranges("bravo").count(), 1);
    assert_eq!(entry.match_ranges("alpha").count(), 0);
}

#[test]
fn rebuilding_an_early_page_keeps_the_prefix_budget() {
    let book = TestBook::new("rebuild-budget", 2);
    book.write_pdf_text(0, "alpha");
    book.write_pdf_text(1, "bravo");
    let mut index = BookIndex::new(small_limits(10));
    index.refresh(&book.dir).unwrap();
    assert_eq!(index.cutoff, Some(1), "both five-char pages fit");

    // Page 0 grows after the index observed it, before its snippet read.
    book.write_pdf_text(0, "alpha beta");
    let mut slot = std::mem::replace(&mut index.pages[0], PageSlot::unscanned());
    let outcome = index.page_texts(&book.dir, 0, &mut slot);
    index.pages[0] = slot;

    assert!(matches!(outcome, PageTextsOutcome::Available(_)));
    // Page 0 keeps the prefix's ten chars; page 1 is dropped to be rescanned in order.
    assert!(matches!(index.pages[0].state, PageState::Indexed(_)));
    assert!(matches!(index.pages[1].state, PageState::Unscanned));
    assert_eq!(index.used_chars, 10);

    // The next refresh resumes the dropped suffix, which no longer fits after page 0.
    index.refresh(&book.dir).unwrap();
    assert_eq!(index.cutoff, Some(0));
    assert_eq!(index.boundary, Some(1));
    assert!(index.truncated);
}

#[test]
fn evicted_books_have_no_revision_entry_and_a_cold_call_still_works() {
    let book = TestBook::new("cold", 1);
    book.write_pdf_text(0, "alpha");
    let indexes = SearchIndexes::with_limits(1, Limits::default());
    let cold = indexes.book_text_revision(&book.dir).unwrap();
    assert_eq!(indexes.cached_books(), 0, "a poll does not create an entry");
    search(&indexes, &book, "alpha");
    assert_eq!(indexes.cached_books(), 1);
    indexes.evict(&book.dir);
    assert_eq!(indexes.cached_books(), 0);
    assert_eq!(
        indexes.book_text_revision(&book.dir).unwrap(),
        cold,
        "after eviction the poll is cold again"
    );
}

#[test]
fn a_growing_early_page_takes_budget_before_a_cached_later_page() {
    let book = TestBook::new("prefix-priority", 2);
    book.write_pdf_text(0, "alpha");
    book.write_pdf_text(1, "bravo");
    let indexes = SearchIndexes::with_limits(8, small_limits(10));
    assert_eq!(search(&indexes, &book, "bravo").indexed_pages, 2);

    book.write_pdf_text(0, "alpha beta");
    let result = search(&indexes, &book, "beta");
    assert_eq!(result.hits.len(), 1);
    assert_eq!(result.hits[0].page, 0);
    assert_eq!(result.indexed_pages, 1);
    assert!(result.index_truncated);
}
