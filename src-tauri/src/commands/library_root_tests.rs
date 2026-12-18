//! Tests for library-root resolution without a Tauri runtime: defaults, fallback, upgrade,
//! configured roots, error classification, canonical snapshots, and write-failure memoization.

use super::*;
use crate::commands::state_file::{RootWrite, StateStore};
use std::time::{SystemTime, UNIX_EPOCH};

struct Tmp(PathBuf);

impl Tmp {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "scriptorium-root-{tag}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn dir(&self, name: &str) -> PathBuf {
        let path = self.path(name);
        std::fs::create_dir_all(&path).unwrap();
        path
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn canon(path: &Path) -> PathBuf {
    dunce::simplified(&path.canonicalize().unwrap()).to_path_buf()
}

fn read_json(file: &Path) -> serde_json::Value {
    serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap()
}

fn write_root_state(file: &Path, value: &str) {
    let json = serde_json::json!({ "libraryRoot": value });
    std::fs::write(file, format!("{json}\n")).unwrap();
}

fn make_roots(store: StateStore, documents: Option<PathBuf>, app_data: PathBuf) -> LibraryRoots {
    LibraryRoots::new(
        store,
        DocumentDirs {
            documents,
            app_data,
        },
    )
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

#[test]
fn missing_or_unusable_documents_falls_back_to_app_data_books() {
    let t = Tmp::new("fallback-none");
    let app_data = t.dir("app-data");
    let state_file = app_data.join("state.json");
    let store = StateStore::new(state_file.clone());
    let roots = make_roots(store, None, app_data.clone());
    let expected = canon(&app_data).join("books");
    assert_eq!(
        roots.resolve_now(),
        RootResolution::Ready {
            root: expected.clone(),
            warning: None
        }
    );
    assert!(expected.is_dir());
    assert_eq!(
        read_json(&state_file)["libraryRoot"],
        expected.to_str().unwrap()
    );

    let t = Tmp::new("fallback-file");
    let docs_file = t.path("Documents");
    std::fs::write(&docs_file, "not a directory").unwrap();
    let app_data = t.dir("app-data");
    let state_file = app_data.join("state.json");
    let store = StateStore::new(state_file.clone());
    let roots = make_roots(store, Some(docs_file.clone()), app_data.clone());
    let expected = canon(&app_data).join("books");
    assert_eq!(
        roots.resolve_now(),
        RootResolution::Ready {
            root: expected.clone(),
            warning: None
        }
    );
    assert!(
        docs_file.is_file(),
        "the failing Documents path is untouched"
    );
    assert_eq!(
        read_json(&state_file)["libraryRoot"],
        expected.to_str().unwrap()
    );
}

#[test]
fn both_default_candidates_unavailable_is_reported_without_panicking() {
    let t = Tmp::new("both-unavailable");
    let docs_file = t.path("Documents");
    std::fs::write(&docs_file, "not a directory").unwrap();
    let app_data = t.dir("app-data");
    let books_file = app_data.join("books");
    std::fs::write(&books_file, "not a directory").unwrap();
    let state_file = app_data.join("state.json");
    let store = StateStore::new(state_file.clone());
    let roots = make_roots(store, Some(docs_file.clone()), app_data.clone());
    match roots.resolve_now() {
        RootResolution::Unavailable { root, reason } => {
            assert_eq!(root, canon(&app_data).join("books"));
            assert!(reason.contains("Documents"), "{reason}");
            assert!(reason.contains("app-data"), "{reason}");
        }
        other => panic!("expected Unavailable, got {other:?}"),
    }
    assert!(!state_file.exists());
    assert!(books_file.is_file());
    assert!(!docs_file.join("Scriptorium").exists());
}

#[test]
fn upgrade_from_legacy_state_persists_default_and_preserves_last_book() {
    let t = Tmp::new("upgrade");
    let docs = t.dir("Documents");
    let app_data = t.dir("app-data");
    let old_book = t.dir("Old Book Café");
    let marker = old_book.join("meta.json");
    std::fs::write(&marker, "{\"id\":\"old\"}").unwrap();
    let state_file = app_data.join("state.json");
    let old_token = serde_json::to_string(old_book.to_str().unwrap()).unwrap();
    let legacy = serde_json::json!({ "lastBook": old_book.to_str().unwrap() });
    std::fs::write(&state_file, format!("{legacy}\n")).unwrap();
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
    let json = read_json(&state_file);
    assert_eq!(json["lastBook"], old_book.to_str().unwrap());
    assert_eq!(json["libraryRoot"], expected.to_str().unwrap());
    let rewritten = std::fs::read_to_string(&state_file).unwrap();
    assert!(
        rewritten.contains(&format!("\"lastBook\": {old_token}")),
        "lastBook serialized bytes changed: {rewritten}"
    );
    assert_eq!(
        std::fs::read_to_string(&marker).unwrap(),
        "{\"id\":\"old\"}"
    );
    assert_eq!(
        std::fs::read_dir(&expected).unwrap().count(),
        0,
        "no existing book is moved into the new root"
    );
}

#[test]
fn configured_root_is_reused_and_never_re_defaulted() {
    let t = Tmp::new("configured");
    let docs = t.dir("Documents");
    let app_data = t.dir("app-data");
    let chosen = t.dir("chosen");
    let chosen_canon = canon(&chosen);
    let state_file = app_data.join("state.json");
    write_root_state(&state_file, chosen_canon.to_str().unwrap());
    let bytes = std::fs::read(&state_file).unwrap();
    let store = StateStore::new(state_file.clone());
    let roots = make_roots(store, Some(docs.clone()), app_data.clone());
    assert_eq!(
        roots.resolve_now(),
        RootResolution::Ready {
            root: chosen_canon.clone(),
            warning: None
        }
    );
    assert!(!docs.join("Scriptorium").exists());
    assert_eq!(
        std::fs::read(&state_file).unwrap(),
        bytes,
        "resolving a Ready configured root leaves state.json byte-identical"
    );

    std::fs::remove_dir_all(&chosen).unwrap();
    match roots.resolve_now() {
        RootResolution::Unavailable { root, reason } => {
            assert_eq!(root, chosen_canon);
            assert!(!reason.is_empty());
        }
        other => panic!("expected Unavailable, got {other:?}"),
    }
    assert!(!chosen.exists());
    assert!(!docs.join("Scriptorium").exists());
    assert_eq!(std::fs::read(&state_file).unwrap(), bytes);

    std::fs::create_dir_all(&chosen).unwrap();
    assert_eq!(
        roots.resolve_now(),
        RootResolution::Ready {
            root: chosen_canon,
            warning: None
        }
    );
    assert!(!docs.join("Scriptorium").exists());
}

#[test]
fn missing_configured_root_is_unavailable_and_not_recreated() {
    let t = Tmp::new("unavailable-missing");
    let docs = t.dir("Documents");
    let app_data = t.dir("app-data");
    let missing = t.path("missing-root");
    let state_file = app_data.join("missing.json");
    write_root_state(&state_file, missing.to_str().unwrap());
    let store = StateStore::new(state_file.clone());
    let roots = make_roots(store, Some(docs.clone()), app_data.clone());
    let expected_root = canon(&t.0).join("missing-root");
    match roots.resolve_now() {
        RootResolution::Unavailable { root, reason } => {
            assert_eq!(root, expected_root);
            assert!(!reason.is_empty());
            let error = crate::library::BookError::LibraryUnavailable {
                root: root.clone(),
                reason,
            };
            let message = error.to_string();
            assert!(
                message.contains(expected_root.to_str().unwrap()),
                "{message}"
            );
            assert!(message.contains("unavailable"), "{message}");
        }
        other => panic!("expected Unavailable, got {other:?}"),
    }
    assert!(!missing.exists());
    assert_eq!(
        std::fs::read(&state_file).unwrap(),
        format!(
            "{}\n",
            serde_json::json!({ "libraryRoot": missing.to_str().unwrap() })
        )
        .as_bytes()
    );
    assert!(!docs.join("Scriptorium").exists());
    assert!(!app_data.join("books").exists());
}

#[test]
fn file_instead_of_directory_root_is_unavailable() {
    let t = Tmp::new("unavailable-file");
    let docs = t.dir("Documents");
    let app_data = t.dir("app-data");
    let file_root = t.path("file-root");
    std::fs::write(&file_root, "a file").unwrap();
    let file_canon = canon(&file_root);
    let state_file = app_data.join("file.json");
    write_root_state(&state_file, file_canon.to_str().unwrap());
    let store = StateStore::new(state_file);
    let roots = make_roots(store, Some(docs.clone()), app_data.clone());
    assert!(matches!(
        roots.resolve_now(),
        RootResolution::Unavailable { root, .. } if root == file_canon
    ));
    assert!(file_root.is_file());
    assert!(!docs.join("Scriptorium").exists());
    assert!(!app_data.join("books").exists());
}

#[cfg(unix)]
#[test]
fn permission_denied_configured_root_is_unavailable() {
    use std::os::unix::fs::PermissionsExt;
    let t = Tmp::new("unavailable-perm");
    let docs = t.dir("Documents");
    let app_data = t.dir("app-data");
    let locked = t.dir("locked-root");
    let locked_canon = canon(&locked);
    let state_file = app_data.join("locked.json");
    write_root_state(&state_file, locked_canon.to_str().unwrap());
    let store = StateStore::new(state_file);
    let roots = make_roots(store, Some(docs.clone()), app_data.clone());
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o555)).unwrap();
    match roots.resolve_now() {
        RootResolution::Unavailable { root, reason } => {
            assert_eq!(root, locked_canon);
            assert!(
                reason.contains("permission") || reason.contains("writable"),
                "{reason}"
            );
        }
        other => panic!("expected Unavailable, got {other:?}"),
    }
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(locked.is_dir());
    assert!(!docs.join("Scriptorium").exists());
    assert!(!app_data.join("books").exists());
}

#[test]
fn malformed_config_is_config_error_and_file_stays_byte_identical() {
    let t = Tmp::new("config-error");
    let docs = t.dir("Documents");
    let app_data = t.dir("app-data");
    let state_file = app_data.join("state.json");
    let book = t.path("book");
    let abs = canon(&t.dir("abs-root"));
    let abs_str = abs.to_str().unwrap();
    let cases: Vec<Vec<u8>> = vec![
        b"not json\n".to_vec(),
        b"[]\n".to_vec(),
        br#"{"libraryRoot": 3}"#.to_vec(),
        br#"{"lastBook": 3, "libraryRoot": "/tmp/root"}"#.to_vec(),
        br#"{"libraryRoot": ""}"#.to_vec(),
        br#"{"libraryRoot": "relative/books"}"#.to_vec(),
        br#"{"libraryRoot": "/tmp/bad\u0000path"}"#.to_vec(),
        format!(r#"{{"libraryRoot": "{abs_str}\u0000bad"}}"#).into_bytes(),
        vec![0xff, 0xfe, 0x00],
    ];
    for bytes in cases {
        std::fs::write(&state_file, &bytes).unwrap();
        let store = StateStore::new(state_file.clone());
        let roots = make_roots(store.clone(), Some(docs.clone()), app_data.clone());
        assert!(
            matches!(roots.resolve_now(), RootResolution::ConfigError { .. }),
            "{bytes:?}"
        );
        assert_eq!(std::fs::read(&state_file).unwrap(), bytes, "{bytes:?}");
        assert!(!docs.join("Scriptorium").exists());
        assert!(!app_data.join("books").exists());
        assert_eq!(store.read_last_book(), None);
        store.write_last_book(&book).unwrap();
        assert_eq!(std::fs::read(&state_file).unwrap(), bytes, "{bytes:?}");
        assert_eq!(store.read_last_book(), None);
    }
}

#[cfg(unix)]
#[test]
fn state_write_failure_keeps_the_in_memory_resolution_and_memoizes_it() {
    use std::os::unix::fs::PermissionsExt;
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let t = Tmp::new("write-fail");
    let docs = t.dir("Documents");
    let app_data = t.dir("app-data");
    let state_file = app_data.join("state.json");
    let store = StateStore::new(state_file.clone());
    let roots = make_roots(store.clone(), Some(docs.clone()), app_data.clone());
    let expected = canon(&docs).join("Scriptorium");
    std::fs::set_permissions(&app_data, std::fs::Permissions::from_mode(0o555)).unwrap();
    let first = roots.resolve_now();
    let RootResolution::Ready {
        root: first_root,
        warning,
    } = first
    else {
        panic!("expected Ready, got {first:?}");
    };
    assert_eq!(first_root, expected);
    assert!(warning.is_some_and(|w| w.contains("state.json")));
    assert!(!state_file.exists());
    std::fs::set_permissions(&app_data, std::fs::Permissions::from_mode(0o755)).unwrap();
    // The memoized default is reused without retrying the failed state write, and the
    // warning stays visible for this run.
    let second = roots.resolve_now();
    let RootResolution::Ready {
        root: second_root,
        warning,
    } = second
    else {
        panic!("expected Ready, got {second:?}");
    };
    assert_eq!(second_root, expected);
    assert!(warning.is_some_and(|w| w.contains("state.json")));
    assert!(!state_file.exists());
    assert_eq!(
        store.snapshot(),
        StateSnapshot::Valid {
            library_root: Some(expected),
            memoized: true
        }
    );
}

#[cfg(unix)]
#[test]
fn symlinked_configured_root_resolves_to_canonical_target() {
    use std::os::unix::fs::symlink;
    let t = Tmp::new("symlink");
    let app_data = t.dir("app-data");
    let real = t.dir("real-root");
    let link = t.path("link-root");
    symlink(&real, &link).unwrap();
    let state_file = app_data.join("state.json");
    write_root_state(&state_file, link.to_str().unwrap());
    let store = StateStore::new(state_file.clone());
    let roots = make_roots(store, None, app_data);
    assert_eq!(
        roots.resolve_now(),
        RootResolution::Ready {
            root: canon(&real),
            warning: None
        }
    );
    assert_eq!(
        read_json(&state_file)["libraryRoot"],
        link.to_str().unwrap()
    );
}

#[cfg(unix)]
#[test]
fn non_utf8_canonical_root_is_config_error() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    let bad = PathBuf::from(OsString::from_vec(b"/tmp/bad-\xff-root".to_vec()));
    match classify_canonical_root(bad) {
        RootResolution::ConfigError { reason } => assert!(reason.contains("UTF-8"), "{reason}"),
        other => panic!("expected ConfigError, got {other:?}"),
    }
}

#[test]
fn ready_accessor_maps_unavailable_and_config_errors() {
    let t = Tmp::new("accessor-errors");
    let docs = t.dir("Documents");
    let app_data = t.dir("app-data");
    let state_file = app_data.join("state.json");
    std::fs::write(&state_file, "bad json").unwrap();
    let store = StateStore::new(state_file.clone());
    let roots = make_roots(store, Some(docs), app_data.clone());
    assert!(matches!(
        ready_resolution(roots.current()),
        Err(crate::library::BookError::LibraryConfig { .. })
    ));
    assert_eq!(roots.ready_snapshot(), None);

    let missing = t.path("gone");
    write_root_state(&state_file, missing.to_str().unwrap());
    let store = StateStore::new(state_file);
    let roots = make_roots(store, None, app_data);
    assert!(matches!(
        ready_resolution(roots.current()),
        Err(crate::library::BookError::LibraryUnavailable { .. })
    ));
    assert_eq!(roots.ready_snapshot(), None);
}

#[test]
fn persist_default_root_reports_existing_configuration() {
    let t = Tmp::new("root-write");
    let file = t.path("state.json");
    let root = t.dir("root");
    let store = StateStore::new(file);
    assert_eq!(store.persist_default_root(&root), Ok(RootWrite::Written));
    assert_eq!(
        store.persist_default_root(&root),
        Ok(RootWrite::AlreadyConfigured(root))
    );
}

#[test]
fn first_run_creates_a_missing_state_parent_and_persists_root() {
    let t = Tmp::new("missing-state-parent");
    let docs = t.dir("Documents");
    let app_data = t.dir("app-data");
    let state_parent = app_data.join("nested");
    let state_file = state_parent.join("state.json");
    assert!(!state_parent.exists());
    let store = StateStore::new(state_file.clone());
    let roots = make_roots(store, Some(docs.clone()), app_data);
    let expected = canon(&docs).join("Scriptorium");
    assert_eq!(
        roots.resolve_now(),
        RootResolution::Ready {
            root: expected.clone(),
            warning: None
        }
    );
    assert!(
        state_file.exists(),
        "first-run state.json must be persisted"
    );
    assert_eq!(
        read_json(&state_file)["libraryRoot"],
        expected.to_str().unwrap()
    );
}

#[cfg(unix)]
#[test]
fn unwritable_documents_falls_back_to_app_data_books() {
    use std::os::unix::fs::PermissionsExt;
    let t = Tmp::new("fallback-unwritable-docs");
    let docs = t.dir("Documents");
    let scriptorium = docs.join("Scriptorium");
    std::fs::create_dir_all(&scriptorium).unwrap();
    std::fs::set_permissions(&scriptorium, std::fs::Permissions::from_mode(0o555)).unwrap();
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
    std::fs::set_permissions(&scriptorium, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn fresh_ready_root_refuses_deleted_configured_root_without_recreating_it() {
    let t = Tmp::new("fresh-ready");
    let docs = t.dir("Documents");
    let app_data = t.dir("app-data");
    let chosen = t.dir("chosen");
    let chosen_canon = canon(&chosen);
    let state_file = app_data.join("state.json");
    write_root_state(&state_file, chosen_canon.to_str().unwrap());
    let store = StateStore::new(state_file);
    let roots = make_roots(store, Some(docs), app_data);
    assert_eq!(
        roots.resolve_now(),
        RootResolution::Ready {
            root: chosen_canon,
            warning: None
        }
    );
    std::fs::remove_dir_all(&chosen).unwrap();
    assert!(matches!(
        roots.resolve_ready_root(),
        Err(crate::library::BookError::LibraryUnavailable { .. })
    ));
    assert!(
        !chosen.exists(),
        "the deleted configured root is not recreated"
    );
}
