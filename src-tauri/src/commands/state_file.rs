//! `state.json`: the document the app remembers between runs (last opened book and library
//! root).

use crate::library::{io_error, write_atomic, BookError};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

/// The full state document: `{ "lastBook": ..., "libraryRoot": ... }`. Both fields are
/// optional; absent fields are omitted when the document is written.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StateData {
    /// The absolute package path last opened, when any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) last_book: Option<String>,
    /// The configured absolute library root, when any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) library_root: Option<String>,
}

/// What reading the state file on disk found.
enum StateRead {
    /// No state file yet.
    Missing,
    /// A structurally valid document, with `libraryRoot` validated when present.
    Valid(StateData),
    /// Unreadable, malformed JSON, wrong field types, or a malformed `libraryRoot`.
    Corrupt(String),
}

/// What the store currently sees on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StateSnapshot {
    /// The document is valid. `library_root` is the configured root, or the memoized default
    /// root of this run whose persistence failed.
    Valid {
        /// The configured or memoized library root, structurally validated.
        library_root: Option<PathBuf>,
        /// True when `library_root` is the memoized default from a failed first-run write.
        memoized: bool,
    },
    /// The document is unreadable or malformed; nothing may be written until repaired.
    Corrupt {
        /// Why the state is corrupt, including the state path.
        reason: String,
    },
}

/// Result of persisting a first-run default root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RootWrite {
    /// The default root was written into `state.json`.
    Written,
    /// The document already held a root; nothing was written.
    AlreadyConfigured(PathBuf),
    /// A memoized default from a failed first-run write is reused without retrying the write.
    Memoized(PathBuf),
}

enum StoreMode {
    /// Writes are allowed.
    Writable,
    /// Automatic writes are suppressed until the user explicitly repairs the state.
    Corrupt(String),
}

struct StoreState {
    data: StateData,
    mode: StoreMode,
    /// A first-run default root whose state write failed; reused for this run without retrying
    /// the write so later resolutions do not hammer an unwritable state path.
    memoized_default: Option<PathBuf>,
}

struct StateStoreInner {
    file: PathBuf,
    state: Mutex<StoreState>,
    /// Test seam: make the next corrupt-state repair fail after its backup.
    #[cfg(test)]
    fail_next_repaired_write: std::sync::atomic::AtomicBool,
}

/// The managed owner of `state.json`: one process-local mutex and a sibling `state.json.lock`
/// file (held across each read-modify-write) serialize full-document atomic writes across
/// windows, and corrupt state suppresses automatic `lastBook` updates.
#[derive(Clone)]
pub(crate) struct StateStore {
    inner: Arc<StateStoreInner>,
}

fn lock_state(state: &Mutex<StoreState>) -> MutexGuard<'_, StoreState> {
    state.lock().unwrap_or_else(|e| e.into_inner())
}

/// Validate a `libraryRoot` value from JSON (or before writing one): non-empty, absolute, and
/// free of NUL. Returns the path to use.
pub(crate) fn validate_library_root_value(value: &str) -> Result<PathBuf, String> {
    if value.is_empty() {
        return Err("libraryRoot must not be empty".into());
    }
    if value.contains('\0') {
        return Err("libraryRoot must not contain a NUL character".into());
    }
    let path = PathBuf::from(value);
    if !path.is_absolute() {
        return Err(format!("libraryRoot must be an absolute path: {value}"));
    }
    Ok(path)
}

/// The sibling lock file that serializes state read-modify-write transactions across app
/// instances. `StateStore`'s mutex only serializes threads within one process; two running
/// windows can share this file and block each other while switching the root or recording the
/// last book.
pub(crate) fn state_lock_path(file: &Path) -> PathBuf {
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    file.with_file_name(format!("{name}.lock"))
}

fn path_to_state_string(path: &Path, what: &str) -> Result<String, BookError> {
    dunce::simplified(path)
        .to_str()
        .map(str::to_owned)
        .ok_or_else(|| BookError::LibraryConfig {
            reason: format!("the {what} path is not valid UTF-8: {}", path.display()),
        })
}

fn read_state_file(file: &Path) -> StateRead {
    let bytes = match std::fs::read(file) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return StateRead::Missing,
        Err(e) => {
            return StateRead::Corrupt(format!("could not read {}: {e}", file.display()));
        }
    };
    let text = match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(_) => {
            return StateRead::Corrupt(format!("{} is not valid UTF-8", file.display()));
        }
    };
    match parse_state(&text) {
        Ok(data) => StateRead::Valid(data),
        Err(reason) => StateRead::Corrupt(format!("{}: {reason}", file.display())),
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
            validate_library_root_value(s)?;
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

fn write_state(file: &Path, data: &StateData) -> Result<(), BookError> {
    if let Some(parent) = file.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).map_err(|e| io_error(parent, &e))?;
        }
    }
    write_atomic(file, &serialize_state(data)?)
}

fn refresh(file: &Path, state: &mut StoreState) {
    match read_state_file(file) {
        StateRead::Missing => {
            state.data = StateData::default();
            state.mode = StoreMode::Writable;
        }
        StateRead::Valid(data) => {
            if data.library_root.is_some() {
                state.memoized_default = None;
            }
            state.data = data;
            state.mode = StoreMode::Writable;
        }
        StateRead::Corrupt(reason) => {
            state.data = StateData::default();
            state.mode = StoreMode::Corrupt(reason);
            state.memoized_default = None;
        }
    }
}

impl StateStore {
    /// Open the store for `file`, classifying its current contents.
    pub(crate) fn new(file: PathBuf) -> Self {
        let mut state = StoreState {
            data: StateData::default(),
            mode: StoreMode::Writable,
            memoized_default: None,
        };
        refresh(&file, &mut state);
        Self {
            inner: Arc::new(StateStoreInner {
                file,
                state: Mutex::new(state),
                #[cfg(test)]
                fail_next_repaired_write: std::sync::atomic::AtomicBool::new(false),
            }),
        }
    }

    /// Open and exclusively lock the sibling state lock file for one read-modify-write
    /// transaction. The OS releases the lock if the process exits; the returned file must be
    /// kept alive until the state write finishes.
    fn acquire_file_lock(&self) -> Result<std::fs::File, BookError> {
        let path = state_lock_path(&self.inner.file);
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|e| io_error(parent, &e))?;
            }
        }
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .map_err(|e| io_error(&path, &e))?;
        file.lock().map_err(|e| io_error(&path, &e))?;
        Ok(file)
    }

    /// Read and classify the state file. Re-reads disk each call so external repairs or
    /// corruption are seen without a restart.
    pub(crate) fn snapshot(&self) -> StateSnapshot {
        let mut state = lock_state(&self.inner.state);
        refresh(&self.inner.file, &mut state);
        match &state.mode {
            StoreMode::Corrupt(reason) => StateSnapshot::Corrupt {
                reason: reason.clone(),
            },
            StoreMode::Writable => {
                let root_raw = state.data.library_root.clone();
                let is_memoized = root_raw.is_none() && state.memoized_default.is_some();
                let library_root = match root_raw {
                    // Second guard: `parse_state` already validates `libraryRoot` on read, but
                    // snapshots can also come from in-memory writes, so never expose an invalid
                    // root even if an internal path skipped validation.
                    Some(raw) => match validate_library_root_value(&raw) {
                        Ok(path) => Some(path),
                        Err(reason) => {
                            let reason = format!("{}: {reason}", self.inner.file.display());
                            state.data = StateData::default();
                            state.mode = StoreMode::Corrupt(reason.clone());
                            state.memoized_default = None;
                            return StateSnapshot::Corrupt { reason };
                        }
                    },
                    None => state.memoized_default.clone(),
                };
                StateSnapshot::Valid {
                    library_root,
                    memoized: is_memoized,
                }
            }
        }
    }

    /// The last opened book recorded in the state file, or `None` when the file is missing,
    /// unreadable, corrupt, or has no non-empty `lastBook`. Never an error: a bad state file
    /// means a home screen.
    pub(crate) fn read_last_book(&self) -> Option<PathBuf> {
        read_last_book(&self.inner.file)
    }

    /// Record `book` as the last opened book, preserving `libraryRoot`, atomically. While the
    /// store is corrupt the update is logged and suppressed, leaving the file byte-identical.
    pub(crate) fn write_last_book(&self, book: &Path) -> Result<(), BookError> {
        let mut state = lock_state(&self.inner.state);
        let _file_lock = self.acquire_file_lock()?;
        refresh(&self.inner.file, &mut state);
        if let StoreMode::Corrupt(reason) = &state.mode {
            eprintln!(
                "state.json is corrupt ({reason}); not recording last book {} until it is repaired",
                book.display()
            );
            return Ok(());
        }
        let last_book = dunce::simplified(book)
            .to_str()
            .ok_or_else(|| BookError::InvalidPackage {
                reason: "the book path is not valid UTF-8".into(),
            })?
            .to_owned();
        let mut next = state.data.clone();
        next.last_book = Some(last_book);
        write_state(&self.inner.file, &next)?;
        state.data = next;
        Ok(())
    }

    /// Persist the first-run default library root while preserving any existing `lastBook`.
    /// A write failure memoizes `root` for this run so later resolutions reuse it without
    /// retrying the write.
    pub(crate) fn persist_default_root(&self, root: &Path) -> Result<RootWrite, BookError> {
        let root_string = path_to_state_string(root, "library root")?;
        validate_library_root_value(&root_string)
            .map_err(|reason| BookError::LibraryConfig { reason })?;
        let mut state = lock_state(&self.inner.state);
        let _file_lock = match self.acquire_file_lock() {
            Ok(lock) => lock,
            Err(error) => {
                state.memoized_default = Some(root.to_path_buf());
                return Err(error);
            }
        };
        refresh(&self.inner.file, &mut state);
        if let StoreMode::Corrupt(reason) = &state.mode {
            return Err(BookError::LibraryConfig {
                reason: reason.clone(),
            });
        }
        if let Some(existing) = &state.data.library_root {
            let path = validate_library_root_value(existing)
                .map_err(|reason| BookError::LibraryConfig { reason })?;
            return Ok(RootWrite::AlreadyConfigured(path));
        }
        if let Some(existing) = &state.memoized_default {
            return Ok(RootWrite::Memoized(existing.clone()));
        }
        let mut next = state.data.clone();
        next.library_root = Some(root_string);
        match write_state(&self.inner.file, &next) {
            Ok(()) => {
                state.data = next;
                state.memoized_default = None;
                Ok(RootWrite::Written)
            }
            Err(e) => {
                state.memoized_default = Some(root.to_path_buf());
                Err(e)
            }
        }
    }

    /// Atomically write a new `libraryRoot`, preserving `lastBook`, on a writable document.
    pub(crate) fn write_library_root_preserving_last_book(
        &self,
        root: &Path,
    ) -> Result<(), BookError> {
        let root_string = path_to_state_string(root, "library root")?;
        validate_library_root_value(&root_string)
            .map_err(|reason| BookError::LibraryConfig { reason })?;
        let mut state = lock_state(&self.inner.state);
        let _file_lock = self.acquire_file_lock()?;
        refresh(&self.inner.file, &mut state);
        if let StoreMode::Corrupt(reason) = &state.mode {
            return Err(BookError::LibraryConfig {
                reason: reason.clone(),
            });
        }
        let mut next = state.data.clone();
        next.library_root = Some(root_string);
        write_state(&self.inner.file, &next)?;
        state.data = next;
        state.memoized_default = None;
        Ok(())
    }

    /// Atomically write a new `libraryRoot` after the corrupt document has been backed up.
    /// When the document is still corrupt, the repaired document has no `lastBook` because the
    /// old one was unreadable; otherwise any valid `lastBook` currently on disk is preserved.
    /// The store becomes writable again after the write succeeds.
    pub(crate) fn write_repaired_library_root(&self, root: &Path) -> Result<(), BookError> {
        let root_string = path_to_state_string(root, "library root")?;
        validate_library_root_value(&root_string)
            .map_err(|reason| BookError::LibraryConfig { reason })?;
        let mut state = lock_state(&self.inner.state);
        let _file_lock = self.acquire_file_lock()?;
        refresh(&self.inner.file, &mut state);
        let mut next = match &state.mode {
            StoreMode::Corrupt(_) => StateData::default(),
            StoreMode::Writable => state.data.clone(),
        };
        next.library_root = Some(root_string);
        #[cfg(test)]
        if self
            .inner
            .fail_next_repaired_write
            .swap(false, Ordering::SeqCst)
        {
            return Err(BookError::UnreadableFile {
                file: self.inner.file.clone(),
                reason: "injected state write failure".into(),
            });
        }
        write_state(&self.inner.file, &next)?;
        state.data = next;
        state.mode = StoreMode::Writable;
        state.memoized_default = None;
        Ok(())
    }

    /// Test seam: make the next repaired-root write fail after any corrupt backup.
    #[cfg(test)]
    pub(crate) fn fail_next_repaired_write(&self) {
        self.inner
            .fail_next_repaired_write
            .store(true, Ordering::SeqCst);
    }

    /// Copy the original state file bytes to a unique sibling
    /// `state.json.corrupt-<unix-timestamp>-<pid>-<counter>`. Refuses to overwrite an existing
    /// name and returns an error without modifying the original if the backup cannot be
    /// written.
    pub(crate) fn backup_corrupt(&self) -> Result<PathBuf, BookError> {
        let _state = lock_state(&self.inner.state);
        let _file_lock = self.acquire_file_lock()?;
        let bytes = std::fs::read(&self.inner.file).map_err(|e| io_error(&self.inner.file, &e))?;
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let name = self
            .inner
            .file
            .file_name()
            .unwrap_or_default()
            .to_string_lossy();
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        loop {
            let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
            let candidate = self.inner.file.with_file_name(format!(
                "{name}.corrupt-{timestamp}-{}-{counter}",
                std::process::id()
            ));
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&candidate)
            {
                Ok(mut file) => {
                    let written = file.write_all(&bytes).and_then(|_| file.sync_all());
                    if let Err(e) = written {
                        let _ = std::fs::remove_file(&candidate);
                        return Err(io_error(&candidate, &e));
                    }
                    return Ok(candidate);
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(io_error(&candidate, &e)),
            }
        }
    }
}

/// The last opened book recorded in `file`, or `None` when the file is missing, unreadable,
/// corrupt, or not what the store writes. Never an error: a bad state file means a home screen.
pub(crate) fn read_last_book(file: &Path) -> Option<PathBuf> {
    let StateRead::Valid(data) = read_state_file(file) else {
        return None;
    };
    data.last_book
        .filter(|book| !book.is_empty())
        .map(PathBuf::from)
}

#[cfg(test)]
#[path = "state_file_tests.rs"]
mod tests;
