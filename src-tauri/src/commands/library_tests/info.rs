//! `library_info` re-resolution, book counting, and wire shape tests.

use super::{canon, roots_with, write_state, Tmp};
use crate::commands::library_cmd::{library_info_in, LibraryStatus, SetLibraryRootResult};
#[cfg(unix)]
use crate::commands::library_root::{DocumentDirs, LibraryRoots};
#[cfg(unix)]
use crate::commands::state_file::StateStore;

#[test]
fn library_info_serializes_the_wire_shape_for_every_status() {
    let t = Tmp::new("shape");
    let app_data = t.dir("app-data");
    let state_file = app_data.join("state.json");
    let root = t.dir("root");
    write_state(
        &state_file,
        serde_json::json!({ "libraryRoot": canon(&root).to_str().unwrap() }),
    );
    let (_store, roots) = roots_with(&state_file, &app_data);
    let info = library_info_in(&roots);
    assert_eq!(info.status, LibraryStatus::Ready);
    assert_eq!(
        serde_json::to_value(&info).unwrap(),
        serde_json::json!({
            "status": "ready",
            "root": canon(&root).to_str().unwrap(),
            "message": "",
            "bookCount": 0
        })
    );

    let missing = t.path("missing-root");
    write_state(
        &state_file,
        serde_json::json!({ "libraryRoot": missing.to_str().unwrap() }),
    );
    let info = library_info_in(&roots);
    assert_eq!(info.status, LibraryStatus::Unavailable);
    assert!(info.root.is_some());
    let json = serde_json::to_value(&info).unwrap();
    let mut keys: Vec<&str> = json
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(keys, ["bookCount", "message", "root", "status"]);
    assert_eq!(json["status"], "unavailable");
    assert_eq!(
        json["root"],
        canon(&t.0).join("missing-root").to_str().unwrap()
    );
    // Unavailable is not a usable root: it never reports a book count, even though a
    // readable-but-unwritable remembered root can still contain package directories.
    assert_eq!(json["bookCount"], 0);
    assert!(!info.message.is_empty());

    std::fs::write(&state_file, b"not json\n").unwrap();
    let info = library_info_in(&roots);
    assert_eq!(info.status, LibraryStatus::ConfigError);
    assert_eq!(
        serde_json::to_value(&info).unwrap(),
        serde_json::json!({
            "status": "configError",
            "root": null,
            "message": info.message,
            "bookCount": 0
        })
    );

    assert_eq!(
        serde_json::to_value(SetLibraryRootResult {
            root: "/r".into(),
            warning: None,
        })
        .unwrap(),
        serde_json::json!({ "root": "/r" })
    );
}

#[test]
fn library_info_reports_a_non_regular_state_path() {
    let t = Tmp::new("shape-state");
    let app_data = t.dir("app-data");
    let state_file = app_data.join("state.json");
    std::fs::create_dir(&state_file).unwrap();
    let (_store, roots) = roots_with(&state_file, &app_data);
    let info = library_info_in(&roots);
    assert_eq!(info.status, LibraryStatus::StateNotRegular);
    assert!(info.message.contains("Move it aside"), "{}", info.message);
    assert_eq!(
        serde_json::to_value(&info).unwrap(),
        serde_json::json!({
            "status": "stateNotRegular",
            "root": null,
            "message": info.message,
            "bookCount": 0
        })
    );
}

// Only Linux reliably permits a non-UTF-8 filename in tests; macOS/Windows normalise or
// refuse them. The cross-platform classifier guard test covers the same invariant elsewhere.
#[cfg(target_os = "linux")]
#[test]
fn non_utf8_configured_root_is_config_error_not_reported_lossily() {
    use crate::commands::library_root::RootResolution;
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    use std::os::unix::fs::symlink;
    let t = Tmp::new("non-utf8-root");
    let app_data = t.dir("app-data");
    let state_file = app_data.join("state.json");
    let mut raw = t.0.as_os_str().as_encoded_bytes().to_vec();
    raw.extend_from_slice(b"/bad-\xff-root");
    let real = std::path::PathBuf::from(OsString::from_vec(raw));
    std::fs::create_dir_all(&real).unwrap();
    let link = t.path("valid-link");
    symlink(&real, &link).unwrap();
    write_state(
        &state_file,
        serde_json::json!({ "libraryRoot": link.to_str().unwrap() }),
    );
    let (_store, roots) = roots_with(&state_file, &app_data);
    let info = library_info_in(&roots);
    assert_eq!(info.status, LibraryStatus::ConfigError);
    assert_eq!(info.root, None);
    assert!(info.message.contains("UTF-8"), "{}", info.message);
    assert!(matches!(
        roots.resolve_now(),
        RootResolution::ConfigError { .. }
    ));
}

#[cfg(unix)]
#[test]
fn ready_library_info_carries_the_first_run_persist_warning() {
    use std::os::unix::fs::PermissionsExt;
    if unsafe { libc::geteuid() } == 0 {
        return;
    }
    let t = Tmp::new("persist-warning");
    let docs = t.dir("Documents");
    let app_data = t.dir("app-data");
    let state_file = app_data.join("state.json");
    let store = StateStore::new(state_file.clone());
    let roots = LibraryRoots::new(
        store,
        DocumentDirs {
            documents: Some(docs.clone()),
            app_data: app_data.clone(),
        },
    );
    std::fs::set_permissions(&app_data, std::fs::Permissions::from_mode(0o555)).unwrap();
    let info = library_info_in(&roots);
    std::fs::set_permissions(&app_data, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(info.status, LibraryStatus::Ready);
    assert_eq!(
        info.root,
        Some(
            canon(&docs)
                .join("Scriptorium")
                .to_str()
                .unwrap()
                .to_owned()
        )
    );
    assert!(
        info.message.contains("state.json"),
        "ready info must carry the persistence warning: {:?}",
        info.message
    );
    let json = serde_json::to_value(&info).unwrap();
    assert_eq!(json["status"], "ready");
    assert_eq!(json["message"], info.message);
    assert_eq!(json["bookCount"], 0);
    assert!(!state_file.exists());

    // The memoized root still reports the warning on the next resolution.
    let again = library_info_in(&roots);
    assert_eq!(again.status, LibraryStatus::Ready);
    assert!(
        again.message.contains("state.json"),
        "memoized warning must stay visible: {:?}",
        again.message
    );
}

#[test]
fn library_info_reresolves_external_fixes_on_every_call() {
    let t = Tmp::new("reresolve");
    let app_data = t.dir("app-data");
    let state_file = app_data.join("state.json");
    let root = t.path("root");
    write_state(
        &state_file,
        serde_json::json!({ "libraryRoot": root.to_str().unwrap() }),
    );
    let (_store, roots) = roots_with(&state_file, &app_data);
    assert_eq!(library_info_in(&roots).status, LibraryStatus::Unavailable);

    std::fs::create_dir_all(&root).unwrap();
    let info = library_info_in(&roots);
    assert_eq!(info.status, LibraryStatus::Ready);
    assert_eq!(info.root, Some(canon(&root).to_str().unwrap().to_owned()));

    std::fs::remove_dir_all(&root).unwrap();
    assert_eq!(library_info_in(&roots).status, LibraryStatus::Unavailable);

    std::fs::write(&state_file, b"broken").unwrap();
    assert_eq!(library_info_in(&roots).status, LibraryStatus::ConfigError);
    std::fs::create_dir_all(&root).unwrap();
    write_state(
        &state_file,
        serde_json::json!({ "libraryRoot": root.to_str().unwrap() }),
    );
    assert_eq!(library_info_in(&roots).status, LibraryStatus::Ready);
}

#[test]
fn book_count_counts_only_immediate_package_directories() {
    let t = Tmp::new("book-count");
    let root = t.dir("root");
    let app_data = t.dir("app-data");
    let state_file = app_data.join("state.json");
    for name in ["one", "two"] {
        let pkg = root.join(name);
        std::fs::create_dir_all(&pkg).unwrap();
        std::fs::write(pkg.join("meta.json"), "{}").unwrap();
    }
    std::fs::create_dir_all(root.join("empty-dir")).unwrap();
    std::fs::write(root.join("loose.txt"), "not a book").unwrap();
    let dir_meta = root.join("dir-meta");
    std::fs::create_dir_all(dir_meta.join("meta.json")).unwrap();
    #[cfg(unix)]
    {
        let dangling = root.join("dangling-meta");
        std::fs::create_dir_all(&dangling).unwrap();
        std::os::unix::fs::symlink(root.join("missing-meta"), dangling.join("meta.json")).unwrap();
    }
    let nested = root.join("nested").join("deep");
    std::fs::create_dir_all(&nested).unwrap();
    std::fs::write(nested.join("meta.json"), "{}").unwrap();
    write_state(
        &state_file,
        serde_json::json!({ "libraryRoot": canon(&root).to_str().unwrap() }),
    );
    let (_store, roots) = roots_with(&state_file, &app_data);
    let info = library_info_in(&roots);
    assert_eq!(info.status, LibraryStatus::Ready);
    assert_eq!(info.book_count, 2);
}
