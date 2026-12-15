//! Repair an invalid page file: back up the raw file, salvage valid layers and legacy
//! curator text, and write a valid page with a durable receipt.

use super::{
    conflict, curator_state, idempotent_write, legacy_text, synthesised_lines, valid_change_id,
    write_layer, CuratorError, CuratorLayer, CuratorRepair, CuratorWrite, CURATOR_FORMAT,
};
use crate::library::create::numbered;
use crate::library::{now_rfc3339, BookError};
use crate::ocr::store::{
    ocr_layer, page_path, read_index, read_page, validate_v1, Entry, PageRead,
};
use serde_json::{json, Map, Value};
use std::path::Path;

fn storage(path: &Path, error: &std::io::Error) -> CuratorError {
    CuratorError::Storage(Box::new(BookError::OcrStorage {
        path: path.to_path_buf(),
        error: error.to_string(),
    }))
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
    let backup_name = format!("{}-{stamp}.json", numbered(page, page_count));
    let backup_rel = format!("ocr/repair-backups/{backup_name}");
    let backup_path = root.join(&backup_rel);
    if let Some(parent) = backup_path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| storage(parent, &error))?;
    }
    std::fs::write(&backup_path, &raw).map_err(|error| storage(&backup_path, &error))?;

    let old_index_skip = read_index(root)
        .and_then(|index| index.pages.get(&page).cloned())
        .is_some_and(|entry| matches!(entry, Entry::Skipped));
    let parsed = serde_json::from_slice::<Value>(&raw).ok();
    let layers = parsed
        .as_ref()
        .and_then(|value| value.get("layers"))
        .and_then(Value::as_object);
    let mut out_layers = Map::new();
    let mut salvaged = Vec::new();

    if let Some(value) = layers.and_then(|layers| layers.get("ocr")) {
        if let Some(layer) = ocr_layer(&json!({ "layers": { "ocr": value } })) {
            if let Ok(layer_value) = serde_json::to_value(&layer) {
                let candidate = json!({ "schema": 1, "layers": { "ocr": layer_value } });
                if validate_v1(&candidate).is_ok() {
                    out_layers.insert("ocr".into(), candidate["layers"]["ocr"].clone());
                    salvaged.push("ocr".into());
                }
            }
        }
    }
    if let Some(value) = layers.and_then(|layers| layers.get("pdf")) {
        let candidate = json!({ "schema": 1, "layers": { "pdf": value } });
        if validate_v1(&candidate).is_ok() {
            out_layers.insert("pdf".into(), value.clone());
            salvaged.push("pdf".into());
        }
    }
    let mut legacy = None;
    let mut legacy_text_value = None;
    let mut legacy_skip = false;
    if let Some(value) = layers
        .and_then(|layers| layers.get("curator"))
        .and_then(Value::as_object)
    {
        let object = Value::Object(value.clone());
        legacy = Some(object.clone());
        legacy_text_value = legacy_text(&object);
        legacy_skip = value.get("skipped").and_then(Value::as_bool) == Some(true);
        salvaged.push("curator".into());
    }

    let lines = legacy_text_value.as_deref().map(synthesised_lines);
    let skip = old_index_skip || legacy_skip;
    let layer = CuratorLayer {
        format: CURATOR_FORMAT.into(),
        updated_at: now.clone(),
        text: legacy_text_value,
        lines,
        reviewed: None,
        reviewed_at: None,
        skipped: skip.then_some(true),
        last_change_id: Some(change_id.to_string()),
        history: None,
        repair: Some(CuratorRepair {
            backup: backup_rel,
            at: now,
            salvaged,
        }),
        legacy,
    };
    let page_value = json!({
        "schema": 1,
        "layers": Value::Object(out_layers)
    });
    write_layer(&path, Some(&page_value), layer)
}
