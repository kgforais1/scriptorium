//! Capped page-read tests: one read for revision and data, the size cap, and bad paths.

use super::*;
use crate::library::sha256_bytes;
#[cfg(unix)]
use crate::library::BookError;
use crate::ocr::store::{published_text, read_page};
use serde_json::json;
use std::path::PathBuf;

/// A temporary directory, removed on drop.
struct Base(PathBuf);

impl Base {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "scriptorium-capped-page-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    /// Write `body` as page `0000.json` and return its path.
    fn page(&self, body: &[u8]) -> PathBuf {
        let path = self.0.join("0000.json");
        std::fs::write(&path, body).unwrap();
        path
    }
}

impl Drop for Base {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn page_body() -> Vec<u8> {
    serde_json::to_vec(&json!({
        "schema": 1,
        "layers": { "pdf": { "text": "one two" } }
    }))
    .unwrap()
}

#[test]
fn a_capped_read_returns_the_page_and_its_content_revision() {
    let base = Base::new("same");
    let body = page_body();
    let path = base.page(&body);
    let capped = read_page_capped(&path).unwrap();
    assert_eq!(capped.revision, format!("page:{}", sha256_bytes(&body)));
    assert_eq!(capped.page, read_page(&path).unwrap());
    let PageRead::Valid(value) = &capped.page else {
        panic!("a valid page read as {:?}", capped.page);
    };
    assert_eq!(published_text(value), Some("one two"));
}

#[test]
fn a_missing_page_is_not_an_error() {
    let base = Base::new("missing");
    let capped = read_page_capped(&base.0.join("0000.json")).unwrap();
    assert_eq!(
        capped,
        CappedPage {
            revision: String::new(),
            page: PageRead::Missing,
        }
    );
}

#[test]
fn invalid_bytes_are_an_invalid_read() {
    let base = Base::new("invalid");
    let path = base.page(b"not json");
    assert!(
        matches!(read_page_capped(&path), Err(CappedReadError::Invalid(_))),
        "bad JSON is invalid"
    );
    let path = base.page(br#"{"schema":1,"layers":{"pdf":{"text":5}}}"#);
    assert!(
        matches!(read_page_capped(&path), Err(CappedReadError::Invalid(_))),
        "a schema violation is invalid"
    );
}

#[test]
fn the_cap_allows_exactly_its_size_and_refuses_one_byte_more() {
    let base = Base::new("cap");
    let body = page_body();
    let path = base.page(&body);
    let len = body.len() as u64;
    assert!(
        read_page_capped_at(&path, len).is_ok(),
        "exactly at the cap is allowed"
    );
    assert_eq!(
        read_page_capped_at(&path, len - 1).unwrap_err(),
        CappedReadError::TooLarge
    );
    assert_eq!(
        read_page_capped_at(&path, 0).unwrap_err(),
        CappedReadError::TooLarge
    );
}

#[test]
fn a_directory_is_invalid() {
    let base = Base::new("dir");
    assert!(matches!(
        read_page_capped(&base.0),
        Err(CappedReadError::Invalid(_))
    ));
}

#[cfg(unix)]
#[test]
fn a_symlink_is_invalid_not_followed() {
    let base = Base::new("link");
    let real = base.page(&page_body());
    let link = base.0.join("link.json");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    assert!(
        matches!(read_page_capped(&link), Err(CappedReadError::Invalid(_))),
        "a symlink is refused before it is followed"
    );
}

#[cfg(unix)]
#[test]
fn a_fifo_is_invalid_without_hanging() {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let base = Base::new("fifo");
    let path = base.0.join("0000.json");
    let c_path = CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: the path is a valid NUL-terminated string, and mkfifo only creates it.
    let made = unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) };
    assert_eq!(
        made,
        0,
        "mkfifo failed: {}",
        std::io::Error::last_os_error()
    );
    assert!(
        matches!(read_page_capped(&path), Err(CappedReadError::Invalid(_))),
        "a FIFO is refused by the pre-open file check"
    );
}

#[cfg(unix)]
#[test]
fn a_permission_error_is_an_io_read() {
    use std::os::unix::fs::PermissionsExt;
    if unsafe { libc::geteuid() } == 0 {
        // Root can read a 0o000 file, so there is no error to observe.
        return;
    }
    let base = Base::new("perm");
    let path = base.page(&page_body());
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
    let result = read_page_capped(&path);
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(
        matches!(
            result,
            Err(CappedReadError::Io(BookError::PermissionDenied { .. }))
        ),
        "a refused open is an I/O read: {result:?}"
    );
}
