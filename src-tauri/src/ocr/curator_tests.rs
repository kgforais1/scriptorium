//! Curator layer tests: legacy fallback, word boxes, mutations, history, and skip rebuilds.

use super::curator::*;
use super::engine::{EngineId, StoredLine, StoredWord};
use super::store::{
    page_path, published_text, rebuild_index, validate_v1, write_index, write_json, Entry,
    OcrIndex, OcrLayer,
};
use crate::book_format::BookMeta;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;

const SHA_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const ENGINE: &str = "fake 1.0";

struct Book(PathBuf);

impl Book {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "scriptorium-curator-test-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("ocr")).unwrap();
        Self(dir)
    }

    fn page(&self) -> PathBuf {
        page_path(&self.0, 0, 4)
    }

    fn write_ocr(&self, lines: Vec<StoredLine>) {
        let text = lines
            .iter()
            .map(|line| {
                line.words
                    .iter()
                    .map(|word| word.text.as_str())
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect::<Vec<_>>()
            .join("\n");
        let layer = OcrLayer {
            engine: ENGINE.into(),
            generated_at: "2026-12-14T00:00:00Z".into(),
            run_id: "r1".into(),
            image_sha256: SHA_A.into(),
            text,
            lines,
        };
        let page = json!({
            "schema": 1,
            "layers": { "ocr": serde_json::to_value(&layer).unwrap() }
        });
        write_json(&self.page(), &page).unwrap();
    }

    fn write_page(&self, page: &Value) {
        write_json(&self.page(), page).unwrap();
    }

    fn meta(&self) -> BookMeta {
        let mut m = BookMeta::sample();
        let page = m.pages[0].clone();
        m.pages = (0..4)
            .map(|i| {
                let mut p = page.clone();
                p.index = i;
                p.sha256 = SHA_A.into();
                p
            })
            .collect();
        m
    }
}

impl Drop for Book {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn engine() -> EngineId {
    EngineId(ENGINE.into())
}

type SaveLines<'a> = Vec<Vec<(&'a str, Option<Vec<SourceKey>>)>>;

fn word(text: &str, bbox: [f64; 4]) -> StoredWord {
    StoredWord {
        text: text.into(),
        bbox,
        conf: 0.9,
    }
}

fn line(bbox: [f64; 4], words: Vec<StoredWord>) -> StoredLine {
    StoredLine { bbox, words }
}

fn save_req(
    source_base: CuratorSourceBase,
    base_revision: &str,
    change_id: &str,
    lines: SaveLines<'_>,
) -> CuratorSaveRequest {
    CuratorSaveRequest {
        source_base,
        base_revision: base_revision.into(),
        change_id: change_id.into(),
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

fn mutation(base_revision: &str, change_id: &str) -> CuratorMutation {
    CuratorMutation {
        base_revision: base_revision.into(),
        change_id: change_id.into(),
    }
}

fn restore_req(
    base_revision: &str,
    change_id: &str,
    history_index: usize,
) -> CuratorRestoreRequest {
    CuratorRestoreRequest {
        base_revision: base_revision.into(),
        change_id: change_id.into(),
        history_index,
        note: None,
    }
}

fn layer_of(write: &CuratorWrite) -> CuratorLayer {
    write.layer.clone()
}

#[test]
fn legacy_curator_text_is_valid_and_uses_the_legacy_token() {
    let book = Book::new("legacy");
    let legacy = json!({
        "text": "Old text",
        "lines": 5,
        "updatedAt": "2026-12-13T00:00:00Z",
        "extra": { "anything": [1, 2, 3] }
    });
    book.write_page(&json!({
        "schema": 1,
        "layers": { "curator": legacy.clone(), "pdf": { "text": "From PDF" } }
    }));
    let page: Value = serde_json::from_str(&std::fs::read_to_string(book.page()).unwrap()).unwrap();
    assert!(validate_v1(&page).is_ok(), "legacy objects stay valid");
    assert_eq!(published_text(&page), Some("Old text"));
    let state = curator_state(&page).unwrap();
    assert!(matches!(state, CuratorState::Legacy(_)));
    let token = curator_revision(&page).unwrap().unwrap();
    assert!(token.starts_with("legacy:"), "{token}");
    assert_ne!(
        token, "2026-12-13T00:00:00Z",
        "legacy token is not updatedAt"
    );

    let lines = synthesised_lines("Old text\n\nNext");
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0].text, "Old text");
    assert!(lines[0].bbox.is_none());
    assert!(lines[1].words.is_empty());
    assert_eq!(lines[2].words[0].bbox, None);
}

#[test]
fn new_shape_is_strict_and_rejects_unknown_fields() {
    let valid = json!({
        "format": "curator-v1",
        "updatedAt": "2026-12-14T00:00:00Z",
        "text": "x",
        "lines": [{ "text": "x", "bbox": null, "words": [{ "text": "x", "bbox": null }] }]
    });
    let page = json!({ "schema": 1, "layers": { "curator": valid } });
    assert!(validate_v1(&page).is_ok());
    let extra = json!({
        "format": "curator-v1",
        "updatedAt": "2026-12-14T00:00:00Z",
        "bogus": true
    });
    assert!(validate_v1(&json!({ "schema": 1, "layers": { "curator": extra } })).is_err());
}

fn saved_book(name: &str) -> (Book, CuratorWrite) {
    let book = Book::new(name);
    book.write_ocr(vec![
        line(
            [0.1, 0.2, 0.5, 0.1],
            vec![
                word("one", [0.1, 0.2, 0.2, 0.1]),
                word("two", [0.4, 0.2, 0.2, 0.1]),
            ],
        ),
        line(
            [0.1, 0.4, 0.3, 0.1],
            vec![word("three", [0.1, 0.4, 0.3, 0.1])],
        ),
    ]);
    let req = save_req(
        CuratorSourceBase::Ocr,
        "",
        "c1",
        vec![
            vec![
                ("one", Some(vec![[0, 0]])),
                ("new", None),
                ("two", Some(vec![[0, 1]])),
            ],
            vec![("three", Some(vec![[1, 0]]))],
        ],
    );
    let first = save_curator_text(&book.page(), &req).unwrap();
    (book, first)
}

#[test]
fn save_from_ocr_computes_boxes() {
    let (_book, first) = saved_book("save");
    let layer = layer_of(&first);
    assert_eq!(layer.format, "curator-v1");
    assert_eq!(layer.text.as_deref(), Some("one new two\nthree"));
    let lines = layer.lines.as_ref().unwrap();
    assert_eq!(lines[0].words[0].bbox, Some([0.1, 0.2, 0.2, 0.1]));
    assert_eq!(lines[0].words[1].bbox, Some([0.3, 0.2, 0.1, 0.1]));
    assert_eq!(lines[0].words[2].bbox, Some([0.4, 0.2, 0.2, 0.1]));
    assert_eq!(lines[0].bbox, Some([0.1, 0.2, 0.5, 0.1]));
    assert_eq!(lines[1].words[0].bbox, Some([0.1, 0.4, 0.3, 0.1]));
    assert_eq!(layer.last_change_id.as_deref(), Some("c1"));
    assert!(layer.history.is_none());
    assert_eq!(published_text(&first.page), Some("one new two\nthree"));
}

#[test]
fn save_retry_is_idempotent_and_edit_keeps_history() {
    let (book, first) = saved_book("save-retry");
    let req = save_req(
        CuratorSourceBase::Ocr,
        "",
        "c1",
        vec![
            vec![
                ("one", Some(vec![[0, 0]])),
                ("new", None),
                ("two", Some(vec![[0, 1]])),
            ],
            vec![("three", Some(vec![[1, 0]]))],
        ],
    );
    let retry = save_curator_text(&book.page(), &req).unwrap();
    assert_eq!(retry.revision, first.revision);
    assert_eq!(retry.layer, first.layer);
    let req2 = save_req(
        CuratorSourceBase::Curator,
        &first.revision,
        "c2",
        vec![
            vec![("won", Some(vec![[0, 0]]))],
            vec![("three", Some(vec![[1, 0]]))],
        ],
    );
    let second = save_curator_text(&book.page(), &req2).unwrap();
    assert_eq!(second.layer.text.as_deref(), Some("won\nthree"));
    assert_eq!(second.layer.history.as_ref().unwrap().len(), 1);
}

#[test]
fn conflicting_save_returns_current_without_writing() {
    let book = Book::new("conflict");
    let first = save_curator_text(
        &book.page(),
        &save_req(CuratorSourceBase::None, "", "c1", vec![vec![("a", None)]]),
    )
    .unwrap();
    let err = save_curator_text(
        &book.page(),
        &save_req(CuratorSourceBase::None, "", "c2", vec![vec![("b", None)]]),
    )
    .unwrap_err();
    assert!(matches!(
        err,
        CuratorError::Conflict { revision, curator: Some(_) } if revision == first.revision
    ));
    let after = std::fs::read_to_string(book.page()).unwrap();
    assert!(after.contains("\"a\""));
    assert!(!after.contains("\"b\""));
}

#[test]
fn word_boxes_split_merge_groups_and_cross_line() {
    let book = Book::new("boxes");
    book.write_ocr(vec![
        line(
            [0.1, 0.1, 0.7, 0.1],
            vec![
                word("alpha", [0.1, 0.1, 0.4, 0.1]),
                word("beta", [0.6, 0.1, 0.2, 0.1]),
            ],
        ),
        line(
            [0.1, 0.3, 0.3, 0.1],
            vec![word("gamma", [0.1, 0.3, 0.3, 0.1])],
        ),
    ]);
    let req = save_req(
        CuratorSourceBase::Ocr,
        "",
        "c1",
        vec![
            vec![
                ("al", Some(vec![[0, 0]])),
                ("pha", Some(vec![[0, 0]])),
                ("betagamma", Some(vec![[0, 1], [1, 0]])),
                ("dup", None),
            ],
            vec![],
        ],
    );
    let write = save_curator_text(&book.page(), &req).unwrap();
    let lines = write.layer.lines.as_ref().unwrap();
    assert_eq!(lines[0].words[0].bbox, Some([0.1, 0.1, 0.16, 0.1]));
    assert_eq!(lines[0].words[1].bbox, Some([0.26, 0.1, 0.24, 0.1]));
    assert_eq!(lines[0].words[2].bbox, Some([0.1, 0.1, 0.7, 0.3]));
    assert_eq!(lines[0].words[3].bbox, None, "no gap at the line end");
    assert_eq!(lines[1].words.len(), 0, "paragraph break");

    let overlap = save_req(
        CuratorSourceBase::Curator,
        &write.revision,
        "c2",
        vec![vec![
            ("a", Some(vec![[0, 0], [0, 1]])),
            ("b", Some(vec![[0, 1], [0, 2]])),
        ]],
    );
    assert!(matches!(
        save_curator_text(&book.page(), &overlap),
        Err(CuratorError::Invalid(_))
    ));
    let duplicate = save_req(
        CuratorSourceBase::Curator,
        &write.revision,
        "c3",
        vec![vec![("a", Some(vec![[0, 0], [0, 0]]))]],
    );
    assert!(matches!(
        save_curator_text(&book.page(), &duplicate),
        Err(CuratorError::Invalid(_))
    ));
}

#[test]
fn metadata_round_trip_preserves_text_and_clears_only_reviewed() {
    let book = Book::new("metadata");
    let first = save_curator_text(
        &book.page(),
        &save_req(CuratorSourceBase::None, "", "c1", vec![vec![("a", None)]]),
    )
    .unwrap();
    let reviewed =
        set_curator_reviewed(&book.page(), true, &mutation(&first.revision, "c2")).unwrap();
    assert_eq!(reviewed.layer.reviewed, Some(true));
    assert!(reviewed.layer.reviewed_at.is_some());
    assert_eq!(reviewed.layer.text.as_deref(), Some("a"));
    let skipped =
        set_curator_skipped(&book.page(), true, &mutation(&reviewed.revision, "c3")).unwrap();
    assert_eq!(skipped.layer.skipped, Some(true));
    assert_eq!(skipped.layer.reviewed, Some(true));
    assert_eq!(skipped.layer.text.as_deref(), Some("a"));
    let edited = save_curator_text(
        &book.page(),
        &save_req(
            CuratorSourceBase::None,
            &skipped.revision,
            "c4",
            vec![vec![("b", None)]],
        ),
    )
    .unwrap();
    assert_eq!(edited.layer.reviewed, None);
    assert_eq!(
        edited.layer.skipped,
        Some(true),
        "skip survives a text edit"
    );
    let restored = restore_curator(&book.page(), &restore_req(&edited.revision, "c5", 0)).unwrap();
    assert_eq!(restored.layer.text.as_deref(), Some("a"));
    assert_eq!(restored.layer.reviewed, None);
    let idem = restore_curator(&book.page(), &restore_req(&edited.revision, "c5", 0)).unwrap();
    assert_eq!(idem.revision, restored.revision);
}

#[test]
fn legacy_metadata_upgrade_preserves_legacy_object_and_text() {
    let book = Book::new("legacy-upgrade");
    let legacy = json!({ "text": "Old text", "note": "kept" });
    book.write_page(&json!({ "schema": 1, "layers": { "curator": legacy.clone() } }));
    let token = curator_revision(
        &serde_json::from_str::<Value>(&std::fs::read_to_string(book.page()).unwrap()).unwrap(),
    )
    .unwrap()
    .unwrap();
    let write = set_curator_reviewed(&book.page(), true, &mutation(&token, "c1")).unwrap();
    assert_eq!(write.layer.legacy, Some(legacy));
    assert_eq!(write.layer.text.as_deref(), Some("Old text"));
    assert!(write.layer.lines.is_some());
    assert_eq!(write.layer.reviewed, Some(true));
    assert_eq!(published_text(&write.page), Some("Old text"));
}

#[test]
fn history_is_bounded_and_restore_clears_reviewed() {
    let book = Book::new("history");
    let mut base = String::new();
    let mut last = None;
    for i in 0..22 {
        let req = save_req(
            CuratorSourceBase::None,
            &base,
            &format!("c{i}"),
            vec![vec![(&format!("v{i}"), None)]],
        );
        let write = save_curator_text(&book.page(), &req).unwrap();
        assert!(write.layer.history.as_ref().map_or(0, Vec::len) <= 20);
        base = write.revision.clone();
        last = Some(write);
    }
    let last = last.unwrap();
    let history = last.layer.history.as_ref().unwrap();
    assert_eq!(history.len(), 20);
    assert_eq!(history[0].text, "v1");
    let restored = restore_curator(&book.page(), &restore_req(&last.revision, "r1", 0)).unwrap();
    assert_eq!(restored.layer.text.as_deref(), Some("v1"));
    assert_eq!(restored.layer.reviewed, None);
    let stale = restore_curator(&book.page(), &restore_req(&last.revision, "r2", 0));
    assert!(matches!(stale, Err(CuratorError::Conflict { .. })));
    assert!(matches!(
        restore_curator(&book.page(), &restore_req(&restored.revision, "r3", 99)),
        Err(CuratorError::Invalid(_))
    ));
}

#[test]
fn invalid_page_requires_repair_and_revision_tracks_bytes() {
    let book = Book::new("invalid");
    std::fs::write(book.page(), "not json").unwrap();
    let before = std::fs::read_to_string(book.page()).unwrap();
    let err = save_curator_text(
        &book.page(),
        &save_req(CuratorSourceBase::None, "", "c1", vec![vec![("a", None)]]),
    )
    .unwrap_err();
    assert!(matches!(err, CuratorError::RepairRequired));
    assert_eq!(std::fs::read_to_string(book.page()).unwrap(), before);
    let token = page_revision(&book.page()).unwrap();
    assert!(token.starts_with("invalid:"));
    std::fs::write(book.page(), "still not json").unwrap();
    assert_ne!(token, page_revision(&book.page()).unwrap());
}

#[test]
fn skip_marker_rebuild_and_unskip_rules() {
    let book = Book::new("skip");
    book.write_ocr(vec![line(
        [0.1, 0.1, 0.4, 0.1],
        vec![word("a", [0.1, 0.1, 0.4, 0.1])],
    )]);
    let ocr_page: Value =
        serde_json::from_str(&std::fs::read_to_string(book.page()).unwrap()).unwrap();
    let mut skipped_page = ocr_page.clone();
    skipped_page["layers"]["curator"] = json!({
        "format": "curator-v1",
        "updatedAt": "2026-12-14T00:00:00Z",
        "skipped": true
    });
    book.write_page(&skipped_page);
    let index = rebuild_index(&book.0, &book.meta(), &engine()).unwrap();
    assert_eq!(index.pages[&0], Entry::Skipped);
    assert_eq!(
        index.summary.with_text, 1,
        "published text remains on a skip"
    );
    assert_eq!(published_text(&skipped_page), Some("a"));

    skipped_page["layers"]["curator"] = json!({
        "format": "curator-v1",
        "updatedAt": "2026-12-14T00:00:00Z",
        "skipped": false
    });
    book.write_page(&skipped_page);
    let old = OcrIndex::new(ENGINE, BTreeMap::from([(0, Entry::Skipped)]), 0);
    write_index(&book.0, &old).unwrap();
    let unskipped = rebuild_index(&book.0, &book.meta(), &engine()).unwrap();
    assert_eq!(
        unskipped.pages[&0],
        Entry::Done {
            image_sha256: SHA_A.into(),
            run_id: "r1".into()
        }
    );

    // A legacy index skip survives when the page has no new-shape marker.
    book.write_page(&ocr_page);
    let legacy = rebuild_index(&book.0, &book.meta(), &engine()).unwrap();
    assert_eq!(legacy.pages[&0], Entry::Skipped);

    // A new shape without a skip field also retains the legacy index skip.
    let mut no_marker = ocr_page.clone();
    no_marker["layers"]["curator"] = json!({
        "format": "curator-v1",
        "updatedAt": "2026-12-14T00:00:00Z"
    });
    book.write_page(&no_marker);
    write_index(&book.0, &old).unwrap();
    let retained = rebuild_index(&book.0, &book.meta(), &engine()).unwrap();
    assert_eq!(retained.pages[&0], Entry::Skipped);
}

#[test]
fn source_base_and_group_validation() {
    let book = Book::new("sourcebase");
    let invalid_cur = save_curator_text(
        &book.page(),
        &save_req(
            CuratorSourceBase::Curator,
            "",
            "c1",
            vec![vec![("a", None)]],
        ),
    );
    assert!(matches!(invalid_cur, Err(CuratorError::Invalid(_))));
    book.write_ocr(vec![line(
        [0.1, 0.1, 0.4, 0.1],
        vec![word("a", [0.1, 0.1, 0.4, 0.1])],
    )]);
    let bad_key = save_curator_text(
        &book.page(),
        &save_req(
            CuratorSourceBase::Ocr,
            "",
            "c2",
            vec![vec![("b", Some(vec![[9, 9]]))]],
        ),
    );
    assert!(matches!(bad_key, Err(CuratorError::Invalid(_))));
    let whitespace = save_curator_text(
        &book.page(),
        &save_req(CuratorSourceBase::Ocr, "", "c3", vec![vec![("a b", None)]]),
    );
    assert!(matches!(whitespace, Err(CuratorError::Invalid(_))));
    let saved = save_curator_text(
        &book.page(),
        &save_req(
            CuratorSourceBase::Ocr,
            "",
            "c4",
            vec![vec![("a", Some(vec![[0, 0]]))]],
        ),
    )
    .unwrap();
    let ocr_after_curator = save_curator_text(
        &book.page(),
        &save_req(
            CuratorSourceBase::Ocr,
            &saved.revision,
            "c5",
            vec![vec![("b", None)]],
        ),
    );
    assert!(matches!(ocr_after_curator, Err(CuratorError::Invalid(_))));
}
