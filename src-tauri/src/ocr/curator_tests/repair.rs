//! Repair backup, new-shape salvage, and first-save note tests for the curator layer.

use super::*;

#[test]
fn repair_backups_never_overwrite_earlier_backups() {
    let book = Book::new("repair-backup-unique");
    std::fs::write(book.page(), "first invalid").unwrap();
    let token1 = invalid_revision(&book.page()).unwrap();
    let first = repair_page_file(&book.0, 0, 4, &token1, "r1").unwrap();
    let first_backup = first.layer.repair.as_ref().unwrap().backup.clone();
    std::fs::write(book.page(), "second invalid").unwrap();
    let token2 = invalid_revision(&book.page()).unwrap();
    let second = repair_page_file(&book.0, 0, 4, &token2, "r2").unwrap();
    let second_backup = second.layer.repair.as_ref().unwrap().backup.clone();
    assert_ne!(first_backup, second_backup);
    assert_eq!(
        std::fs::read_to_string(book.0.join(&first_backup)).unwrap(),
        "first invalid"
    );
    assert_eq!(
        std::fs::read_to_string(book.0.join(&second_backup)).unwrap(),
        "second invalid"
    );
}

#[test]
fn repair_leaves_the_invalid_page_untouched_when_the_backup_cannot_be_written() {
    // The backup (and its durability) is a precondition of replacing the page: a failure
    // before the page write must leave the only record as it is.
    let book = Book::new("repair-backup-blocked");
    std::fs::write(book.page(), "raw invalid page").unwrap();
    // A file where the backup directory belongs makes the backup impossible.
    std::fs::write(book.0.join("ocr/repair-backups"), "not a directory").unwrap();
    let token = invalid_revision(&book.page()).unwrap();
    let error = repair_page_file(&book.0, 0, 4, &token, "r1").unwrap_err();
    assert!(matches!(error, CuratorError::Storage(_)));
    assert_eq!(
        std::fs::read_to_string(book.page()).unwrap(),
        "raw invalid page"
    );
}

#[test]
fn repair_salvages_a_valid_new_shape_curator_layer() {
    let book = Book::new("repair-new-shape");
    let page = json!({
        "schema": 1,
        "layers": {
            "curator": {
                "format": "curator-v1",
                "updatedAt": "2026-12-14T00:00:00Z",
                "text": "New text",
                "reviewed": true,
                "reviewedAt": "2026-12-14T01:00:00Z",
                "legacy": { "text": "Old", "extra": 1 },
                "history": []
            },
            "pdf": { "text": "" }
        }
    });
    std::fs::write(book.page(), serde_json::to_string(&page).unwrap()).unwrap();
    write_index(
        &book.0,
        &OcrIndex::new(ENGINE, BTreeMap::from([(0, Entry::Skipped)]), 0),
    )
    .unwrap();
    let token = invalid_revision(&book.page()).unwrap();
    let repaired = repair_page_file(&book.0, 0, 4, &token, "r1").unwrap();
    let layer = &repaired.layer;
    assert_eq!(layer.text.as_deref(), Some("New text"));
    assert_eq!(layer.reviewed, Some(true));
    assert_eq!(layer.reviewed_at.as_deref(), Some("2026-12-14T01:00:00Z"));
    assert_eq!(layer.skipped, Some(true), "legacy index skip is carried");
    assert_eq!(layer.legacy, Some(json!({ "text": "Old", "extra": 1 })));
    assert_eq!(layer.last_change_id.as_deref(), Some("r1"));
    let repair = layer.repair.as_ref().unwrap();
    assert!(repair.salvaged.contains(&"curator".into()));
    assert!(book.0.join(&repair.backup).is_file());
}

#[test]
fn note_on_first_save_records_a_history_entry() {
    let book = Book::new("note-first-save");
    let mut req = save_req(
        CuratorSourceBase::None,
        "",
        "c1",
        vec![vec![("first", None)]],
    );
    req.note = Some("Imported from scan.txt".into());
    let saved = save_curator_text(&book.page(), &req).unwrap();
    let history = saved.layer.history.as_ref().unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].note.as_deref(), Some("Imported from scan.txt"));
    assert_eq!(history[0].text, "");
    assert!(history[0].lines.is_empty());
}
