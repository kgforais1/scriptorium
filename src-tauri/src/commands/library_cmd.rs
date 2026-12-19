//! Commands for reading and switching the library root.
//!
//! The switch is config-only: it validates the target folder, updates `state.json`
//! atomically, and moves or touches no books, sessions, OCR jobs, or reading positions. The
//! pure bodies take `&LibraryRoots` so they are testable without a Tauri runtime.

use super::blocking;
use super::library_root::{
    book_package_containing, verify_usable_dir, LibraryRoots, RootResolution,
};
use crate::library::command_error::CommandError;
use crate::library::BookError;
use serde::Serialize;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager};

/// The classification the Home screen shows for the library root.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum LibraryStatus {
    /// The root is usable for new imports.
    Ready,
    /// A remembered root exists in config but cannot currently be used.
    Unavailable,
    /// `state.json` is corrupt/unreadable or its root value is malformed.
    ConfigError,
    /// The state path is not a regular file; it must be moved aside or restored before retrying.
    StateNotRegular,
}

/// What `library_info` reports: the re-resolved state, path, explanation, and book count.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryInfo {
    /// Current resolution status.
    pub status: LibraryStatus,
    /// The remembered path for `Ready` and `Unavailable`; `null` for `ConfigError` and
    /// `StateNotRegular`.
    pub root: Option<String>,
    /// Empty when ready with no warning; a first-run persistence warning when ready, or the
    /// unavailable/configuration reason otherwise.
    pub message: String,
    /// Immediate package directories in the ready root that contain a `meta.json`.
    pub book_count: usize,
}

/// Result of a successful `set_library_root` switch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SetLibraryRootResult {
    /// The canonical folder that is now the library root for new imports.
    pub root: String,
    /// Present when the switch committed but the directory sync failed; the setting may not
    /// survive a crash.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

/// Report the current library root. Always re-resolves the state and folder so an external
/// repair (or a folder that reappeared/disappeared) is seen without a restart.
#[tauri::command]
pub async fn library_info(app: AppHandle) -> Result<LibraryInfo, CommandError> {
    blocking(move || Ok(library_info_in(&app.state::<LibraryRoots>()))).await
}

/// Point the library root at `folder` for new imports, from any resolution state. Nothing is
/// moved: existing books and open sessions keep their absolute paths.
#[tauri::command]
pub async fn set_library_root(
    app: AppHandle,
    folder: String,
) -> Result<SetLibraryRootResult, CommandError> {
    blocking(move || {
        let roots = app.state::<LibraryRoots>();
        let (root, warning) = set_library_root_with_warning_in(&roots, Path::new(&folder))?;
        Ok(SetLibraryRootResult {
            root: path_string(&root),
            warning,
        })
    })
    .await
}

/// Resolve the state into the wire shape. The pure body of `library_info`.
pub(crate) fn library_info_in(roots: &LibraryRoots) -> LibraryInfo {
    match roots.resolve_for_info() {
        RootResolution::Ready { root, warning } => LibraryInfo {
            status: LibraryStatus::Ready,
            root: Some(path_string(&root)),
            message: warning.unwrap_or_default(),
            book_count: count_books(&root),
        },
        RootResolution::Unavailable { root, reason } => LibraryInfo {
            status: LibraryStatus::Unavailable,
            root: Some(path_string(&root)),
            message: reason,
            book_count: 0,
        },
        RootResolution::ConfigError { reason } => LibraryInfo {
            status: LibraryStatus::ConfigError,
            root: None,
            message: reason,
            book_count: 0,
        },
        RootResolution::StateNotRegular { reason } => LibraryInfo {
            status: LibraryStatus::StateNotRegular,
            root: None,
            message: reason,
            book_count: 0,
        },
    }
}

/// Validate `folder`, write it into `state.json` atomically (backing up a corrupt state first),
/// and update the resolution only after the write succeeds. The pure body of
/// `set_library_root`.
#[cfg(test)]
pub(crate) fn set_library_root_in(
    roots: &LibraryRoots,
    folder: &Path,
) -> Result<PathBuf, BookError> {
    set_library_root_with_warning_in(roots, folder).map(|(root, _)| root)
}

/// Validate and save the selected library root, returning a warning when the state write
/// committed but syncing its directory failed.
pub(crate) fn set_library_root_with_warning_in(
    roots: &LibraryRoots,
    folder: &Path,
) -> Result<(PathBuf, Option<String>), BookError> {
    let canonical = validate_switch_target(folder)?;
    let warning = roots.switch_root(&canonical, || {
        let checked = validate_switch_target(folder)?;
        if checked != canonical {
            return Err(BookError::LibraryUnavailable {
                root: canonical.clone(),
                reason: "the selected folder changed while the switch was being prepared".into(),
            });
        }
        Ok(())
    })?;
    Ok((canonical, warning))
}

fn path_string(path: &Path) -> String {
    // Every path-bearing RootResolution is UTF-8-checked before it reaches the wire, so this
    // conversion is never lossy in practice; keep it round-trippable if that ever changes.
    dunce::simplified(path).to_string_lossy().into_owned()
}

/// Count immediate subdirectories of `root` that look like book packages (`meta.json`).
fn count_books(root: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(root) else {
        return 0;
    };
    entries
        .flatten()
        .filter(|entry| {
            let path = entry.path();
            path.is_dir() && path.join("meta.json").is_file()
        })
        .count()
}

fn validate_switch_target(folder: &Path) -> Result<PathBuf, BookError> {
    if !folder.is_absolute() {
        return Err(BookError::LibraryUnavailable {
            root: folder.to_path_buf(),
            reason: format!(
                "library folder must be an absolute path: {}",
                folder.display()
            ),
        });
    }
    let canonical = folder
        .canonicalize()
        .map_err(|e| BookError::LibraryUnavailable {
            root: folder.to_path_buf(),
            reason: format!("could not resolve {}: {e}", folder.display()),
        })?;
    let canonical = dunce::simplified(&canonical).to_path_buf();
    if canonical.to_str().is_none() {
        return Err(BookError::LibraryUnavailable {
            root: canonical,
            reason: "the folder path is not valid UTF-8".into(),
        });
    }
    let metadata = std::fs::metadata(&canonical).map_err(|e| BookError::LibraryUnavailable {
        root: canonical.clone(),
        reason: format!("could not read {}: {e}", canonical.display()),
    })?;
    if !metadata.is_dir() {
        return Err(BookError::LibraryUnavailable {
            root: canonical.clone(),
            reason: format!("{} is not a directory", canonical.display()),
        });
    }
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
        return Err(BookError::LibraryUnavailable {
            root: canonical,
            reason,
        });
    }
    verify_usable_dir(&canonical).map_err(|reason| BookError::LibraryUnavailable {
        root: canonical.clone(),
        reason,
    })?;
    Ok(canonical)
}

#[cfg(test)]
#[path = "library_tests.rs"]
mod tests;
