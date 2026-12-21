//! Wire-shape tests for the search DTOs and the search error.

use super::*;
use crate::ocr::published::PublishedSource;
use serde_json::json;

fn hit() -> SearchHit {
    SearchHit {
        page: 0,
        source: PublishedSource::Ocr,
        page_revision: "page:abc".into(),
        before: "b".into(),
        matched: "m".into(),
        after: "a".into(),
        marks: vec![SearchMark {
            line: 1,
            word_start: 2,
            word_end: 3,
        }],
    }
}

#[test]
fn the_search_dtos_serialize_in_camel_case() {
    let response = SearchResponse {
        query: "m".into(),
        total: 2,
        truncated: false,
        index_truncated: true,
        indexed_pages: 1,
        text_pages: 1,
        unreadable_pages: 0,
        book_text_revision: "text:x".into(),
        hits: vec![hit()],
    };
    let value = serde_json::to_value(&response).unwrap();
    assert_eq!(value["bookTextRevision"], "text:x");
    assert_eq!(value["indexTruncated"], true);
    assert_eq!(value["indexedPages"], 1);
    assert_eq!(value["textPages"], 1);
    let hit = &value["hits"][0];
    assert_eq!(hit["pageRevision"], "page:abc");
    assert_eq!(hit["matched"], "m");
    assert_eq!(hit["source"], "ocr");
    assert_eq!(
        hit["marks"][0],
        json!({ "line": 1, "wordStart": 2, "wordEnd": 3 })
    );
}

#[test]
fn an_empty_response_echoes_the_raw_query() {
    let response = SearchResponse::empty("  ", "text:y".into());
    assert_eq!(response.query, "  ");
    assert_eq!(response.total, 0);
    assert!(response.hits.is_empty());
    assert_eq!(response.book_text_revision, "text:y");
}

#[test]
fn query_too_long_maps_to_a_typed_command_error() {
    let error = crate::commands::search::SearchCommandError::from(SearchError::QueryTooLong);
    assert_eq!(error.kind, "queryTooLong");
    assert_eq!(
        error.message,
        "query too long — 200 characters after normalization"
    );
}
