//! Creating a book package from a folder of scans (`create_book_from_folder`).
//!
//! The package is assembled in a temp directory under the library root, validated, and
//! renamed into place, so a crash never leaves a half-written book under its real name.

use super::load::parse_meta;
use super::ocr::OcrLog;
use super::{io_error, now_rfc3339, sha256_bytes, sort, sweep, BookError};
use crate::book_format::{
    validate_book_id, BookMeta, PageEntry, PageSource, RenderMode, SourceEntry, StorageMode,
    CURRENT_FORMAT_VERSION, PAGES_MAX_ITEMS,
};
use crate::ingest::convert::{self, DisplayImage, InputKind, Inspection};
use std::path::{Path, PathBuf};

/// Headroom the free-space check keeps on top of the estimate (plan: 50 MB).
const SPACE_HEADROOM: u64 = 50 * 1024 * 1024;

/// What to create.
#[derive(Debug, Clone)]
pub struct CreateOptions {
    /// Book id and package directory name: a lowercase slug (see `docs/book-format.md`).
    pub id: String,
    /// Book title.
    pub title: String,
    /// Rights statement.
    pub rights: String,
    /// Attribution line.
    pub attribution: String,
}

/// List the supported image files in `folder`. Hidden files and subfolders are skipped;
/// a symbolic link is an error, because ingest copies real files only.
pub(super) fn list_inputs(folder: &Path) -> Result<Vec<PathBuf>, BookError> {
    let entries = std::fs::read_dir(folder).map_err(|e| io_error(folder, &e))?;
    let mut any_file = false;
    let mut inputs = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| io_error(folder, &e))?;
        let path = entry.path();
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        let kind = entry.file_type().map_err(|e| io_error(&path, &e))?;
        if kind.is_symlink() {
            return Err(BookError::UnreadableFile {
                file: path,
                reason: "symbolic links are not copied; use the real file".into(),
            });
        }
        if !kind.is_file() {
            continue;
        }
        any_file = true;
        if InputKind::from_path(&path).is_some() {
            inputs.push(path);
        }
    }
    if !any_file {
        return Err(BookError::EmptyFolder {
            folder: folder.to_path_buf(),
        });
    }
    if inputs.is_empty() {
        return Err(BookError::NoSupportedImages {
            folder: folder.to_path_buf(),
        });
    }
    Ok(inputs)
}

/// Two inputs whose stems match case-insensitively (`1.jpg` and `1.JPG`, or `1.jpg` and
/// `1.png`) are ambiguous page names.
pub(super) fn check_duplicate_stems(inputs: &[PathBuf]) -> Result<(), BookError> {
    let mut seen = std::collections::HashMap::new();
    for path in inputs {
        let stem = path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .to_lowercase();
        if let Some(first) = seen.insert(stem, path.clone()) {
            return Err(BookError::DuplicatePageStem {
                first,
                second: path.clone(),
            });
        }
    }
    Ok(())
}

/// Whether `id` matches an existing entry in the library case-insensitively (A11).
pub(super) fn id_taken(library: &Path, id: &str) -> Result<bool, BookError> {
    let folded = id.to_lowercase();
    for entry in std::fs::read_dir(library).map_err(|e| io_error(library, &e))? {
        let entry = entry.map_err(|e| io_error(library, &e))?;
        if entry.file_name().to_string_lossy().to_lowercase() == folded {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Refuse an id that matches an existing entry in the library case-insensitively (A11).
fn check_destination(library: &Path, id: &str) -> Result<(), BookError> {
    if id_taken(library, id)? {
        return Err(BookError::DestinationExists { id: id.to_string() });
    }
    Ok(())
}

/// Fail unless the library's volume has room for `estimated` bytes plus a 10% margin and the
/// fixed headroom.
pub(crate) fn check_space(library: &Path, estimated: u64) -> Result<(), BookError> {
    let available = fs4::available_space(library).map_err(|e| io_error(library, &e))?;
    let needed = estimated
        .saturating_add(estimated / 10)
        .saturating_add(SPACE_HEADROOM);
    if available < needed {
        return Err(BookError::InsufficientDiskSpace { needed, available });
    }
    Ok(())
}

/// Turn a conversion error into the matching book error, attributed to `file`.
fn unreadable(file: &Path, err: convert::ConvertError) -> BookError {
    match err {
        convert::ConvertError::UnreadableFile(reason) => BookError::UnreadableFile {
            file: file.to_path_buf(),
            reason,
        },
        convert::ConvertError::UnsupportedFormat => BookError::UnreadableFile {
            file: file.to_path_buf(),
            reason: "not a supported input format".into(),
        },
        convert::ConvertError::EncryptedPdf => BookError::EncryptedPdf {
            file: file.to_path_buf(),
        },
        convert::ConvertError::PdfiumUnavailable(reason) => BookError::PdfiumUnavailable { reason },
    }
}

/// Zero-padded page or source number, at least four digits.
pub(crate) fn numbered(i: usize, count: usize) -> String {
    let width = count.saturating_sub(1).to_string().len().max(4);
    format!("{i:0width$}")
}

/// Removes the temp directory unless the build succeeds.
/// Removes the temp directory unless the build succeeds. It also owns the ingest lock, so on
/// failure the lock's handle is closed before the directory is deleted (Windows refuses to
/// delete a file that is still open).
struct TempDir {
    path: Option<PathBuf>,
    lock: Option<std::fs::File>,
}
impl TempDir {
    /// Release the ingest lock and delete its file before the package is renamed: the package
    /// must not ship it, and Windows cannot rename a directory with a file open inside it.
    fn unlock(&mut self) -> Result<(), BookError> {
        drop(self.lock.take());
        if let Some(path) = &self.path {
            let lock = path.join(sweep::INGEST_LOCK);
            std::fs::remove_file(&lock).map_err(|e| io_error(&lock, &e))?;
        }
        Ok(())
    }
    /// Keep the directory: the build succeeded and it has been renamed into place.
    fn keep(mut self) {
        self.path = None;
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        drop(self.lock.take());
        if let Some(p) = self.path.take() {
            let _ = std::fs::remove_dir_all(p);
        }
    }
}

/// Display copies are re-encoded, so their size is not the input's. Each converted frame is
/// budgeted at least 6 MB: a q92 JPEG of an 11 MP scan is 2–4 MB, with room for detailed or
/// heavily compressed sources whose re-encode grows.
const DISPLAY_FRAME_ESTIMATE: u64 = 6 * 1024 * 1024;

/// A PDF page is budgeted at 12 MB: a noisy 12 MP page at q92 can pass 6 MB, and a vector
/// PDF's bytes per page say nothing about the rasters it holds.
const PDF_FRAME_ESTIMATE: u64 = 12 * 1024 * 1024;

/// Room for one PDF page's `ocr/` text file.
const PDF_TEXT_ESTIMATE: u64 = 64 * 1024;

/// Bytes ingest will write for one input: the file itself when copied as-is, or the kept
/// original plus one display copy per frame when converted.
pub(crate) fn estimate_bytes(size: u64, info: &Inspection) -> u64 {
    if !info.needs_conversion {
        return size;
    }
    let frames = u64::from(info.frames.max(1));
    if info.kind == InputKind::Pdf {
        let per_frame = PDF_FRAME_ESTIMATE + PDF_TEXT_ESTIMATE;
        return size.saturating_add(frames.saturating_mul(per_frame));
    }
    size.saturating_add(frames.saturating_mul((size / frames).max(DISPLAY_FRAME_ESTIMATE)))
}

/// The number of pages `opened` produces: one per frame. Create's progress total and
/// `inspect_folder`'s `frames` both use this. More pages than a book can hold is
/// `TooManyPages`, so the error comes before any page is rendered.
pub(super) fn total_frames(opened: &[(&Path, Inspection)]) -> Result<u32, BookError> {
    let total: u64 = opened.iter().map(|(_, info)| u64::from(info.frames)).sum();
    match u32::try_from(total) {
        Ok(pages) if pages as usize <= PAGES_MAX_ITEMS => Ok(pages),
        _ => Err(BookError::TooManyPages {
            pages: total,
            max: PAGES_MAX_ITEMS as u32,
        }),
    }
}

/// Each input path with its inspection, in page order.
pub(super) type Inspected<'a> = Vec<(&'a Path, Inspection)>;

/// Inspect every input before writing anything, so a bad file fails fast. Only the
/// inspection is kept: each file is read again when its pages are written, so memory holds
/// one input at a time, not the whole folder. Returns the inspections and a size estimate.
pub(super) fn inspect_all(inputs: &[PathBuf]) -> Result<(Inspected<'_>, u64), BookError> {
    let mut opened = Vec::with_capacity(inputs.len());
    let mut estimated = 0u64;
    for path in inputs {
        // Open first so an OS refusal is reported as PermissionDenied, not a decode failure.
        std::fs::File::open(path).map_err(|e| io_error(path, &e))?;
        let info = convert::open(path).map_err(|e| unreadable(path, e))?.info;
        let size = std::fs::metadata(path)
            .map_err(|e| io_error(path, &e))?
            .len();
        estimated += estimate_bytes(size, &info);
        opened.push((path.as_path(), info));
    }
    Ok((opened, estimated))
}

/// Pages and originals written so far into the temp package.
struct Builder {
    tmp: PathBuf,
    page_count: usize,
    originals_count: usize,
    pages: Vec<PageEntry>,
    sources: Vec<SourceEntry>,
    ocr: OcrLog,
}

impl Builder {
    /// Create the temp package directory, take its ingest lock, and lay out `pages/` and
    /// `ocr/` inside it.
    fn new(
        library: &Path,
        id: &str,
        opened: &[(&Path, Inspection)],
        total: u32,
    ) -> Result<(Self, TempDir), BookError> {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let tmp = library.join(format!(
            "{}{id}-{}-{nanos}",
            sweep::TMP_PREFIX,
            std::process::id()
        ));
        std::fs::create_dir(&tmp).map_err(|e| io_error(&tmp, &e))?;
        let mut guard = TempDir {
            path: Some(tmp.clone()),
            lock: None,
        };
        // Held for the whole build, so the orphan sweep can tell a running ingest from a
        // crashed one. The OS releases it if the process dies.
        guard.lock = Some(sweep::lock_dir(&tmp, sweep::INGEST_LOCK)?);
        for dir in ["pages", "ocr"] {
            let d = tmp.join(dir);
            std::fs::create_dir(&d).map_err(|e| io_error(&d, &e))?;
        }
        let builder = Self {
            tmp,
            page_count: total as usize,
            originals_count: opened.iter().filter(|(_, i)| i.needs_conversion).count(),
            pages: Vec::new(),
            sources: Vec::new(),
            ocr: OcrLog::default(),
        };
        Ok((builder, guard))
    }

    /// Write the original into `originals/` from the bytes that were inspected, and record
    /// it. Returns the new source id.
    fn add_original(&mut self, path: &Path, source: &convert::Source) -> Result<String, BookError> {
        let info = &source.info;
        let n = numbered(self.sources.len(), self.originals_count);
        let ext = path
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        let rel = format!("originals/{n}.{ext}");
        let dest = self.tmp.join(&rel);
        let originals = self.tmp.join("originals");
        if !originals.is_dir() {
            std::fs::create_dir(&originals).map_err(|e| io_error(&originals, &e))?;
        }
        std::fs::write(&dest, source.bytes()).map_err(|e| io_error(&dest, &e))?;
        let (sha256, byte_size) = (sha256_bytes(source.bytes()), source.bytes().len() as u64);
        let id = format!("src-{n}");
        self.sources.push(SourceEntry {
            id: id.clone(),
            file: rel,
            format: info.kind.source_format(),
            frames: info.frames,
            byte_size,
            sha256,
        });
        Ok(id)
    }

    /// Write one display page and record it.
    fn add_page(
        &mut self,
        input: &convert::Source,
        display: &DisplayImage,
        source: Option<PageSource>,
    ) -> Result<(), BookError> {
        let index = self.pages.len();
        let rel = format!("pages/{}.{}", numbered(index, self.page_count), display.ext);
        let dest = self.tmp.join(&rel);
        // A page copied as-is is written from the inspected bytes, never re-read from disk.
        let bytes = display.bytes.as_deref().unwrap_or(input.bytes());
        std::fs::write(&dest, bytes).map_err(|e| io_error(&dest, &e))?;
        let (sha256, byte_size) = (sha256_bytes(bytes), bytes.len() as u64);
        self.pages.push(PageEntry {
            index: index as u32,
            file: rel,
            width: display.width,
            height: display.height,
            byte_size,
            sha256,
            page_label: None,
            storage: StorageMode::Copied,
            source,
        });
        Ok(())
    }

    /// Write every page of one input, plus its original when it was converted.
    fn add_input(
        &mut self,
        path: &Path,
        info: &Inspection,
        on_frame: &mut impl FnMut(u32, u32),
    ) -> Result<(), BookError> {
        let source = convert::open(path).map_err(|e| unreadable(path, e))?;
        if source.info != *info {
            return Err(BookError::UnreadableFile {
                file: path.to_path_buf(),
                reason: "the file changed while the book was being created".into(),
            });
        }
        let source_id = if info.needs_conversion {
            Some(self.add_original(path, &source)?)
        } else {
            None
        };
        for frame in 0..info.frames {
            let display = source.frame(frame).map_err(|e| unreadable(path, e))?;
            let page_source = source_id.as_ref().map(|id| PageSource {
                source_ref: id.clone(),
                frame: (info.frames > 1).then_some(frame),
            });
            self.add_page(&source, &display, page_source)?;
            if let Some(text) = source.page_text(frame) {
                let index = self.pages.len() - 1;
                self.ocr
                    .add_page(&self.tmp, index, self.page_count, &text)?;
            }
            on_frame(self.pages.len() as u32, self.page_count as u32);
        }
        Ok(())
    }

    /// Write `meta.json` and `annotations.json`, validating exactly what is written (A1).
    fn finish(self, opts: &CreateOptions) -> Result<PathBuf, BookError> {
        let now = now_rfc3339();
        let meta = BookMeta {
            format_version: CURRENT_FORMAT_VERSION,
            id: opts.id.clone(),
            title: opts.title.clone(),
            created_at: now.clone(),
            updated_at: now,
            render_mode: RenderMode::Scan,
            last_read_page: 0,
            rights: opts.rights.clone(),
            attribution: opts.attribution.clone(),
            pages: self.pages,
            sources: (!self.sources.is_empty()).then_some(self.sources),
        };
        let text = serde_json::to_string_pretty(&meta).map_err(|e| BookError::InvalidPackage {
            reason: e.to_string(),
        })?;
        parse_meta(&text)?;
        self.ocr.finish(&self.tmp, self.page_count)?;
        for (name, body) in [
            ("meta.json", text + "\n"),
            ("annotations.json", "[]\n".to_string()),
        ] {
            let p = self.tmp.join(name);
            std::fs::write(&p, body).map_err(|e| io_error(&p, &e))?;
        }
        Ok(self.tmp)
    }
}

/// Rename the finished temp package to its real name.
fn commit(tmp: &Path, library: &Path, id: &str) -> Result<PathBuf, BookError> {
    let dest = library.join(id);
    // Re-check right before the rename: on POSIX, rename silently replaces an empty
    // directory, so the name must still be free.
    check_destination(library, id)?;
    std::fs::rename(tmp, &dest).map_err(|e| {
        // Another book took the name between the check and the rename. A rename that fails
        // for another reason while the name is taken is reported the same way; the re-check
        // just above makes the race the likely cause.
        if dest.exists() {
            BookError::DestinationExists { id: id.to_string() }
        } else {
            io_error(&dest, &e)
        }
    })?;
    Ok(dest)
}

/// The supported inputs of `folder` in page order: listed, checked for duplicate stems, and
/// naturally sorted. Shared by create and `inspect_folder` so both see the same pages.
pub(super) fn ordered_inputs(folder: &Path) -> Result<Vec<PathBuf>, BookError> {
    let mut inputs = list_inputs(folder)?;
    check_duplicate_stems(&inputs)?;
    sort::sort_pages(&mut inputs);
    Ok(inputs)
}

/// Build a new book in `library` from the images in `folder`. Returns the package path.
pub fn create_book_from_folder(
    folder: &Path,
    library: &Path,
    opts: &CreateOptions,
) -> Result<PathBuf, BookError> {
    create_book_from_folder_with(folder, library, opts, |_, _| {})
}

/// Like [`create_book_from_folder`], and calls `on_frame(done, total)` once after each page
/// is written. `total` is the page count across all inputs, so the last call has
/// `done == total`.
pub fn create_book_from_folder_with(
    folder: &Path,
    library: &Path,
    opts: &CreateOptions,
    on_frame: impl FnMut(u32, u32),
) -> Result<PathBuf, BookError> {
    create_book_from_folder_inner(folder, library, opts, on_frame, true)
}

/// Like [`create_book_from_folder_with`], but requires `library` to already exist as a
/// directory: a missing root or ancestor is an error, never recreated. Used by the import
/// command after it resolved a root, so a root that disappears mid-import stays gone.
pub(crate) fn create_book_from_folder_in_existing_root_with(
    folder: &Path,
    library: &Path,
    opts: &CreateOptions,
    on_frame: impl FnMut(u32, u32),
) -> Result<PathBuf, BookError> {
    create_book_from_folder_inner(folder, library, opts, on_frame, false)
}

fn create_book_from_folder_inner(
    folder: &Path,
    library: &Path,
    opts: &CreateOptions,
    mut on_frame: impl FnMut(u32, u32),
    create_library: bool,
) -> Result<PathBuf, BookError> {
    validate_book_id(&opts.id).map_err(|e| BookError::InvalidPackage {
        reason: e.to_string(),
    })?;
    if create_library {
        std::fs::create_dir_all(library).map_err(|e| io_error(library, &e))?;
    } else {
        match std::fs::metadata(library) {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => {
                return Err(BookError::LibraryUnavailable {
                    root: library.to_path_buf(),
                    reason: "the library folder is not a directory".into(),
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(BookError::LibraryUnavailable {
                    root: library.to_path_buf(),
                    reason: "the library folder no longer exists".into(),
                });
            }
            Err(e) => return Err(io_error(library, &e)),
        }
    }
    sweep::sweep_orphans(library, sweep::ORPHAN_AGE);
    check_destination(library, &opts.id)?;

    let inputs = ordered_inputs(folder)?;
    let (opened, estimated) = inspect_all(&inputs)?;
    let total = total_frames(&opened)?;
    check_space(library, estimated)?;

    let (mut builder, mut guard) = Builder::new(library, &opts.id, &opened, total)?;
    for (path, info) in &opened {
        builder.add_input(path, info, &mut on_frame)?;
    }
    let tmp = builder.finish(opts)?;
    guard.unlock()?;
    let dest = commit(&tmp, library, &opts.id)?;
    guard.keep();
    Ok(dest)
}
