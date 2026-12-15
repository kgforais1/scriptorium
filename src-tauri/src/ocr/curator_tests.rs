//! Curator layer tests: legacy fallback, word boxes, mutations, history, and skip rebuilds.
// policy:file-size allow=1100 reason=curator schema, boxes, history, skip, and repair tests share one fixture

use super::curator::*;
use super::engine::{EngineId, StoredLine, StoredWord};
use super::store::{
    page_path, published_text, read_page, rebuild_index, validate_v1, write_index, write_json,
    Entry, OcrIndex, OcrLayer, PageRead,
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

fn page_token(book: &Book) -> String {
    let page: Value = serde_json::from_str(&std::fs::read_to_string(book.page()).unwrap()).unwrap();
    curator_revision(&page).unwrap().unwrap_or_default()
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
    let page_rev = page_revision(&book.page()).unwrap();
    let invalid = invalid_revision(&book.page()).unwrap();
    assert!(page_rev.starts_with("page:"));
    assert!(invalid.starts_with("invalid:"));
    std::fs::write(book.page(), "still not json").unwrap();
    assert_ne!(page_rev, page_revision(&book.page()).unwrap());
    assert_ne!(invalid, invalid_revision(&book.page()).unwrap());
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

#[test]
fn reordered_words_and_line_split_merge() {
    let book = Book::new("reorder");
    book.write_ocr(vec![
        line(
            [0.1, 0.1, 0.6, 0.1],
            vec![
                word("one", [0.1, 0.1, 0.2, 0.1]),
                word("two", [0.5, 0.1, 0.2, 0.1]),
            ],
        ),
        line(
            [0.1, 0.3, 0.3, 0.1],
            vec![word("three", [0.1, 0.3, 0.3, 0.1])],
        ),
    ]);
    let first = save_curator_text(
        &book.page(),
        &save_req(
            CuratorSourceBase::Ocr,
            "",
            "c1",
            vec![
                vec![("two", Some(vec![[0, 1]])), ("one", Some(vec![[0, 0]]))],
                vec![("three", Some(vec![[1, 0]]))],
            ],
        ),
    )
    .unwrap();
    let lines = first.layer.lines.as_ref().unwrap();
    assert_eq!(lines[0].words[0].text, "two");
    assert_eq!(lines[0].words[0].bbox, Some([0.5, 0.1, 0.2, 0.1]));
    assert_eq!(lines[0].words[1].bbox, Some([0.1, 0.1, 0.2, 0.1]));

    let split = save_curator_text(
        &book.page(),
        &save_req(
            CuratorSourceBase::Curator,
            &first.revision,
            "c2",
            vec![
                vec![("two", Some(vec![[0, 0]]))],
                vec![("one", Some(vec![[0, 1]]))],
                vec![("three", Some(vec![[1, 0]]))],
            ],
        ),
    )
    .unwrap();
    let lines = split.layer.lines.as_ref().unwrap();
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0].bbox, Some([0.5, 0.1, 0.2, 0.1]));
    assert_eq!(lines[1].bbox, Some([0.1, 0.1, 0.2, 0.1]));
    assert_eq!(split.layer.text.as_deref(), Some("two\none\nthree"));

    let merged = save_curator_text(
        &book.page(),
        &save_req(
            CuratorSourceBase::Curator,
            &split.revision,
            "c3",
            vec![vec![
                ("two", Some(vec![[0, 0]])),
                ("one", Some(vec![[1, 0]])),
                ("three", Some(vec![[2, 0]])),
            ]],
        ),
    )
    .unwrap();
    let lines = merged.layer.lines.as_ref().unwrap();
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].text, "two one three");
    assert_eq!(lines[0].bbox, Some([0.1, 0.1, 0.6, 0.3]));
}

#[test]
fn rounding_none_ignores_sources_and_legacy_base() {
    let book = Book::new("rounding");
    book.write_ocr(vec![line(
        [0.12345, 0.23456, 0.33333, 0.1],
        vec![word("abcdef", [0.12345, 0.23456, 0.33333, 0.1])],
    )]);
    let write = save_curator_text(
        &book.page(),
        &save_req(
            CuratorSourceBase::Ocr,
            "",
            "c1",
            vec![vec![
                ("ab", Some(vec![[0, 0]])),
                ("cd", Some(vec![[0, 0]])),
                ("ef", Some(vec![[0, 0]])),
            ]],
        ),
    )
    .unwrap();
    let words = &write.layer.lines.as_ref().unwrap()[0].words;
    assert_eq!(words[0].bbox, Some([0.12345, 0.23456, 0.11111, 0.1]));
    assert_eq!(words[1].bbox, Some([0.23456, 0.23456, 0.11111, 0.1]));
    assert_eq!(words[2].bbox, Some([0.34567, 0.23456, 0.11111, 0.1]));
    let right = words[2].bbox.unwrap()[0] + words[2].bbox.unwrap()[2];
    assert!((right - 0.45678).abs() < 1e-9, "{right}");

    let none = save_curator_text(
        &book.page(),
        &save_req(
            CuratorSourceBase::None,
            &write.revision,
            "c2",
            vec![vec![("x", Some(vec![[0, 0]]))]],
        ),
    )
    .unwrap();
    assert_eq!(none.layer.lines.as_ref().unwrap()[0].words[0].bbox, None);
    assert_eq!(none.layer.text.as_deref(), Some("x"));

    let legacy_book = Book::new("legacy-base");
    legacy_book.write_page(&json!({
        "schema": 1,
        "layers": { "curator": { "text": "Old text", "extra": true } }
    }));
    let token = page_token(&legacy_book);
    let legacy = save_curator_text(
        &legacy_book.page(),
        &save_req(
            CuratorSourceBase::Curator,
            &token,
            "c3",
            vec![vec![
                ("Old", Some(vec![[0, 0]])),
                ("text", Some(vec![[0, 1]])),
            ]],
        ),
    )
    .unwrap();
    assert_eq!(legacy.layer.text.as_deref(), Some("Old text"));
    assert_eq!(legacy.layer.lines.as_ref().unwrap()[0].words[0].bbox, None);
    assert_eq!(
        legacy.layer.legacy,
        Some(json!({ "text": "Old text", "extra": true }))
    );
}

#[test]
fn history_bytes_cap_and_legacy_survives_pruning() {
    let book = Book::new("history-bytes");
    let big = "x".repeat(300_000);
    let first = save_curator_text(
        &book.page(),
        &save_req(
            CuratorSourceBase::None,
            "",
            "c1",
            vec![vec![(big.as_str(), None)]],
        ),
    )
    .unwrap();
    let second = save_curator_text(
        &book.page(),
        &save_req(
            CuratorSourceBase::None,
            &first.revision,
            "c2",
            vec![vec![("b", None)]],
        ),
    )
    .unwrap();
    assert!(
        second.layer.history.is_none(),
        "the 300 KB snapshot is pruned"
    );

    let legacy_book = Book::new("legacy-history");
    let original = json!({ "text": "Old", "extra": "keep" });
    legacy_book.write_page(&json!({
        "schema": 1,
        "layers": { "curator": original.clone() }
    }));
    let first = save_curator_text(
        &legacy_book.page(),
        &save_req(
            CuratorSourceBase::None,
            &page_token(&legacy_book),
            "c1",
            vec![vec![("v0", None)]],
        ),
    )
    .unwrap();
    let mut base = first.revision.clone();
    let mut last = first;
    for i in 1..24 {
        let write = save_curator_text(
            &legacy_book.page(),
            &save_req(
                CuratorSourceBase::None,
                &base,
                &format!("c{i}"),
                vec![vec![(&format!("v{i}"), None)]],
            ),
        )
        .unwrap();
        base = write.revision.clone();
        last = write;
    }
    assert_eq!(last.layer.legacy, Some(original), "legacy survives pruning");
    assert!(last.layer.history.as_ref().map_or(0, Vec::len) <= 20);
}

#[test]
fn empty_text_falls_back_and_retry_is_idempotent() {
    let book = Book::new("empty");
    book.write_ocr(vec![line(
        [0.1, 0.1, 0.4, 0.1],
        vec![word("ocr", [0.1, 0.1, 0.4, 0.1])],
    )]);
    let first = save_curator_text(
        &book.page(),
        &save_req(CuratorSourceBase::Ocr, "", "c1", vec![vec![("a", None)]]),
    )
    .unwrap();
    assert_eq!(published_text(&first.page), Some("a"));
    let empty_req = save_req(CuratorSourceBase::None, &first.revision, "c2", vec![]);
    let empty = save_curator_text(&book.page(), &empty_req).unwrap();
    assert_eq!(empty.layer.text, None);
    assert_eq!(empty.layer.lines, None);
    assert_eq!(published_text(&empty.page), Some("ocr"));
    assert_eq!(empty.layer.last_change_id.as_deref(), Some("c2"));
    let retry = save_curator_text(&book.page(), &empty_req).unwrap();
    assert_eq!(retry.revision, empty.revision);
    assert_eq!(empty.layer.history.as_ref().unwrap().len(), 1);
}

#[test]
fn metadata_mutations_conflict_and_are_idempotent() {
    let meta_book = Book::new("meta-conflict");
    let first = save_curator_text(
        &meta_book.page(),
        &save_req(CuratorSourceBase::None, "", "c1", vec![vec![("a", None)]]),
    )
    .unwrap();
    assert!(matches!(
        set_curator_reviewed(&meta_book.page(), true, &mutation("", "c2")),
        Err(CuratorError::Conflict { .. })
    ));
    let reviewed =
        set_curator_reviewed(&meta_book.page(), true, &mutation(&first.revision, "c3")).unwrap();
    let retry_review =
        set_curator_reviewed(&meta_book.page(), true, &mutation(&first.revision, "c3")).unwrap();
    assert_eq!(retry_review.revision, reviewed.revision);
    assert!(matches!(
        set_curator_skipped(&meta_book.page(), true, &mutation(&first.revision, "c4")),
        Err(CuratorError::Conflict { .. })
    ));
    let skipped =
        set_curator_skipped(&meta_book.page(), true, &mutation(&reviewed.revision, "c5")).unwrap();
    let retry_skip =
        set_curator_skipped(&meta_book.page(), true, &mutation(&reviewed.revision, "c5")).unwrap();
    assert_eq!(retry_skip.revision, skipped.revision);
    let unskipped =
        set_curator_skipped(&meta_book.page(), false, &mutation(&skipped.revision, "c6")).unwrap();
    assert_eq!(unskipped.layer.skipped, Some(false));
    assert_eq!(unskipped.layer.text.as_deref(), Some("a"));
}

#[test]
fn repair_backs_up_salvages_legacy_text_and_is_idempotent() {
    let book = Book::new("repair-salvage");
    book.write_ocr(vec![line(
        [0.1, 0.1, 0.4, 0.1],
        vec![word("a", [0.1, 0.1, 0.4, 0.1])],
    )]);
    let mut page: Value =
        serde_json::from_str(&std::fs::read_to_string(book.page()).unwrap()).unwrap();
    let legacy = json!({ "text": "Old text", "extra": true });
    page["layers"]["curator"] = legacy.clone();
    page["layers"]["pdf"] = json!({ "text": "" });
    let raw = serde_json::to_string(&page).unwrap();
    std::fs::write(book.page(), &raw).unwrap();
    write_index(
        &book.0,
        &OcrIndex::new(ENGINE, BTreeMap::from([(0, Entry::Skipped)]), 0),
    )
    .unwrap();
    let token = invalid_revision(&book.page()).unwrap();
    let repaired = repair_page_file(&book.0, 0, 4, &token, "r1").unwrap();
    let layer = &repaired.layer;
    assert_eq!(layer.text.as_deref(), Some("Old text"));
    assert_eq!(layer.legacy, Some(legacy));
    assert_eq!(layer.skipped, Some(true), "legacy skip survives repair");
    let repair = layer.repair.as_ref().unwrap();
    assert!(repair.salvaged.contains(&"ocr".into()));
    assert!(repair.salvaged.contains(&"curator".into()));
    assert!(!repair.salvaged.contains(&"pdf".into()));
    let backup = book.0.join(&repair.backup);
    assert_eq!(std::fs::read_to_string(backup).unwrap(), raw);
    let PageRead::Valid(repaired_page) = read_page(&book.page()).unwrap() else {
        panic!("the repaired page is valid");
    };
    assert_eq!(published_text(&repaired_page), Some("Old text"));
    assert!(repaired_page["layers"].get("ocr").is_some());
    assert!(repaired_page["layers"].get("pdf").is_none());

    let retry = repair_page_file(&book.0, 0, 4, &token, "r1").unwrap();
    assert_eq!(retry.revision, repaired.revision);
    let backups = std::fs::read_dir(book.0.join("ocr/repair-backups"))
        .unwrap()
        .count();
    assert_eq!(backups, 1);
    assert!(matches!(
        repair_page_file(&book.0, 0, 4, &token, "r2"),
        Err(CuratorError::Conflict { .. })
    ));
}

#[test]
fn repair_without_salvage_writes_a_receipt_layer() {
    let book = Book::new("repair-none");
    std::fs::write(book.page(), "not json").unwrap();
    write_index(
        &book.0,
        &OcrIndex::new(
            ENGINE,
            BTreeMap::from([(
                0,
                Entry::Failed {
                    error: "invalid page file".into(),
                    failed_at: "2026-12-14T00:00:00Z".into(),
                    after_run_id: None,
                },
            )]),
            0,
        ),
    )
    .unwrap();
    let token = invalid_revision(&book.page()).unwrap();
    let repaired = repair_page_file(&book.0, 0, 4, &token, "r1").unwrap();
    assert_eq!(repaired.layer.text, None);
    assert_eq!(repaired.layer.lines, None);
    assert_eq!(repaired.layer.legacy, None);
    assert_eq!(repaired.layer.skipped, None);
    let repair = repaired.layer.repair.as_ref().unwrap();
    assert!(repair.salvaged.is_empty());
    assert!(book.0.join(&repair.backup).is_file());
    let PageRead::Valid(page) = read_page(&book.page()).unwrap() else {
        panic!("the repaired page is valid");
    };
    assert!(page["layers"].get("ocr").is_none());
    assert_eq!(repaired.layer.last_change_id.as_deref(), Some("r1"));
}

#[test]
fn legacy_skip_is_migrated_on_save() {
    let book = Book::new("legacy-skip-save");
    let legacy = json!({ "text": "Old" });
    book.write_page(&json!({ "schema": 1, "layers": { "curator": legacy.clone() } }));
    let token = page_token(&book);
    let saved = save_curator_text_inheriting(
        &book.page(),
        &save_req(
            CuratorSourceBase::Curator,
            &token,
            "c1",
            vec![vec![("Old", Some(vec![[0, 0]]))]],
        ),
        Some(true),
    )
    .unwrap();
    assert_eq!(saved.layer.skipped, Some(true));
    assert_eq!(saved.layer.text.as_deref(), Some("Old"));
    assert_eq!(saved.layer.legacy, Some(legacy));
}

#[test]
fn repair_backups_never_overwrite_earlier_backups() {
    let book = Book::new("repair-backup-unique");
    std::fs::write(book.page(), "first invalid").unwrap();
    let token1 = invalid_revision(&book.page()).unwrap();
    let first = repair_page_file(&book.0, 0, 4, &token1, "r1").unwrap();
    let first_backup = first.layer.repair.as_ref().unwrap().backup.clone();
    std::fs::write(book.page(), "second invalid").unwrap();
    let token2 = invalid_revision(&book.page()).unwrap();
    let second = repair_page_file(&book.0, 0, 4, &token2, "r2").unwrap();
    let second_backup = second.layer.repair.as_ref().unwrap().backup.clone();
    assert_ne!(first_backup, second_backup);
    assert_eq!(
        std::fs::read_to_string(book.0.join(&first_backup)).unwrap(),
        "first invalid"
    );
    assert_eq!(
        std::fs::read_to_string(book.0.join(&second_backup)).unwrap(),
        "second invalid"
    );
}

#[test]
fn repair_salvages_a_valid_new_shape_curator_layer() {
    let book = Book::new("repair-new-shape");
    let page = json!({
        "schema": 1,
        "layers": {
            "curator": {
                "format": "curator-v1",
                "updatedAt": "2026-12-14T00:00:00Z",
                "text": "New text",
                "reviewed": true,
                "reviewedAt": "2026-12-14T01:00:00Z",
                "legacy": { "text": "Old", "extra": 1 },
                "history": []
            },
            "pdf": { "text": "" }
        }
    });
    std::fs::write(book.page(), serde_json::to_string(&page).unwrap()).unwrap();
    write_index(
        &book.0,
        &OcrIndex::new(ENGINE, BTreeMap::from([(0, Entry::Skipped)]), 0),
    )
    .unwrap();
    let token = invalid_revision(&book.page()).unwrap();
    let repaired = repair_page_file(&book.0, 0, 4, &token, "r1").unwrap();
    let layer = &repaired.layer;
    assert_eq!(layer.text.as_deref(), Some("New text"));
    assert_eq!(layer.reviewed, Some(true));
    assert_eq!(layer.reviewed_at.as_deref(), Some("2026-12-14T01:00:00Z"));
    assert_eq!(layer.skipped, Some(true), "legacy index skip is carried");
    assert_eq!(layer.legacy, Some(json!({ "text": "Old", "extra": 1 })));
    assert_eq!(layer.last_change_id.as_deref(), Some("r1"));
    let repair = layer.repair.as_ref().unwrap();
    assert!(repair.salvaged.contains(&"curator".into()));
    assert!(book.0.join(&repair.backup).is_file());
}

#[test]
fn note_on_first_save_records_a_history_entry() {
    let book = Book::new("note-first-save");
    let mut req = save_req(
        CuratorSourceBase::None,
        "",
        "c1",
        vec![vec![("first", None)]],
    );
    req.note = Some("Imported from scan.txt".into());
    let saved = save_curator_text(&book.page(), &req).unwrap();
    let history = saved.layer.history.as_ref().unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].note.as_deref(), Some("Imported from scan.txt"));
    assert_eq!(history[0].text, "");
    assert!(history[0].lines.is_empty());
}
