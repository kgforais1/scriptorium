//! The per-page progress callback of `create_book_from_folder_with`.

use super::create::{create_book_from_folder_in_existing_root_with, create_book_from_folder_with};
use super::tests::{mixed_folder, opts, Tmp};
use super::BookError;

#[test]
fn callback_fires_once_per_page_and_ends_at_total() {
    let t = Tmp::new("callback");
    let lib = t.dir("lib");
    let mut calls: Vec<(u32, u32)> = Vec::new();
    create_book_from_folder_with(&mixed_folder(&t), &lib, &opts("bk"), |done, total| {
        calls.push((done, total));
    })
    .unwrap();
    // The mixed fixture has 6 pages: 1.jpg, 3 TIFF frames, 3.png, and the BMP.
    assert_eq!(calls.len(), 6);
    assert!(calls.iter().all(|&(_, total)| total == 6), "{calls:?}");
    let done: Vec<u32> = calls.iter().map(|&(d, _)| d).collect();
    assert_eq!(done, [1, 2, 3, 4, 5, 6]);
}

#[test]
fn callback_is_not_called_when_creation_fails_early() {
    let t = Tmp::new("callback-fail");
    let lib = t.dir("lib");
    let mut calls = 0;
    let res = create_book_from_folder_with(&t.dir("empty"), &lib, &opts("bk"), |_, _| calls += 1);
    assert!(res.is_err());
    assert_eq!(calls, 0);
}

#[test]
fn existing_root_import_does_not_create_a_missing_root_or_ancestors() {
    let t = Tmp::new("existing-root-import");
    let missing_parent = t.path("missing-parent");
    let missing_root = missing_parent.join("library");
    let scans = mixed_folder(&t);
    let res = create_book_from_folder_in_existing_root_with(
        &scans,
        &missing_root,
        &opts("bk"),
        |_, _| {},
    );
    assert!(
        matches!(res, Err(BookError::LibraryUnavailable { .. })),
        "a missing root must fail, got {res:?}"
    );
    assert!(
        !missing_parent.exists(),
        "neither the root nor its missing ancestors may be recreated"
    );

    let existing = t.dir("existing");
    let book =
        create_book_from_folder_in_existing_root_with(&scans, &existing, &opts("bk"), |_, _| {})
            .unwrap();
    assert!(book.starts_with(&existing));
}
