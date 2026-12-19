//! The remembered library root: where new books are imported, resolved into managed state.
//!
//! Resolution is pure filesystem work with injected directories so it is testable without a
//! Tauri runtime. `resolve_now` reads the state, validates the root, and updates the stored
//! resolution in one critical section; callers receive cloned canonical `PathBuf` snapshots
//! and never hold the resolution guard across ingest or other blocking work.

use super::state_file::{
    RootPersistError, RootWrite, StateSnapshot, StateStore, StateWriteOutcome,
};
use crate::library::BookError;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

/// Platform directories used to resolve the default library root. Injected at construction;
/// `setup` fills it from Tauri's path resolver, while tests pass plain paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DocumentDirs {
    /// The user's Documents folder, when the platform resolver supplies one.
    pub(crate) documents: Option<PathBuf>,
    /// The app-data folder (legacy `books/` and `state.json` live here).
    pub(crate) app_data: PathBuf,
}

/// The current classification of the library root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RootResolution {
    /// The root is a canonical, existing, writable directory.
    Ready {
        /// Canonical (and on Windows simplified) root path.
        root: PathBuf,
        /// Non-empty for a first-run persistence warning, contention, or a durability
        /// warning when a state write committed but syncing its directory failed.
        warning: Option<String>,
    },
    /// A well-formed absolute root that cannot currently be used (missing, not a directory,
    /// or unreadable/unwritable). The path is preserved and never recreated or re-defaulted.
    Unavailable {
        /// The remembered (or intended fallback) path.
        root: PathBuf,
        /// Why it cannot be used.
        reason: String,
    },
    /// The state file is corrupt/unreadable or its `libraryRoot` is malformed. No default is
    /// chosen and nothing is created or overwritten.
    ConfigError {
        /// Why the configuration is invalid, including the state path when relevant.
        reason: String,
    },
    /// The state path is not a regular file; automatic writes are suppressed and the user must
    /// move it aside or restore a regular `state.json` before retrying.
    StateNotRegular {
        /// Why the path is not usable as a state file, including the path.
        reason: String,
    },
}

/// Managed state owning the resolved library root. The mutex is separate from the
/// `StateStore` mutex; `StateStore` never calls back into `LibraryRoots`, so nesting is
/// one-way (resolution → state store) and acyclic. The resolution guard is only held for the
/// short read/validate/update critical section.
pub(crate) struct LibraryRoots {
    store: StateStore,
    dirs: DocumentDirs,
    resolution: Mutex<RootResolution>,
    resolved: AtomicBool,
    /// A durability warning from the first-run default write, reported by `library_info` for
    /// the same root for the rest of this run, so a resolution triggered by another command
    /// first does not swallow it. Cleared when a switch or another ready root supersedes it.
    startup_warning: Mutex<Option<(PathBuf, String)>>,
}

static PROBE_COUNTER: AtomicU64 = AtomicU64::new(0);

fn lock_resolution(resolution: &Mutex<RootResolution>) -> MutexGuard<'_, RootResolution> {
    resolution.lock().unwrap_or_else(|e| e.into_inner())
}

impl LibraryRoots {
    /// Construct the managed state without touching disk; the first `resolve_now` (or root
    /// accessor) performs resolution and first-run persistence.
    pub(crate) fn new(store: StateStore, dirs: DocumentDirs) -> Self {
        Self {
            store,
            dirs,
            resolution: Mutex::new(RootResolution::ConfigError {
                reason: "the library root has not been resolved yet".into(),
            }),
            resolved: AtomicBool::new(false),
            startup_warning: Mutex::new(None),
        }
    }

    /// Re-read the state file, validate the configured or default root, and update the stored
    /// resolution. Holds the resolution mutex for the whole read → validate → update so a
    /// concurrent caller cannot observe a half-committed switch or overwrite a resolution.
    pub(crate) fn resolve_now(&self) -> RootResolution {
        let mut guard = lock_resolution(&self.resolution);
        let next = self.resolve_locked();
        *guard = next.clone();
        self.resolved.store(true, Ordering::Release);
        next
    }

    /// Like [`Self::resolve_now`], for the Home screen: a pending first-run durability warning
    /// is attached to every ready resolution of the same root for the rest of this run, so a
    /// response the UI discards (for example a development-mode effect replay) cannot swallow
    /// it. A ready resolution of a different root supersedes and discards it; a non-ready one
    /// leaves it pending.
    pub(crate) fn resolve_for_info(&self) -> RootResolution {
        let mut guard = lock_resolution(&self.resolution);
        let mut next = self.resolve_locked();
        if let RootResolution::Ready { root, warning } = &mut next {
            let mut pending = lock_startup_warning(&self.startup_warning);
            match pending.as_ref() {
                Some((pending_root, message)) if pending_root == root => {
                    if warning.is_none() {
                        *warning = Some(message.clone());
                    }
                }
                Some(_) => *pending = None,
                None => {}
            }
        }
        *guard = next.clone();
        self.resolved.store(true, Ordering::Release);
        next
    }

    /// Test seam: record a pending first-run durability warning for `root`.
    #[cfg(test)]
    pub(crate) fn set_startup_warning(&self, root: &Path, message: &str) {
        *lock_startup_warning(&self.startup_warning) = Some((root.to_path_buf(), message.into()));
    }

    /// The stored resolution, resolving first when this is the first access.
    #[cfg(test)]
    pub(crate) fn current(&self) -> RootResolution {
        if !self.resolved.load(Ordering::Acquire) {
            return self.resolve_now();
        }
        lock_resolution(&self.resolution).clone()
    }

    /// A cloned canonical library-root snapshot when the resolution is `Ready`.
    #[cfg(test)]
    pub(crate) fn ready_snapshot(&self) -> Option<PathBuf> {
        match self.current() {
            RootResolution::Ready { root, .. } => Some(root),
            _ => None,
        }
    }

    /// Re-resolve the root and return a ready snapshot, refusing a configured root that has
    /// disappeared instead of using a stale startup resolution.
    pub(crate) fn resolve_ready_root(&self) -> Result<PathBuf, BookError> {
        ready_resolution(self.resolve_now())
    }

    /// Atomically switch the configured library root from any resolution state (backing up a
    /// corrupt state file first, from the same bytes it replaces). Holds the resolution mutex
    /// across the state transaction and the in-memory update so a concurrent `resolve_now`
    /// cannot observe or overwrite a half-committed switch. `validate` runs while the
    /// resolution and state locks are held; it must not call back into `LibraryRoots` or
    /// `StateStore`. On any failure the previous resolution is left untouched.
    pub(crate) fn switch_root(
        &self,
        canonical: &Path,
        validate: impl FnOnce() -> Result<(), BookError>,
    ) -> Result<Option<String>, BookError> {
        let mut guard = lock_resolution(&self.resolution);
        let outcome = self.store.switch_library_root(canonical, validate)?;
        let warning = match outcome {
            StateWriteOutcome::Durable => None,
            StateWriteOutcome::DurabilityWarning(error) => Some(durability_warning(&error)),
        };
        *guard = RootResolution::Ready {
            root: canonical.to_path_buf(),
            warning: warning.clone(),
        };
        *lock_startup_warning(&self.startup_warning) = None;
        self.resolved.store(true, Ordering::Release);
        Ok(warning)
    }

    fn resolve_locked(&self) -> RootResolution {
        match self.store.snapshot() {
            StateSnapshot::Corrupt { reason } => RootResolution::ConfigError { reason },
            StateSnapshot::NotRegular { reason } => not_regular_resolution(&reason),
            StateSnapshot::Valid {
                library_root: Some(root),
                memoized,
            } => {
                let resolved = resolve_configured(&root);
                if memoized {
                    match resolved {
                        RootResolution::Ready { root, .. } => RootResolution::Ready {
                            warning: Some(persist_failure_warning(&root, None)),
                            root,
                        },
                        other => other,
                    }
                } else {
                    resolved
                }
            }
            StateSnapshot::Valid {
                library_root: None, ..
            } => self.resolve_default(),
        }
    }

    fn resolve_default(&self) -> RootResolution {
        let mut failures = Vec::new();
        if let Some(docs) = &self.dirs.documents {
            let candidate = docs.join("Scriptorium");
            match prepare_default_dir(&candidate) {
                Ok(root) => return self.persist_default(root),
                Err(reason) => failures.push(format!(
                    "the Documents folder ({}) could not be used: {reason}",
                    candidate.display()
                )),
            }
        } else {
            failures.push("the system Documents folder is unavailable".to_string());
        }
        let fallback = self.dirs.app_data.join("books");
        match prepare_default_dir(&fallback) {
            Ok(root) => self.persist_default(root),
            Err(reason) => {
                failures.push(format!(
                    "the app-data books folder ({}) could not be used: {reason}",
                    fallback.display()
                ));
                let root = canonical_target_or_remembered(&fallback);
                if root.to_str().is_none() {
                    return non_utf8_config_error(&root);
                }
                RootResolution::Unavailable {
                    root,
                    reason: format!(
                        "could not create a default library folder: {}",
                        failures.join("; ")
                    ),
                }
            }
        }
    }

    fn persist_default(&self, root: PathBuf) -> RootResolution {
        match self.store.persist_default_root(&root) {
            Ok(RootWrite::Written) => RootResolution::Ready {
                root,
                warning: None,
            },
            Ok(RootWrite::WrittenWithWarning(error)) => {
                let warning = durability_warning(&error);
                *lock_startup_warning(&self.startup_warning) =
                    Some((root.clone(), warning.clone()));
                RootResolution::Ready {
                    root,
                    warning: Some(warning),
                }
            }
            Ok(RootWrite::AlreadyConfigured(existing)) => resolve_configured(&existing),
            Ok(RootWrite::Memoized(existing)) => {
                let warning = persist_failure_warning(&existing, None);
                RootResolution::Ready {
                    root: existing,
                    warning: Some(warning),
                }
            }
            Err(RootPersistError::NotRegular(reason)) => not_regular_resolution(&reason),
            Err(RootPersistError::Failed(BookError::LibraryConfig { reason })) => {
                RootResolution::ConfigError { reason }
            }
            Err(RootPersistError::Failed(error)) => {
                eprintln!("could not save the library root to state.json: {error}");
                let warning = persist_failure_warning(&root, Some(&error));
                RootResolution::Ready {
                    root,
                    warning: Some(warning),
                }
            }
            Err(RootPersistError::Contention(error)) => {
                eprintln!("another window is holding the state lock: {error}");
                let warning = contention_warning(&root, &error);
                RootResolution::Ready {
                    root,
                    warning: Some(warning),
                }
            }
        }
    }
}

fn lock_startup_warning(
    pending: &Mutex<Option<(PathBuf, String)>>,
) -> MutexGuard<'_, Option<(PathBuf, String)>> {
    pending.lock().unwrap_or_else(|e| e.into_inner())
}

/// The recovery resolution for a state path that is not a regular file, whether it was seen by
/// the snapshot or appeared during first-run persistence.
fn not_regular_resolution(reason: &str) -> RootResolution {
    RootResolution::StateNotRegular {
        reason: format!(
            "{reason}. Move it aside or restore a regular state.json, then reopen Scriptorium."
        ),
    }
}

#[cfg_attr(not(unix), allow(dead_code))]
fn durability_warning(error: &BookError) -> String {
    format!(
        "The library folder was saved, but the change may not survive a crash or power loss: {error}"
    )
}

fn contention_warning(root: &Path, error: &BookError) -> String {
    format!(
        "Another window was saving the library setting ({error}). New books are saved in {} for this run; the setting will be saved on the next check.",
        root.display()
    )
}

fn persist_failure_warning(root: &Path, error: Option<&BookError>) -> String {
    let detail = match error {
        Some(error) => format!(" ({error})"),
        None => String::new(),
    };
    format!(
        "Could not save the library folder setting to state.json{detail}. New books are saved in {} for this run; the setting is resolved again next launch.",
        root.display()
    )
}

fn ready_resolution(resolution: RootResolution) -> Result<PathBuf, BookError> {
    match resolution {
        RootResolution::Ready { root, .. } => Ok(root),
        RootResolution::Unavailable { root, reason } => {
            Err(BookError::LibraryUnavailable { root, reason })
        }
        RootResolution::ConfigError { reason } => Err(BookError::LibraryConfig { reason }),
        RootResolution::StateNotRegular { reason } => Err(BookError::LibraryConfig { reason }),
    }
}

fn non_utf8_config_error(path: &Path) -> RootResolution {
    RootResolution::ConfigError {
        reason: format!(
            "the configured library root resolves to a path that is not valid UTF-8: {}",
            path.display()
        ),
    }
}

fn resolve_configured(configured: &Path) -> RootResolution {
    let canonical = match configured.canonicalize() {
        Ok(path) => dunce::simplified(&path).to_path_buf(),
        Err(e) => {
            let root = canonical_target_or_remembered(configured);
            if root.to_str().is_none() {
                return non_utf8_config_error(&root);
            }
            return RootResolution::Unavailable {
                root: root.clone(),
                reason: format!("could not resolve {}: {e}", root.display()),
            };
        }
    };
    classify_canonical_root(canonical)
}

fn classify_canonical_root(canonical: PathBuf) -> RootResolution {
    if canonical.to_str().is_none() {
        return non_utf8_config_error(&canonical);
    }
    // A configured root edited into (or later turned into) a book package would nest new books
    // inside that book; refuse it before the write probe so the user can choose another folder.
    if let Some(package) = book_package_containing(&canonical) {
        let reason = if package == canonical {
            format!(
                "{} is a book package; choose a folder outside any book",
                canonical.display()
            )
        } else {
            format!(
                "{} is inside the book package {}; choose a folder outside any book",
                canonical.display(),
                package.display()
            )
        };
        return RootResolution::Unavailable {
            root: canonical,
            reason,
        };
    }
    match verify_usable_dir(&canonical) {
        Ok(()) => RootResolution::Ready {
            root: canonical,
            warning: None,
        },
        Err(reason) => RootResolution::Unavailable {
            root: canonical,
            reason,
        },
    }
}

/// The best path to report for an unusable root: the canonical target when the path resolves,
/// otherwise the canonicalized longest existing ancestor with the remaining tail, and the
/// simplified remembered path if no ancestor resolves.
fn canonical_target_or_remembered(configured: &Path) -> PathBuf {
    if let Ok(canonical) = configured.canonicalize() {
        return dunce::simplified(&canonical).to_path_buf();
    }
    let mut tail = Vec::new();
    let mut cursor = configured.to_path_buf();
    while let Some(parent) = cursor.parent() {
        if parent == cursor.as_path() {
            break;
        }
        match cursor.components().next_back() {
            Some(Component::Normal(name)) => tail.push(name.to_os_string()),
            // `file_name()` is None for a trailing `..`; keep unresolved parent components in
            // order so the reported path still matches the configured one.
            Some(Component::ParentDir) => tail.push("..".into()),
            Some(Component::CurDir) => tail.push(".".into()),
            _ => {}
        }
        cursor = parent.to_path_buf();
        if let Ok(canonical) = cursor.canonicalize() {
            let mut path = dunce::simplified(&canonical).to_path_buf();
            for part in tail.iter().rev() {
                path.push(part);
            }
            return path;
        }
    }
    dunce::simplified(configured).to_path_buf()
}

fn prepare_default_dir(candidate: &Path) -> Result<PathBuf, String> {
    reject_book_package(candidate)?;
    reject_package_in_existing_ancestor(candidate)?;
    std::fs::create_dir_all(candidate)
        .map_err(|e| format!("could not create {}: {e}", candidate.display()))?;
    let canonical = candidate
        .canonicalize()
        .map_err(|e| format!("could not resolve {}: {e}", candidate.display()))?;
    let simplified = dunce::simplified(&canonical).to_path_buf();
    if simplified.to_str().is_none() {
        return Err(format!("{} is not valid UTF-8", simplified.display()));
    }
    reject_book_package(&simplified)?;
    verify_usable_dir(&simplified)?;
    Ok(simplified)
}

/// Refuse a default root that is itself a book package or lies inside one; creating books
/// inside an existing package would make moving or backing up that book carry unrelated books.
fn reject_book_package(candidate: &Path) -> Result<(), String> {
    match book_package_containing(candidate) {
        Some(package) => Err(package_error(candidate, &package)),
        None => Ok(()),
    }
}

/// Check the canonicalized deepest existing ancestor before creating anything. This catches a
/// symlink chain from `candidate` into a subdirectory of a book package, where checking the
/// lexical candidate would miss the package until after `create_dir_all` made a directory.
fn reject_package_in_existing_ancestor(candidate: &Path) -> Result<(), String> {
    let mut cursor = candidate.to_path_buf();
    while !cursor.exists() {
        if !cursor.pop() {
            return Ok(());
        }
    }
    let canonical = cursor
        .canonicalize()
        .map_err(|e| format!("could not resolve {}: {e}", cursor.display()))?;
    let simplified = dunce::simplified(&canonical).to_path_buf();
    match book_package_containing(&simplified) {
        Some(package) => Err(package_error(candidate, &package)),
        None => Ok(()),
    }
}

fn package_error(candidate: &Path, package: &Path) -> String {
    if package == candidate {
        format!(
            "{} is a book package; choose a different folder for new books",
            candidate.display()
        )
    } else {
        format!(
            "{} is inside the book package {}; choose a different folder for new books",
            candidate.display(),
            package.display()
        )
    }
}

/// The nearest directory at or above `path` that holds a `meta.json`, following symlinks.
/// Shared by the switch target check and the default-folder check so neither accepts a book
/// package or a folder inside one as the library root.
pub(crate) fn book_package_containing(path: &Path) -> Option<PathBuf> {
    path.ancestors()
        .find(|dir| dir.join("meta.json").is_file())
        .map(Path::to_path_buf)
}

pub(crate) fn verify_usable_dir(path: &Path) -> Result<(), String> {
    let metadata =
        std::fs::metadata(path).map_err(|e| format!("could not read {}: {e}", path.display()))?;
    if !metadata.is_dir() {
        return Err(format!("{} is not a directory", path.display()));
    }
    check_unix_permissions(&metadata, path)?;
    std::fs::read_dir(path).map_err(|e| format!("{} is not readable: {e}", path.display()))?;
    probe_write(path)
}

#[cfg(unix)]
fn check_unix_permissions(metadata: &std::fs::Metadata, path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let mode = metadata.permissions().mode();
    if mode & 0o444 == 0 {
        return Err(format!(
            "permission denied: {} is not readable",
            path.display()
        ));
    }
    if mode & 0o222 == 0 {
        return Err(format!(
            "permission denied: {} is not writable",
            path.display()
        ));
    }
    Ok(())
}

#[cfg(not(unix))]
fn check_unix_permissions(_metadata: &std::fs::Metadata, _path: &Path) -> Result<(), String> {
    Ok(())
}

fn probe_write(path: &Path) -> Result<(), String> {
    loop {
        let probe = path.join(format!(
            ".scriptorium-write-probe-{}-{}",
            std::process::id(),
            PROBE_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&probe)
        {
            Ok(file) => {
                drop(file);
                return std::fs::remove_file(&probe).map_err(|e| {
                    format!(
                        "could not remove the write probe at {}: {e}",
                        probe.display()
                    )
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("{} is not writable: {e}", path.display())),
        }
    }
}

#[cfg(test)]
#[path = "library_root_tests.rs"]
mod tests;
