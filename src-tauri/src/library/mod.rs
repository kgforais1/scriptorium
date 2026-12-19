//! The book library: creating packages from folders, loading them, and saving progress.
//!
//! Every failure is a [`BookError`] from the M1 error taxonomy, each with a message a reader
//! can act on. Nothing here panics on bad input or aborts the process (acceptance A3).

pub mod command_error;
pub mod create;
pub mod inspect;
pub mod load;
pub(crate) mod ocr;
pub mod progress;
pub mod slug;
pub mod sort;
pub mod sweep;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_callback;
#[cfg(test)]
mod tests_pdf;

use std::path::{Path, PathBuf};

/// Library errors (M1 plan, "Error taxonomy").
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BookError {
    /// The source folder has no files.
    EmptyFolder {
        /// The folder that was scanned.
        folder: PathBuf,
    },
    /// The source folder has files, but none in a supported input format.
    NoSupportedImages {
        /// The folder that was scanned.
        folder: PathBuf,
    },
    /// A file could not be read or decoded.
    UnreadableFile {
        /// The file that failed.
        file: PathBuf,
        /// Why it failed.
        reason: String,
    },
    /// A book with this id already exists (case-insensitively).
    DestinationExists {
        /// The id that is taken.
        id: String,
    },
    /// Two input files share a name stem (case-insensitively).
    DuplicatePageStem {
        /// The first file with the stem.
        first: PathBuf,
        /// The second file with the stem.
        second: PathBuf,
    },
    /// The library volume lacks room for the copy.
    InsufficientDiskSpace {
        /// Bytes needed.
        needed: u64,
        /// Bytes available.
        available: u64,
    },
    /// The package's `formatVersion` is not one this build reads.
    UnsupportedFormatVersion {
        /// The `formatVersion` found in `meta.json`.
        found: u64,
    },
    /// `meta.json` is missing or fails the schema or validation rules.
    InvalidPackage {
        /// What is wrong with the package.
        reason: String,
    },
    /// A page or original no longer matches its recorded checksum or size.
    ChecksumMismatch {
        /// The file that no longer matches.
        file: String,
    },
    /// The operating system refused access.
    PermissionDenied {
        /// The path that was refused.
        path: PathBuf,
    },
    /// The inputs add up to more pages than a book can hold.
    TooManyPages {
        /// Pages the inputs would produce.
        pages: u64,
        /// Most pages a book can hold.
        max: u32,
    },
    /// A PDF needs a password, so its pages cannot be read.
    EncryptedPdf {
        /// The PDF that is protected.
        file: PathBuf,
    },
    /// The PDF library could not be loaded, so no PDF can be imported.
    PdfiumUnavailable {
        /// Why it could not be loaded.
        reason: String,
    },
    /// The OCR engine or its language data is missing or will not start.
    OcrUnavailable {
        /// What could not be found, and where it was looked for.
        reason: String,
    },
    /// An OCR page file or index could not be written.
    OcrStorage {
        /// The file that could not be written.
        path: PathBuf,
        /// The operating system's error text.
        error: String,
    },
    /// The remembered library root exists as a path but cannot currently be used.
    LibraryUnavailable {
        /// The remembered library root.
        root: PathBuf,
        /// Why it cannot be used.
        reason: String,
    },
    /// The library-root configuration in `state.json` is unreadable or malformed.
    LibraryConfig {
        /// What is wrong with the configuration.
        reason: String,
    },
}

impl std::fmt::Display for BookError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mb = |b: &u64| b.div_ceil(1_048_576);
        match self {
            Self::EmptyFolder { folder } => write!(f, "The folder {} has no files.", folder.display()),
            Self::NoSupportedImages { folder } => write!(
                f,
                "No supported images or PDFs found in {}. Use JPEG, PNG, WebP, BMP, GIF, TIFF, JPEG 2000, or PDF.",
                folder.display()
            ),
            Self::UnreadableFile { file, reason } => write!(f, "Could not read {}: {reason}.", file.display()),
            Self::DestinationExists { id } => {
                write!(f, "A book named \"{id}\" already exists. It was not overwritten.")
            }
            Self::DuplicatePageStem { first, second } => write!(
                f,
                "Duplicate page names: {} and {} have the same name. Rename one and try again.",
                first.display(),
                second.display()
            ),
            Self::InsufficientDiskSpace { needed: 0, .. } => write!(
                f,
                "Not enough free space: the disk filled up while the book was being written."
            ),
            Self::InsufficientDiskSpace { needed, available } => write!(
                f,
                "Not enough free space: the book needs about {} MB and {} MB is free.",
                mb(needed),
                mb(available)
            ),
            Self::UnsupportedFormatVersion { found } => write!(
                f,
                "This book uses format version {found}, which this version of Scriptorium cannot open."
            ),
            Self::InvalidPackage { reason } => write!(f, "This is not a valid Scriptorium book: {reason}."),
            Self::ChecksumMismatch { file } => write!(
                f,
                "The book's files are corrupted or were modified: {file} no longer matches its checksum."
            ),
            Self::PermissionDenied { path } => write!(f, "Permission denied: {}.", path.display()),
            Self::TooManyPages { pages, max } => write!(
                f,
                "Too many pages: these files make {pages} pages and a book holds at most {max}."
            ),
            Self::EncryptedPdf { file } => write!(
                f,
                "{} is password-protected. Remove the password and try again.",
                file.display()
            ),
            Self::PdfiumUnavailable { reason } => write!(
                f,
                "PDF import is unavailable because the PDF component could not be loaded ({reason})."
            ),
            Self::OcrUnavailable { reason } => write!(
                f,
                "Text recognition is unavailable because the OCR component could not be loaded ({reason})."
            ),
            Self::OcrStorage { path, error } => write!(
                f,
                "Could not save the text recognition result to {}: {error}.",
                path.display()
            ),
            Self::LibraryUnavailable { root, reason } if root.as_os_str().is_empty() => {
                write!(f, "The library folder is unavailable: {reason}.")
            }
            Self::LibraryUnavailable { root, reason } => write!(
                f,
                "The library folder {} is unavailable: {reason}.",
                root.display()
            ),
            Self::LibraryConfig { reason } => {
                write!(f, "The library configuration is invalid: {reason}.")
            }
        }
    }
}

impl std::error::Error for BookError {}

/// Map an I/O error on `path`: permission problems become `PermissionDenied`, the rest
/// `UnreadableFile`.
pub(crate) fn io_error(path: &Path, err: &std::io::Error) -> BookError {
    if err.kind() == std::io::ErrorKind::PermissionDenied {
        BookError::PermissionDenied {
            path: path.to_path_buf(),
        }
    } else if err.kind() == std::io::ErrorKind::StorageFull {
        // The volume filled up mid-copy despite the preflight estimate.
        BookError::InsufficientDiskSpace {
            needed: 0,
            available: 0,
        }
    } else {
        BookError::UnreadableFile {
            file: path.to_path_buf(),
            reason: err.to_string(),
        }
    }
}

/// Lowercase hex SHA-256 of a file, streamed so large pages are not held in memory.
pub(crate) fn sha256_file(path: &Path) -> Result<(String, u64), BookError> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut file = std::fs::File::open(path).map_err(|e| io_error(path, &e))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    let mut total = 0u64;
    loop {
        let n = file.read(&mut buf).map_err(|e| io_error(path, &e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total += n as u64;
    }
    Ok((hex(&hasher.finalize()), total))
}

pub(crate) fn sha256_bytes(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex(&Sha256::digest(bytes))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The current time as RFC 3339, for `createdAt` and `updatedAt`.
pub(crate) fn now_rfc3339() -> String {
    use time::format_description::well_known::Rfc3339;
    time::OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .unwrap_or_else(|_| "1970-01-01T00:00:00Z".into())
}

/// Errors that mean "this filesystem cannot sync a directory", as opposed to a failed write.
/// errno values: EINVAL is 22 everywhere; ENOTSUP/EOPNOTSUPP are 45/102 on macOS and 95 on Linux.
#[cfg(unix)]
fn dir_sync_unsupported(e: &std::io::Error) -> bool {
    #[cfg(target_os = "macos")]
    const NOT_SUPPORTED: &[i32] = &[22, 45, 102];
    #[cfg(not(target_os = "macos"))]
    const NOT_SUPPORTED: &[i32] = &[22, 95];
    matches!(
        e.kind(),
        std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::Unsupported
    ) || e
        .raw_os_error()
        .is_some_and(|code| NOT_SUPPORTED.contains(&code))
}

/// Sync a directory so the entries created in it survive a crash.
///
/// A filesystem that cannot sync or open a directory (network and FUSE mounts, write-only
/// directories) is not a failed write, so only a real I/O error is reported.
#[cfg(unix)]
pub(crate) fn sync_dir(path: &Path) -> Result<(), std::io::Error> {
    match std::fs::File::open(path).and_then(|dir| dir.sync_all()) {
        Ok(()) => Ok(()),
        Err(error) if dir_sync_unsupported(&error) => Ok(()),
        Err(error) => Err(error),
    }
}

/// Sync a directory on platforms that cannot sync one at all.
#[cfg(not(unix))]
pub(crate) fn sync_dir(_path: &Path) -> Result<(), std::io::Error> {
    Ok(())
}

/// Write `bytes` to `path` atomically: a uniquely named sibling temp file, fsync, rename
/// over, then fsync the directory.
pub(crate) fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), BookError> {
    write_atomic_io(path, bytes).map_err(|(p, e)| io_error(&p, &e))
}

/// Outcome of an atomic replacement: the file is now in place, but a failure after the rename
/// only affects durability, not the new contents.
#[derive(Debug)]
pub(crate) enum AtomicWriteOutcome {
    /// The file was replaced and its directory synced.
    Durable,
    /// The file was replaced, but syncing its parent directory failed. The new contents are
    /// visible now but may not survive a crash. Unix only: other platforms have no directory sync.
    #[cfg_attr(not(unix), allow(dead_code))]
    Unsynced {
        /// The directory that could not be synced.
        dir: PathBuf,
        /// The underlying OS error.
        error: std::io::Error,
    },
}

/// Replace `path` atomically while distinguishing failures before the rename from a directory
/// sync failure after the rename has already committed.
pub(crate) fn write_atomic_outcome(
    path: &Path,
    bytes: &[u8],
) -> Result<AtomicWriteOutcome, (PathBuf, std::io::Error)> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};
    // A unique name keeps two overlapping saves (a page turn and the close flush) from
    // sharing one temp file.
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let tmp = path.with_file_name(format!(
        "{name}.{}-{}{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed),
        sweep::TMP_SUFFIX
    ));
    let written = std::fs::File::create(&tmp).and_then(|mut f| {
        f.write_all(bytes)?;
        f.sync_all()
    });
    if let Err(e) = written {
        // Never leave a half-written temp file behind.
        let _ = std::fs::remove_file(&tmp);
        return Err((path.to_path_buf(), e));
    }
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        (path.to_path_buf(), e)
    })?;
    // Sync the directory too, so the rename itself survives a crash. The rename has already
    // committed, so report a durability warning rather than a failed write.
    #[cfg(unix)]
    if let Some(dir) = path.parent() {
        if let Err(error) = sync_dir(dir) {
            return Ok(AtomicWriteOutcome::Unsynced {
                dir: dir.to_path_buf(),
                error,
            });
        }
    }
    Ok(AtomicWriteOutcome::Durable)
}

/// Write `bytes` atomically, returning the raw OS error and the path it concerns, for callers
/// that map it to their own error kind.
pub(crate) fn write_atomic_io(path: &Path, bytes: &[u8]) -> Result<(), (PathBuf, std::io::Error)> {
    match write_atomic_outcome(path, bytes)? {
        AtomicWriteOutcome::Durable => Ok(()),
        AtomicWriteOutcome::Unsynced { dir, error } => Err((dir, error)),
    }
}

#[cfg(all(test, unix))]
mod dir_sync_tests {
    use super::dir_sync_unsupported;
    use std::io::{Error, ErrorKind};

    #[test]
    fn only_unsupported_dir_sync_errors_are_tolerated() {
        assert!(dir_sync_unsupported(&Error::from_raw_os_error(22)));
        assert!(dir_sync_unsupported(&Error::from(ErrorKind::Unsupported)));
        assert!(!dir_sync_unsupported(&Error::from_raw_os_error(5)), "EIO");
        assert!(
            !dir_sync_unsupported(&Error::from_raw_os_error(28)),
            "ENOSPC"
        );
    }
}
