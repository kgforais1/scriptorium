//! Removing temp directories left by an ingest that crashed.

use std::path::Path;
use std::time::Duration;

/// Prefix of an in-progress ingest directory under the library root.
pub const TMP_PREFIX: &str = ".ingest-tmp-";
/// Suffix of other Scriptorium temp entries (atomic `meta.json` writes).
pub const TMP_SUFFIX: &str = ".scriptorium-tmp";
/// Only entries older than this are removed, so a concurrent ingest is never disturbed.
pub const ORPHAN_AGE: Duration = Duration::from_secs(60 * 60);

/// Name of the lock file an ingest holds inside its temp directory while it runs.
pub const INGEST_LOCK: &str = ".ingest.lock";
/// Name of the lock file a running OCR job holds inside the book's `ocr/` folder.
#[allow(dead_code)] // Phase 4 Chunk 4's job takes this lock.
pub const JOB_LOCK: &str = ".job.lock";
/// Name of the lock file a temp OCR run directory holds while it is live.
pub const RUN_LOCK: &str = ".ocr.lock";

/// Create and exclusively lock `name` inside `dir`. Keep the returned file open for the whole
/// operation; the OS drops the lock if the process crashes. The file may already exist, so it is
/// opened, never created with `create_new`.
pub(crate) fn lock_dir(dir: &Path, name: &str) -> Result<std::fs::File, super::BookError> {
    let path = dir.join(name);
    let file = std::fs::File::create(&path).map_err(|e| super::io_error(&path, &e))?;
    file.lock().map_err(|e| super::io_error(&path, &e))?;
    Ok(file)
}

/// A non-blocking attempt at [`lock_dir`].
#[allow(dead_code)] // Phase 4 Chunk 4's `start` and `book_status` are the consumers.
pub(crate) enum TryLock {
    /// The file is open and this process holds the lock.
    Acquired(std::fs::File),
    /// Another handle holds the lock.
    Held,
    /// `dir` is missing or is not a directory. Neither was created.
    Absent,
}

/// Try to take the lock in `dir`/`name` without blocking. The file is opened read-write and
/// created when its parent directory exists; it is never truncated, so a probe cannot erase a
/// marker another process is about to read. `Absent` means the parent directory itself is
/// missing or is not a directory.
#[allow(dead_code)] // Phase 4 Chunk 4's `start` and `book_status` are the consumers.
pub(crate) fn try_lock_dir(dir: &Path, name: &str) -> Result<TryLock, super::BookError> {
    use std::fs::OpenOptions;
    use std::io::ErrorKind;
    let path = dir.join(name);
    let file = match OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
    {
        Ok(file) => file,
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            return Ok(TryLock::Absent)
        }
        Err(error) => return Err(super::io_error(&path, &error)),
    };
    match file.try_lock() {
        Ok(()) => Ok(TryLock::Acquired(file)),
        Err(std::fs::TryLockError::WouldBlock) => Ok(TryLock::Held),
        Err(std::fs::TryLockError::Error(error)) => Err(super::io_error(&path, &error)),
    }
}

/// True while another ingest holds `dir`'s lock, or when the lock cannot be checked.
fn ingest_running(dir: &Path) -> bool {
    match std::fs::File::open(dir.join(INGEST_LOCK)) {
        Ok(file) => file.try_lock().is_err(),
        // No lock file: the ingest died before taking it. Any other error means we cannot
        // tell, so keep the directory rather than risk deleting a live build.
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    }
}

/// Delete orphaned temp entries under `library` older than `max_age`. Directories are removed
/// only when they are ingest temp dirs (`.ingest-tmp-*`), which a book id can never be, and only
/// when no running ingest holds their lock. Stray temp files are removed at the top level and
/// inside each book. A directory that merely ends in the temp suffix is treated as a book,
/// whether or not its `meta.json` survives. Returns how many entries were removed. Errors are
/// ignored: a sweep must never block ingest or startup.
pub fn sweep_orphans(library: &Path, max_age: Duration) -> usize {
    let Ok(entries) = std::fs::read_dir(library) else {
        return 0;
    };
    let mut removed = 0;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if kind.is_dir() && name.starts_with(TMP_PREFIX) {
            if is_old(&entry, max_age) && !ingest_running(&path) {
                removed += usize::from(std::fs::remove_dir_all(&path).is_ok());
            }
        } else if kind.is_file() && name.ends_with(TMP_SUFFIX) {
            if is_old(&entry, max_age) {
                removed += usize::from(std::fs::remove_file(&path).is_ok());
            }
        } else if kind.is_dir() {
            removed += sweep_book(&path, max_age);
        }
    }
    removed
}

/// Whether `entry`'s modification time is at least `max_age` old.
fn is_old(entry: &std::fs::DirEntry, max_age: Duration) -> bool {
    entry
        .metadata()
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age >= max_age)
}

/// Remove old `*.scriptorium-tmp` files (never directories) directly inside one book and its
/// `ocr/` folder, where atomic page-text writes put theirs.
fn sweep_book(book: &Path, max_age: Duration) -> usize {
    sweep_tmp_files(book, max_age) + sweep_tmp_files(&book.join("ocr"), max_age)
}

/// Remove old `*.scriptorium-tmp` files (never directories) directly inside `dir`.
fn sweep_tmp_files(dir: &Path, max_age: Duration) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter(|e| e.file_name().to_string_lossy().ends_with(TMP_SUFFIX) && is_old(e, max_age))
        .filter(|e| std::fs::remove_file(e.path()).is_ok())
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// A temp directory removed on drop.
    struct Base(PathBuf);

    impl Base {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "scriptorium-lock-test-{name}-{}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Base {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_missing_directory_is_absent_and_is_not_created() {
        let base = Base::new("absent");
        let missing = base.0.join("missing");
        assert!(matches!(
            try_lock_dir(&missing, ".job.lock").unwrap(),
            TryLock::Absent
        ));
        assert!(!missing.exists());
    }

    #[test]
    fn an_existing_directory_gets_the_lock_file() {
        let base = Base::new("create");
        let lock = try_lock_dir(&base.0, ".job.lock").unwrap();
        assert!(matches!(lock, TryLock::Acquired(_)));
        assert!(base.0.join(".job.lock").is_file());
    }

    #[test]
    fn a_held_lock_is_reported() {
        let base = Base::new("held");
        let _held = lock_dir(&base.0, ".job.lock").unwrap();
        assert!(matches!(
            try_lock_dir(&base.0, ".job.lock").unwrap(),
            TryLock::Held
        ));
    }

    #[test]
    fn a_non_directory_is_absent() {
        let base = Base::new("file");
        let file = base.0.join("not-a-dir");
        std::fs::write(&file, b"x").unwrap();
        assert!(matches!(
            try_lock_dir(&file, ".job.lock").unwrap(),
            TryLock::Absent
        ));
        assert!(file.is_file());
    }
}
