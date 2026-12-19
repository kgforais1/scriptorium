//! State contention and non-regular state handling for library-root resolution.

use super::*;
use crate::commands::state_file::state_lock_path;

#[test]
fn first_run_contention_is_reported_then_retried_after_the_lock_clears() {
    let t = Tmp::new("first-run-contention");
    let docs = t.dir("Documents");
    let app_data = t.dir("app-data");
    let state_file = app_data.join("state.json");
    let store = StateStore::new(state_file.clone());
    let roots = make_roots(store, Some(docs.clone()), app_data.clone());
    let expected = canon(&docs).join("Scriptorium");

    let held = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(state_lock_path(&state_file))
        .unwrap();
    held.lock().unwrap();
    match roots.resolve_now() {
        RootResolution::Ready { root, warning } => {
            assert_eq!(root, expected);
            let warning = warning.expect("contention reports a warning");
            assert!(warning.contains("Another window"), "{warning}");
        }
        other => panic!("expected Ready during contention, got {other:?}"),
    }
    assert!(
        !state_file.exists(),
        "nothing persisted while another window held the lock"
    );

    drop(held);
    assert_eq!(
        roots.resolve_now(),
        RootResolution::Ready {
            root: expected.clone(),
            warning: None
        },
        "the next resolution retries the save once contention clears"
    );
    assert_eq!(
        read_json(&state_file)["libraryRoot"],
        expected.to_str().unwrap()
    );
}

#[test]
fn non_regular_state_path_asks_for_manual_recovery_without_touching_it() {
    let t = Tmp::new("state-not-regular");
    let docs = t.dir("Documents");
    let app_data = t.dir("app-data");
    let state_file = app_data.join("state.json");
    std::fs::create_dir(&state_file).unwrap();
    let store = StateStore::new(state_file.clone());
    let roots = make_roots(store, Some(docs), app_data);
    match roots.resolve_now() {
        RootResolution::StateNotRegular { reason } => {
            assert!(reason.contains("not a regular file"), "{reason}");
            assert!(reason.contains("Move it aside"), "{reason}");
            assert!(reason.contains("regular state.json"), "{reason}");
        }
        other => panic!("expected StateNotRegular, got {other:?}"),
    }
    assert!(
        state_file.is_dir(),
        "the non-regular state entry is untouched"
    );
}

#[test]
fn first_run_persist_sees_a_non_regular_state_path_as_manual_recovery() {
    use crate::commands::state_file::RootPersistError;
    let t = Tmp::new("persist-not-regular");
    let app_data = t.dir("app-data");
    let state_file = app_data.join("state.json");
    let store = StateStore::new(state_file.clone());
    // The path turns into a directory after the store last classified it.
    std::fs::create_dir(&state_file).unwrap();
    match store.persist_default_root(&canon(&app_data)) {
        Err(RootPersistError::NotRegular(reason)) => {
            assert!(reason.contains("not a regular file"), "{reason}");
        }
        other => panic!("expected NotRegular, got {other:?}"),
    }
    assert!(state_file.is_dir(), "the non-regular entry is untouched");
}

#[test]
fn configured_root_inside_a_book_package_is_unavailable() {
    let t = Tmp::new("configured-in-package");
    let package = t.dir("Book");
    std::fs::write(package.join("meta.json"), r#"{"id":"book"}"#).unwrap();
    let nested = package.join("pages");
    std::fs::create_dir(&nested).unwrap();
    let app_data = t.dir("app-data");
    let state_file = app_data.join("state.json");
    for (configured, needle) in [
        (&package, "is a book package"),
        (&nested, "inside the book package"),
    ] {
        write_root_state(&state_file, configured.to_str().unwrap());
        let before = std::fs::read(&state_file).unwrap();
        // On Unix the folder is made read-only, so a package reason (not a permission reason)
        // proves the package check runs before the write probe.
        #[cfg(unix)]
        set_mode(configured, 0o555);
        let roots = make_roots(StateStore::new(state_file.clone()), None, app_data.clone());
        let resolved = roots.resolve_now();
        #[cfg(unix)]
        set_mode(configured, 0o755);
        match resolved {
            RootResolution::Unavailable { root, reason } => {
                assert_eq!(root, canon(configured));
                assert!(reason.contains(needle), "{reason}");
            }
            other => panic!("expected Unavailable, got {other:?}"),
        }
        assert_eq!(
            std::fs::read(&state_file).unwrap(),
            before,
            "state untouched"
        );
    }
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

#[test]
fn startup_durability_warning_is_reported_for_the_same_root_until_superseded() {
    let t = Tmp::new("startup-warning");
    let root = t.dir("Library");
    let app_data = t.dir("app-data");
    let state_file = app_data.join("state.json");
    write_root_state(&state_file, root.to_str().unwrap());
    let roots = make_roots(StateStore::new(state_file.clone()), None, app_data.clone());
    roots.set_startup_warning(&canon(&root), "may not survive a crash");
    // An import-side resolution does not consume it.
    assert!(matches!(
        roots.resolve_now(),
        RootResolution::Ready { warning: None, .. }
    ));
    match roots.resolve_for_info() {
        RootResolution::Ready { warning, .. } => {
            assert_eq!(warning.as_deref(), Some("may not survive a crash"));
        }
        other => panic!("expected Ready, got {other:?}"),
    }
    // A repeated request (such as a discarded development-mode effect replay) still sees it.
    match roots.resolve_for_info() {
        RootResolution::Ready { warning, .. } => {
            assert_eq!(warning.as_deref(), Some("may not survive a crash"));
        }
        other => panic!("expected Ready, got {other:?}"),
    }

    // A warning recorded for a root that has since been superseded is discarded.
    roots.set_startup_warning(&canon(&app_data), "stale");
    assert!(matches!(
        roots.resolve_for_info(),
        RootResolution::Ready { warning: None, .. }
    ));
    write_root_state(&state_file, canon(&app_data).to_str().unwrap());
    assert!(matches!(
        roots.resolve_for_info(),
        RootResolution::Ready { warning: None, .. }
    ));
}
