//! The book text revision: an opaque hash of everything that can change search results.
//!
//! It hashes the text-relevant `meta.json` fingerprint (page count plus ordered page file
//! names, so a progress-only rewrite does not move it), the `ocr/` directory stamp, and the
//! stamps of the indexed prefix plus the boundary page. Page bodies are never read.

use super::stamp::{Stamp, StampKind};
use crate::book_format::BookMeta;
use crate::library::load::{parse_meta, read_meta_text};
use crate::library::sha256_bytes;
use crate::library::BookError;
use std::path::Path;

/// The text-relevant `meta.json` fingerprint: page count plus ordered page file names.
pub(crate) fn meta_fingerprint(meta: &BookMeta) -> String {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&(meta.pages.len() as u64).to_le_bytes());
    for page in &meta.pages {
        bytes.extend_from_slice(page.file.as_bytes());
        bytes.push(0);
    }
    sha256_bytes(&bytes)
}

/// Read `meta.json` now and fingerprint it.
pub(crate) fn read_meta_fingerprint(root: &Path) -> Result<(String, usize), BookError> {
    let text = read_meta_text(&root.join("meta.json"))?;
    let meta = parse_meta(&text)?;
    Ok((meta_fingerprint(&meta), meta.pages.len()))
}

/// The revision of a book with no index entry: meta fingerprint plus `ocr/` stamp.
pub(crate) fn cold_revision(root: &Path) -> Result<String, BookError> {
    let (fingerprint, _) = read_meta_fingerprint(root)?;
    let dir = Stamp::of(&root.join("ocr"));
    Ok(text_revision(&fingerprint, Some(&dir), Vec::new()))
}

/// Hash the text-relevant observations into the opaque revision token.
pub(crate) fn text_revision(fingerprint: &str, dir: Option<&Stamp>, pages: Vec<Stamp>) -> String {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(b"scriptorium-text-v1\0");
    bytes.extend_from_slice(fingerprint.as_bytes());
    hash_stamp(&mut bytes, dir);
    bytes.extend_from_slice(&(pages.len() as u64).to_le_bytes());
    for stamp in &pages {
        hash_stamp(&mut bytes, Some(stamp));
    }
    format!("text:{}", sha256_bytes(&bytes))
}

/// Append a stamp's fields, or a marker for no stamp.
fn hash_stamp(out: &mut Vec<u8>, stamp: Option<&Stamp>) {
    let Some(stamp) = stamp else {
        out.push(0);
        return;
    };
    out.push(1);
    out.push(match stamp.kind {
        StampKind::Missing => 0,
        StampKind::File => 1,
        StampKind::Dir => 2,
        StampKind::Other => 3,
    });
    out.push(u8::from(stamp.stable));
    out.extend_from_slice(&stamp.len.to_le_bytes());
    for part in [stamp.modified, stamp.change] {
        match part {
            Some((seconds, nanos)) => {
                out.push(1);
                out.extend_from_slice(&seconds.to_le_bytes());
                out.extend_from_slice(&nanos.to_le_bytes());
            }
            None => out.push(0),
        }
    }
    match stamp.identity {
        Some((volume, id)) => {
            out.push(1);
            out.extend_from_slice(&volume.to_le_bytes());
            out.extend_from_slice(&id.to_le_bytes());
        }
        None => out.push(0),
    }
}
