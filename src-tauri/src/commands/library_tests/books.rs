//! Old-root book reuse and stale `lastBook` fallback tests after a switch.

use super::{canon, make_book, reopen_with_load, roots_with, write_state, Tmp};
use crate::commands::library_cmd::set_library_root_in;
use crate::commands::library_root::RootResolution;
use crate::library::load::load_book;
use crate::library::progress::save_last_read_page;

#[test]
fn old_root_book_still_opens_and_saves_after_switch_keeping_last_book() {
    let t = Tmp::new("old-book-after-switch");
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
    let (store, roots) = roots_with(&state_file, &app_data);
    assert_eq!(
        roots.resolve_now(),
        RootResolution::Ready {
            root: old_root,
            warning: None
        }
    );
    set_library_root_in(&roots, &new_root).unwrap();
    assert_eq!(store.read_last_book(), Some(old_book.clone()));
    let book = load_book(&old_book).unwrap();
    assert_eq!(book.meta.last_read_page, 0);
    save_last_read_page(&old_book, 1).unwrap();
    assert_eq!(load_book(&old_book).unwrap().meta.last_read_page, 1);
    assert_eq!(store.read_last_book(), Some(old_book.clone()));
    assert!(old_book.join("meta.json").is_file());
}

#[test]
fn stale_or_corrupt_last_book_falls_back_to_home_without_writing_state() {
    let t = Tmp::new("stale-last-book");
    let app_data = t.dir("app-data");
    let state_file = app_data.join("state.json");
    let old_root = canon(&t.dir("old-root"));
    let book = make_book(&t, &old_root, "old");
    write_state(
        &state_file,
        serde_json::json!({
            "lastBook": book.to_str().unwrap(),
            "libraryRoot": old_root.to_str().unwrap()
        }),
    );
    let (store, _roots) = roots_with(&state_file, &app_data);
    assert_eq!(reopen_with_load(&store), Some(()));
    std::fs::remove_dir_all(&book).unwrap();
    assert_eq!(reopen_with_load(&store), None, "deleted package");
    write_state(
        &state_file,
        serde_json::json!({
            "lastBook": old_root.to_str().unwrap(),
            "libraryRoot": old_root.to_str().unwrap()
        }),
    );
    assert_eq!(reopen_with_load(&store), None, "lastBook equal to old root");
    let corrupt = b"{ not json\n";
    std::fs::write(&state_file, corrupt).unwrap();
    assert_eq!(reopen_with_load(&store), None, "ConfigError");
    assert_eq!(store.read_last_book(), None);
    assert_eq!(std::fs::read(&state_file).unwrap(), corrupt);
}
