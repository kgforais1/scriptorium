//! Tests for the state document and store: shape, corrupt classification, suppression,
//! backup, and field-preserving concurrent writes.

use super::*;
use std::time::{SystemTime, UNIX_EPOCH};

fn tmp(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "scriptorium-state-{tag}-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn parse_json(file: &Path) -> serde_json::Value {
    serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap()
}

#[test]
fn round_trips_and_has_the_documented_shape() {
    let dir = tmp("round");
    let file = dir.join("state.json");
    let book = dir.join("books").join("my book");
    let store = StateStore::new(file.clone());
    store.write_last_book(&book).unwrap();
    assert_eq!(read_last_book(&file), Some(book.clone()));
    assert_eq!(store.read_last_book(), Some(book.clone()));
    let json = parse_json(&file);
    assert_eq!(
        json,
        serde_json::json!({ "lastBook": book.to_str().unwrap() })
    );
    // A second write replaces the first.
    store.write_last_book(&dir).unwrap();
    assert_eq!(read_last_book(&file), Some(dir.clone()));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn missing_or_corrupt_files_read_as_none() {
    let dir = tmp("bad");
    let file = dir.join("state.json");
    assert_eq!(read_last_book(&file), None, "missing");
    for text in [
        "",
        "not json",
        "[]",
        "{}",
        r#"{"lastBook": 3}"#,
        r#"{"lastBook": ""}"#,
        r#"{"libraryRoot": 3}"#,
        r#"{"libraryRoot": ""}"#,
        r#"{"libraryRoot": "relative/books"}"#,
    ] {
        std::fs::write(&file, text).unwrap();
        let store = StateStore::new(file.clone());
        assert_eq!(store.read_last_book(), None, "{text:?}");
        assert_eq!(read_last_book(&file), None, "{text:?}");
    }
    std::fs::write(&file, [0xff, 0xfe, 0x00]).unwrap();
    let store = StateStore::new(file.clone());
    assert_eq!(store.read_last_book(), None, "not UTF-8");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn state_writes_preserve_sibling_fields_and_full_document_shape() {
    let dir = tmp("fields");
    let file = dir.join("state.json");
    let root1 = dir.join("root-one");
    let root2 = dir.join("root-two");
    let book = dir.join("book");
    let store = StateStore::new(file.clone());
    assert_eq!(store.persist_default_root(&root1), Ok(RootWrite::Written));
    assert_eq!(
        parse_json(&file),
        serde_json::json!({ "libraryRoot": root1.to_str().unwrap() })
    );
    store.write_last_book(&book).unwrap();
    assert_eq!(
        parse_json(&file),
        serde_json::json!({
            "lastBook": book.to_str().unwrap(),
            "libraryRoot": root1.to_str().unwrap()
        })
    );
    store
        .write_library_root_preserving_last_book(&root2)
        .unwrap();
    assert_eq!(
        parse_json(&file),
        serde_json::json!({
            "lastBook": book.to_str().unwrap(),
            "libraryRoot": root2.to_str().unwrap()
        })
    );
    assert_eq!(
        store.persist_default_root(&root1),
        Ok(RootWrite::AlreadyConfigured(root2))
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn malformed_state_is_corrupt_and_suppresses_automatic_writes() {
    let dir = tmp("corrupt");
    let file = dir.join("state.json");
    let book = dir.join("book");
    let cases: Vec<&[u8]> = vec![
        b"not json\n",
        b"",
        b"[]\n",
        b"\"just a string\"\n",
        br#"{"libraryRoot": 3}"#,
        br#"{"libraryRoot": null}"#,
        br#"{"lastBook": 3, "libraryRoot": "/tmp/root"}"#,
        br#"{"libraryRoot": ""}"#,
        br#"{"libraryRoot": "relative/books"}"#,
        br#"{"libraryRoot": "/tmp/bad\u0000path"}"#,
        &[0xff, 0xfe, 0x00],
    ];
    for bytes in cases {
        std::fs::write(&file, bytes).unwrap();
        let store = StateStore::new(file.clone());
        assert!(
            matches!(store.snapshot(), StateSnapshot::Corrupt { .. }),
            "{bytes:?}"
        );
        assert_eq!(store.read_last_book(), None, "{bytes:?}");
        store.write_last_book(&book).unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), bytes, "{bytes:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn valid_state_without_library_root_is_not_corrupt() {
    let dir = tmp("legacy");
    let file = dir.join("state.json");
    for text in [
        "{}",
        r#"{"lastBook": null}"#,
        r#"{"lastBook": "/abs/book"}"#,
        r#"{"oldField": 1}"#,
    ] {
        std::fs::write(&file, text).unwrap();
        let store = StateStore::new(file.clone());
        assert_eq!(
            store.snapshot(),
            StateSnapshot::Valid {
                library_root: None,
                memoized: false
            },
            "{text}"
        );
    }
    std::fs::write(&file, r#"{"lastBook": "/abs/book"}"#).unwrap();
    let store = StateStore::new(file.clone());
    assert_eq!(store.read_last_book(), Some(PathBuf::from("/abs/book")));
    std::fs::write(&file, r#"{"lastBook": null}"#).unwrap();
    let store = StateStore::new(file.clone());
    assert_eq!(store.read_last_book(), None);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn valid_last_book_with_malformed_library_root_reads_as_none() {
    let dir = tmp("book-bad-root");
    let file = dir.join("state.json");
    for text in [
        r#"{"lastBook": "/abs/book", "libraryRoot": ""}"#,
        r#"{"lastBook": "/abs/book", "libraryRoot": "relative/root"}"#,
        r#"{"lastBook": "/abs/book", "libraryRoot": 5}"#,
        r#"{"lastBook": "/abs/book", "libraryRoot": null}"#,
        r#"{"lastBook": "/abs/book", "libraryRoot": "/tmp/bad\u0000root"}"#,
    ] {
        std::fs::write(&file, text).unwrap();
        let store = StateStore::new(file.clone());
        assert_eq!(store.read_last_book(), None, "{text}");
        assert_eq!(read_last_book(&file), None, "{text}");
        assert!(
            matches!(store.snapshot(), StateSnapshot::Corrupt { .. }),
            "{text}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn corrupt_backup_copies_bytes_uniquely_and_fails_closed() {
    let dir = tmp("backup");
    let file = dir.join("state.json");
    let original = b"{ not json at all\n";
    std::fs::write(&file, original).unwrap();
    let store = StateStore::new(file.clone());
    let first = store.backup_corrupt().unwrap();
    let second = store.backup_corrupt().unwrap();
    assert_ne!(first, second);
    for backup in [&first, &second] {
        let name = backup.file_name().unwrap().to_string_lossy();
        assert!(name.starts_with("state.json.corrupt-"), "{name}");
        assert_eq!(std::fs::read(backup).unwrap(), original);
    }
    assert_eq!(std::fs::read(&file).unwrap(), original);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if unsafe { libc::geteuid() } != 0 {
            let locked = dir.join("locked");
            std::fs::create_dir_all(&locked).unwrap();
            let state = locked.join("state.json");
            std::fs::write(&state, original).unwrap();
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o555)).unwrap();
            let store = StateStore::new(state.clone());
            assert!(store.backup_corrupt().is_err());
            assert_eq!(std::fs::read(&state).unwrap(), original);
            assert_eq!(std::fs::read_dir(&locked).unwrap().count(), 1);
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn concurrent_writes_do_not_clobber_fields() {
    let dir = tmp("concurrent");
    let file = dir.join("state.json");
    let root = dir.join("library-root");
    let book = dir.join("book");
    let store = StateStore::new(file.clone());
    let barrier = Arc::new(std::sync::Barrier::new(2));
    let root_thread = {
        let store = store.clone();
        let root = root.clone();
        let barrier = barrier.clone();
        std::thread::spawn(move || {
            barrier.wait();
            for _ in 0..50 {
                store
                    .write_library_root_preserving_last_book(&root)
                    .unwrap();
            }
        })
    };
    let book_thread = {
        let store = store.clone();
        let book = book.clone();
        let barrier = barrier.clone();
        std::thread::spawn(move || {
            barrier.wait();
            for _ in 0..50 {
                store.write_last_book(&book).unwrap();
            }
        })
    };
    root_thread.join().unwrap();
    book_thread.join().unwrap();
    let json = parse_json(&file);
    assert_eq!(json["lastBook"], book.to_str().unwrap());
    assert_eq!(json["libraryRoot"], root.to_str().unwrap());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn cross_process_state_lock_serializes_a_switch_and_a_last_book_write() {
    let dir = tmp("cross-process");
    let file = dir.join("state.json");
    let old_root = dir.join("root-old");
    let new_root = dir.join("root-new");
    let book = dir.join("book");
    let store = StateStore::new(file.clone());
    store.persist_default_root(&old_root).unwrap();

    // Another app instance holds the cross-process lock while it commits a root switch.
    let held = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(state_lock_path(&file))
        .unwrap();
    held.lock().unwrap();

    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let writer = store.clone();
    let book_path = book.clone();
    let thread = std::thread::spawn(move || {
        done_tx.send(writer.write_last_book(&book_path)).unwrap();
    });
    // The book write must wait for the cross-process lock before reading state.
    assert!(
        done_rx
            .recv_timeout(std::time::Duration::from_millis(300))
            .is_err(),
        "write_last_book did not wait for the cross-process lock"
    );

    // The other instance commits the new root while still holding the lock.
    let switched = StateData {
        last_book: None,
        library_root: Some(new_root.to_str().unwrap().to_owned()),
    };
    write_state(&file, &switched).unwrap();
    drop(held);

    thread.join().unwrap();
    done_rx
        .recv()
        .expect("the blocked write reports its result")
        .unwrap();
    let json = parse_json(&file);
    assert_eq!(json["libraryRoot"], new_root.to_str().unwrap());
    assert_eq!(json["lastBook"], book.to_str().unwrap());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn switch_library_root_preserves_last_book_when_repaired_externally_before_switch() {
    let dir = tmp("switched-after-repair");
    let file = dir.join("state.json");
    let root = dir.join("new-root");
    std::fs::write(&file, b"{ not json\n").unwrap();
    let store = StateStore::new(file.clone());
    assert!(matches!(store.snapshot(), StateSnapshot::Corrupt { .. }));
    // Another instance or a user repaired the file to a valid document while this instance
    // still showed ConfigError; the switch must read the current bytes and keep its lastBook.
    std::fs::write(&file, r#"{"lastBook":"/abs/book"}"#).unwrap();
    store.switch_library_root(&root, || Ok(())).unwrap();
    let json = parse_json(&file);
    assert_eq!(json["libraryRoot"], root.to_str().unwrap());
    assert_eq!(json["lastBook"], "/abs/book");
    let backups: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().contains(".corrupt-"))
        .collect();
    assert!(backups.is_empty(), "valid repaired bytes need no backup");
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
fn make_state_fifo(path: &Path) {
    use std::os::unix::ffi::OsStrExt;
    let c_path = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
    // SAFETY: `c_path` is a valid NUL-terminated path that outlives the call.
    let result = unsafe { libc::mkfifo(c_path.as_ptr(), 0o600) };
    assert_eq!(
        result,
        0,
        "mkfifo failed: {}",
        std::io::Error::last_os_error()
    );
}

#[cfg(unix)]
#[test]
fn fifo_state_file_is_rejected_without_hanging_or_backing_up() {
    let dir = tmp("state-fifo");
    let file = dir.join("state.json");
    make_state_fifo(&file);
    let store = StateStore::new(file.clone());
    assert!(matches!(store.snapshot(), StateSnapshot::NotRegular { .. }));
    assert_eq!(store.read_last_book(), None);
    assert!(store.backup_corrupt().is_err());
    assert!(store
        .switch_library_root(&dir.join("new-root"), || Ok(()))
        .is_err());
    assert!(file.symlink_metadata().is_ok(), "the FIFO is untouched");
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn symlinked_state_file_is_not_followed() {
    let dir = tmp("state-symlink");
    let target = dir.join("real-state.json");
    let file = dir.join("state.json");
    std::fs::write(&target, r#"{"lastBook":"/abs/book"}"#).unwrap();
    std::os::unix::fs::symlink(&target, &file).unwrap();
    let store = StateStore::new(file.clone());
    assert!(matches!(store.snapshot(), StateSnapshot::NotRegular { .. }));
    assert_eq!(store.read_last_book(), None);
    store.write_last_book(Path::new("/abs/other")).unwrap();
    assert!(store.backup_corrupt().is_err());
    assert_eq!(
        std::fs::read_to_string(&target).unwrap(),
        r#"{"lastBook":"/abs/book"}"#
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn write_last_book_reports_lock_timeout_and_succeeds_after_release() {
    let dir = tmp("lock-timeout");
    let file = dir.join("state.json");
    let store = StateStore::new(file.clone());
    store.persist_default_root(&dir.join("root")).unwrap();

    let held = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(state_lock_path(&file))
        .unwrap();
    held.lock().unwrap();
    let err = store.write_last_book(Path::new("/abs/book")).unwrap_err();
    assert!(
        matches!(err, BookError::UnreadableFile { .. }),
        "timeout must be a write error so open still returns the book: {err:?}"
    );
    drop(held);
    store.write_last_book(Path::new("/abs/book")).unwrap();
    assert_eq!(read_last_book(&file), Some(PathBuf::from("/abs/book")));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn switch_library_root_revalidation_failure_leaves_state_unchanged() {
    let dir = tmp("revalidate");
    let file = dir.join("state.json");
    let old_root = dir.join("old-root");
    let new_root = dir.join("new-root");
    let store = StateStore::new(file.clone());
    store.persist_default_root(&old_root).unwrap();
    let before = std::fs::read(&file).unwrap();

    let err = store
        .switch_library_root(&new_root, || {
            Err(BookError::LibraryUnavailable {
                root: new_root.clone(),
                reason: "the selected folder became unusable".into(),
            })
        })
        .unwrap_err();
    assert!(matches!(err, BookError::LibraryUnavailable { .. }));
    assert_eq!(
        std::fs::read(&file).unwrap(),
        before,
        "state must be unchanged"
    );
    assert_eq!(read_last_book(&file), None);
    assert_eq!(parse_json(&file)["libraryRoot"], old_root.to_str().unwrap());

    store.switch_library_root(&new_root, || Ok(())).unwrap();
    assert_eq!(parse_json(&file)["libraryRoot"], new_root.to_str().unwrap());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn switch_library_root_waits_for_the_lock_before_revalidating() {
    let dir = tmp("revalidate-lock-order");
    let file = dir.join("state.json");
    let old_root = dir.join("old-root");
    let new_root = dir.join("new-root");
    let store = StateStore::new(file.clone());
    store.persist_default_root(&old_root).unwrap();

    let held = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(state_lock_path(&file))
        .unwrap();
    held.lock().unwrap();
    let (called_tx, called_rx) = std::sync::mpsc::channel();
    let worker = store.clone();
    let root = new_root.clone();
    let thread = std::thread::spawn(move || {
        worker.switch_library_root(&root, || {
            called_tx.send(()).unwrap();
            Ok(())
        })
    });
    assert!(
        called_rx
            .recv_timeout(std::time::Duration::from_millis(300))
            .is_err(),
        "validation must not run before the state lock is acquired"
    );
    drop(held);
    thread.join().unwrap().unwrap();
    assert!(
        called_rx
            .recv_timeout(std::time::Duration::from_millis(100))
            .is_ok(),
        "validation runs once the lock is held"
    );
    assert_eq!(parse_json(&file)["libraryRoot"], new_root.to_str().unwrap());
    let _ = std::fs::remove_dir_all(&dir);
}
