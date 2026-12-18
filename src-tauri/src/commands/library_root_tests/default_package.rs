//! Default-folder package checks: a default candidate that is or lies inside a book package
//! falls back to the app-data books folder instead of nesting new books in that package.

use super::*;
#[test]
fn default_candidate_that_is_a_book_package_falls_back() {
    let t = Tmp::new("default-candidate-package");
    let docs = t.dir("Documents");
    let scriptorium = docs.join("Scriptorium");
    std::fs::create_dir_all(&scriptorium).unwrap();
    std::fs::write(scriptorium.join("meta.json"), r#"{"id":"existing"}"#).unwrap();
    let app_data = t.dir("app-data");
    let state_file = app_data.join("state.json");
    let store = StateStore::new(state_file.clone());
    let roots = make_roots(store, Some(docs.clone()), app_data.clone());
    let expected = canon(&app_data).join("books");
    assert_eq!(
        roots.resolve_now(),
        RootResolution::Ready {
            root: expected.clone(),
            warning: None
        }
    );
    assert_eq!(
        read_json(&state_file)["libraryRoot"],
        expected.to_str().unwrap()
    );
    assert_eq!(
        std::fs::read_to_string(scriptorium.join("meta.json")).unwrap(),
        r#"{"id":"existing"}"#
    );
}

#[test]
fn default_candidate_inside_a_book_package_falls_back() {
    let t = Tmp::new("default-ancestor-package");
    let docs = t.dir("Documents");
    std::fs::write(docs.join("meta.json"), r#"{"id":"whole-docs-book"}"#).unwrap();
    let app_data = t.dir("app-data");
    let state_file = app_data.join("state.json");
    let store = StateStore::new(state_file.clone());
    let roots = make_roots(store, Some(docs.clone()), app_data.clone());
    let expected = canon(&app_data).join("books");
    assert_eq!(
        roots.resolve_now(),
        RootResolution::Ready {
            root: expected.clone(),
            warning: None
        }
    );
    assert!(!docs.join("Scriptorium").exists());
    assert_eq!(
        read_json(&state_file)["libraryRoot"],
        expected.to_str().unwrap()
    );
}

#[cfg(unix)]
#[test]
fn symlinked_default_candidate_into_a_book_package_falls_back() {
    let t = Tmp::new("default-link-package");
    let docs = t.dir("Documents");
    let book = t.dir("existing-book");
    std::fs::write(book.join("meta.json"), r#"{"id":"linked-book"}"#).unwrap();
    std::os::unix::fs::symlink(&book, docs.join("Scriptorium")).unwrap();
    let app_data = t.dir("app-data");
    let state_file = app_data.join("state.json");
    let store = StateStore::new(state_file.clone());
    let roots = make_roots(store, Some(docs.clone()), app_data.clone());
    let expected = canon(&app_data).join("books");
    assert_eq!(
        roots.resolve_now(),
        RootResolution::Ready {
            root: expected.clone(),
            warning: None
        }
    );
    assert_eq!(
        read_json(&state_file)["libraryRoot"],
        expected.to_str().unwrap()
    );
    assert!(docs.join("Scriptorium").is_symlink());
    assert_eq!(
        std::fs::read_to_string(book.join("meta.json")).unwrap(),
        r#"{"id":"linked-book"}"#
    );
}

#[cfg(unix)]
#[test]
fn symlinked_ancestor_into_a_package_is_rejected_before_creating_anything() {
    let t = Tmp::new("default-linked-ancestor");
    let package = t.dir("existing-book");
    let pages = package.join("pages");
    std::fs::create_dir_all(&pages).unwrap();
    std::fs::write(package.join("meta.json"), r#"{"id":"parent-book"}"#).unwrap();
    let docs = t.path("Documents");
    std::os::unix::fs::symlink(&pages, &docs).unwrap();
    let app_data = t.dir("app-data");
    let state_file = app_data.join("state.json");
    let store = StateStore::new(state_file.clone());
    let roots = make_roots(store, Some(docs.clone()), app_data.clone());
    let expected = canon(&app_data).join("books");
    assert_eq!(
        roots.resolve_now(),
        RootResolution::Ready {
            root: expected.clone(),
            warning: None
        }
    );
    assert_eq!(
        read_json(&state_file)["libraryRoot"],
        expected.to_str().unwrap()
    );
    assert!(
        !pages.join("Scriptorium").exists(),
        "nothing may be created inside the existing book package"
    );
}

#[test]
fn first_run_creates_persists_and_reresolves_the_default_root() {
    let t = Tmp::new("first-run");
    let docs = t.dir("Documents");
    let app_data = t.dir("app-data");
    let state_file = app_data.join("state.json");
    let store = StateStore::new(state_file.clone());
    let roots = make_roots(store, Some(docs.clone()), app_data.clone());
    let expected = canon(&docs).join("Scriptorium");
    assert_eq!(
        roots.resolve_now(),
        RootResolution::Ready {
            root: expected.clone(),
            warning: None
        }
    );
    assert!(expected.is_dir());
    let json = read_json(&state_file);
    assert_eq!(json["libraryRoot"], expected.to_str().unwrap());
    assert!(json.get("lastBook").is_none());
    assert!(!app_data.join("books").exists());
    let bytes = std::fs::read(&state_file).unwrap();
    assert_eq!(
        roots.resolve_now(),
        RootResolution::Ready {
            root: expected.clone(),
            warning: None
        }
    );
    assert_eq!(std::fs::read(&state_file).unwrap(), bytes);
    assert_eq!(
        roots.ready_snapshot(),
        Some(expected.clone()),
        "snapshot is the canonical ready root"
    );
    assert_eq!(ready_resolution(roots.current()), Ok(expected));
}
