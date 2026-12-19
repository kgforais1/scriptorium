//! Low-level `state.json` I/O: safe regular-file reads, parsing, and durable atomic writes.

use super::StateData;
use crate::library::{io_error, sync_dir, write_atomic_outcome, AtomicWriteOutcome, BookError};
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// What reading the state file on disk found.
pub(super) enum StateRead {
    /// No state file yet.
    Missing,
    /// A structurally valid document, with `libraryRoot` validated when present.
    Valid(StateData),
    /// Unreadable, malformed JSON, wrong field types, or a malformed `libraryRoot`.
    Corrupt(String),
    /// The path is a symlink, directory, FIFO, or other non-regular file.
    NotRegular(String),
}

/// Outcome of writing the state document.
#[derive(Debug)]
pub(crate) enum StateWriteOutcome {
    /// The file was replaced and its directory synced.
    Durable,
    /// The file was replaced, but syncing its directory failed; the new contents are visible
    /// now but may not survive a crash.
    #[cfg_attr(not(unix), allow(dead_code))]
    DurabilityWarning(BookError),
}

/// Why reading a state file did not produce bytes.
pub(super) enum StateFileError {
    /// The file does not exist yet.
    Missing,
    /// Opening or reading failed.
    Io(std::io::Error),
    /// The path is a symlink, directory, FIFO, or other non-regular file.
    NotRegular,
}

/// Read the state file through a regular-file check and, on Unix, a nonblocking open that never
/// follows a link. Replacing the path with a FIFO between the check and the open therefore
/// cannot hang startup, and a swapped link is refused instead of followed.
pub(super) fn read_state_bytes(file: &Path) -> Result<Vec<u8>, StateFileError> {
    match file.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(StateFileError::Missing),
        Err(e) => return Err(StateFileError::Io(e)),
        Ok(meta) if !meta.file_type().is_file() => return Err(StateFileError::NotRegular),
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
    let mut handle = options.open(file).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            StateFileError::Missing
        } else {
            StateFileError::Io(e)
        }
    })?;
    let handle_meta = handle.metadata().map_err(StateFileError::Io)?;
    if handle_meta.file_type().is_symlink() || !handle_meta.is_file() {
        return Err(StateFileError::NotRegular);
    }
    let mut bytes = Vec::new();
    handle.read_to_end(&mut bytes).map_err(StateFileError::Io)?;
    Ok(bytes)
}

/// Parse raw state bytes into the document, reporting the file and cause on failure.
pub(super) fn parse_state_bytes(file: &Path, bytes: &[u8]) -> Result<StateData, String> {
    let text =
        std::str::from_utf8(bytes).map_err(|_| format!("{} is not valid UTF-8", file.display()))?;
    parse_state(text).map_err(|reason| format!("{}: {reason}", file.display()))
}

pub(super) fn read_state_file(file: &Path) -> StateRead {
    match read_state_bytes(file) {
        Ok(bytes) => match parse_state_bytes(file, &bytes) {
            Ok(data) => StateRead::Valid(data),
            Err(reason) => StateRead::Corrupt(reason),
        },
        Err(StateFileError::Missing) => StateRead::Missing,
        Err(StateFileError::Io(e)) => {
            StateRead::Corrupt(format!("could not read {}: {e}", file.display()))
        }
        Err(StateFileError::NotRegular) => {
            StateRead::NotRegular(format!("{} is not a regular file", file.display()))
        }
    }
}

fn parse_state(text: &str) -> Result<StateData, String> {
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|e| format!("the state file is not valid JSON: {e}"))?;
    let object = value
        .as_object()
        .ok_or_else(|| "the state file must be a JSON object".to_string())?;
    let last_book = match object.get("lastBook") {
        None | Some(serde_json::Value::Null) => None,
        Some(serde_json::Value::String(s)) => Some(s.clone()),
        Some(_) => return Err("lastBook must be a string".into()),
    };
    let library_root = match object.get("libraryRoot") {
        None => None,
        Some(serde_json::Value::String(s)) => {
            super::validate_library_root_value(s)?;
            Some(s.clone())
        }
        Some(_) => return Err("libraryRoot must be a string".into()),
    };
    Ok(StateData {
        last_book,
        library_root,
    })
}

fn serialize_state(data: &StateData) -> Result<Vec<u8>, BookError> {
    let text = serde_json::to_string_pretty(data).map_err(|e| BookError::InvalidPackage {
        reason: e.to_string(),
    })?;
    Ok((text + "\n").into_bytes())
}

pub(super) fn write_state(file: &Path, data: &StateData) -> Result<StateWriteOutcome, BookError> {
    if let Some(parent) = file.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| io_error(parent, &e))?;
        }
    }
    match write_atomic_outcome(file, &serialize_state(data)?).map_err(|(p, e)| io_error(&p, &e))? {
        AtomicWriteOutcome::Durable => Ok(StateWriteOutcome::Durable),
        AtomicWriteOutcome::Unsynced { dir, error } => {
            Ok(StateWriteOutcome::DurabilityWarning(io_error(&dir, &error)))
        }
    }
}

/// Copy corrupt state bytes to a unique sibling `state.json.corrupt-<timestamp>-<pid>-<counter>`,
/// refusing to overwrite an existing name. The caller already holds the state lock and passes the
/// exact bytes read under it.
pub(super) fn write_corrupt_backup(
    file: &Path,
    bytes: &[u8],
) -> Result<std::path::PathBuf, BookError> {
    use std::io::Write;
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    loop {
        let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = file.with_file_name(format!(
            "{name}.corrupt-{timestamp}-{}-{counter}",
            std::process::id()
        ));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(mut backup) => {
                let written = backup.write_all(bytes).and_then(|_| backup.sync_all());
                if let Err(e) = written {
                    let _ = std::fs::remove_file(&candidate);
                    return Err(io_error(&candidate, &e));
                }
                // Sync the directory entry too, so a system crash after the repaired state
                // replaces `state.json` cannot keep the repair but lose the backup's name.
                // Fail closed: the caller replaces nothing if this errors.
                if let Some(dir) = file.parent().filter(|p| !p.as_os_str().is_empty()) {
                    sync_dir(dir).map_err(|e| io_error(dir, &e))?;
                }
                return Ok(candidate);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(io_error(&candidate, &e)),
        }
    }
}
