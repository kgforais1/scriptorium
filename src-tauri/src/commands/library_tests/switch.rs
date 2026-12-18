//! Root-switch validation, repair, failure, snapshot, and error-mapping tests.

use super::{canon, corrupt_backups, make_book, read_json, roots_with, write_state, Tmp};
use crate::commands::library_cmd::{library_info_in, set_library_root_in, LibraryStatus};
use crate::commands::library_root::RootResolution;
#[cfg(unix)]
use crate::commands::session::{canonical_key, Session, SAVE_INTERVAL};
#[cfg(unix)]
use crate::commands::state_file::StateSnapshot;
use crate::library::command_error::CommandError;
use crate::library::create::{create_book_from_folder, CreateOptions};
#[cfg(unix)]
use crate::library::load::load_book;
#[cfg(unix)]
use crate::library::progress::save_last_read_page;
use crate::library::BookError;
use image::codecs::jpeg::JpegEncoder;
use image::{ImageBuffer, Rgb};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(unix)]
use std::sync::Mutex;
use std::sync::{Arc, Barrier};
#[cfg(unix)]
use std::time::Instant;

#[test]
fn switch_from_ready_changes_only_root_and_preserves_last_book_and_files() {
    let t = Tmp::new("switch-ready");
    let app_data = t.dir("app-data");
    let state_file = app_data.join("state.json");
    let old_root = canon(&t.dir("old-root"));
    let new_root = canon(&t.dir("new-root"));
    let old_book = make_book(&t, &old_root, "old");
    write_state(
        &state_file,
        serde_json::json!({
            "lastBook": old_book.to_str().unwrap(),
            "libraryRoot": old_root.to_str().unwrap()
        }),
    );
    let (_store, roots) = roots_with(&state_file, &app_data);
    assert_eq!(
        roots.resolve_now(),
        RootResolution::Ready {
            root: old_root.clone(),
            warning: None
        }
    );
    let meta_before = std::fs::read(old_book.join("meta.json")).unwrap();
    let sub = new_root.join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    let switched = set_library_root_in(&roots, &sub.join("..")).unwrap();
    std::fs::remove_dir(&sub).unwrap();
    assert_eq!(switched, new_root);
    let json = read_json(&state_file);
    assert_eq!(json["libraryRoot"], new_root.to_str().unwrap());
    assert_eq!(json["lastBook"], old_book.to_str().unwrap());
    assert_eq!(
        std::fs::read(old_book.join("meta.json")).unwrap(),
        meta_before
    );
    assert_eq!(
        roots.resolve_now(),
        RootResolution::Ready {
            root: new_root.clone(),
            warning: None
        }
    );
    assert_eq!(library_info_in(&roots).book_count, 0);
    assert_eq!(std::fs::read_dir(&new_root).unwrap().count(), 0);
}

#[test]
fn repair_from_unavailable_replaces_the_configured_path() {
    let t = Tmp::new("repair-unavailable");
    let app_data = t.dir("app-data");
    let state_file = app_data.join("state.json");
    let missing = canon(&t.0).join("gone");
    let new_root = canon(&t.dir("new-root"));
    write_state(
        &state_file,
        serde_json::json!({
            "lastBook": "/abs/old/book",
            "libraryRoot": missing.to_str().unwrap()
        }),
    );
    let (_store, roots) = roots_with(&state_file, &app_data);
    assert!(matches!(
        roots.resolve_now(),
        RootResolution::Unavailable { .. }
    ));
    let got = set_library_root_in(&roots, &new_root).unwrap();
    assert_eq!(got, new_root);
    let json = read_json(&state_file);
    assert_eq!(json["libraryRoot"], new_root.to_str().unwrap());
    assert_eq!(json["lastBook"], "/abs/old/book");
    assert_eq!(
        roots.resolve_now(),
        RootResolution::Ready {
            root: new_root,
            warning: None
        }
    );
}

#[test]
fn repair_from_config_error_backs_up_corrupt_bytes_and_drops_last_book() {
    let cases: Vec<Vec<u8>> = vec![
        b"{ not json at all\n".to_vec(),
        br#"{"lastBook":"/abs/book","libraryRoot":""}"#.to_vec(),
    ];
    for (index, corrupt) in cases.into_iter().enumerate() {
        let t = Tmp::new(&format!("repair-config-{index}"));
        let app_data = t.dir("app-data");
        let state_file = app_data.join("state.json");
        let new_root = canon(&t.dir("new-root"));
        std::fs::write(&state_file, &corrupt).unwrap();
        let (_store, roots) = roots_with(&state_file, &app_data);
        let info = library_info_in(&roots);
        assert_eq!(info.status, LibraryStatus::ConfigError, "{corrupt:?}");
        assert_eq!(info.root, None);

        assert_eq!(set_library_root_in(&roots, &new_root).unwrap(), new_root);
        let backups = corrupt_backups(&app_data);
        assert_eq!(backups.len(), 1, "{corrupt:?}");
        assert_eq!(std::fs::read(&backups[0]).unwrap(), corrupt);
        let json = read_json(&state_file);
        assert_eq!(json["libraryRoot"], new_root.to_str().unwrap());
        assert!(json.get("lastBook").is_none(), "{json}");
        let info = library_info_in(&roots);
        assert_eq!(info.status, LibraryStatus::Ready);
        assert_eq!(info.root, Some(new_root.to_str().unwrap().to_owned()));
    }
}

#[cfg(unix)]
#[test]
fn corrupt_backup_failure_aborts_without_writing_or_changing_resolution() {
    use std::os::unix::fs::PermissionsExt;
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let t = Tmp::new("backup-fail");
    let app_data = t.dir("app-data");
    let state_file = app_data.join("state.json");
    let new_root = canon(&t.dir("new-root"));
    let corrupt = b"{ not json\n";
    std::fs::write(&state_file, corrupt).unwrap();
    let (store, roots) = roots_with(&state_file, &app_data);
    assert_eq!(library_info_in(&roots).status, LibraryStatus::ConfigError);
    std::fs::set_permissions(&app_data, std::fs::Permissions::from_mode(0o555)).unwrap();
    let result = set_library_root_in(&roots, &new_root);
    std::fs::set_permissions(&app_data, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(matches!(result, Err(BookError::PermissionDenied { .. })));
    assert_eq!(std::fs::read(&state_file).unwrap(), corrupt);
    assert!(corrupt_backups(&app_data).is_empty());
    assert!(matches!(store.snapshot(), StateSnapshot::Corrupt { .. }));
    assert_eq!(library_info_in(&roots).status, LibraryStatus::ConfigError);
}

#[test]
fn failed_repaired_write_after_corrupt_backup_leaves_state_and_resolution_untouched() {
    let t = Tmp::new("repair-write-fail");
    let app_data = t.dir("app-data");
    let state_file = app_data.join("state.json");
    let new_root = canon(&t.dir("new-root"));
    let corrupt = b"{ not json at all\n";
    std::fs::write(&state_file, corrupt).unwrap();
    let (store, roots) = roots_with(&state_file, &app_data);
    assert_eq!(library_info_in(&roots).status, LibraryStatus::ConfigError);
    store.fail_next_repaired_write();
    let err = set_library_root_in(&roots, &new_root).unwrap_err();
    assert!(matches!(err, BookError::UnreadableFile { .. }));
    let backups = corrupt_backups(&app_data);
    assert_eq!(backups.len(), 1);
    assert_eq!(std::fs::read(&backups[0]).unwrap(), corrupt);
    assert_eq!(std::fs::read(&state_file).unwrap(), corrupt);
    assert!(matches!(
        roots.current(),
        RootResolution::ConfigError { .. }
    ));
    assert_eq!(library_info_in(&roots).status, LibraryStatus::ConfigError);
}

#[cfg(unix)]
#[test]
fn atomic_write_failure_leaves_root_and_open_session_state_untouched() {
    use std::os::unix::fs::PermissionsExt;
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let t = Tmp::new("write-fail");
    let app_data = t.dir("app-data");
    let state_file = app_data.join("state.json");
    let old_root = canon(&t.dir("old-root"));
    let new_root = canon(&t.dir("new-root"));
    let old_book = make_book(&t, &old_root, "old");
    write_state(
        &state_file,
        serde_json::json!({
            "lastBook": old_book.to_str().unwrap(),
            "libraryRoot": old_root.to_str().unwrap()
        }),
    );
    let state_before = std::fs::read(&state_file).unwrap();
    let (_store, roots) = roots_with(&state_file, &app_data);
    let t0 = Instant::now();
    let session = Mutex::new(Session::new(SAVE_INTERVAL));
    let key = canonical_key(&old_book).unwrap();
    session.lock().unwrap().register(key.clone(), 0, 2, t0);
    session.lock().unwrap().record_seq(&key, 1, 1, t0).unwrap();
    std::fs::set_permissions(&app_data, std::fs::Permissions::from_mode(0o555)).unwrap();
    let result = set_library_root_in(&roots, &new_root);
    std::fs::set_permissions(&app_data, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(result.is_err());
    assert_eq!(std::fs::read(&state_file).unwrap(), state_before);
    assert_eq!(
        roots.resolve_now(),
        RootResolution::Ready {
            root: old_root.clone(),
            warning: None
        }
    );
    assert_eq!(
        library_info_in(&roots).root,
        Some(old_root.to_str().unwrap().to_owned())
    );
    assert_eq!(load_book(&old_book).unwrap().meta.last_read_page, 0);
    let failures = session.lock().unwrap().flush(None, t0, |root, page| {
        save_last_read_page(root, page).map(|_| ())
    });
    assert!(failures.is_empty(), "{failures:?}");
    assert_eq!(load_book(&old_book).unwrap().meta.last_read_page, 1);
}

#[test]
fn snapshot_semantics_keep_an_inflight_import_in_the_captured_old_root() {
    let t = Tmp::new("snapshot");
    let app_data = t.dir("app-data");
    let state_file = app_data.join("state.json");
    let old_root = canon(&t.dir("old-root"));
    let new_root = canon(&t.dir("new-root"));
    write_state(
        &state_file,
        serde_json::json!({ "libraryRoot": old_root.to_str().unwrap() }),
    );
    let (_store, roots) = roots_with(&state_file, &app_data);
    let captured = roots.resolve_ready_root().unwrap();
    assert_eq!(captured, old_root);
    assert_eq!(set_library_root_in(&roots, &new_root).unwrap(), new_root);
    let opts = |id: &str| CreateOptions {
        id: id.into(),
        title: "Book".into(),
        rights: "public domain".into(),
        attribution: "test".into(),
    };
    let scans_old = t.dir("scans-old");
    for i in 0..1u32 {
        let img = ImageBuffer::from_fn(20, 20, |x, y| Rgb([i as u8, x as u8, y as u8]));
        let mut out = Vec::new();
        JpegEncoder::new_with_quality(&mut out, 80)
            .encode_image(&img)
            .unwrap();
        std::fs::write(scans_old.join(format!("{}.jpg", i + 1)), out).unwrap();
    }
    let old_import = create_book_from_folder(&scans_old, &captured, &opts("old-import")).unwrap();
    assert!(canon(&old_import).starts_with(&old_root));
    let next = roots.resolve_ready_root().unwrap();
    assert_eq!(next, new_root);
    let new_import = create_book_from_folder(&scans_old, &next, &opts("new-import")).unwrap();
    assert!(canon(&new_import).starts_with(&new_root));
    assert!(old_root.join("old-import").is_dir());
    assert!(!old_root.join("new-import").exists());
    assert!(new_root.join("new-import").is_dir());
    assert!(!new_root.join("old-import").exists());
}

#[test]
fn concurrent_library_info_and_switch_observe_a_complete_resolution() {
    let t = Tmp::new("race");
    let app_data = t.dir("app-data");
    let state_file = app_data.join("state.json");
    let old_root = canon(&t.dir("old-root"));
    let new_root = canon(&t.dir("new-root"));
    write_state(
        &state_file,
        serde_json::json!({ "libraryRoot": old_root.to_str().unwrap() }),
    );
    let (_store, roots) = roots_with(&state_file, &app_data);
    let roots = Arc::new(roots);
    // Capture the exact document bytes for each root.
    set_library_root_in(&roots, &new_root).unwrap();
    let new_bytes = std::fs::read(&state_file).unwrap();
    set_library_root_in(&roots, &old_root).unwrap();
    let old_bytes = std::fs::read(&state_file).unwrap();
    assert_ne!(old_bytes, new_bytes);

    let stop = Arc::new(AtomicBool::new(false));
    let barrier = Arc::new(Barrier::new(4));
    let mut readers = Vec::new();
    for _ in 0..3 {
        let roots = roots.clone();
        let stop = stop.clone();
        let barrier = barrier.clone();
        let old_root = old_root.clone();
        let new_root = new_root.clone();
        let old_string = old_root.to_str().unwrap().to_owned();
        let new_string = new_root.to_str().unwrap().to_owned();
        readers.push(std::thread::spawn(move || {
            barrier.wait();
            while !stop.load(Ordering::Relaxed) {
                let info = library_info_in(&roots);
                assert_eq!(info.status, LibraryStatus::Ready);
                assert!(
                    info.root.as_deref() == Some(old_string.as_str())
                        || info.root.as_deref() == Some(new_string.as_str())
                );
                assert!(matches!(
                    roots.current(),
                    RootResolution::Ready { ref root, .. }
                        if root == &old_root || root == &new_root
                ));
            }
        }));
    }
    barrier.wait();
    for i in 0..40 {
        let target = if i % 2 == 0 { &new_root } else { &old_root };
        set_library_root_in(&roots, target).unwrap();
    }
    set_library_root_in(&roots, &new_root).unwrap();
    stop.store(true, Ordering::SeqCst);
    for reader in readers {
        reader.join().unwrap();
    }
    assert_eq!(
        roots.current(),
        RootResolution::Ready {
            root: new_root.clone(),
            warning: None
        },
        "a concurrent resolve_now must not leave a stale cached resolution"
    );
    assert_eq!(
        roots.resolve_now(),
        RootResolution::Ready {
            root: new_root,
            warning: None
        }
    );
    assert_eq!(std::fs::read(&state_file).unwrap(), new_bytes);
}

#[test]
fn target_that_is_or_is_inside_a_book_package_is_rejected() {
    let t = Tmp::new("package-target");
    let app_data = t.dir("app-data");
    let state_file = app_data.join("state.json");
    let old_root = canon(&t.dir("old-root"));
    let book = make_book(&t, &old_root, "old");
    write_state(
        &state_file,
        serde_json::json!({ "libraryRoot": old_root.to_str().unwrap() }),
    );
    let state_before = std::fs::read(&state_file).unwrap();
    let (_store, roots) = roots_with(&state_file, &app_data);
    for target in [book.clone(), book.join("pages")] {
        let err = set_library_root_in(&roots, &target).unwrap_err();
        match err {
            BookError::LibraryUnavailable { reason, .. } => {
                assert!(reason.contains("book package"), "{reason}");
            }
            other => panic!("expected LibraryUnavailable, got {other:?}"),
        }
        assert_eq!(std::fs::read(&state_file).unwrap(), state_before);
        assert_eq!(
            roots.resolve_now(),
            RootResolution::Ready {
                root: old_root.clone(),
                warning: None
            }
        );
    }
    let leftovers: Vec<_> = std::fs::read_dir(book.join("pages"))
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().contains("probe"))
        .collect();
    assert!(leftovers.is_empty());
    // A directory named meta.json is not a regular package file, so this target is accepted.
    let dir_meta = canon(&t.dir("dir-meta"));
    std::fs::create_dir_all(dir_meta.join("meta.json")).unwrap();
    assert_eq!(set_library_root_in(&roots, &dir_meta).unwrap(), dir_meta);
}

#[test]
fn relative_switch_target_is_rejected_before_canonicalizing() {
    let t = Tmp::new("relative-target");
    let app_data = t.dir("app-data");
    let state_file = app_data.join("state.json");
    let old_root = canon(&t.dir("old-root"));
    write_state(
        &state_file,
        serde_json::json!({
            "lastBook": "/abs/old/book",
            "libraryRoot": old_root.to_str().unwrap()
        }),
    );
    let state_before = std::fs::read(&state_file).unwrap();
    let (_store, roots) = roots_with(&state_file, &app_data);
    assert_eq!(
        roots.resolve_now(),
        RootResolution::Ready {
            root: old_root.clone(),
            warning: None
        }
    );
    // "." and "relative/sub" would canonicalize against the process CWD if checked too late.
    for target in [
        std::path::Path::new("."),
        std::path::Path::new("relative/sub"),
    ] {
        let err = set_library_root_in(&roots, target).unwrap_err();
        match err {
            BookError::LibraryUnavailable { reason, .. } => {
                assert!(reason.contains("absolute"), "{reason}");
            }
            other => panic!("expected LibraryUnavailable, got {other:?}"),
        }
        assert_eq!(std::fs::read(&state_file).unwrap(), state_before);
        assert_eq!(
            roots.resolve_now(),
            RootResolution::Ready {
                root: old_root.clone(),
                warning: None
            }
        );
    }
}

#[cfg(unix)]
#[test]
fn target_missing_not_directory_or_not_writable_is_rejected() {
    use std::os::unix::fs::PermissionsExt;
    let t = Tmp::new("target-invalid");
    let app_data = t.dir("app-data");
    let state_file = app_data.join("state.json");
    let old_root = canon(&t.dir("old-root"));
    write_state(
        &state_file,
        serde_json::json!({ "libraryRoot": old_root.to_str().unwrap() }),
    );
    let state_before = std::fs::read(&state_file).unwrap();
    let (_store, roots) = roots_with(&state_file, &app_data);

    let missing = t.path("does-not-exist");
    let err = set_library_root_in(&roots, &missing).unwrap_err();
    assert!(matches!(err, BookError::LibraryUnavailable { .. }));

    let file = t.path("a-file");
    std::fs::write(&file, "x").unwrap();
    let err = set_library_root_in(&roots, &file).unwrap_err();
    match err {
        BookError::LibraryUnavailable { reason, .. } => {
            assert!(reason.contains("not a directory"), "{reason}")
        }
        other => panic!("expected LibraryUnavailable, got {other:?}"),
    }

    if unsafe { libc::geteuid() } != 0 {
        let locked = canon(&t.dir("locked"));
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o555)).unwrap();
        let err = set_library_root_in(&roots, &locked).unwrap_err();
        std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
        match err {
            BookError::LibraryUnavailable { reason, .. } => assert!(
                reason.contains("permission") || reason.contains("writable"),
                "{reason}"
            ),
            other => panic!("expected LibraryUnavailable, got {other:?}"),
        }
    }
    assert_eq!(std::fs::read(&state_file).unwrap(), state_before);
    assert_eq!(
        roots.resolve_now(),
        RootResolution::Ready {
            root: old_root,
            warning: None
        }
    );
}

#[test]
fn library_errors_map_to_command_error_kinds() {
    let unavailable = BookError::LibraryUnavailable {
        root: PathBuf::from("/gone"),
        reason: "missing".into(),
    };
    let mapped = CommandError::from(unavailable.clone());
    assert_eq!(mapped.kind, "LibraryUnavailable");
    assert_eq!(mapped.message, unavailable.to_string());
    let config = BookError::LibraryConfig {
        reason: "bad state".into(),
    };
    let mapped = CommandError::from(config.clone());
    assert_eq!(mapped.kind, "LibraryConfig");
    assert_eq!(mapped.message, config.to_string());
    let t = Tmp::new("error-map");
    let app_data = t.dir("app-data");
    let state_file = app_data.join("state.json");
    let root = t.dir("root");
    write_state(
        &state_file,
        serde_json::json!({ "libraryRoot": canon(&root).to_str().unwrap() }),
    );
    let (_store, roots) = roots_with(&state_file, &app_data);
    let err = set_library_root_in(&roots, &t.path("missing")).unwrap_err();
    assert_eq!(CommandError::from(err).kind, "LibraryUnavailable");
}
