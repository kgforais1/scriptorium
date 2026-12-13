//! OCR commands and their view: the only way the webview starts, stops, or reads the job.

use super::blocking;
use crate::library::command_error::CommandError;
use crate::library::BookError;
use crate::ocr::job::{BookStatus, JobState, OcrJobs};
use crate::ocr::store::{Entry, Summary};
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::Path;
use tauri::{AppHandle, Manager};

/// What the webview sees for a book's OCR state.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrStatusView {
    /// Canonical package root, simplified like `BookView.root`.
    pub root: String,
    /// The last event number this process issued for the book.
    pub seq: u64,
    /// The lifecycle state.
    pub state: JobState,
    /// Why OCR is unavailable, when it is.
    pub reason: Option<String>,
    /// Every page's status, keyed by its zero-based position.
    pub pages: BTreeMap<usize, Entry>,
    /// The rollup of `pages`.
    pub summary: Summary,
}

impl TryFrom<BookStatus> for OcrStatusView {
    type Error = BookError;

    fn try_from(status: BookStatus) -> Result<Self, Self::Error> {
        let root = dunce::simplified(&status.root)
            .to_str()
            .ok_or_else(|| BookError::InvalidPackage {
                reason: "the book path is not UTF-8".into(),
            })?
            .to_string();
        Ok(Self {
            root,
            seq: status.seq,
            state: status.state,
            reason: status.reason,
            pages: status.pages,
            summary: status.summary,
        })
    }
}

fn jobs(app: &AppHandle) -> Result<tauri::State<'_, OcrJobs>, CommandError> {
    app.try_state::<OcrJobs>()
        .ok_or_else(|| CommandError::internal("OCR is not available in this run"))
}

/// Start OCR for `root`, or join/upgrade the job already running for it.
///
/// `force` re-runs every non-skipped page; otherwise only unfinished pages run.
#[tauri::command]
pub async fn run_ocr(
    app: AppHandle,
    root: String,
    force: bool,
) -> Result<OcrStatusView, CommandError> {
    blocking(move || {
        let jobs = jobs(&app)?;
        jobs.start(Path::new(&root), force)
            .map_err(CommandError::from)
            .and_then(|status| OcrStatusView::try_from(status).map_err(CommandError::from))
    })
    .await
}

/// Ask the book's job to stop. With no local job this changes nothing.
#[tauri::command]
pub fn cancel_ocr(app: AppHandle, root: String) -> Result<OcrStatusView, CommandError> {
    let jobs = jobs(&app)?;
    jobs.cancel(Path::new(&root))
        .map_err(CommandError::from)
        .and_then(|status| OcrStatusView::try_from(status).map_err(CommandError::from))
}

/// Read the book's OCR state without starting a job.
#[tauri::command]
pub async fn ocr_status(app: AppHandle, root: String) -> Result<OcrStatusView, CommandError> {
    blocking(move || {
        let jobs = jobs(&app)?;
        crate::ocr::status::book_status(Path::new(&root), &jobs)
            .map_err(CommandError::from)
            .and_then(|status| OcrStatusView::try_from(status).map_err(CommandError::from))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn start_after_open_invokes_the_starter_on_success() {
        let dir = std::env::temp_dir().join(format!(
            "scriptorium-ocr-start-ok-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut started_with = None;
        super::super::start_after_open(&dir, |root| {
            started_with = Some(root.to_path_buf());
            Ok(BookStatus {
                root: root.to_path_buf(),
                seq: 1,
                state: JobState::Finished,
                reason: None,
                pages: BTreeMap::new(),
                summary: Summary::default(),
            })
        });
        assert_eq!(started_with.as_deref(), Some(dir.as_path()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_ocr_start_failure_does_not_escape_the_open() {
        let dir =
            std::env::temp_dir().join(format!("scriptorium-ocr-start-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        super::super::start_after_open(&dir, |_| {
            Err(BookError::OcrUnavailable {
                reason: "no engine".into(),
            })
        });
        assert!(dir.is_dir());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_status_converts_to_the_view() {
        let status = BookStatus {
            root: PathBuf::from("/books/one"),
            seq: 4,
            state: JobState::Finished,
            reason: None,
            pages: BTreeMap::new(),
            summary: Summary::default(),
        };
        let view = OcrStatusView::try_from(status.clone()).unwrap();
        assert_eq!(view.root, "/books/one");
        assert_eq!(view.seq, 4);
        assert_eq!(view.state, JobState::Finished);
        assert!(view.reason.is_none());

        #[cfg(unix)]
        {
            use std::ffi::OsString;
            use std::os::unix::ffi::OsStringExt;

            let non_utf8 = BookStatus {
                root: PathBuf::from(OsString::from_vec(vec![b'/', 0xff])),
                ..status
            };
            assert!(matches!(
                OcrStatusView::try_from(non_utf8),
                Err(BookError::InvalidPackage { reason })
                    if reason == "the book path is not UTF-8"
            ));
        }
    }
}
