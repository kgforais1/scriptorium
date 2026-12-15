//! Text command tests: locking, index withText/status, skip migration, repair, and import.

use super::*;
use crate::book_format::{BookMeta, PageEntry, StorageMode};
use crate::library::sha256_file;
use crate::library::sweep::{try_lock_dir, TryLock, JOB_LOCK};
use crate::library::BookError;
use crate::ocr::curator::{invalid_revision, CuratorSourceBase};
use crate::ocr::engine::{StoredLine, StoredWord};
use crate::ocr::job::{EngineFactory, EventSink, JobState, OcrJobs};
use crate::ocr::store::{page_path, read_index, write_index, Entry, OcrIndex, OcrLayer, PageRead};
use serde_json::json;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const ENGINE: &str = "fake 1";

struct TextBook(PathBuf);

impl TextBook {
    fn new(name: &str, pages: usize) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "scriptorium-text-cmd-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("pages")).unwrap();
        let smoke = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/ocr/smoke.png");
        let bytes = std::fs::read(smoke).unwrap();
        let mut meta = BookMeta::sample();
        meta.id = "text-test-book".into();
        meta.pages.clear();
        for index in 0..pages {
            let file = format!("pages/{index:04}.png");
            let path = dir.join(&file);
            std::fs::write(&path, &bytes).unwrap();
            let (sha256, byte_size) = sha256_file(&path).unwrap();
            meta.pages.push(PageEntry {
                index: index as u32,
                file,
                width: 900,
                height: 160,
                byte_size,
                sha256,
                page_label: None,
                storage: StorageMode::Copied,
                source: None,
            });
        }
        std::fs::write(dir.join("meta.json"), serde_json::to_string(&meta).unwrap()).unwrap();
        std::fs::create_dir_all(dir.join("ocr")).unwrap();
        Self(dir)
    }

    fn page(&self, index: usize) -> PathBuf {
        crate::ocr::store::page_path(&self.0, index, 2)
    }

    fn ocr_dir(&self) -> PathBuf {
        self.0.join("ocr")
    }
}

impl Drop for TextBook {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn test_jobs() -> OcrJobs {
    let factory: EngineFactory = Box::new(|| {
        Err(BookError::OcrUnavailable {
            reason: "test".into(),
        })
    });
    let sink: EventSink = Arc::new(|_| {});
    OcrJobs::with_workers(factory, sink, 1)
}

type Lines<'a> = Vec<Vec<(&'a str, Option<Vec<[usize; 2]>>)>>;

fn save_req(
    source: CuratorSourceBase,
    base: &str,
    change: &str,
    lines: Lines<'_>,
) -> CuratorSaveRequest {
    CuratorSaveRequest {
        source_base: source,
        base_revision: base.into(),
        change_id: change.into(),
        lines: lines
            .into_iter()
            .map(|words| CuratorSaveLine {
                words: words
                    .into_iter()
                    .map(|(text, source)| CuratorSaveWord {
                        text: text.into(),
                        source,
                    })
                    .collect(),
            })
            .collect(),
        note: None,
    }
}

fn mutation(base: &str, change: &str) -> CuratorMutation {
    CuratorMutation {
        base_revision: base.into(),
        change_id: change.into(),
    }
}

fn write_status(book: &TextBook, page: usize, entry: Entry) {
    let mut pages = BTreeMap::new();
    pages.insert(0, Entry::Pending);
    pages.insert(1, Entry::Pending);
    pages.insert(page, entry);
    write_index(&book.0, &OcrIndex::new(ENGINE, pages, 0)).unwrap();
}

fn meta_sha(book: &TextBook, page: usize) -> String {
    let meta: BookMeta =
        serde_json::from_str(&std::fs::read_to_string(book.0.join("meta.json")).unwrap()).unwrap();
    meta.pages[page].sha256.clone()
}

fn write_invalid_page_with_ocr(book: &TextBook, engine: &str, image_sha256: &str) {
    let layer = OcrLayer {
        engine: engine.into(),
        generated_at: "2026-12-14T00:00:00Z".into(),
        run_id: "run-old".into(),
        image_sha256: image_sha256.into(),
        text: "old".into(),
        lines: vec![StoredLine {
            bbox: [0.1, 0.1, 0.5, 0.1],
            words: vec![StoredWord {
                text: "old".into(),
                bbox: [0.1, 0.1, 0.5, 0.1],
                conf: 0.5,
            }],
        }],
    };
    let page = json!({
        "schema": 1,
        "layers": {
            "ocr": serde_json::to_value(&layer).unwrap(),
            "pdf": { "text": "" }
        }
    });
    std::fs::write(book.page(0), serde_json::to_string(&page).unwrap()).unwrap();
}

#[test]
fn save_reads_and_updates_the_index() {
    let book = TextBook::new("save", 2);
    write_status(&book, 0, Entry::Pending);
    let jobs = test_jobs();
    let req = save_req(
        CuratorSourceBase::None,
        "",
        "c1",
        vec![vec![("hello", None)]],
    );
    let saved = save_text_core(&jobs, &book.0, 0, &req).unwrap();
    assert_eq!(saved.view.published_text.as_deref(), Some("hello"));
    assert_eq!(
        saved.view.curator.as_ref().unwrap().text.as_deref(),
        Some("hello")
    );
    assert_eq!(saved.view.curator.as_ref().unwrap().lines.len(), 1);
    assert_eq!(saved.event.revision, saved.view.base_revision);
    assert!(saved.event.page_revision.starts_with("page:"));
    let index = read_index(&book.0).unwrap();
    assert_eq!(index.summary.with_text, 1);
    assert_eq!(index.pages[&0], Entry::Pending);

    let read = read_text_core(&book.0, 0).unwrap();
    assert_eq!(read.published_text.as_deref(), Some("hello"));
    assert_eq!(read.base_revision, saved.view.base_revision);
    let retry = save_text_core(&jobs, &book.0, 0, &req).unwrap();
    assert_eq!(retry.view.base_revision, saved.view.base_revision);
    let conflict = save_text_core(
        &jobs,
        &book.0,
        0,
        &save_req(
            CuratorSourceBase::None,
            "",
            "c2",
            vec![vec![("other", None)]],
        ),
    );
    assert_eq!(conflict.unwrap_err().kind, "Conflict");
    assert_eq!(
        read_text_core(&book.0, 0)
            .unwrap()
            .published_text
            .as_deref(),
        Some("hello")
    );
    assert_eq!(read_text_core(&book.0, 99).unwrap_err().kind, "Invalid");
}

#[test]
fn save_is_busy_while_the_job_lock_is_held() {
    let book = TextBook::new("busy", 2);
    let jobs = test_jobs();
    let held = match try_lock_dir(&book.ocr_dir(), JOB_LOCK).unwrap() {
        TryLock::Acquired(file) => file,
        _ => panic!("expected the lock"),
    };
    let err = save_text_core(
        &jobs,
        &book.0,
        0,
        &save_req(
            CuratorSourceBase::None,
            "",
            "c1",
            vec![vec![("hello", None)]],
        ),
    )
    .unwrap_err();
    assert_eq!(err.kind, "Busy");
    assert!(err.status.is_some(), "Busy carries the current status");
    assert!(!book.page(0).exists());
    let skip_err = skipped_text_core(&jobs, &book.0, 0, true, &mutation("", "skip"));
    assert_eq!(skip_err.unwrap_err().kind, "Busy");
    drop(held);
    assert!(save_text_core(
        &jobs,
        &book.0,
        0,
        &save_req(
            CuratorSourceBase::None,
            "",
            "c2",
            vec![vec![("hello", None)]],
        ),
    )
    .is_ok());
}

#[test]
fn job_start_is_busy_while_an_editor_holds_the_lock() {
    let book = TextBook::new("start-busy", 2);
    let jobs = test_jobs();
    let held = match try_lock_dir(&book.ocr_dir(), JOB_LOCK).unwrap() {
        TryLock::Acquired(file) => file,
        _ => panic!("expected the lock"),
    };
    let status = jobs.start(&book.0, false).unwrap();
    assert_eq!(status.state, JobState::Busy);
    drop(held);
}

#[test]
fn skip_migrates_from_legacy_and_unskip_updates_status() {
    let book = TextBook::new("skip", 2);
    let page = json!({
        "schema": 1,
        "layers": { "curator": { "text": "Old" } }
    });
    std::fs::write(book.page(0), serde_json::to_string(&page).unwrap()).unwrap();
    write_status(&book, 0, Entry::Skipped);
    let jobs = test_jobs();
    let before = read_text_core(&book.0, 0).unwrap();
    assert!(before.base_revision.starts_with("legacy:"));
    assert!(before.curator.as_ref().unwrap().legacy);
    let saved = save_text_core(
        &jobs,
        &book.0,
        0,
        &save_req(
            CuratorSourceBase::Curator,
            &before.base_revision,
            "c1",
            vec![vec![("Old", Some(vec![[0, 0]]))]],
        ),
    )
    .unwrap();
    assert_eq!(saved.view.curator.as_ref().unwrap().skipped, Some(true));
    let index = read_index(&book.0).unwrap();
    assert_eq!(index.pages[&0], Entry::Skipped);
    let unskipped = skipped_text_core(
        &jobs,
        &book.0,
        0,
        false,
        &mutation(&saved.view.base_revision, "c2"),
    )
    .unwrap();
    assert_eq!(
        unskipped.view.curator.as_ref().unwrap().skipped,
        Some(false)
    );
    let index = read_index(&book.0).unwrap();
    assert_eq!(index.pages[&0], Entry::Pending);
    assert_eq!(index.summary.skipped, 0);
    let skipped = skipped_text_core(
        &jobs,
        &book.0,
        0,
        true,
        &mutation(&unskipped.view.base_revision, "c3"),
    )
    .unwrap();
    assert_eq!(skipped.view.curator.as_ref().unwrap().skipped, Some(true));
    assert_eq!(read_index(&book.0).unwrap().pages[&0], Entry::Skipped);
}

#[test]
fn repair_clears_the_cached_failure() {
    let book = TextBook::new("repair", 2);
    std::fs::write(book.page(0), "not json").unwrap();
    write_status(
        &book,
        0,
        Entry::Failed {
            error: "invalid page file".into(),
            failed_at: "2026-12-14T00:00:00Z".into(),
            after_run_id: None,
        },
    );
    let read = read_text_core(&book.0, 0).unwrap();
    assert!(read.invalid_reason.is_some());
    assert!(read.base_revision.starts_with("invalid:"));
    assert!(read.page_revision.starts_with("page:"));
    let jobs = test_jobs();
    let repaired = repair_text_core(&jobs, &book.0, 0, &read.base_revision, "r1").unwrap();
    assert!(repaired.view.invalid_reason.is_none());
    assert!(repaired.view.curator.is_some());
    let index = read_index(&book.0).unwrap();
    assert_eq!(index.pages[&0], Entry::Pending);
    let backups = std::fs::read_dir(book.ocr_dir().join("repair-backups"))
        .unwrap()
        .count();
    assert_eq!(backups, 1);
    let retry = repair_text_core(&jobs, &book.0, 0, &read.base_revision, "r1").unwrap();
    assert_eq!(retry.view.base_revision, repaired.view.base_revision);
    let stale = repair_text_core(&jobs, &book.0, 0, &read.base_revision, "r2");
    assert_eq!(stale.unwrap_err().kind, "Conflict");
    assert_eq!(read_text_core(&book.0, 0).unwrap().invalid_reason, None);
    assert!(matches!(
        read_page(&book.page(0)).unwrap(),
        PageRead::Valid(_)
    ));
}

#[test]
fn import_normalizes_and_rejects_bad_input() {
    let book = TextBook::new("import", 2);
    let jobs = test_jobs();
    let file = book.0.join("import.txt");
    std::fs::write(&file, "Hello world\r\n\r\nNext").unwrap();
    let imported = import_text_core(&jobs, &book.0, 0, &file, "", "c1", None).unwrap();
    assert_eq!(
        imported.view.published_text.as_deref(),
        Some("Hello world\n\nNext")
    );
    let curator = imported.view.curator.unwrap();
    assert_eq!(curator.lines.len(), 3);
    assert_eq!(curator.lines[0].words[1].text, "world");
    assert_eq!(curator.lines[0].words[0].bbox, None);
    assert!(curator.lines[1].words.is_empty());

    std::fs::write(&file, "x".repeat(1_048_577)).unwrap();
    assert_eq!(
        import_text_core(&jobs, &book.0, 0, &file, "", "c2", None)
            .unwrap_err()
            .kind,
        "Invalid"
    );
    std::fs::write(&file, [0xff, 0xfe]).unwrap();
    assert_eq!(
        import_text_core(&jobs, &book.0, 0, &file, "", "c3", None)
            .unwrap_err()
            .kind,
        "Invalid"
    );
    std::fs::write(&file, "   \n").unwrap();
    assert_eq!(
        import_text_core(&jobs, &book.0, 0, &file, "", "c4", None)
            .unwrap_err()
            .kind,
        "Invalid"
    );
    std::fs::write(&file, "valid text").unwrap();
    std::fs::write(book.page(1), "not json").unwrap();
    assert_eq!(
        import_text_core(&jobs, &book.0, 1, &file, "", "c5", None)
            .unwrap_err()
            .kind,
        "RepairRequired"
    );
    let _ = invalid_revision(&book.page(1));
}

#[test]
fn repair_salvaged_current_ocr_is_done() {
    let book = TextBook::new("repair-current-ocr", 2);
    let sha = meta_sha(&book, 0);
    write_invalid_page_with_ocr(&book, ENGINE, &sha);
    write_status(
        &book,
        0,
        Entry::Failed {
            error: "invalid page file".into(),
            failed_at: "2026-12-14T00:00:00Z".into(),
            after_run_id: None,
        },
    );
    let jobs = test_jobs();
    let read = read_text_core(&book.0, 0).unwrap();
    let repaired = repair_text_core(&jobs, &book.0, 0, &read.base_revision, "r1").unwrap();
    assert_eq!(repaired.view.published_text.as_deref(), Some("old"));
    assert!(repaired.view.ocr.is_some(), "the valid OCR layer is kept");
    let index = read_index(&book.0).unwrap();
    assert_eq!(
        index.pages[&0],
        Entry::Done {
            image_sha256: sha,
            run_id: "run-old".into()
        }
    );
    assert_eq!(index.summary.done, 1);
    assert_eq!(index.summary.with_text, 1);
}

#[test]
fn repair_salvaged_stale_ocr_is_pending() {
    let book = TextBook::new("repair-stale-ocr", 2);
    write_invalid_page_with_ocr(&book, ENGINE, &"b".repeat(64));
    write_status(
        &book,
        0,
        Entry::Failed {
            error: "invalid page file".into(),
            failed_at: "2026-12-14T00:00:00Z".into(),
            after_run_id: None,
        },
    );
    let jobs = test_jobs();
    let read = read_text_core(&book.0, 0).unwrap();
    let repaired = repair_text_core(&jobs, &book.0, 0, &read.base_revision, "r1").unwrap();
    assert!(repaired.view.ocr.is_some());
    let index = read_index(&book.0).unwrap();
    assert_eq!(index.pages[&0], Entry::Pending);
    assert_eq!(
        index.summary.pending, 2,
        "repaired page plus the other pending page"
    );
    assert_eq!(index.summary.done, 0);
}

#[test]
fn repair_legacy_skip_with_current_ocr_stays_skipped_until_unskip() {
    let book = TextBook::new("repair-skip-ocr", 2);
    let sha = meta_sha(&book, 0);
    write_invalid_page_with_ocr(&book, ENGINE, &sha);
    write_status(&book, 0, Entry::Skipped);
    let jobs = test_jobs();
    let read = read_text_core(&book.0, 0).unwrap();
    let repaired = repair_text_core(&jobs, &book.0, 0, &read.base_revision, "r1").unwrap();
    assert_eq!(repaired.view.curator.as_ref().unwrap().skipped, Some(true));
    let index = read_index(&book.0).unwrap();
    assert_eq!(index.pages[&0], Entry::Skipped);
    assert_eq!(index.summary.skipped, 1);
    let unskipped = skipped_text_core(
        &jobs,
        &book.0,
        0,
        false,
        &mutation(&repaired.view.base_revision, "c2"),
    )
    .unwrap();
    assert_eq!(
        unskipped.view.curator.as_ref().unwrap().skipped,
        Some(false)
    );
    let index = read_index(&book.0).unwrap();
    assert_eq!(
        index.pages[&0],
        Entry::Done {
            image_sha256: sha,
            run_id: "run-old".into()
        }
    );
    assert_eq!(index.summary.skipped, 0);
    assert_eq!(index.summary.done, 1);
}

#[test]
fn with_text_tracks_add_change_remove_reviewed_and_restore() {
    let book = TextBook::new("with-text", 2);
    write_status(&book, 0, Entry::Pending);
    let jobs = test_jobs();
    let one = save_text_core(
        &jobs,
        &book.0,
        0,
        &save_req(CuratorSourceBase::None, "", "c1", vec![vec![("one", None)]]),
    )
    .unwrap();
    assert_eq!(read_index(&book.0).unwrap().summary.with_text, 1);
    let two = save_text_core(
        &jobs,
        &book.0,
        0,
        &save_req(
            CuratorSourceBase::None,
            &one.view.base_revision,
            "c2",
            vec![vec![("two", None)]],
        ),
    )
    .unwrap();
    assert_eq!(read_index(&book.0).unwrap().summary.with_text, 1);
    let reviewed = reviewed_text_core(
        &jobs,
        &book.0,
        0,
        true,
        &mutation(&two.view.base_revision, "c3"),
    )
    .unwrap();
    assert!(reviewed.view.curator.as_ref().unwrap().reviewed);
    assert_eq!(read_index(&book.0).unwrap().summary.with_text, 1);
    let restored = restore_text_core(
        &jobs,
        &book.0,
        0,
        &CuratorRestoreRequest {
            base_revision: reviewed.view.base_revision.clone(),
            change_id: "c4".into(),
            history_index: 0,
            note: None,
        },
    )
    .unwrap();
    assert_eq!(restored.view.published_text.as_deref(), Some("one"));
    assert!(!restored.view.curator.as_ref().unwrap().reviewed);
    assert_eq!(read_index(&book.0).unwrap().summary.with_text, 1);
    let empty = save_text_core(
        &jobs,
        &book.0,
        0,
        &save_req(
            CuratorSourceBase::None,
            &restored.view.base_revision,
            "c5",
            vec![vec![]],
        ),
    )
    .unwrap();
    assert_eq!(empty.view.published_text, None);
    assert!(
        empty.view.curator.is_some(),
        "a metadata-only layer remains"
    );
    assert_eq!(read_index(&book.0).unwrap().summary.with_text, 0);
    let _ = page_path(&book.0, 0, 2);
}

#[test]
fn legacy_skip_migrates_on_reviewed_save() {
    let book = TextBook::new("skip-reviewed", 2);
    let page = json!({
        "schema": 1,
        "layers": { "curator": { "text": "Old" } }
    });
    std::fs::write(book.page(0), serde_json::to_string(&page).unwrap()).unwrap();
    write_status(&book, 0, Entry::Skipped);
    let jobs = test_jobs();
    let before = read_text_core(&book.0, 0).unwrap();
    let reviewed = reviewed_text_core(
        &jobs,
        &book.0,
        0,
        true,
        &mutation(&before.base_revision, "c1"),
    )
    .unwrap();
    assert_eq!(reviewed.view.curator.as_ref().unwrap().skipped, Some(true));
    assert_eq!(reviewed.view.published_text.as_deref(), Some("Old"));
    assert_eq!(read_index(&book.0).unwrap().pages[&0], Entry::Skipped);
}
