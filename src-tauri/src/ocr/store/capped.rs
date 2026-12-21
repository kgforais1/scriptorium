//! Bounded reads for search and the text overlay.

use super::{parse_page, PageRead};
use crate::library::{io_error, BookError};
use std::path::Path;

/// Largest page file the capped reader accepts. A page file is one scan's text and word
/// boxes, so this is far past any real page while still bounding one read.
pub(crate) const PAGE_READ_MAX_BYTES: u64 = 64 * 1024 * 1024;

/// One page file read through [`read_page_capped`]: its content revision and parsed data,
/// both produced from the same bytes.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CappedPage {
    /// `page:<sha256>` of the bytes read, or empty when the file is missing.
    pub revision: String,
    /// The parsed page.
    pub page: PageRead,
}

/// Why [`read_page_capped`] did not produce a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CappedReadError {
    /// The file is larger than [`PAGE_READ_MAX_BYTES`].
    TooLarge,
    /// Opening or reading the file failed.
    Io(BookError),
    /// The path is not a regular file, or its bytes are not a valid page.
    Invalid(String),
}

/// Read one page file with a hard size cap, returning its content revision and parsed data
/// from the same bytes.
///
/// A missing file is [`PageRead::Missing`], not an error, like [`read_page`]. The open follows
/// the repository's safe pattern (`commands/state_file/io.rs`): the path is checked as a
/// regular file first, the handle is opened without following links (non-blocking on Unix, so
/// a FIFO cannot hang the open), the opened handle is checked again, and the read is bounded
/// at the cap plus one byte so a file that grows after the size check is still refused.
pub(crate) fn read_page_capped(path: &Path) -> Result<CappedPage, CappedReadError> {
    read_page_capped_at(path, PAGE_READ_MAX_BYTES)
}

/// [`read_page_capped`] with an explicit cap, so tests can exercise the boundary cheaply.
fn read_page_capped_at(path: &Path, cap: u64) -> Result<CappedPage, CappedReadError> {
    use std::io::Read;

    let missing = || CappedPage {
        revision: String::new(),
        page: PageRead::Missing,
    };
    match path.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(missing()),
        Err(e) => return Err(CappedReadError::Io(io_error(path, &e))),
        Ok(meta) if !meta.file_type().is_file() => {
            return Err(CappedReadError::Invalid(format!(
                "{} is not a regular file",
                path.display()
            )))
        }
        Ok(_) => {}
    }

    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS);
    }
    let file = match options.open(path) {
        Ok(file) => file,
        // The file vanished between the check and the open: still "nothing recorded".
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(missing()),
        Err(e) if is_link_open_error(&e) => {
            return Err(CappedReadError::Invalid(format!(
                "{} is a symlink",
                path.display()
            )))
        }
        Err(e) => return Err(CappedReadError::Io(io_error(path, &e))),
    };
    // Check the opened handle, not the path, so a swap between the two cannot help.
    let meta = file
        .metadata()
        .map_err(|e| CappedReadError::Io(io_error(path, &e)))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(CappedReadError::Invalid(format!(
            "{} is not a regular file",
            path.display()
        )));
    }
    if meta.len() > cap {
        return Err(CappedReadError::TooLarge);
    }
    let mut bytes = Vec::new();
    file.take(cap + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| CappedReadError::Io(io_error(path, &e)))?;
    if bytes.len() as u64 > cap {
        return Err(CappedReadError::TooLarge);
    }
    let revision = format!("page:{}", crate::library::sha256_bytes(&bytes));
    match parse_page(bytes) {
        PageRead::Invalid(reason) => Err(CappedReadError::Invalid(reason)),
        page => Ok(CappedPage { revision, page }),
    }
}

/// Whether an open failure means the path is a link the open refused to follow.
#[cfg(unix)]
fn is_link_open_error(error: &std::io::Error) -> bool {
    error.raw_os_error() == Some(libc::ELOOP)
}

/// On Windows the reparse-point open succeeds and the handle check rejects it; a reparse
/// open that cannot access the file is the same "not a regular file" case.
#[cfg(windows)]
fn is_link_open_error(error: &std::io::Error) -> bool {
    const ERROR_CANT_ACCESS_FILE: i32 = 1920;
    error.raw_os_error() == Some(ERROR_CANT_ACCESS_FILE)
}

/// Platforms without link-aware opens have no link-specific failure to recognise.
#[cfg(not(any(unix, windows)))]
fn is_link_open_error(_error: &std::io::Error) -> bool {
    false
}

#[cfg(test)]
#[path = "capped_tests.rs"]
mod tests;
