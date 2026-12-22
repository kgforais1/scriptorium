//! Text-panel commands: read and mutate the curator layer under the shared book/job lock.
// policy:file-size allow=950 reason=view DTOs, lock authority, and every text command share one wire contract

use super::ocr::OcrStatusView;
use super::session::canonical_key;
use crate::book_format::BookMeta;
use crate::library::command_error::CommandError;
use crate::library::load::{load_book, parse_meta, read_meta_text};
use crate::library::sweep::{try_lock_dir, TryLock, JOB_LOCK};
use crate::library::{now_rfc3339, BookError};
use crate::ocr::curator::{
    curator_revision, curator_state, effective_reviewed, invalid_revision, legacy_text,
    ocr_revision, page_revision, repair_page_file, restore_curator, restore_curator_inheriting,
    save_curator_text, save_curator_text_inheriting, set_curator_reviewed,
    set_curator_reviewed_inheriting, set_curator_skipped, skipped_marker, synthesised_lines,
    CuratorError, CuratorLine, CuratorMutation, CuratorRestoreRequest, CuratorSaveLine,
    CuratorSaveRequest, CuratorSaveWord, CuratorSourceBase, CuratorState, CuratorWrite,
};
use crate::ocr::engine::EngineId;
use crate::ocr::job::{JobState, OcrJobs};
use crate::ocr::store::{
    count_text_pages, ocr_layer, page_path, published_text, read_index, read_page, write_index,
    Entry, OcrIndex, PageRead, Summary,
};
use serde::Serialize;
use serde_json::Value;
use std::path::Path;
use tauri::{AppHandle, Emitter, Manager};

/// The error shape the text commands return to the UI.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextCommandError {
    /// One of `Busy`, `Conflict`, `RepairRequired`, `Invalid`, `Internal`, or a `BookError` kind.
    pub kind: String,
    /// Text a reader can act on.
    pub message: String,
    /// The current revision on a conflict.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    /// The current curator layer on a conflict.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub curator: Option<Value>,
    /// The current OCR status when an active run makes the command busy.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<Box<OcrStatusView>>,
}

impl TextCommandError {
    fn internal(message: impl Into<String>) -> Self {
        Self {
            kind: "Internal".into(),
            message: message.into(),
            revision: None,
            curator: None,
            status: None,
        }
    }

    fn busy(jobs: &OcrJobs, root: &Path) -> Self {
        let status = crate::ocr::status::book_status(root, jobs)
            .ok()
            .and_then(|status| OcrStatusView::try_from(status).ok())
            .map(Box::new);
        let message = match status.as_deref().map(|view| &view.state) {
            Some(JobState::Running | JobState::Cancelling) => {
                "Text recognition is running; editing resumes when it finishes."
            }
            _ => "Another window is updating this book's text; try again when it finishes.",
        };
        Self {
            kind: "Busy".into(),
            message: message.into(),
            revision: None,
            curator: None,
            status,
        }
    }

    pub(crate) fn invalid(message: impl Into<String>) -> Self {
        Self {
            kind: "Invalid".into(),
            message: message.into(),
            revision: None,
            curator: None,
            status: None,
        }
    }

    pub(crate) fn from_book(error: BookError) -> Self {
        let command = CommandError::from(error);
        Self {
            kind: command.kind,
            message: command.message,
            revision: None,
            curator: None,
            status: None,
        }
    }

    fn from_curator(error: CuratorError) -> Self {
        match error {
            CuratorError::Conflict { revision, curator } => Self {
                kind: "Conflict".into(),
                message: "The text changed while you were editing. Reload and try again.".into(),
                revision: Some(revision),
                curator,
                status: None,
            },
            CuratorError::RepairRequired => Self {
                kind: "RepairRequired".into(),
                message: "This page file is invalid. Repair it first.".into(),
                revision: None,
                curator: None,
                status: None,
            },
            CuratorError::Invalid(reason) => Self::invalid(reason),
            CuratorError::Storage(error) => Self::from_book(*error),
        }
    }
}

/// One word in the panel view.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextWordView {
    /// The word text.
    pub text: String,
    /// Its box, or null.
    pub bbox: Option<[f64; 4]>,
}

/// One line in the panel view.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextLineView {
    /// The line text.
    pub text: String,
    /// The union box, or null.
    pub bbox: Option<[f64; 4]>,
    /// The line's words.
    pub words: Vec<TextWordView>,
}

/// The receipt for an explicit repair in the panel view.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextRepairView {
    /// The backup path relative to the package.
    pub backup: String,
    /// When the repair ran, RFC 3339.
    pub at: String,
    /// Layers or text fields salvaged from the invalid file.
    pub salvaged: Vec<String>,
}

/// One previous curator revision in the panel view.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextHistoryView {
    /// The previous text.
    pub text: String,
    /// The previous lines with boxes.
    pub lines: Vec<TextLineView>,
    /// When the previous layer was written, RFC 3339.
    pub updated_at: String,
    /// Optional note for the revision.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Whether the previous text was reviewed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reviewed: Option<bool>,
    /// When the previous text was reviewed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reviewed_at: Option<String>,
}

/// The curator layer as the panel sees it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextLayerView {
    /// The curator text, if any.
    pub text: Option<String>,
    /// The curator lines with boxes.
    pub lines: Vec<TextLineView>,
    /// Whether the current text was reviewed.
    pub reviewed: bool,
    /// When it was reviewed.
    pub reviewed_at: Option<String>,
    /// The skip marker: true = skipped, false = explicitly unskipped, null = no marker.
    pub skipped: Option<bool>,
    /// Whether the layer came from the open legacy shape.
    pub legacy: bool,
    /// The last mutation's idempotency id.
    pub last_change_id: Option<String>,
    /// The repair receipt, when the page was repaired.
    pub repair: Option<TextRepairView>,
    /// Previous new-shape revisions, oldest first.
    pub history: Vec<TextHistoryView>,
}

/// A page's text state for the panel.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextView {
    /// The simplified package root.
    pub root: String,
    /// The zero-based page index.
    pub page: usize,
    /// Full page-file revision used for external-change polling.
    pub page_revision: String,
    /// Curator revision used as the base for mutations, or `invalid:<hash>` for repair.
    pub base_revision: String,
    /// The published text.
    pub published_text: Option<String>,
    /// The curator layer view.
    pub curator: Option<TextLayerView>,
    /// The raw OCR layer with words and confidence, when present.
    pub ocr: Option<Value>,
    /// The OCR layer revision the draft's `sourceBase: "ocr"` keys were drafted against.
    pub ocr_revision: String,
    /// The PDF text layer, when present.
    pub pdf_text: Option<String>,
    /// Why the page file is invalid, when it is.
    pub invalid_reason: Option<String>,
}

/// A same-instance notification that a page's text changed.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextChangedEvent {
    /// The simplified package root.
    pub root: String,
    /// The page index.
    pub page: usize,
    /// The new curator revision (the next base).
    pub revision: String,
    /// The full page-file revision.
    pub page_revision: String,
}

#[derive(Debug)]
struct TextMutation {
    view: TextView,
    event: TextChangedEvent,
}

fn lines_view(lines: &[CuratorLine]) -> Vec<TextLineView> {
    lines
        .iter()
        .map(|line| TextLineView {
            text: line.text.clone(),
            bbox: line.bbox,
            words: line
                .words
                .iter()
                .map(|word| TextWordView {
                    text: word.text.clone(),
                    bbox: word.bbox,
                })
                .collect(),
        })
        .collect()
}

fn simplified(key: &Path) -> String {
    dunce::simplified(key)
        .to_str()
        .unwrap_or_default()
        .to_string()
}

fn view_at(key: &Path, page: usize, meta: &BookMeta) -> Result<TextView, TextCommandError> {
    let path = page_path(key, page, meta.pages.len());
    let page_revision = page_revision(&path).map_err(TextCommandError::from_curator)?;
    let root = simplified(key);
    let read = read_page(&path).map_err(TextCommandError::from_book)?;
    match read {
        PageRead::Missing => Ok(TextView {
            root,
            page,
            page_revision,
            base_revision: String::new(),
            published_text: None,
            curator: None,
            ocr: None,
            ocr_revision: String::new(),
            pdf_text: None,
            invalid_reason: None,
        }),
        PageRead::Invalid(reason) => {
            let base_revision = invalid_revision(&path).map_err(TextCommandError::from_curator)?;
            Ok(TextView {
                root,
                page,
                page_revision,
                base_revision,
                published_text: None,
                curator: None,
                ocr: None,
                ocr_revision: String::new(),
                pdf_text: None,
                invalid_reason: Some(reason),
            })
        }
        PageRead::Valid(value) => {
            let base_revision = curator_revision(&value)
                .map_err(TextCommandError::invalid)?
                .unwrap_or_default();
            let curator = match curator_state(&value).map_err(TextCommandError::invalid)? {
                CuratorState::Missing => None,
                CuratorState::Legacy(layer) => {
                    let text = legacy_text(&layer);
                    let raw_lines = text.as_deref().map(synthesised_lines).unwrap_or_default();
                    Some(TextLayerView {
                        lines: lines_view(&raw_lines),
                        text,
                        reviewed: false,
                        reviewed_at: None,
                        skipped: None,
                        legacy: true,
                        last_change_id: None,
                        repair: None,
                        history: Vec::new(),
                    })
                }
                CuratorState::New(layer) => Some(TextLayerView {
                    text: layer.text.clone(),
                    lines: lines_view(layer.lines.as_deref().unwrap_or(&[])),
                    reviewed: effective_reviewed(&value, &layer),
                    reviewed_at: layer.reviewed_at.clone(),
                    skipped: layer.skipped,
                    legacy: false,
                    last_change_id: layer.last_change_id.clone(),
                    repair: layer.repair.as_ref().map(|repair| TextRepairView {
                        backup: repair.backup.clone(),
                        at: repair.at.clone(),
                        salvaged: repair.salvaged.clone(),
                    }),
                    history: layer
                        .history
                        .as_deref()
                        .unwrap_or(&[])
                        .iter()
                        .map(|entry| TextHistoryView {
                            text: entry.text.clone(),
                            lines: lines_view(&entry.lines),
                            updated_at: entry.updated_at.clone(),
                            note: entry.note.clone(),
                            reviewed: entry.reviewed,
                            reviewed_at: entry.reviewed_at.clone(),
                        })
                        .collect(),
                }),
            };
            let layers = value.get("layers");
            let ocr = layers.and_then(|layers| layers.get("ocr")).cloned();
            let ocr_revision = ocr_revision(&value);
            let pdf_text = layers
                .and_then(|layers| layers.get("pdf"))
                .and_then(|pdf| pdf.get("text"))
                .and_then(Value::as_str)
                .map(str::to_string);
            let published = published_text(&value).map(str::to_string);
            Ok(TextView {
                root,
                page,
                page_revision,
                base_revision,
                published_text: published,
                curator,
                ocr,
                ocr_revision,
                pdf_text,
                invalid_reason: None,
            })
        }
    }
}

/// Read a page's `meta.json` without re-checking every page image and original file. The
/// schema and `BookMeta::validate` still run, so the page count stays safe for locating the
/// page file; the read-only panel polls this every 2 seconds and must not hash whole books.
pub(crate) fn light_meta(key: &Path) -> Result<BookMeta, TextCommandError> {
    let text = read_meta_text(&key.join("meta.json")).map_err(TextCommandError::from_book)?;
    parse_meta(&text).map_err(TextCommandError::from_book)
}

/// Read a page's text state.
fn read_text_core(root: &Path, page: usize) -> Result<TextView, TextCommandError> {
    let key = canonical_key(root).map_err(TextCommandError::from_book)?;
    let meta = light_meta(&key)?;
    if page >= meta.pages.len() {
        return Err(TextCommandError::invalid("page out of range"));
    }
    view_at(&key, page, &meta)
}

/// Refresh the page's cached index entry after a mutation.
///
/// `withText` is recounted from the page files rather than adjusted by a delta: the cached count
/// was taken for a page state this mutation may not describe. A repaired page that salvaged OCR
/// text was invalid when the count was taken, so a delta would add a second contribution for the
/// one page; a same-`changeId` retry after a page save whose index write failed reads the new page
/// on both sides, so a delta would omit the change. A recount keeps the cached count exact.
fn update_index_after_text(
    key: &Path,
    page: usize,
    meta: &BookMeta,
    old_index: Option<OcrIndex>,
    write: &CuratorWrite,
    reset_status: bool,
) -> Result<(), TextCommandError> {
    let Some(mut index) = old_index else {
        return Ok(());
    };
    let with_text = count_text_pages(key, meta);
    let marker = skipped_marker(&write.page);
    let old_skipped = matches!(index.pages.get(&page), Some(Entry::Skipped));
    if reset_status || marker == Some(true) || (marker == Some(false) && old_skipped) {
        let entry = if marker == Some(true) {
            Entry::Skipped
        } else if let Some(layer) = ocr_layer(&write.page) {
            if layer.is_current(&EngineId(index.engine.clone()), &meta.pages[page].sha256) {
                Entry::Done {
                    image_sha256: layer.image_sha256,
                    run_id: layer.run_id,
                }
            } else {
                Entry::Pending
            }
        } else {
            Entry::Pending
        };
        index.pages.insert(page, entry);
    }
    index.summary = Summary::of(&index.pages, with_text);
    index.updated_at = now_rfc3339();
    write_index(key, &index).map_err(TextCommandError::from_book)
}

fn with_book_lock(
    jobs: &OcrJobs,
    root: &Path,
    page: usize,
    reset_status: bool,
    work: impl FnOnce(&Path, &BookMeta, Option<bool>) -> Result<CuratorWrite, CuratorError>,
) -> Result<TextMutation, TextCommandError> {
    let key = canonical_key(root).map_err(TextCommandError::from_book)?;
    let loaded = load_book(&key).map_err(TextCommandError::from_book)?;
    let count = loaded.meta.pages.len();
    if page >= count {
        return Err(TextCommandError::invalid("page out of range"));
    }
    let ocr = key.join("ocr");
    std::fs::create_dir_all(&ocr).map_err(|error| {
        TextCommandError::from_book(BookError::OcrStorage {
            path: ocr.clone(),
            error: error.to_string(),
        })
    })?;
    let file = match try_lock_dir(&ocr, JOB_LOCK).map_err(TextCommandError::from_book)? {
        TryLock::Held => return Err(TextCommandError::busy(jobs, &key)),
        TryLock::Acquired(file) => file,
        TryLock::Absent => {
            return Err(TextCommandError::from_book(BookError::OcrStorage {
                path: ocr,
                error: "the ocr directory disappeared".into(),
            }))
        }
    };
    let write_lock = jobs.write_lock(&key);
    let guard = write_lock
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    let old_index = read_index(&key);
    let inherited = old_index
        .as_ref()
        .and_then(|index| index.pages.get(&page))
        .is_some_and(|entry| matches!(entry, Entry::Skipped))
        .then_some(true);
    let write = work(&key, &loaded.meta, inherited).map_err(TextCommandError::from_curator)?;
    update_index_after_text(&key, page, &loaded.meta, old_index, &write, reset_status)?;
    let view = view_at(&key, page, &loaded.meta)?;
    drop(guard);
    drop(file);
    let event = TextChangedEvent {
        root: view.root.clone(),
        page,
        revision: view.base_revision.clone(),
        page_revision: view.page_revision.clone(),
    };
    Ok(TextMutation { view, event })
}

/// Save edited curator text.
fn save_text_core(
    jobs: &OcrJobs,
    root: &Path,
    page: usize,
    request: &CuratorSaveRequest,
) -> Result<TextMutation, TextCommandError> {
    with_book_lock(jobs, root, page, false, |key, meta, inherited| {
        let path = page_path(key, page, meta.pages.len());
        match inherited {
            Some(skip) => save_curator_text_inheriting(&path, request, Some(skip)),
            None => save_curator_text(&path, request),
        }
    })
}

/// Set or clear the reviewed mark.
fn reviewed_text_core(
    jobs: &OcrJobs,
    root: &Path,
    page: usize,
    reviewed: bool,
    request: &CuratorMutation,
) -> Result<TextMutation, TextCommandError> {
    with_book_lock(jobs, root, page, false, |key, meta, inherited| {
        let path = page_path(key, page, meta.pages.len());
        match inherited {
            Some(skip) => set_curator_reviewed_inheriting(&path, reviewed, request, Some(skip)),
            None => set_curator_reviewed(&path, reviewed, request),
        }
    })
}

/// Set or clear the do-not-OCR marker.
fn skipped_text_core(
    jobs: &OcrJobs,
    root: &Path,
    page: usize,
    skipped: bool,
    request: &CuratorMutation,
) -> Result<TextMutation, TextCommandError> {
    with_book_lock(jobs, root, page, true, |key, meta, _| {
        let path = page_path(key, page, meta.pages.len());
        set_curator_skipped(&path, skipped, request)
    })
}

/// Restore a history revision.
fn restore_text_core(
    jobs: &OcrJobs,
    root: &Path,
    page: usize,
    request: &CuratorRestoreRequest,
) -> Result<TextMutation, TextCommandError> {
    with_book_lock(jobs, root, page, false, |key, meta, inherited| {
        let path = page_path(key, page, meta.pages.len());
        match inherited {
            Some(skip) => restore_curator_inheriting(&path, request, Some(skip)),
            None => restore_curator(&path, request),
        }
    })
}

/// Repair an invalid page file.
fn repair_text_core(
    jobs: &OcrJobs,
    root: &Path,
    page: usize,
    base_revision: &str,
    change_id: &str,
) -> Result<TextMutation, TextCommandError> {
    with_book_lock(jobs, root, page, true, |key, meta, _| {
        repair_page_file(key, page, meta.pages.len(), base_revision, change_id)
    })
}

/// Import a UTF-8 text file as a new curator transcription.
fn import_text_core(
    jobs: &OcrJobs,
    root: &Path,
    page: usize,
    source: &Path,
    base_revision: &str,
    change_id: &str,
    note: Option<String>,
) -> Result<TextMutation, TextCommandError> {
    let metadata = std::fs::metadata(source).map_err(|error| {
        TextCommandError::invalid(format!("cannot read {}: {error}", source.display()))
    })?;
    // A FIFO or device reports a size of zero and blocks `read` until a writer opens it, so the
    // source must be a regular file before the size check and the read.
    if !metadata.is_file() {
        return Err(TextCommandError::invalid(
            "the import source must be a regular file",
        ));
    }
    if metadata.len() > 1_048_576 {
        return Err(TextCommandError::invalid(
            "the text file is larger than 1 MiB",
        ));
    }
    let bytes = std::fs::read(source).map_err(|error| {
        TextCommandError::invalid(format!("cannot read {}: {error}", source.display()))
    })?;
    if bytes.len() > 1_048_576 {
        return Err(TextCommandError::invalid(
            "the text file is larger than 1 MiB",
        ));
    }
    if bytes.contains(&0)
        || bytes
            .iter()
            .any(|byte| *byte < 0x20 && !matches!(*byte, b'\n' | b'\r' | b'\t' | 0x0b | 0x0c))
    {
        return Err(TextCommandError::invalid(
            "the text file looks binary; choose a UTF-8 text file",
        ));
    }
    let text = String::from_utf8(bytes)
        .map_err(|_| TextCommandError::invalid("the text file is not UTF-8"))?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    let body = normalized.strip_suffix('\n').unwrap_or(&normalized);
    if body.trim().is_empty() {
        return Err(TextCommandError::invalid("the text file is empty"));
    }
    let lines = body
        .split('\n')
        .map(|line| CuratorSaveLine {
            words: line
                .split_whitespace()
                .map(|word| CuratorSaveWord {
                    text: word.to_string(),
                    source: None,
                })
                .collect(),
        })
        .collect();
    let file_name = source
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("text")
        .to_string();
    let import_note = match note {
        Some(extra) if !extra.trim().is_empty() => {
            format!("Imported from {file_name}: {}", extra.trim())
        }
        _ => format!("Imported from {file_name}"),
    };
    let request = CuratorSaveRequest {
        source_base: CuratorSourceBase::None,
        base_revision: base_revision.to_string(),
        ocr_revision: None,
        change_id: change_id.to_string(),
        lines,
        note: Some(import_note),
    };
    save_text_core(jobs, root, page, &request)
}

fn jobs_state(app: &AppHandle) -> Result<tauri::State<'_, OcrJobs>, TextCommandError> {
    app.try_state::<OcrJobs>()
        .ok_or_else(|| TextCommandError::internal("OCR is not available in this run"))
}

pub(crate) async fn blocking_text<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, TextCommandError> + Send + 'static,
) -> Result<T, TextCommandError> {
    tauri::async_runtime::spawn_blocking(work)
        .await
        .map_err(|error| TextCommandError::internal(format!("a background task failed: {error}")))?
}

fn emit_changed(app: &AppHandle, event: &TextChangedEvent) {
    let _ = app.emit("text-changed", event);
}

/// Read a page's text state.
#[tauri::command]
pub async fn read_text(root: String, page: usize) -> Result<TextView, TextCommandError> {
    blocking_text(move || read_text_core(Path::new(&root), page)).await
}

/// Save edited curator text.
#[tauri::command]
pub async fn save_text(
    app: AppHandle,
    root: String,
    page: usize,
    request: CuratorSaveRequest,
) -> Result<TextView, TextCommandError> {
    blocking_text(move || {
        let jobs = jobs_state(&app)?;
        let result = save_text_core(&jobs, Path::new(&root), page, &request)?;
        emit_changed(&app, &result.event);
        Ok(result.view)
    })
    .await
}

/// Import a text file as a curator transcription.
#[tauri::command]
pub async fn import_text(
    app: AppHandle,
    root: String,
    page: usize,
    path: String,
    base_revision: String,
    change_id: String,
    note: Option<String>,
) -> Result<TextView, TextCommandError> {
    blocking_text(move || {
        let jobs = jobs_state(&app)?;
        let result = import_text_core(
            &jobs,
            Path::new(&root),
            page,
            Path::new(&path),
            &base_revision,
            &change_id,
            note,
        )?;
        emit_changed(&app, &result.event);
        Ok(result.view)
    })
    .await
}

/// Restore a history revision.
#[tauri::command]
pub async fn restore_text(
    app: AppHandle,
    root: String,
    page: usize,
    request: CuratorRestoreRequest,
) -> Result<TextView, TextCommandError> {
    blocking_text(move || {
        let jobs = jobs_state(&app)?;
        let result = restore_text_core(&jobs, Path::new(&root), page, &request)?;
        emit_changed(&app, &result.event);
        Ok(result.view)
    })
    .await
}

/// Set or clear the reviewed mark.
#[tauri::command]
pub async fn set_text_reviewed(
    app: AppHandle,
    root: String,
    page: usize,
    reviewed: bool,
    request: CuratorMutation,
) -> Result<TextView, TextCommandError> {
    blocking_text(move || {
        let jobs = jobs_state(&app)?;
        let result = reviewed_text_core(&jobs, Path::new(&root), page, reviewed, &request)?;
        emit_changed(&app, &result.event);
        Ok(result.view)
    })
    .await
}

/// Set or clear the do-not-OCR marker.
#[tauri::command]
pub async fn set_text_skipped(
    app: AppHandle,
    root: String,
    page: usize,
    skipped: bool,
    request: CuratorMutation,
) -> Result<TextView, TextCommandError> {
    blocking_text(move || {
        let jobs = jobs_state(&app)?;
        let result = skipped_text_core(&jobs, Path::new(&root), page, skipped, &request)?;
        emit_changed(&app, &result.event);
        Ok(result.view)
    })
    .await
}

/// Repair an invalid page file.
#[tauri::command]
pub async fn repair_text_page(
    app: AppHandle,
    root: String,
    page: usize,
    base_revision: String,
    change_id: String,
) -> Result<TextView, TextCommandError> {
    blocking_text(move || {
        let jobs = jobs_state(&app)?;
        let result = repair_text_core(&jobs, Path::new(&root), page, &base_revision, &change_id)?;
        emit_changed(&app, &result.event);
        Ok(result.view)
    })
    .await
}

#[cfg(test)]
#[path = "text_tests.rs"]
mod tests;
