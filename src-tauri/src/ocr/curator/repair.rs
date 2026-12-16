//! Repair an invalid page file: back up the raw file, salvage valid layers and curator data,
//! and write a valid page with a durable receipt.

use super::{
    conflict, curator_state, idempotent_write, legacy_text, synthesised_lines, valid_change_id,
    write_layer, CuratorError, CuratorLayer, CuratorRepair, CuratorWrite, CURATOR_FORMAT,
};
use crate::library::create::numbered;
use crate::library::{now_rfc3339, sync_dir, BookError};
use crate::ocr::store::{
    ocr_layer, page_path, read_index, read_page, validate_v1, Entry, PageRead,
};
use serde_json::{json, Map, Value};
use std::io::Write;
use std::path::Path;

fn storage(path: &Path, error: &std::io::Error) -> CuratorError {
    CuratorError::Storage(Box::new(BookError::OcrStorage {
        path: path.to_path_buf(),
        error: error.to_string(),
    }))
}

struct Salvage {
    layers: Map<String, Value>,
    salvaged: Vec<String>,
    new_layer: Option<CuratorLayer>,
    legacy: Option<Value>,
    legacy_text: Option<String>,
    legacy_skip: bool,
}

fn salvage_ocr(layers: Option<&Map<String, Value>>) -> Option<Value> {
    let value = layers?.get("ocr")?;
    let layer = ocr_layer(&json!({ "layers": { "ocr": value } }))?;
    let layer_value = serde_json::to_value(&layer).ok()?;
    let candidate = json!({ "schema": 1, "layers": { "ocr": layer_value } });
    validate_v1(&candidate)
        .is_ok()
        .then(|| candidate["layers"]["ocr"].clone())
}

fn salvage_pdf(layers: Option<&Map<String, Value>>) -> Option<Value> {
    let value = layers?.get("pdf")?;
    let candidate = json!({ "schema": 1, "layers": { "pdf": value } });
    validate_v1(&candidate).is_ok().then(|| value.clone())
}

fn salvage_curator(value: &Value) -> (Option<CuratorLayer>, Option<Value>, Option<String>, bool) {
    let parsed = serde_json::from_value::<CuratorLayer>(value.clone())
        .ok()
        .filter(|_| {
            value.get("format").and_then(Value::as_str) == Some(CURATOR_FORMAT)
                && validate_v1(&json!({ "schema": 1, "layers": { "curator": value } })).is_ok()
        });
    if let Some(layer) = parsed {
        return (Some(layer), None, None, false);
    }
    let legacy = value
        .as_object()
        .map(|object| Value::Object(object.clone()));
    let legacy_text = legacy.as_ref().and_then(legacy_text);
    let legacy_skip = legacy
        .as_ref()
        .and_then(|object| object.get("skipped"))
        .and_then(Value::as_bool)
        == Some(true);
    (None, legacy, legacy_text, legacy_skip)
}

fn salvage(raw: &[u8]) -> Salvage {
    let parsed = serde_json::from_slice::<Value>(raw).ok();
    let layers = parsed
        .as_ref()
        .and_then(|value| value.get("layers"))
        .and_then(Value::as_object);
    let mut out = Salvage {
        layers: Map::new(),
        salvaged: Vec::new(),
        new_layer: None,
        legacy: None,
        legacy_text: None,
        legacy_skip: false,
    };
    if let Some(ocr) = salvage_ocr(layers) {
        out.layers.insert("ocr".into(), ocr);
        out.salvaged.push("ocr".into());
    }
    if let Some(pdf) = salvage_pdf(layers) {
        out.layers.insert("pdf".into(), pdf);
        out.salvaged.push("pdf".into());
    }
    if let Some(value) = layers.and_then(|layers| layers.get("curator")) {
        let (new_layer, legacy, legacy_text, legacy_skip) = salvage_curator(value);
        if new_layer.is_some() || legacy.is_some() {
            out.salvaged.push("curator".into());
        }
        out.new_layer = new_layer;
        out.legacy = legacy;
        out.legacy_text = legacy_text;
        out.legacy_skip = legacy_skip;
    }
    out
}

fn backup_file_name(backup_base: &str, attempt: u32) -> String {
    if attempt == 0 {
        format!("{backup_base}.json")
    } else {
        format!("{backup_base}-{attempt}.json")
    }
}

/// Write the raw bytes to one backup path and make them durable: fsync the file, then the
/// backup directory entry that names it, then the `ocr/` entry that names a new backup
/// directory. A failure removes the partial file and leaves the invalid page untouched.
fn finish_backup(
    path: &Path,
    relative: String,
    backup_dir: &Path,
    ocr_dir: &Path,
    mut file: std::fs::File,
    raw: &[u8],
) -> Result<String, CuratorError> {
    if let Err(error) = file.write_all(raw) {
        let _ = std::fs::remove_file(path);
        return Err(storage(path, &error));
    }
    if let Err(error) = file.sync_all() {
        let _ = std::fs::remove_file(path);
        return Err(storage(path, &error));
    }
    if let Err(error) = sync_dir(backup_dir) {
        let _ = std::fs::remove_file(path);
        return Err(storage(backup_dir, &error));
    }
    if let Err(error) = sync_dir(ocr_dir) {
        let _ = std::fs::remove_file(path);
        return Err(storage(ocr_dir, &error));
    }
    Ok(relative)
}

fn backup_raw(
    root: &Path,
    page: usize,
    page_count: usize,
    stamp: &str,
    raw: &[u8],
) -> Result<String, CuratorError> {
    let backup_base = format!("{}-{stamp}", numbered(page, page_count));
    let backup_dir = root.join("ocr/repair-backups");
    let ocr_dir = root.join("ocr");
    std::fs::create_dir_all(&backup_dir).map_err(|error| storage(&backup_dir, &error))?;
    let mut attempt = 0u32;
    loop {
        let relative = format!(
            "ocr/repair-backups/{}",
            backup_file_name(&backup_base, attempt)
        );
        let path = root.join(&relative);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(file) => {
                return finish_backup(&path, relative, &backup_dir, &ocr_dir, file, raw);
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                attempt += 1;
            }
            Err(error) => return Err(storage(&path, &error)),
        }
    }
}

fn repaired_page(
    salvage: Salvage,
    old_index_skip: bool,
    change_id: &str,
    backup: String,
    now: String,
) -> (Value, CuratorLayer) {
    let Salvage {
        layers,
        salvaged,
        new_layer,
        legacy,
        legacy_text,
        legacy_skip,
    } = salvage;
    let (
        text,
        lines,
        reviewed,
        reviewed_at,
        reviewed_run_id,
        reviewed_pdf_sha256,
        skipped,
        history,
        legacy,
    ) = if let Some(layer) = new_layer {
        let skipped = layer
            .skipped
            .or(if old_index_skip { Some(true) } else { None });
        (
            layer.text,
            layer.lines,
            layer.reviewed,
            layer.reviewed_at,
            layer.reviewed_run_id,
            layer.reviewed_pdf_sha256,
            skipped,
            layer.history,
            layer.legacy,
        )
    } else {
        let lines = legacy_text.as_deref().map(synthesised_lines);
        let skip = old_index_skip || legacy_skip;
        (
            legacy_text,
            lines,
            None,
            None,
            None,
            None,
            skip.then_some(true),
            None,
            legacy,
        )
    };
    let layer = CuratorLayer {
        format: CURATOR_FORMAT.into(),
        updated_at: now.clone(),
        text,
        lines,
        reviewed,
        reviewed_at,
        reviewed_run_id,
        reviewed_pdf_sha256,
        skipped,
        last_change_id: Some(change_id.to_string()),
        history,
        repair: Some(CuratorRepair {
            backup,
            at: now,
            salvaged,
        }),
        legacy,
    };
    let page = json!({ "schema": 1, "layers": Value::Object(layers) });
    (page, layer)
}

/// Repair an invalid page file under the caller's locks.
pub(crate) fn repair_page_file(
    root: &Path,
    page: usize,
    page_count: usize,
    base_revision: &str,
    change_id: &str,
) -> Result<CuratorWrite, CuratorError> {
    if !valid_change_id(change_id) {
        return Err(CuratorError::Invalid("invalid change id".into()));
    }
    let path = page_path(root, page, page_count);
    match read_page(&path)? {
        PageRead::Missing => {
            return Err(CuratorError::Invalid("no page file to repair".into()));
        }
        PageRead::Valid(page_value) => {
            let state = curator_state(&page_value).map_err(CuratorError::Invalid)?;
            if let Some(done) = idempotent_write(Some(&page_value), &state, change_id) {
                return Ok(done);
            }
            return Err(conflict(&state));
        }
        PageRead::Invalid(_) => {}
    }
    let raw = std::fs::read(&path).map_err(|error| storage(&path, &error))?;
    let token = format!("invalid:{}", super::sha256_hex(&raw));
    if base_revision != token {
        return Err(CuratorError::Conflict {
            revision: token,
            curator: None,
        });
    }
    let now = now_rfc3339();
    let stamp: String = now
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let backup = backup_raw(root, page, page_count, &stamp, &raw)?;
    let old_index_skip = read_index(root)
        .and_then(|index| index.pages.get(&page).cloned())
        .is_some_and(|entry| matches!(entry, Entry::Skipped));
    let (page_value, layer) = repaired_page(salvage(&raw), old_index_skip, change_id, backup, now);
    write_layer(&path, Some(&page_value), layer)
}
