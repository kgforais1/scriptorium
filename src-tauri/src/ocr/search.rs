//! Full-text search over a book's published text.
//!
//! The index is in memory and per app session (see [`index`]), matching is literal
//! substring on the shared normalization (see [`normalize`]), and snippets and marks come
//! from [`hits`]. This module owns the wire DTOs and the search error.
//!
//! Page text is the published layer: the first layer in `curator`, `ocr`, `pdf` order with
//! a string `text`, exactly as `published_text` resolves it.

mod hits;
mod index;
mod normalize;
mod registry;
mod revision;
mod slot;
mod stamp;

pub(crate) use registry::SearchIndexes;

use crate::library::BookError;
use crate::ocr::published::PublishedSource;
use serde::Serialize;

/// Most hits returned; `total` still counts every match.
pub(crate) const MAX_HITS: usize = 500;

/// One line's worth of a hit, with inclusive word indices.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchMark {
    /// The line's original index in the published layer.
    pub line: usize,
    /// First word index in the line.
    pub word_start: usize,
    /// Last word index in the line.
    pub word_end: usize,
}

/// One match of the query.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    /// Zero-based page index.
    pub page: usize,
    /// The layer the text came from.
    pub source: PublishedSource,
    /// `page:<sha256>` of the page file the hit was indexed from.
    pub page_revision: String,
    /// Context before the match.
    pub before: String,
    /// The matched span; `match` is a Rust keyword.
    pub matched: String,
    /// Context after the match.
    pub after: String,
    /// One mark per line the match touches.
    pub marks: Vec<SearchMark>,
}

/// The result of one search.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResponse {
    /// The raw submitted query.
    pub query: String,
    /// Every stable match, including those past the hit cap.
    pub total: usize,
    /// Whether hits were capped.
    pub truncated: bool,
    /// Whether the read cap or the book budget left later pages unindexed.
    pub index_truncated: bool,
    /// Pages fully processed in order before the boundary.
    pub indexed_pages: usize,
    /// Pages that contributed words.
    pub text_pages: usize,
    /// Pages whose file was invalid or whose read failed.
    pub unreadable_pages: usize,
    /// The text revision the results were computed against.
    pub book_text_revision: String,
    /// The hits, in reading order.
    pub hits: Vec<SearchHit>,
}

impl SearchResponse {
    /// An empty result for an empty query.
    pub(crate) fn empty(raw: &str, revision: String) -> Self {
        Self {
            query: raw.to_string(),
            total: 0,
            truncated: false,
            index_truncated: false,
            indexed_pages: 0,
            text_pages: 0,
            unreadable_pages: 0,
            book_text_revision: revision,
            hits: Vec::new(),
        }
    }
}

/// Why a search did not run.
#[derive(Debug)]
pub(crate) enum SearchError {
    /// The normalized query is over the scalar limit.
    QueryTooLong,
    /// A book-level failure: the root or `meta.json` could not be used.
    Book(BookError),
}

impl From<BookError> for SearchError {
    fn from(error: BookError) -> Self {
        Self::Book(error)
    }
}

#[cfg(test)]
#[path = "search/tests.rs"]
mod tests;
