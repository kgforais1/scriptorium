//! `state.json`: the document the app remembers between runs (last opened book and library
//! root).

mod io;

use crate::library::{io_error, BookError};
pub(crate) use io::StateWriteOutcome;
use io::{
    parse_state_bytes, read_state_bytes, read_state_file, write_corrupt_backup, write_state,
    StateFileError, StateRead,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
#[cfg(test)]
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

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
    /// The state path is not a regular file; the user must move it aside or restore one.
    NotRegular {
        /// Why the path cannot be read as a state file, including the state path.
        reason: String,
    },
}

/// Result of persisting a first-run default root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RootWrite {
    /// The default root was written into `state.json`.
    Written,
    /// The default root was written into `state.json`, but syncing its directory failed; the
    /// setting is active but may not survive a crash.
    #[cfg_attr(not(unix), allow(dead_code))]
    WrittenWithWarning(BookError),
    /// The document already held a root; nothing was written.
    AlreadyConfigured(PathBuf),
    /// A memoized default from a failed first-run write is reused without retrying the write.
    Memoized(PathBuf),
}

/// Why persisting a first-run default root did not complete.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RootPersistError {
    /// Another window held the state lock through the whole acquisition window. Callers may
    /// retry after contention clears, without memoizing the default as a failed write.
    Contention(BookError),
    /// The state path became a non-regular file; the caller reports the manual-recovery state
    /// rather than a malformed-configuration error.
    NotRegular(String),
    /// Any other failure; the default root is memoized for this run.
    Failed(BookError),
}

enum StoreMode {
    /// Writes are allowed.
    Writable,
    /// Automatic writes are suppressed until the user explicitly repairs the state.
    Corrupt(String),
    /// The state path is a non-regular file; automatic writes are suppressed and repair is not
    /// offered until the user moves it aside.
    NotRegular(String),
}

/// How long a state write waits for another app instance's file lock before giving up.
const STATE_LOCK_TIMEOUT: Duration = Duration::from_secs(2);
/// How often the bounded state lock acquisition retries.
const STATE_LOCK_POLL: Duration = Duration::from_millis(10);

/// A failed attempt to take the cross-process state lock.
enum LockError {
    /// Another window kept the lock past [`STATE_LOCK_TIMEOUT`].
    TimedOut,
    /// Opening or locking the lock file failed.
    Io(BookError),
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
        StateRead::NotRegular(reason) => {
            state.data = StateData::default();
            state.mode = StoreMode::NotRegular(reason);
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
    /// transaction, waiting at most [`STATE_LOCK_TIMEOUT`]. The OS releases the lock if the
    /// process exits; the returned file must be kept alive until the state write finishes.
    fn acquire_file_lock(&self) -> Result<std::fs::File, LockError> {
        let path = state_lock_path(&self.inner.file);
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|e| LockError::Io(io_error(parent, &e)))?;
            }
        }
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .map_err(|e| LockError::Io(io_error(&path, &e)))?;
        let deadline = Instant::now() + STATE_LOCK_TIMEOUT;
        loop {
            // The first attempt is immediate; every retry happens strictly before the deadline,
            // so a lock freed after the deadline is never taken.
            match file.try_lock() {
                Ok(()) => return Ok(file),
                Err(std::fs::TryLockError::WouldBlock) => {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        return Err(LockError::TimedOut);
                    }
                    std::thread::sleep(remaining.min(STATE_LOCK_POLL));
                    if Instant::now() >= deadline {
                        return Err(LockError::TimedOut);
                    }
                }
                Err(std::fs::TryLockError::Error(e)) => {
                    return Err(LockError::Io(io_error(&path, &e)));
                }
            }
        }
    }

    /// The timeout reported when another window held the state lock too long.
    fn lock_timeout_error(&self) -> BookError {
        BookError::UnreadableFile {
            file: state_lock_path(&self.inner.file),
            reason: "timed out waiting for another window to finish with state.json".into(),
        }
    }

    /// Map a lock error to a BookError for callers that report any write failure alike.
    fn lock_error(&self, error: LockError) -> BookError {
        match error {
            LockError::TimedOut => self.lock_timeout_error(),
            LockError::Io(error) => error,
        }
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
            StoreMode::NotRegular(reason) => StateSnapshot::NotRegular {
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
    /// store is corrupt or its path is not a regular file the update is logged and suppressed,
    /// leaving the entry untouched.
    pub(crate) fn write_last_book(&self, book: &Path) -> Result<(), BookError> {
        let mut state = lock_state(&self.inner.state);
        let _file_lock = self.acquire_file_lock().map_err(|e| self.lock_error(e))?;
        refresh(&self.inner.file, &mut state);
        match &state.mode {
            StoreMode::Corrupt(reason) | StoreMode::NotRegular(reason) => {
                eprintln!(
                    "state.json is unusable ({reason}); not recording last book {} until it is fixed",
                    book.display()
                );
                return Ok(());
            }
            StoreMode::Writable => {}
        }
        let last_book = dunce::simplified(book)
            .to_str()
            .ok_or_else(|| BookError::InvalidPackage {
                reason: "the book path is not valid UTF-8".into(),
            })?
            .to_owned();
        let mut next = state.data.clone();
        next.last_book = Some(last_book);
        let outcome = write_state(&self.inner.file, &next)?;
        state.data = next;
        if let StateWriteOutcome::DurabilityWarning(error) = outcome {
            eprintln!("state.json was written but may not survive a crash: {error}");
        }
        Ok(())
    }

    /// Persist the first-run default library root while preserving any existing `lastBook`.
    /// A write failure memoizes `root` for this run so later resolutions reuse it without
    /// retrying the write.
    pub(crate) fn persist_default_root(&self, root: &Path) -> Result<RootWrite, RootPersistError> {
        let root_string =
            path_to_state_string(root, "library root").map_err(RootPersistError::Failed)?;
        validate_library_root_value(&root_string)
            .map_err(|reason| RootPersistError::Failed(BookError::LibraryConfig { reason }))?;
        let mut state = lock_state(&self.inner.state);
        let _file_lock = match self.acquire_file_lock() {
            Ok(lock) => lock,
            Err(LockError::TimedOut) => {
                return Err(RootPersistError::Contention(self.lock_timeout_error()));
            }
            Err(LockError::Io(error)) => {
                state.memoized_default = Some(root.to_path_buf());
                return Err(RootPersistError::Failed(error));
            }
        };
        refresh(&self.inner.file, &mut state);
        match &state.mode {
            StoreMode::Corrupt(reason) => {
                return Err(RootPersistError::Failed(BookError::LibraryConfig {
                    reason: reason.clone(),
                }));
            }
            StoreMode::NotRegular(reason) => {
                return Err(RootPersistError::NotRegular(reason.clone()));
            }
            StoreMode::Writable => {}
        }
        if let Some(existing) = &state.data.library_root {
            let path = validate_library_root_value(existing)
                .map_err(|reason| RootPersistError::Failed(BookError::LibraryConfig { reason }))?;
            return Ok(RootWrite::AlreadyConfigured(path));
        }
        if let Some(existing) = &state.memoized_default {
            return Ok(RootWrite::Memoized(existing.clone()));
        }
        let mut next = state.data.clone();
        next.library_root = Some(root_string);
        match write_state(&self.inner.file, &next) {
            Ok(StateWriteOutcome::Durable) => {
                state.data = next;
                state.memoized_default = None;
                Ok(RootWrite::Written)
            }
            Ok(StateWriteOutcome::DurabilityWarning(error)) => {
                state.data = next;
                state.memoized_default = None;
                Ok(RootWrite::WrittenWithWarning(error))
            }
            Err(e) => {
                state.memoized_default = Some(root.to_path_buf());
                Err(RootPersistError::Failed(e))
            }
        }
    }

    /// Atomically switch the configured library root from any state. Reads the state file once
    /// under the state and cross-process locks: corrupt bytes are backed up from that same
    /// version before a repaired document (with `libraryRoot` and no `lastBook`) replaces them,
    /// while a valid document keeps its `lastBook` and a document repaired externally while the
    /// lock was waited for is treated as valid. Nothing is replaced unless its bytes were backed
    /// up first.
    pub(crate) fn switch_library_root(
        &self,
        root: &Path,
        validate: impl FnOnce() -> Result<(), BookError>,
    ) -> Result<StateWriteOutcome, BookError> {
        let root_string = path_to_state_string(root, "library root")?;
        validate_library_root_value(&root_string)
            .map_err(|reason| BookError::LibraryConfig { reason })?;
        let mut state = lock_state(&self.inner.state);
        let _file_lock = self.acquire_file_lock().map_err(|e| self.lock_error(e))?;
        validate()?;
        let (mut next, repaired) = match read_state_bytes(&self.inner.file) {
            Ok(bytes) => match parse_state_bytes(&self.inner.file, &bytes) {
                Ok(data) => (data, false),
                Err(_) => {
                    write_corrupt_backup(&self.inner.file, &bytes)?;
                    (StateData::default(), true)
                }
            },
            Err(StateFileError::Missing) => (StateData::default(), false),
            Err(StateFileError::Io(e)) => return Err(io_error(&self.inner.file, &e)),
            Err(StateFileError::NotRegular) => {
                return Err(BookError::UnreadableFile {
                    file: self.inner.file.clone(),
                    reason: "the state file is not a regular file".into(),
                });
            }
        };
        if repaired {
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
        }
        next.library_root = Some(root_string);
        let outcome = write_state(&self.inner.file, &next)?;
        state.data = next;
        state.mode = StoreMode::Writable;
        state.memoized_default = None;
        Ok(outcome)
    }

    /// Atomically write a new `libraryRoot`, preserving `lastBook`, on a writable document.
    #[cfg(test)]
    pub(crate) fn write_library_root_preserving_last_book(
        &self,
        root: &Path,
    ) -> Result<(), BookError> {
        let root_string = path_to_state_string(root, "library root")?;
        validate_library_root_value(&root_string)
            .map_err(|reason| BookError::LibraryConfig { reason })?;
        let mut state = lock_state(&self.inner.state);
        let _file_lock = self.acquire_file_lock().map_err(|e| self.lock_error(e))?;
        refresh(&self.inner.file, &mut state);
        match &state.mode {
            StoreMode::Corrupt(reason) | StoreMode::NotRegular(reason) => {
                return Err(BookError::LibraryConfig {
                    reason: reason.clone(),
                });
            }
            StoreMode::Writable => {}
        }
        let mut next = state.data.clone();
        next.library_root = Some(root_string);
        let outcome = write_state(&self.inner.file, &next)?;
        state.data = next;
        state.memoized_default = None;
        if let StateWriteOutcome::DurabilityWarning(error) = outcome {
            eprintln!("state.json was written but may not survive a crash: {error}");
        }
        Ok(())
    }

    /// Test seam: make the next repaired-root write fail after any corrupt backup.
    #[cfg(test)]
    pub(crate) fn fail_next_repaired_write(&self) {
        self.inner
            .fail_next_repaired_write
            .store(true, Ordering::SeqCst);
    }

    /// Copy the original state file bytes to a unique sibling backup. Refuses non-regular
    /// files and never overwrites an existing backup; returns an error without modifying the
    /// original if the backup cannot be written. Test-only now that `switch_library_root`
    /// performs backup and repair under one lock.
    #[cfg(test)]
    pub(crate) fn backup_corrupt(&self) -> Result<PathBuf, BookError> {
        let _state = lock_state(&self.inner.state);
        let _file_lock = self.acquire_file_lock().map_err(|e| self.lock_error(e))?;
        let bytes = match read_state_bytes(&self.inner.file) {
            Ok(bytes) => bytes,
            Err(StateFileError::Missing) => {
                return Err(BookError::UnreadableFile {
                    file: self.inner.file.clone(),
                    reason: "the state file is missing".into(),
                });
            }
            Err(StateFileError::Io(e)) => return Err(io_error(&self.inner.file, &e)),
            Err(StateFileError::NotRegular) => {
                return Err(BookError::UnreadableFile {
                    file: self.inner.file.clone(),
                    reason: "the state file is not a regular file".into(),
                });
            }
        };
        write_corrupt_backup(&self.inner.file, &bytes)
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
