//! Search and text-layer commands: read-only views of a page's published text.
//!
//! The hidden text layer polls one page at a time, so its read is capped like the search
//! index's (see `ocr::store::read_page_capped`) and never holds a whole oversized file.
//! Search and the book text revision run on the blocking pool; they never take the
//! OCR/curator job lock because they only read.

use super::session::canonical_key;
use super::text::{blocking_text, light_meta, TextCommandError};
use crate::library::command_error::CommandError;
use crate::library::BookError;
use crate::ocr::published::{published_layer, PublishedLine, PublishedSource};
use crate::ocr::search::{SearchError, SearchIndexes, SearchResponse};
use crate::ocr::store::{page_path, read_page_capped, CappedPage, CappedReadError, PageRead};
use serde::Serialize;
use std::path::Path;
use tauri::{AppHandle, Manager};

/// Most words the text overlay will position for one page. It makes one DOM node per word,
/// so a crafted page must not hand it millions; past this the page becomes one fallback
/// block over its text. A real page has far fewer words than this.
const TEXT_LAYER_WORD_LIMIT: usize = 10_000;

/// Most lines the overlay will render for one page; each line is a wrapper element.
const TEXT_LAYER_LINE_LIMIT: usize = 5_000;

/// Most UTF-8 bytes the synthesized fallback carries when positioned lines are dropped and
/// the layer has no text of its own. Bytes, not characters, bound its memory and IPC size. A
/// layer's real text is kept whole (the page read cap bounds it): it is the copyable content.
const TEXT_LAYER_FALLBACK_BYTES: usize = 200_000;

/// Why a page file could not be read for the text layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum InvalidReason {
    /// The file is larger than the 64 MB page cap.
    TooLarge,
    /// Opening or reading the file failed.
    Io,
    /// The path is not a regular file, or the bytes are not a valid page.
    Invalid,
}

impl InvalidReason {
    /// The wire tag, also used in `pageRevision`.
    fn tag(self) -> &'static str {
        match self {
            Self::TooLarge => "tooLarge",
            Self::Io => "io",
            Self::Invalid => "invalid",
        }
    }
}

/// One page's published layer for the hidden text overlay.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextLayerView {
    /// The zero-based page index.
    pub page: usize,
    /// `page:<sha256>` of the page file, `""` when it is missing, or `error:<reason>`.
    pub page_revision: String,
    /// Which layer won, mirroring `published_text`; null when none did.
    pub source: Option<PublishedSource>,
    /// The winning layer's text; null exactly when `source` is.
    pub text: Option<String>,
    /// The winning layer's lines with normalised boxes.
    pub lines: Vec<PublishedLine>,
    /// Why the page file could not be read; absent when it was missing or readable.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub invalid_reason: Option<InvalidReason>,
}

/// The view of one capped page read. A read error keeps the page's shape and reports the
/// reason instead of failing the command, so one bad page never blanks the overlay.
fn text_layer_view(page: usize, read: Result<CappedPage, CappedReadError>) -> TextLayerView {
    let (page_revision, read) = match read {
        Ok(read) => (read.revision, read.page),
        Err(error) => {
            let reason = match error {
                CappedReadError::TooLarge => InvalidReason::TooLarge,
                CappedReadError::Io(_) => InvalidReason::Io,
                CappedReadError::Invalid(_) => InvalidReason::Invalid,
            };
            return TextLayerView {
                page,
                page_revision: format!("error:{}", reason.tag()),
                source: None,
                text: None,
                lines: Vec::new(),
                invalid_reason: Some(reason),
            };
        }
    };
    let value = match read {
        PageRead::Missing => None,
        PageRead::Valid(value) => Some(value),
        // `read_page_capped` reports a parse failure as an error, never as this.
        PageRead::Invalid(_) => {
            return TextLayerView {
                page,
                page_revision: "error:invalid".into(),
                source: None,
                text: None,
                lines: Vec::new(),
                invalid_reason: Some(InvalidReason::Invalid),
            }
        }
    };
    match value.and_then(|value| published_layer(&value)) {
        Some(layer) => {
            let words: usize = layer.lines.iter().map(|line| line.words.len()).sum();
            // The overlay makes one node per word and one wrapper per line; a crafted page
            // over either cap keeps a single fallback block instead.
            let over = words > TEXT_LAYER_WORD_LIMIT || layer.lines.len() > TEXT_LAYER_LINE_LIMIT;
            // A layer with lines but empty text would leave the fallback with nothing to
            // copy, so its words are joined (bounded) when the lines are dropped.
            let fallback = (over && layer.text.is_empty()).then(|| bounded_words(&layer.lines));
            let lines = if over { Vec::new() } else { layer.lines };
            TextLayerView {
                page,
                page_revision,
                source: Some(layer.source),
                text: Some(fallback.unwrap_or(layer.text)),
                lines,
                invalid_reason: None,
            }
        }
        None => TextLayerView {
            page,
            page_revision,
            source: None,
            text: None,
            lines: Vec::new(),
            invalid_reason: None,
        },
    }
}

/// The largest char boundary of `text` not past `limit`.
fn floor_char_boundary(text: &str, limit: usize) -> usize {
    let mut end = limit.min(text.len());
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    end
}

/// The dropped words joined in order, bounded so the fallback stays cheap to send and render.
fn bounded_words(lines: &[PublishedLine]) -> String {
    let mut text = String::new();
    for line in lines {
        for word in &line.words {
            if !text.is_empty() {
                text.push(' ');
            }
            let remaining = TEXT_LAYER_FALLBACK_BYTES.saturating_sub(text.len());
            if word.text.len() >= remaining {
                // One word can be huge, so cut it (on a char boundary) and the byte budget
                // is enforced before anything past it is appended.
                text.push_str(&word.text[..floor_char_boundary(&word.text, remaining)]);
                return text;
            }
            text.push_str(&word.text);
        }
    }
    text
}

/// Read one page's published layer for the hidden text overlay.
fn text_layer_core(root: &Path, page: usize) -> Result<TextLayerView, TextCommandError> {
    let key = canonical_key(root).map_err(TextCommandError::from_book)?;
    let meta = light_meta(&key)?;
    if page >= meta.pages.len() {
        return Err(TextCommandError::invalid("page out of range"));
    }
    let path = page_path(&key, page, meta.pages.len());
    Ok(text_layer_view(page, read_page_capped(&path)))
}

/// Read one page's published layer for the hidden text overlay.
#[tauri::command]
pub async fn text_layer(root: String, page: usize) -> Result<TextLayerView, TextCommandError> {
    blocking_text(move || text_layer_core(Path::new(&root), page)).await
}

/// The error shape the search commands return to the UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchCommandError {
    /// `queryTooLong`, a `BookError` kind, or `Internal`.
    pub kind: String,
    /// Text a reader can act on.
    pub message: String,
}

impl SearchCommandError {
    /// The query is over the scalar limit after normalization.
    fn query_too_long() -> Self {
        Self {
            kind: "queryTooLong".into(),
            message: "query too long — 200 characters after normalization".into(),
        }
    }

    /// A background task failed to run.
    fn internal(message: impl Into<String>) -> Self {
        Self {
            kind: "Internal".into(),
            message: message.into(),
        }
    }

    /// A book-level failure, in the shared command error taxonomy.
    fn from_book(error: BookError) -> Self {
        let command = CommandError::from(error);
        Self {
            kind: command.kind,
            message: command.message,
        }
    }
}

impl From<SearchError> for SearchCommandError {
    fn from(error: SearchError) -> Self {
        match error {
            SearchError::QueryTooLong => Self::query_too_long(),
            SearchError::Book(error) => Self::from_book(error),
        }
    }
}

/// Run search work on the blocking pool, the same shape as `blocking_text`.
async fn blocking_search<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, SearchCommandError> + Send + 'static,
) -> Result<T, SearchCommandError> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|error| {
            SearchCommandError::internal(format!("a background task failed: {error}"))
        })?
}

fn search_indexes(app: &AppHandle) -> Result<tauri::State<'_, SearchIndexes>, SearchCommandError> {
    app.try_state::<SearchIndexes>()
        .ok_or_else(|| SearchCommandError::internal("search is not available in this run"))
}

/// Search one book's published text.
#[tauri::command]
pub async fn search_text(
    app: AppHandle,
    root: String,
    query: String,
) -> Result<SearchResponse, SearchCommandError> {
    blocking_search(move || {
        let indexes = search_indexes(&app)?;
        indexes
            .search(Path::new(&root), &query)
            .map_err(SearchCommandError::from)
    })
    .await
}

/// The opaque text revision of one book, for polling while results are open.
#[tauri::command]
pub async fn book_text_revision(
    app: AppHandle,
    root: String,
) -> Result<String, SearchCommandError> {
    blocking_search(move || {
        let indexes = search_indexes(&app)?;
        indexes
            .book_text_revision(Path::new(&root))
            .map_err(SearchCommandError::from_book)
    })
    .await
}

#[cfg(test)]
#[path = "search_tests.rs"]
mod tests;
