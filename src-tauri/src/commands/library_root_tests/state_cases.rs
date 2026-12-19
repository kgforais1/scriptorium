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
