//! Reading and writing `ocr/`: page files, the index, and `forced.json`.
//!
//! Page files are the truth; `index.json` is a cache rebuilt from them (see
//! `docs/book-format.md`). Every write goes through [`write_atomic_io`] and is validated against
//! `docs/ocr.v1.schema.json` first. A page file that cannot be parsed and validated is never
//! rewritten, so a damaged file that still holds curator text survives as it is.

mod capped;

#[cfg(test)]
pub(crate) use capped::PAGE_READ_MAX_BYTES;
pub(crate) use capped::{read_page_capped, CappedPage, CappedReadError};

use super::engine::{normalise, EngineId, PageOcr, StoredLine};
use super::published::winning_layer;
use crate::book_format::BookMeta;
use crate::library::create::numbered;
use crate::library::{io_error, now_rfc3339, write_atomic_io, BookError};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const SCHEMA_V0: &str = include_str!("../../../docs/ocr.v0.schema.json");
const SCHEMA_V1: &str = include_str!("../../../docs/ocr.v1.schema.json");

type Compiled = Result<jsonschema::Validator, String>;

/// Compile the schema in `src` once into `cell` and return the cached validator.
fn compile(
    cell: &'static OnceLock<Compiled>,
    src: &str,
) -> Result<&'static jsonschema::Validator, String> {
    cell.get_or_init(|| {
        let schema: Value = serde_json::from_str(src).map_err(|e| e.to_string())?;
        jsonschema::options()
            .should_validate_formats(true)
            .build(&schema)
            .map_err(|e| e.to_string())
    })
    .as_ref()
    .map_err(|e| format!("built-in ocr schema failed to compile: {e}"))
}

/// Return the first schema violation in `value`, or `Ok(())` when it conforms.
fn check(v: &jsonschema::Validator, value: &Value) -> Result<(), String> {
    v.iter_errors(value)
        .next()
        .map_or(Ok(()), |e| Err(e.to_string()))
}

/// Check a document against `ocr.v1.schema.json`. The error is the first violation.
pub(crate) fn validate_v1(value: &Value) -> Result<(), String> {
    static V: OnceLock<Compiled> = OnceLock::new();
    check(compile(&V, SCHEMA_V1)?, value)
}

/// Check a document against `ocr.v0.schema.json`, which M1.5 wrote. Kept for the read shim.
pub(crate) fn validate_v0(value: &Value) -> Result<(), String> {
    static V: OnceLock<Compiled> = OnceLock::new();
    check(compile(&V, SCHEMA_V0)?, value)
}

/// Write `value` as pretty JSON, atomically, after checking it against the v1 schema.
///
/// A schema or serialization failure is `InvalidPackage`, because it is a bug. A disk failure
/// is `OcrStorage`, with the operating system's own error text.
pub(crate) fn write_json(path: &Path, value: &Value) -> Result<(), BookError> {
    validate_v1(value).map_err(|reason| BookError::InvalidPackage {
        reason: format!("{} would fail the ocr schema: {reason}", path.display()),
    })?;
    let text = serde_json::to_string_pretty(value).map_err(|e| BookError::InvalidPackage {
        reason: e.to_string(),
    })?;
    write_atomic_io(path, (text + "\n").as_bytes()).map_err(|(failed, error)| {
        BookError::OcrStorage {
            path: failed,
            error: error.to_string(),
        }
    })
}

/// A page file as read from disk.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PageRead {
    /// No file: nothing recorded yet.
    Missing,
    /// A valid v1 file, or a valid v0 file read as v1 with only a `pdf` layer.
    Valid(Value),
    /// A file that is neither valid v0 nor valid v1, with the reason.
    Invalid(String),
}

/// Read one page file. Only an I/O error other than "not found" is an error. Bytes that are
/// not UTF-8 are an invalid page, not an error, so the panel shows `invalidReason` and the
/// repair path can back up and replace the raw file.
pub(crate) fn read_page(path: &Path) -> Result<PageRead, BookError> {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(PageRead::Missing),
        Err(e) => return Err(io_error(path, &e)),
    };
    Ok(parse_page(bytes))
}

/// Parse and validate page bytes. [`read_page`] and [`read_page_capped`] share this so the
/// uncapped panel path and the capped search path accept exactly the same files.
fn parse_page(bytes: Vec<u8>) -> PageRead {
    let text = match String::from_utf8(bytes) {
        Ok(t) => t,
        Err(e) => return PageRead::Invalid(format!("not UTF-8 text ({e})")),
    };
    let value: Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(e) => return PageRead::Invalid(format!("not JSON ({e})")),
    };
    if value.get("layers").is_some() {
        return match validate_v1(&value) {
            Ok(()) => PageRead::Valid(value),
            Err(e) => PageRead::Invalid(format!("fails the ocr v1 schema: {e}")),
        };
    }
    if value.get("source").is_some() && validate_v0(&value).is_ok() {
        return PageRead::Valid(
            json!({ "schema": 1, "layers": { "pdf": { "text": value["text"] } } }),
        );
    }
    let reason = validate_v1(&value)
        .err()
        .unwrap_or_else(|| "it is a v1 index or forced file, not a page".into());
    PageRead::Invalid(format!("is neither a v0 nor a v1 page file: {reason}"))
}

/// The `ocr` layer of a page file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct OcrLayer {
    /// The engine id that produced it.
    pub engine: String,
    /// When it was written, RFC 3339.
    pub generated_at: String,
    /// The run that wrote it.
    pub run_id: String,
    /// The page's `sha256` from `meta.json` at the time of the run.
    pub image_sha256: String,
    /// Lines joined with `\n`, paragraphs with `\n\n`.
    pub text: String,
    /// Lines with normalised boxes.
    pub lines: Vec<StoredLine>,
}

impl OcrLayer {
    /// Build the layer for `page` as read by `engine` in run `run_id`.
    pub(crate) fn new(page: &PageOcr, engine: &EngineId, run_id: &str, image_sha256: &str) -> Self {
        let (text, lines) = normalise(page);
        Self {
            engine: engine.0.clone(),
            generated_at: now_rfc3339(),
            run_id: run_id.into(),
            image_sha256: image_sha256.into(),
            text,
            lines,
        }
    }

    /// Whether this layer is still good: same engine, and the image has not changed.
    pub(crate) fn is_current(&self, engine: &EngineId, image_sha256: &str) -> bool {
        self.engine == engine.0 && self.image_sha256 == image_sha256
    }
}

/// The `ocr` layer of a valid page file, if it has one.
pub(crate) fn ocr_layer(page: &Value) -> Option<OcrLayer> {
    serde_json::from_value(page.get("layers")?.get("ocr")?.clone()).ok()
}

/// The published text of a page: the first layer present in the order `curator`, `ocr`,
/// `pdf`. A `curator` layer counts once it has a string `text`, since M2c sets its shape.
///
/// This stays string-only: [`super::published::published_layer`] resolves the same winner's
/// lines and boxes, and `count_text_pages` must not parse them.
pub(crate) fn published_text(page: &Value) -> Option<&str> {
    winning_layer(page).and_then(|(_, layer)| layer.get("text").and_then(Value::as_str))
}

/// What happened to an OCR write.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum OcrWrite {
    /// The `ocr` layer is on disk, and this is the merged page that was written.
    Written(Value),
    /// The existing file is invalid, so it was left untouched. The page is `failed`.
    Refused(String),
}

/// Replace only `layers.ocr` of the page file at `path`, creating the file if needed. Every
/// other layer is kept as read. An invalid file is never rewritten.
pub(crate) fn write_ocr_layer(path: &Path, layer: &OcrLayer) -> Result<OcrWrite, BookError> {
    let layer = serde_json::to_value(layer).map_err(|e| BookError::InvalidPackage {
        reason: e.to_string(),
    })?;
    // An unreadable file (a directory, no permission) is refused like an invalid one.
    let read =
        read_page(path).unwrap_or_else(|e| PageRead::Invalid(format!("cannot be read: {e}")));
    let page = match read {
        PageRead::Invalid(reason) => return Ok(OcrWrite::Refused(reason)),
        PageRead::Missing => json!({ "schema": 1, "layers": { "ocr": layer } }),
        PageRead::Valid(mut page) => {
            page["layers"]["ocr"] = layer;
            page
        }
    };
    write_json(path, &page)?;
    Ok(OcrWrite::Written(page))
}

/// One page's status in `index.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "lowercase")]
pub(crate) enum Entry {
    /// Not run yet, or stale.
    Pending,
    /// The page file holds a current `ocr` layer.
    Done {
        /// The page's checksum when it ran.
        #[serde(rename = "imageSha256")]
        image_sha256: String,
        /// The run that wrote the layer.
        #[serde(rename = "runId")]
        run_id: String,
    },
    /// The page failed.
    Failed {
        /// Why.
        error: String,
        /// When, for display only.
        #[serde(rename = "failedAt")]
        failed_at: String,
        /// The `runId` of the `ocr` layer on disk when it failed, if any.
        #[serde(
            rename = "afterRunId",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        after_run_id: Option<String>,
    },
    /// The curator said not to OCR this page (M2c).
    Skipped,
}

/// The book-level rollup in `index.json`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Summary {
    /// Every page in the book.
    pub pages: usize,
    /// Pages `done`.
    pub done: usize,
    /// Pages `failed`.
    pub failed: usize,
    /// Pages `pending`.
    pub pending: usize,
    /// Pages `skipped`.
    pub skipped: usize,
    /// Pages whose published text is not empty.
    pub with_text: usize,
}

impl Summary {
    /// Count the statuses of `pages`.
    pub(crate) fn of(pages: &BTreeMap<usize, Entry>, with_text: usize) -> Self {
        let mut s = Self {
            pages: pages.len(),
            with_text,
            ..Self::default()
        };
        for entry in pages.values() {
            match entry {
                Entry::Pending => s.pending += 1,
                Entry::Done { .. } => s.done += 1,
                Entry::Failed { .. } => s.failed += 1,
                Entry::Skipped => s.skipped += 1,
            }
        }
        s
    }
}

/// `ocr/index.json` v1.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct OcrIndex {
    /// Always 1.
    pub schema: u32,
    /// The engine id the index was built for.
    pub engine: String,
    /// When it was written, RFC 3339.
    pub updated_at: String,
    /// Every page of the book, by position.
    pub pages: BTreeMap<usize, Entry>,
    /// The rollup.
    pub summary: Summary,
}

impl OcrIndex {
    /// An index stamped now, with its summary computed.
    pub(crate) fn new(engine: &str, pages: BTreeMap<usize, Entry>, with_text: usize) -> Self {
        Self {
            schema: 1,
            engine: engine.into(),
            updated_at: now_rfc3339(),
            summary: Summary::of(&pages, with_text),
            pages,
        }
    }
}

/// The path of a book's `ocr/index.json`.
fn index_path(book: &Path) -> PathBuf {
    book.join("ocr/index.json")
}

/// The path of page `index`'s file in a book of `page_count` pages.
pub(crate) fn page_path(book: &Path, index: usize, page_count: usize) -> PathBuf {
    book.join(format!("ocr/{}.json", numbered(index, page_count)))
}

/// Read `ocr/index.json` if it is a valid v1 index. Missing, v0, and invalid all read as `None`.
pub(crate) fn read_index(book: &Path) -> Option<OcrIndex> {
    let text = std::fs::read_to_string(index_path(book)).ok()?;
    let value: Value = serde_json::from_str(&text).ok()?;
    validate_v1(&value).ok()?;
    serde_json::from_value(value).ok()
}

/// Write `ocr/index.json` atomically.
pub(crate) fn write_index(book: &Path, index: &OcrIndex) -> Result<(), BookError> {
    let value = serde_json::to_value(index).map_err(|e| BookError::InvalidPackage {
        reason: e.to_string(),
    })?;
    write_json(&index_path(book), &value)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Forced {
    run_id: String,
}

/// The forced-run marker as read. `run_id` is `None` when there is no forced run, including a
/// damaged file. `invalid` records that a file was present but unusable, so the job that holds
/// the lock can delete it and log once; a read-only query never removes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ForcedRun {
    /// The id of the unfinished forced run, if the marker is valid.
    pub run_id: Option<String>,
    /// True when a file exists but is not a valid forced marker.
    pub invalid: bool,
}

/// Write `ocr/forced.json` for a forced run. The v1 writer validates the forced shape and
/// writes atomically.
pub(crate) fn write_forced(book: &Path, run_id: &str) -> Result<(), BookError> {
    write_json(&book.join("ocr/forced.json"), &json!({ "runId": run_id }))
}

/// Delete `ocr/forced.json`. A missing file is success; other I/O is `OcrStorage`.
pub(crate) fn delete_forced(book: &Path) -> Result<(), BookError> {
    let path = book.join("ocr/forced.json");
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(BookError::OcrStorage {
            path,
            error: error.to_string(),
        }),
    }
}

/// Read the forced marker. A missing file means no forced run. An invalid file also means no
/// forced run, because the intent is unknown, but it is left in place: only the job holds the
/// lock that makes deletion safe (see `docs/book-format.md`).
pub(crate) fn read_forced(book: &Path) -> Result<ForcedRun, BookError> {
    let path = book.join("ocr/forced.json");
    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(ForcedRun {
                run_id: None,
                invalid: false,
            })
        }
        Err(e) => return Err(io_error(&path, &e)),
    };
    // Damaged bytes, including invalid UTF-8, take the same path as bad JSON: treat the run
    // as unforced rather than block every later rebuild. The v1 schema's `forced` shape
    // checks the id; the struct rejects a page or an index.
    let parsed = serde_json::from_slice::<Value>(&bytes)
        .ok()
        .filter(|v| validate_v1(v).is_ok())
        .and_then(|v| serde_json::from_value::<Forced>(v).ok());
    match parsed {
        Some(f) => Ok(ForcedRun {
            run_id: Some(f.run_id),
            invalid: false,
        }),
        None => Ok(ForcedRun {
            run_id: None,
            invalid: true,
        }),
    }
}

/// The current state of one page, as the rebuild needs it.
struct PageState<'a> {
    read: &'a PageRead,
    image_sha256: &'a str,
}

/// Apply the index rules to one page, first match wins (see `docs/book-format.md`).
fn rebuild_entry(
    old: Option<&Entry>,
    page: &PageState,
    engine: &EngineId,
    forced: Option<&str>,
) -> Entry {
    let marker = match page.read {
        PageRead::Valid(value) => crate::ocr::curator::skipped_marker(value),
        _ => None,
    };
    if marker == Some(true) {
        return Entry::Skipped;
    }
    if marker != Some(false) && matches!(old, Some(Entry::Skipped)) {
        return Entry::Skipped;
    }
    let layer = match page.read {
        PageRead::Invalid(reason) => {
            return Entry::Failed {
                error: format!("invalid page file: {reason}"),
                failed_at: now_rfc3339(),
                after_run_id: None,
            }
        }
        PageRead::Valid(v) => ocr_layer(v),
        PageRead::Missing => None,
    };
    let run_id = layer.as_ref().map(|l| l.run_id.as_str());
    if let Some(Entry::Failed { after_run_id, .. }) = old {
        if after_run_id.as_deref() == run_id {
            return old.cloned().unwrap_or(Entry::Pending);
        }
    }
    match layer {
        Some(l)
            if l.is_current(engine, page.image_sha256) && forced.is_none_or(|f| f == l.run_id) =>
        {
            Entry::Done {
                image_sha256: l.image_sha256,
                run_id: l.run_id,
            }
        }
        _ => Entry::Pending,
    }
}

/// Count the pages whose published text is not empty, reading every page file.
///
/// The index's `withText` is a cache. A text mutation recounts it from the page files so a page
/// contributes exactly once even when the cached count was written for a state the page has since
/// left: an invalid page that a repair salvages text into, or a page whose save landed while its
/// index write failed. An unreadable file (a directory, no permission) counts as no text.
///
/// `rebuild_index` counts from its own page reads instead, so a status and the count come from
/// one pass; this pass stays for a mutation's recount under its own lock.
pub(crate) fn count_text_pages(book: &Path, meta: &BookMeta) -> usize {
    let count = meta.pages.len();
    meta.pages
        .iter()
        .enumerate()
        .filter(|(i, _)| {
            matches!(
                read_page(&page_path(book, *i, count)),
                Ok(PageRead::Valid(v)) if published_text(&v).is_some_and(|t| !t.trim().is_empty())
            )
        })
        .count()
}

/// Rebuild the index for `engine` from the page files, carrying over what only the old index
/// knows (`skipped`, and failures). Does not write it.
///
/// `withText` is counted from the same page reads as the statuses, in the same pass: a separate
/// count pass could observe a page before another process's repair replaces it, and report a
/// `Done` page that contributes no text. An unreadable file (a directory, no permission) fails
/// that page, not the job, and counts as no text.
pub(crate) fn rebuild_index(
    book: &Path,
    meta: &BookMeta,
    engine: &EngineId,
) -> Result<OcrIndex, BookError> {
    let old = read_index(book).map(|i| i.pages).unwrap_or_default();
    let forced = read_forced(book)?;
    let count = meta.pages.len();
    let mut pages = BTreeMap::new();
    let mut with_text = 0;
    for (i, entry) in meta.pages.iter().enumerate() {
        // An unreadable file (a directory, no permission) fails that page, not the job.
        let read = read_page(&page_path(book, i, count))
            .unwrap_or_else(|e| PageRead::Invalid(format!("cannot be read: {e}")));
        if matches!(&read, PageRead::Valid(v) if published_text(v).is_some_and(|t| !t.trim().is_empty()))
        {
            with_text += 1;
        }
        let state = PageState {
            read: &read,
            image_sha256: &entry.sha256,
        };
        pages.insert(
            i,
            rebuild_entry(old.get(&i), &state, engine, forced.run_id.as_deref()),
        );
    }
    Ok(OcrIndex::new(&engine.0, pages, with_text))
}
