//! Tests for the config-only library-root switch and `library_info`, without a Tauri runtime.

use crate::commands::library_root::{DocumentDirs, LibraryRoots};
use crate::commands::reopen_last_book;
use crate::commands::state_file::StateStore;
use crate::library::command_error::CommandError;
use crate::library::create::{create_book_from_folder, CreateOptions};
use crate::library::load::load_book;
use image::codecs::jpeg::JpegEncoder;
use image::{ImageBuffer, Rgb};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

struct Tmp(PathBuf);

impl Tmp {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "scriptorium-library-cmd-{tag}-{}-{}",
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

fn write_state(file: &Path, value: serde_json::Value) {
    std::fs::write(file, format!("{value}\n")).unwrap();
}

fn roots_with(state_file: &Path, app_data: &Path) -> (StateStore, LibraryRoots) {
    let store = StateStore::new(state_file.to_path_buf());
    let roots = LibraryRoots::new(
        store.clone(),
        DocumentDirs {
            documents: None,
            app_data: app_data.to_path_buf(),
        },
    );
    (store, roots)
}

fn make_book(t: &Tmp, library: &Path, id: &str) -> PathBuf {
    let scans = t.dir(&format!("scans-{id}"));
    for i in 0..2u32 {
        let img = ImageBuffer::from_fn(30, 40, |x, y| Rgb([i as u8 * 90, x as u8, y as u8]));
        let mut out = Vec::new();
        JpegEncoder::new_with_quality(&mut out, 90)
            .encode_image(&img)
            .unwrap();
        std::fs::write(scans.join(format!("{}.jpg", i + 1)), out).unwrap();
    }
    let opts = CreateOptions {
        id: id.into(),
        title: "Test Book".into(),
        rights: "public domain".into(),
        attribution: "test".into(),
    };
    canon(&create_book_from_folder(&scans, library, &opts).unwrap())
}

fn corrupt_backups(dir: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("state.json.corrupt-"))
        })
        .collect();
    found.sort();
    found
}

fn reopen_with_load(store: &StateStore) -> Option<()> {
    reopen_last_book(store, |root| {
        load_book(root).map(|_| ()).map_err(CommandError::from)
    })
}

#[path = "library_tests/books.rs"]
mod books;
#[path = "library_tests/info.rs"]
mod info;
#[path = "library_tests/switch.rs"]
mod switch;
