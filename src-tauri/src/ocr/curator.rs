//! The M2c curator layer: legacy fallback, word-box mapping, history, and optimistic mutations.
//!
//! The page file remains the source of truth. A new curator layer is marked `format:
//! "curator-v1"`; an object without the marker is the open legacy shape M2a allowed. This module
//! computes word boxes from source references in the request, never from a text diff, and keeps
//! the lock and command layers outside so the pure mutations can be tested directly.
// policy:file-size allow=900 reason=curator wire types, revision rules, mutations, and the bounded text synthesis used by search and the text layer share one contract; the two reviewed-transcript identity fields and the effective-state snapshot share it too

use super::store::{ocr_layer, read_page, write_json, PageRead};
use crate::library::{now_rfc3339, BookError};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::Path;

mod boxes;
mod repair;
mod reviewed;
pub(crate) use repair::repair_page_file;
pub(crate) use reviewed::effective_reviewed;
use reviewed::pdf_text_sha256;

const CURATOR_FORMAT: &str = "curator-v1";
const HISTORY_MAX: usize = 20;
const HISTORY_BYTES_MAX: usize = 256 * 1024;
const CHANGE_ID_MAX: usize = 128;

/// One word in the curator layer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct CuratorWord {
    /// The word text.
    pub text: String,
    /// Normalized box, or null when no source box exists.
    pub bbox: Option<[f64; 4]>,
}

/// One curator line. An empty line with no words and `bbox: null` is a paragraph break.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct CuratorLine {
    /// The line's words joined with one space.
    pub text: String,
    /// The union of the word boxes, or null.
    pub bbox: Option<[f64; 4]>,
    /// The line's words.
    pub words: Vec<CuratorWord>,
}

/// One previous text state in history.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct CuratorSnapshot {
    /// The previous text.
    pub text: String,
    /// The previous lines.
    pub lines: Vec<CuratorLine>,
    /// When the previous layer was written.
    pub updated_at: String,
    /// Optional note for this revision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Whether the previous text was reviewed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewed: Option<bool>,
    /// When the previous text was reviewed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewed_at: Option<String>,
}

/// The receipt for an explicit repair of an invalid page file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct CuratorRepair {
    /// Backup path relative to the package, under `ocr/repair-backups/`.
    pub backup: String,
    /// When the repair ran.
    pub at: String,
    /// Layers or text fields salvaged from the invalid file.
    #[serde(default)]
    pub salvaged: Vec<String>,
}

/// A new-shape curator layer (`format: "curator-v1"`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct CuratorLayer {
    /// Always `curator-v1`.
    pub format: String,
    /// Revision token for optimistic mutations.
    pub updated_at: String,
    /// Published curator text, when the layer has a transcription or correction.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Curator lines and word boxes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lines: Option<Vec<CuratorLine>>,
    /// Whether the text was reviewed; text changes clear it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewed: Option<bool>,
    /// When it was reviewed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewed_at: Option<String>,
    /// The `ocr.runId` the mark was set on, when the page had an OCR layer. The mark covers
    /// that transcript identity, so a replacement run clears it whatever the clocks say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewed_run_id: Option<String>,
    /// The sha256 of the `pdf` text the mark was set on, when the page had no OCR layer. The
    /// mark covers that transcript identity, so a first OCR run clears it whatever the clocks
    /// say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewed_pdf_sha256: Option<String>,
    /// Whether OCR is suppressed; false is an explicit unskip.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skipped: Option<bool>,
    /// The last mutation's idempotency id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_change_id: Option<String>,
    /// Previous new-shape text states, oldest first, bounded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history: Option<Vec<CuratorSnapshot>>,
    /// Repair receipt, when this layer was written by a repair.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repair: Option<CuratorRepair>,
    /// The original legacy object, preserved outside the history cap.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legacy: Option<Value>,
}

/// The current curator layer of a valid page.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum CuratorState {
    /// No curator layer.
    Missing,
    /// An open legacy object without the `curator-v1` marker.
    Legacy(Value),
    /// A new-shape layer.
    New(Box<CuratorLayer>),
}

/// Why a curator mutation did not write.
#[derive(Debug)]
pub(crate) enum CuratorError {
    /// The base revision is stale; the current layer is returned.
    Conflict {
        /// The current revision token.
        revision: String,
        /// The current curator layer, or null when none exists.
        curator: Option<Value>,
    },
    /// The page file is invalid and must be repaired first.
    RepairRequired,
    /// The request is invalid (source keys, words, change id, missing history).
    Invalid(String),
    /// A storage error.
    Storage(Box<BookError>),
}

impl From<BookError> for CuratorError {
    fn from(error: BookError) -> Self {
        Self::Storage(Box::new(error))
    }
}

impl std::fmt::Display for CuratorError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Conflict { revision, curator } => write!(
                f,
                "conflict at revision {revision} (current layer: {})",
                if curator.is_some() {
                    "present"
                } else {
                    "missing"
                }
            ),
            Self::RepairRequired => f.write_str("repair the page file first"),
            Self::Invalid(reason) => f.write_str(reason),
            Self::Storage(error) => write!(f, "{error}"),
        }
    }
}

/// The result of a successful curator mutation.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CuratorWrite {
    /// The merged page that was written.
    pub page: Value,
    /// The new revision token.
    pub revision: String,
    /// The new curator layer.
    pub layer: CuratorLayer,
}

/// A source reference: `[line, word]` in the declared base layer.
pub(crate) type SourceKey = [usize; 2];

/// The layer source keys index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CuratorSourceBase {
    /// The current curator layer's words.
    Curator,
    /// The OCR layer's words.
    Ocr,
    /// No sources; used by imports and new transcriptions.
    None,
}

impl<'de> Deserialize<'de> for CuratorSourceBase {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        match value.as_str() {
            "curator" => Ok(Self::Curator),
            "ocr" => Ok(Self::Ocr),
            "none" => Ok(Self::None),
            other => Err(serde::de::Error::custom(format!(
                "unknown sourceBase {other:?}"
            ))),
        }
    }
}

/// One word in a save request.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct CuratorSaveWord {
    /// The word text (no whitespace).
    pub text: String,
    /// Source keys in the declared base layer, or null for a new word.
    #[serde(default)]
    pub source: Option<Vec<SourceKey>>,
}

/// One line in a save request.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct CuratorSaveLine {
    /// The line's words; empty for a paragraph break.
    pub words: Vec<CuratorSaveWord>,
}

/// A save/import request.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct CuratorSaveRequest {
    /// Where `source` keys point.
    pub source_base: CuratorSourceBase,
    /// The curator revision the editor loaded, or `""` when none.
    pub base_revision: String,
    /// The OCR layer revision ([`ocr_revision`]) the editor loaded, for `sourceBase: "ocr"`.
    /// Omitted is read as `""`, so a save against an existing OCR layer it did not name is a
    /// conflict rather than a silent remapping.
    #[serde(default)]
    pub ocr_revision: Option<String>,
    /// Idempotency id for this save.
    pub change_id: String,
    /// The edited lines.
    pub lines: Vec<CuratorSaveLine>,
    /// Optional note stored on the previous state's history entry.
    #[serde(default)]
    pub note: Option<String>,
}

/// A metadata mutation request.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct CuratorMutation {
    /// The curator revision the editor loaded, or `""` when none.
    pub base_revision: String,
    /// Idempotency id for this mutation.
    pub change_id: String,
}

/// A history-restore request.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct CuratorRestoreRequest {
    /// The curator revision the editor loaded, or `""` when none.
    pub base_revision: String,
    /// Idempotency id for this restore.
    pub change_id: String,
    /// The history entry to restore.
    pub history_index: usize,
    /// Optional note stored for the current state before restoring.
    #[serde(default)]
    pub note: Option<String>,
}

/// Read the curator layer of a valid page.
pub(crate) fn curator_state(page: &Value) -> Result<CuratorState, String> {
    let Some(layer) = page.get("layers").and_then(|layers| layers.get("curator")) else {
        return Ok(CuratorState::Missing);
    };
    if !layer.is_object() {
        return Err("the curator layer is not an object".into());
    }
    if layer.get("format").and_then(Value::as_str) == Some(CURATOR_FORMAT) {
        let parsed: CuratorLayer =
            serde_json::from_value(layer.clone()).map_err(|e| e.to_string())?;
        if parsed.format != CURATOR_FORMAT {
            return Err("the curator layer format is not curator-v1".into());
        }
        Ok(CuratorState::New(Box::new(parsed)))
    } else {
        Ok(CuratorState::Legacy(layer.clone()))
    }
}

/// The curator skip marker, if a new-shape layer exists.
///
/// Legacy open objects have no skip semantics; a legacy index skip lives in `index.json` and
/// is retained by rebuild and migrated on save/repair (repair also carries a legacy
/// `skipped: true` into the new marker).
pub(crate) fn skipped_marker(page: &Value) -> Option<bool> {
    match curator_state(page).ok()? {
        CuratorState::New(layer) => layer.skipped,
        _ => None,
    }
}

/// The mutation revision token: updatedAt, legacy hash, or empty when no layer exists.
pub(crate) fn state_revision(state: &CuratorState) -> String {
    match state {
        CuratorState::Missing => String::new(),
        CuratorState::New(layer) => layer.updated_at.clone(),
        CuratorState::Legacy(value) => format!("legacy:{}", sha256_hex(&canonical(value))),
    }
}

/// The current revision token of a valid page, or None when it has no curator layer.
pub(crate) fn curator_revision(page: &Value) -> Result<Option<String>, String> {
    let state = curator_state(page)?;
    Ok(match state {
        CuratorState::Missing => None,
        other => Some(state_revision(&other)),
    })
}

/// The OCR layer identity a draft's source keys were drafted against: `ocr:<sha256>` of the
/// layer's canonical JSON, or `""` when the page has no OCR layer. A re-OCR changes it, so a
/// save with `sourceBase: "ocr"` conflicts instead of resolving keys against new boxes.
pub(crate) fn ocr_revision(page: &Value) -> String {
    match page.get("layers").and_then(|layers| layers.get("ocr")) {
        Some(layer) => format!("ocr:{}", sha256_hex(&canonical(layer))),
        None => String::new(),
    }
}

/// The full page revision (all layers) used by panels to notice any external change.
pub(crate) fn page_revision(path: &Path) -> Result<String, CuratorError> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(format!("page:{}", sha256_hex(&bytes))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(CuratorError::Invalid(format!(
            "cannot read {}: {error}",
            path.display()
        ))),
    }
}

/// The base revision token for repairing an invalid page file.
pub(crate) fn invalid_revision(path: &Path) -> Result<String, CuratorError> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(format!("invalid:{}", sha256_hex(&bytes))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(CuratorError::Invalid(format!(
            "cannot read {}: {error}",
            path.display()
        ))),
    }
}

/// Most lines and words one text-only layer may synthesise. The page read cap bounds bytes,
/// not expansion: a file of millions of newlines would otherwise cost far more than its size.
/// The word limit matches the search index's per-book record budget, so a page the index
/// could hold is not dropped here; past either limit the layer keeps its text but no lines.
const SYNTHESIS_LINE_LIMIT: usize = 500_000;
const SYNTHESIS_WORD_LIMIT: usize = 1_500_000;

/// One editor line from one line of text. Boxes are null.
fn synthesised_line(line: &str) -> CuratorLine {
    let words: Vec<CuratorWord> = line
        .split_whitespace()
        .map(|word| CuratorWord {
            text: word.to_string(),
            bbox: None,
        })
        .collect();
    let text = words
        .iter()
        .map(|word| word.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    CuratorLine {
        text,
        bbox: None,
        words,
    }
}

/// Synthesize editor lines for a legacy string text. Boxes are null.
pub(crate) fn synthesised_lines(text: &str) -> Vec<CuratorLine> {
    if text.is_empty() {
        return Vec::new();
    }
    text.split('\n').map(synthesised_line).collect()
}

/// Like [`synthesised_lines`], but `None` when the text expands past the limits. Callers that
/// treat a page as untrusted (search and the text layer) use this rather than trust its size.
pub(crate) fn synthesised_lines_within(text: &str) -> Option<Vec<CuratorLine>> {
    synthesised_lines_bounded(text, SYNTHESIS_LINE_LIMIT, SYNTHESIS_WORD_LIMIT)
}

/// The bounded synthesis with explicit limits, so both boundaries are testable cheaply.
pub(crate) fn synthesised_lines_bounded(
    text: &str,
    line_limit: usize,
    word_limit: usize,
) -> Option<Vec<CuratorLine>> {
    if text.is_empty() {
        return Some(Vec::new());
    }
    let mut lines = Vec::new();
    let mut words = 0usize;
    for line in text.split('\n') {
        if lines.len() >= line_limit {
            return None;
        }
        // Count before building: one pathological line must not allocate past the limit.
        let line_words = line.split_whitespace().count();
        if words + line_words > word_limit {
            return None;
        }
        words += line_words;
        lines.push(synthesised_line(line));
    }
    Some(lines)
}

/// Legacy curator text, when the open-shape object has a string `text`.
pub(crate) fn legacy_text(layer: &Value) -> Option<String> {
    layer
        .get("text")
        .and_then(Value::as_str)
        .map(str::to_string)
}

fn canonical(value: &Value) -> Vec<u8> {
    serde_json::to_vec(value).unwrap_or_default()
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn valid_change_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= CHANGE_ID_MAX
}

fn read_curator_page(path: &Path) -> Result<Option<Value>, CuratorError> {
    match read_page(path)? {
        PageRead::Missing => Ok(None),
        PageRead::Invalid(_) => Err(CuratorError::RepairRequired),
        PageRead::Valid(page) => Ok(Some(page)),
    }
}

fn read_state(page: Option<&Value>) -> Result<CuratorState, CuratorError> {
    match page {
        Some(page) => curator_state(page).map_err(CuratorError::Invalid),
        None => Ok(CuratorState::Missing),
    }
}

fn conflict(state: &CuratorState) -> CuratorError {
    CuratorError::Conflict {
        revision: state_revision(state),
        curator: match state {
            CuratorState::Missing => None,
            CuratorState::Legacy(value) => Some(value.clone()),
            CuratorState::New(layer) => serde_json::to_value(layer).ok(),
        },
    }
}

fn idempotent_write(
    page: Option<&Value>,
    state: &CuratorState,
    change_id: &str,
) -> Option<CuratorWrite> {
    let (Some(page), CuratorState::New(layer)) = (page, state) else {
        return None;
    };
    if layer.last_change_id.as_deref() == Some(change_id) {
        return Some(CuratorWrite {
            page: page.clone(),
            revision: layer.updated_at.clone(),
            layer: layer.as_ref().clone(),
        });
    }
    None
}

fn begin_mutation(
    path: &Path,
    base_revision: &str,
    change_id: &str,
) -> Result<(Option<Value>, CuratorState, Option<CuratorWrite>), CuratorError> {
    if !valid_change_id(change_id) {
        return Err(CuratorError::Invalid("invalid change id".into()));
    }
    let page = read_curator_page(path)?;
    let state = read_state(page.as_ref())?;
    if let Some(done) = idempotent_write(page.as_ref(), &state, change_id) {
        return Ok((page, state, Some(done)));
    }
    if base_revision != state_revision(&state) {
        return Err(conflict(&state));
    }
    Ok((page, state, None))
}

fn write_layer(
    path: &Path,
    page: Option<&Value>,
    layer: CuratorLayer,
) -> Result<CuratorWrite, CuratorError> {
    let mut page = page
        .cloned()
        .unwrap_or_else(|| json!({ "schema": 1, "layers": {} }));
    let value = serde_json::to_value(&layer).map_err(|e| CuratorError::Invalid(e.to_string()))?;
    page["layers"]["curator"] = value;
    write_json(path, &page)?;
    Ok(CuratorWrite {
        revision: layer.updated_at.clone(),
        page,
        layer,
    })
}

fn snapshot_of(
    page: Option<&Value>,
    layer: &CuratorLayer,
    note: Option<String>,
) -> CuratorSnapshot {
    // The snapshot records the state the panel showed: the effective review state, because a
    // later OCR run can invalidate the stored mark without rewriting the layer (M2a's rule).
    // An explicit unreviewed flag is preserved as-is.
    let reviewed = match layer.reviewed {
        Some(true) => Some(page.is_some_and(|page| effective_reviewed(page, layer))),
        other => other,
    };
    CuratorSnapshot {
        text: layer.text.clone().unwrap_or_default(),
        lines: layer.lines.clone().unwrap_or_default(),
        updated_at: layer.updated_at.clone(),
        note,
        reviewed,
        reviewed_at: layer.reviewed_at.clone(),
    }
}

fn prune_history(history: &mut Vec<CuratorSnapshot>) {
    while history.len() > HISTORY_MAX {
        history.remove(0);
    }
    loop {
        if history.is_empty() {
            break;
        }
        let bytes = serde_json::to_vec(history).map(|v| v.len()).unwrap_or(0);
        if bytes <= HISTORY_BYTES_MAX {
            break;
        }
        history.remove(0);
    }
}

struct BaseFields {
    text: Option<String>,
    lines: Option<Vec<CuratorLine>>,
    reviewed: Option<bool>,
    reviewed_at: Option<String>,
    reviewed_run_id: Option<String>,
    reviewed_pdf_sha256: Option<String>,
    skipped: Option<bool>,
    legacy: Option<Value>,
    repair: Option<CuratorRepair>,
    history: Option<Vec<CuratorSnapshot>>,
}

fn base_fields(state: &CuratorState) -> BaseFields {
    match state {
        CuratorState::Missing => BaseFields {
            text: None,
            lines: None,
            reviewed: None,
            reviewed_at: None,
            reviewed_run_id: None,
            reviewed_pdf_sha256: None,
            skipped: None,
            legacy: None,
            repair: None,
            history: None,
        },
        CuratorState::Legacy(value) => {
            let text = legacy_text(value);
            let lines = text.as_deref().map(synthesised_lines);
            BaseFields {
                text,
                lines,
                reviewed: None,
                reviewed_at: None,
                reviewed_run_id: None,
                reviewed_pdf_sha256: None,
                skipped: None,
                legacy: Some(value.clone()),
                repair: None,
                history: None,
            }
        }
        CuratorState::New(layer) => BaseFields {
            text: layer.text.clone(),
            lines: layer.lines.clone(),
            reviewed: layer.reviewed,
            reviewed_at: layer.reviewed_at.clone(),
            reviewed_run_id: layer.reviewed_run_id.clone(),
            reviewed_pdf_sha256: layer.reviewed_pdf_sha256.clone(),
            skipped: layer.skipped,
            legacy: layer.legacy.clone(),
            repair: layer.repair.clone(),
            history: layer.history.clone(),
        },
    }
}

/// Save or import curator text with the deterministic word-box mapping.
pub(crate) fn save_curator_text(
    path: &Path,
    request: &CuratorSaveRequest,
) -> Result<CuratorWrite, CuratorError> {
    save_curator_text_inheriting(path, request, None)
}

/// Save text while migrating a legacy index skip into the new page marker.
pub(crate) fn save_curator_text_inheriting(
    path: &Path,
    request: &CuratorSaveRequest,
    inherited_skip: Option<bool>,
) -> Result<CuratorWrite, CuratorError> {
    let (page, state, done) = begin_mutation(path, &request.base_revision, &request.change_id)?;
    if let Some(done) = done {
        return Ok(done);
    }
    if request.source_base == CuratorSourceBase::Ocr {
        let current = page.as_ref().map(ocr_revision).unwrap_or_default();
        if request.ocr_revision.as_deref().unwrap_or_default() != current {
            return Err(conflict(&state));
        }
    }
    let base = boxes::base_lines(&state, request.source_base, page.as_ref())?;
    let lines = boxes::map_lines(
        &request.lines,
        &base,
        request.source_base == CuratorSourceBase::None,
    )?;
    let has_words = lines.iter().any(|line| !line.words.is_empty());
    let (text, lines_opt) = if has_words {
        let text = lines
            .iter()
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        (Some(text), Some(lines))
    } else {
        (None, None)
    };
    let fields = base_fields(&state);
    let skipped = fields.skipped.or(inherited_skip);
    let mut history = fields.history.unwrap_or_default();
    let now = now_rfc3339();
    if let CuratorState::New(layer) = &state {
        history.push(snapshot_of(page.as_ref(), layer, request.note.clone()));
        prune_history(&mut history);
    } else if request.note.is_some() {
        history.push(CuratorSnapshot {
            text: fields.text.clone().unwrap_or_default(),
            lines: fields.lines.clone().unwrap_or_default(),
            updated_at: now.clone(),
            note: request.note.clone(),
            reviewed: None,
            reviewed_at: None,
        });
        prune_history(&mut history);
    }
    let layer = CuratorLayer {
        format: CURATOR_FORMAT.into(),
        updated_at: now,
        text,
        lines: lines_opt,
        reviewed: None,
        reviewed_at: None,
        reviewed_run_id: None,
        reviewed_pdf_sha256: None,
        skipped,
        last_change_id: Some(request.change_id.clone()),
        history: if history.is_empty() {
            None
        } else {
            Some(history)
        },
        repair: fields.repair,
        legacy: fields.legacy,
    };
    write_layer(path, page.as_ref(), layer)
}

/// Set or clear the reviewed mark without changing text.
pub(crate) fn set_curator_reviewed(
    path: &Path,
    reviewed: bool,
    request: &CuratorMutation,
) -> Result<CuratorWrite, CuratorError> {
    set_curator_reviewed_inheriting(path, reviewed, request, None)
}

/// Set reviewed while migrating a legacy index skip into the new page marker.
pub(crate) fn set_curator_reviewed_inheriting(
    path: &Path,
    reviewed: bool,
    request: &CuratorMutation,
    inherited_skip: Option<bool>,
) -> Result<CuratorWrite, CuratorError> {
    let (page, state, done) = begin_mutation(path, &request.base_revision, &request.change_id)?;
    if let Some(done) = done {
        return Ok(done);
    }
    let fields = base_fields(&state);
    let layer = CuratorLayer {
        format: CURATOR_FORMAT.into(),
        updated_at: now_rfc3339(),
        text: fields.text,
        lines: fields.lines,
        reviewed: reviewed.then_some(true),
        reviewed_at: reviewed.then(now_rfc3339),
        // Bind the mark to the transcript it covers: the run that wrote the current OCR layer.
        // Wall-clock order is not used, so a package whose `generatedAt` is ahead of the local
        // clock still reads as reviewed.
        reviewed_run_id: reviewed
            .then(|| page.as_ref().and_then(ocr_layer).map(|l| l.run_id))
            .flatten(),
        // With no OCR layer the published transcript is the PDF text, so its hash is the
        // identity the mark covers: a first OCR run clears the mark whatever the clocks say.
        // A missing page records the empty transcript, like an existing metadata-only page.
        reviewed_pdf_sha256: reviewed
            .then(|| {
                page.as_ref()
                    .is_none_or(|page| ocr_layer(page).is_none())
                    .then(|| {
                        page.as_ref()
                            .map_or_else(|| crate::library::sha256_bytes(&[]), pdf_text_sha256)
                    })
            })
            .flatten(),
        skipped: fields.skipped.or(inherited_skip),
        last_change_id: Some(request.change_id.clone()),
        history: fields.history,
        repair: fields.repair,
        legacy: fields.legacy,
    };
    write_layer(path, page.as_ref(), layer)
}

/// Set or clear the curator skip marker without changing text.
pub(crate) fn set_curator_skipped(
    path: &Path,
    skipped: bool,
    request: &CuratorMutation,
) -> Result<CuratorWrite, CuratorError> {
    let (page, state, done) = begin_mutation(path, &request.base_revision, &request.change_id)?;
    if let Some(done) = done {
        return Ok(done);
    }
    let fields = base_fields(&state);
    let layer = CuratorLayer {
        format: CURATOR_FORMAT.into(),
        updated_at: now_rfc3339(),
        text: fields.text,
        lines: fields.lines,
        reviewed: fields.reviewed,
        reviewed_at: fields.reviewed_at,
        reviewed_run_id: fields.reviewed_run_id,
        reviewed_pdf_sha256: fields.reviewed_pdf_sha256,
        skipped: Some(skipped),
        last_change_id: Some(request.change_id.clone()),
        history: fields.history,
        repair: fields.repair,
        legacy: fields.legacy,
    };
    write_layer(path, page.as_ref(), layer)
}

/// Restore a history revision; this is a text mutation and clears reviewed.
pub(crate) fn restore_curator(
    path: &Path,
    request: &CuratorRestoreRequest,
) -> Result<CuratorWrite, CuratorError> {
    restore_curator_inheriting(path, request, None)
}

/// Restore history while migrating a legacy index skip into the new page marker.
pub(crate) fn restore_curator_inheriting(
    path: &Path,
    request: &CuratorRestoreRequest,
    inherited_skip: Option<bool>,
) -> Result<CuratorWrite, CuratorError> {
    let (page, state, done) = begin_mutation(path, &request.base_revision, &request.change_id)?;
    if let Some(done) = done {
        return Ok(done);
    }
    let CuratorState::New(layer) = &state else {
        return Err(CuratorError::Invalid(
            "no curator history to restore".into(),
        ));
    };
    let history = layer.history.as_deref().unwrap_or(&[]);
    let snapshot = history
        .get(request.history_index)
        .cloned()
        .ok_or_else(|| CuratorError::Invalid("history index out of range".into()))?;
    let mut new_history = history.to_vec();
    new_history.push(snapshot_of(
        page.as_ref(),
        layer,
        request
            .note
            .clone()
            .or_else(|| Some("Restored revision".into())),
    ));
    prune_history(&mut new_history);
    let lines = if snapshot.lines.is_empty() {
        None
    } else {
        Some(snapshot.lines.clone())
    };
    let text = if snapshot.text.is_empty() && lines.is_none() {
        None
    } else {
        Some(snapshot.text.clone())
    };
    let next = CuratorLayer {
        format: CURATOR_FORMAT.into(),
        updated_at: now_rfc3339(),
        text,
        lines,
        reviewed: None,
        reviewed_at: None,
        reviewed_run_id: None,
        reviewed_pdf_sha256: None,
        skipped: layer.skipped.or(inherited_skip),
        last_change_id: Some(request.change_id.clone()),
        history: if new_history.is_empty() {
            None
        } else {
            Some(new_history)
        },
        repair: layer.repair.clone(),
        legacy: layer.legacy.clone(),
    };
    write_layer(path, page.as_ref(), next)
}
