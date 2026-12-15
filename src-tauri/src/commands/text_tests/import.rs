//! Import source validation: a non-regular file is rejected before the import opens it.

use super::*;

#[test]
fn import_rejects_a_directory_as_the_source() {
    let book = TextBook::new("import-dir", 2);
    let jobs = test_jobs();
    let dir = book.0.join("not-a-file.txt");
    std::fs::create_dir_all(&dir).unwrap();
    let error = import_text_core(&jobs, &book.0, 0, &dir, "", "c1", None)
        .expect_err("a directory is not an import source");
    assert_eq!(error.kind, "Invalid");
    assert!(error.message.contains("regular file"), "{error:?}");
}

/// A FIFO reports a size of zero and blocks `open` until a writer arrives, so the import must
/// refuse it by type. Opening it would hang the command with no writer.
#[cfg(unix)]
#[test]
fn import_rejects_a_fifo_without_opening_it() {
    let book = TextBook::new("import-fifo", 2);
    let jobs = test_jobs();
    let fifo = book.0.join("pipe.txt");
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .expect("mkfifo is available");
    assert!(made.success());
    let error = import_text_core(&jobs, &book.0, 0, &fifo, "", "c1", None)
        .expect_err("a FIFO is not an import source");
    assert_eq!(error.kind, "Invalid");
    assert!(error.message.contains("regular file"), "{error:?}");
}
