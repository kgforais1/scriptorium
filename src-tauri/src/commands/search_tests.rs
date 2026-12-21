//! Text-layer command tests: the DTO contents and every read outcome the overlay sees.

use super::*;
use crate::book_format::{BookMeta, PageEntry, StorageMode};
use crate::library::BookError;
use crate::ocr::published::PublishedWord;
use crate::ocr::store::PAGE_READ_MAX_BYTES;
use serde_json::{json, Value};
use std::path::PathBuf;

const SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

/// A two-page book directory with an `ocr/` folder, removed on drop.
struct TextLayerBook(PathBuf);

impl TextLayerBook {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "scriptorium-text-layer-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("ocr")).unwrap();
        let mut meta = BookMeta::sample();
        meta.pages.clear();
        for index in 0..2 {
            meta.pages.push(PageEntry {
                index,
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
        std::fs::write(dir.join("meta.json"), serde_json::to_string(&meta).unwrap()).unwrap();
        Self(dir)
    }

    fn page_path(&self, index: usize) -> PathBuf {
        page_path(&self.0, index, 2)
    }

    fn write_page(&self, index: usize, value: &Value) {
        std::fs::write(self.page_path(index), serde_json::to_vec(value).unwrap()).unwrap();
    }

    fn write_bytes(&self, index: usize, bytes: &[u8]) {
        std::fs::write(self.page_path(index), bytes).unwrap();
    }
}

impl Drop for TextLayerBook {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn ocr_page(text: &str) -> Value {
    json!({
        "schema": 1,
        "layers": { "ocr": {
            "engine": "fake 1",
            "generatedAt": "2026-12-20T00:00:00Z",
            "runId": "run-1",
            "imageSha256": SHA,
            "text": text,
            "lines": [{ "bbox": [0.0, 0.1, 1.0, 0.1], "words": [
                { "text": "one", "bbox": [0.0, 0.1, 0.4, 0.1], "conf": 0.9 },
                { "text": "two", "bbox": [0.5, 0.1, 0.4, 0.1], "conf": 0.8 }
            ] }]
        } }
    })
}

#[test]
fn the_dto_carries_the_published_layer() {
    let book = TextLayerBook::new("contents");
    book.write_page(0, &ocr_page("one two"));
    let view = text_layer_core(&book.0, 0).unwrap();
    assert_eq!(view.page, 0);
    assert!(
        view.page_revision.starts_with("page:"),
        "{}",
        view.page_revision
    );
    assert_eq!(view.source, Some(PublishedSource::Ocr));
    assert_eq!(view.text.as_deref(), Some("one two"));
    assert_eq!(view.invalid_reason, None);
    assert_eq!(view.lines.len(), 1);
    assert_eq!(view.lines[0].index, 0);
    assert_eq!(view.lines[0].bbox, Some([0.0, 0.1, 1.0, 0.1]));
    assert_eq!(view.lines[0].words[1].text, "two");
}

#[test]
fn an_overloaded_page_keeps_its_text_but_no_positioned_lines() {
    let book = TextLayerBook::new("overloaded");
    let words: Vec<Value> = (0..=TEXT_LAYER_WORD_LIMIT)
        .map(|index| {
            json!({ "text": format!("w{index}"), "bbox": [0.0, 0.1, 0.4, 0.1], "conf": 0.9 })
        })
        .collect();
    book.write_page(
        0,
        &json!({
            "schema": 1,
            "layers": { "ocr": {
                "engine": "fake 1",
                "generatedAt": "2026-12-20T00:00:00Z",
                "runId": "run-1",
                "imageSha256": SHA,
                "text": "",
                "lines": [{ "bbox": [0.0, 0.1, 1.0, 0.1], "words": words }]
            } }
        }),
    );
    let view = text_layer_core(&book.0, 0).unwrap();
    assert_eq!(view.source, Some(PublishedSource::Ocr));
    assert!(
        view.lines.is_empty(),
        "the overlay gets the fallback block only"
    );
    // The dropped words still reach the fallback block for copying.
    let text = view.text.expect("the fallback carries the dropped words");
    assert!(text.starts_with("w0 w1"), "{}", &text[..text.len().min(20)]);
    assert!(text.ends_with("w10000"), "the whole bounded run is joined");
}

#[test]
fn the_fallback_text_is_bounded_by_bytes_on_a_char_boundary() {
    let ascii = PublishedLine {
        index: 0,
        bbox: None,
        words: vec![PublishedWord {
            text: "a".repeat(TEXT_LAYER_FALLBACK_BYTES + 50),
            bbox: None,
        }],
    };
    assert_eq!(bounded_words(&[ascii]).len(), TEXT_LAYER_FALLBACK_BYTES);

    // Multibyte text stops at the byte budget without splitting a character.
    let wide = PublishedLine {
        index: 0,
        bbox: None,
        words: vec![PublishedWord {
            text: "漢".repeat(TEXT_LAYER_FALLBACK_BYTES / 3 + 10),
            bbox: None,
        }],
    };
    let text = bounded_words(&[wide]);
    assert!(text.len() <= TEXT_LAYER_FALLBACK_BYTES);
    assert!(text.chars().all(|ch| ch == '漢'), "no broken character");
    assert!(
        text.len() > TEXT_LAYER_FALLBACK_BYTES - 4,
        "the budget is used"
    );
}

#[test]
fn the_dto_serializes_in_camel_case() {
    let book = TextLayerBook::new("json");
    book.write_page(0, &ocr_page("one two"));
    let view = text_layer_core(&book.0, 0).unwrap();
    let json = serde_json::to_value(&view).unwrap();
    assert_eq!(json["page"], 0);
    assert_eq!(json["pageRevision"], view.page_revision);
    assert_eq!(json["source"], "ocr");
    assert_eq!(json["text"], "one two");
    assert_eq!(json["lines"][0]["index"], 0);
    assert_eq!(json["lines"][0]["bbox"], json!([0.0, 0.1, 1.0, 0.1]));
    assert_eq!(
        json["lines"][0]["words"][1]["bbox"],
        json!([0.5, 0.1, 0.4, 0.1])
    );
    assert!(json.get("invalidReason").is_none());
}

#[test]
fn the_curator_layer_wins_the_dto_like_published_text() {
    let book = TextLayerBook::new("curator");
    book.write_page(
        0,
        &json!({ "schema": 1, "layers": {
            "curator": {
                "format": "curator-v1",
                "updatedAt": "2026-12-20T00:00:00Z",
                "text": "fixed",
                "lines": [{ "text": "fixed", "bbox": [0.1, 0.1, 0.2, 0.1], "words": [
                    { "text": "fixed", "bbox": [0.1, 0.1, 0.2, 0.1] }
                ] }]
            },
            "ocr": ocr_page("one two")["layers"]["ocr"].clone()
        } }),
    );
    let view = text_layer_core(&book.0, 0).unwrap();
    assert_eq!(view.source, Some(PublishedSource::Curator));
    assert_eq!(view.text.as_deref(), Some("fixed"));
    assert_eq!(view.lines[0].words[0].text, "fixed");
}

#[test]
fn a_missing_page_reports_no_source_and_an_empty_revision() {
    let book = TextLayerBook::new("missing");
    let view = text_layer_core(&book.0, 0).unwrap();
    assert_eq!(view.page_revision, "");
    assert_eq!(view.source, None);
    assert_eq!(view.text, None);
    assert!(view.lines.is_empty());
    assert_eq!(view.invalid_reason, None);
    let json = serde_json::to_value(&view).unwrap();
    assert_eq!(json["source"], Value::Null);
    assert_eq!(json["text"], Value::Null);
    assert_eq!(json["lines"], json!([]));
    assert!(json.get("invalidReason").is_none());
}

#[test]
fn a_readable_page_without_a_winning_layer_has_no_source() {
    let book = TextLayerBook::new("empty");
    book.write_page(
        0,
        &json!({ "schema": 1, "layers": {
            "curator": { "format": "curator-v1", "updatedAt": "2026-12-20T00:00:00Z" }
        } }),
    );
    let view = text_layer_core(&book.0, 0).unwrap();
    assert!(view.page_revision.starts_with("page:"));
    assert_eq!(view.source, None);
    assert_eq!(view.text, None);
    assert!(view.lines.is_empty());
    assert_eq!(view.invalid_reason, None);
}

#[test]
fn a_blank_ocr_plate_still_reports_its_source() {
    let book = TextLayerBook::new("blank");
    book.write_page(
        0,
        &json!({ "schema": 1, "layers": { "ocr": {
            "engine": "fake 1",
            "generatedAt": "2026-12-20T00:00:00Z",
            "runId": "run-1",
            "imageSha256": SHA,
            "text": "",
            "lines": []
        } } }),
    );
    let view = text_layer_core(&book.0, 0).unwrap();
    assert_eq!(view.source, Some(PublishedSource::Ocr));
    assert_eq!(view.text.as_deref(), Some(""));
    assert!(view.lines.is_empty());
}

#[test]
fn an_invalid_page_reports_the_invalid_reason() {
    let book = TextLayerBook::new("invalid");
    book.write_bytes(0, b"not json");
    let view = text_layer_core(&book.0, 0).unwrap();
    assert_eq!(view.page_revision, "error:invalid");
    assert_eq!(view.invalid_reason, Some(InvalidReason::Invalid));
    assert_eq!(view.source, None);
    let json = serde_json::to_value(&view).unwrap();
    assert_eq!(json["invalidReason"], "invalid");
}

#[test]
fn an_oversized_page_reports_too_large() {
    let book = TextLayerBook::new("large");
    // A sparse file: the metadata check refuses it before any bytes are read.
    let file = std::fs::File::create(book.page_path(0)).unwrap();
    file.set_len(PAGE_READ_MAX_BYTES + 1).unwrap();
    let view = text_layer_core(&book.0, 0).unwrap();
    assert_eq!(view.page_revision, "error:tooLarge");
    assert_eq!(view.invalid_reason, Some(InvalidReason::TooLarge));
}

#[test]
fn every_read_error_maps_to_its_reason_tag() {
    for (error, revision, reason) in [
        (
            CappedReadError::TooLarge,
            "error:tooLarge",
            InvalidReason::TooLarge,
        ),
        (
            CappedReadError::Io(BookError::PermissionDenied {
                path: PathBuf::from("page.json"),
            }),
            "error:io",
            InvalidReason::Io,
        ),
        (
            CappedReadError::Invalid("bad".into()),
            "error:invalid",
            InvalidReason::Invalid,
        ),
    ] {
        let view = text_layer_view(7, Err(error));
        assert_eq!(view.page, 7);
        assert_eq!(view.page_revision, revision);
        assert_eq!(view.invalid_reason, Some(reason));
        assert_eq!(view.source, None);
        assert_eq!(view.text, None);
        assert!(view.lines.is_empty());
    }
}

#[cfg(unix)]
#[test]
fn an_io_error_reports_the_io_reason() {
    use std::os::unix::fs::PermissionsExt;
    if unsafe { libc::geteuid() } == 0 {
        // Root can read a 0o000 file, so there is no error to observe.
        return;
    }
    let book = TextLayerBook::new("io");
    book.write_page(0, &ocr_page("one two"));
    let path = book.page_path(0);
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
    let view = text_layer_core(&book.0, 0);
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    let view = view.unwrap();
    assert_eq!(view.page_revision, "error:io");
    assert_eq!(view.invalid_reason, Some(InvalidReason::Io));
}

#[test]
fn a_page_past_the_book_is_the_reader_error() {
    let book = TextLayerBook::new("range");
    let error = text_layer_core(&book.0, 2).unwrap_err();
    assert_eq!(error.kind, "Invalid");
    assert_eq!(error.message, "page out of range");
}
