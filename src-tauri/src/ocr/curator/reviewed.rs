//! The effective reviewed mark: the reviewed state of the transcript the page publishes.

use crate::ocr::store::ocr_layer;
use serde_json::Value;

use super::CuratorLayer;

/// Whether the stored reviewed mark still covers the text the page publishes.
///
/// The mark is bound to the identity of the published transcript, so a text change clears it:
/// while the curator layer supplies the published text it keeps the mark, and a metadata-only
/// layer keeps it only until a later OCR run replaces that transcript. The stored layer itself is
/// never rewritten by OCR (M2a's rule); this is the effective state the panel reads.
pub(crate) fn effective_reviewed(page: &Value, layer: &CuratorLayer) -> bool {
    if layer.reviewed != Some(true) {
        return false;
    }
    if layer.text.is_some() {
        // The curator text still wins published text, whatever the OCR layer holds.
        return true;
    }
    let Some(reviewed_at) = layer.reviewed_at.as_deref() else {
        return false;
    };
    match ocr_layer(page) {
        // A transcript written after the review replaced the checked text.
        Some(ocr) => stamp_at_most(&ocr.generated_at, reviewed_at),
        // PDF-only or empty pages are never rewritten by OCR.
        None => true,
    }
}

/// Whether `first` is at or before `second` as an RFC 3339 stamp. Unparseable stamps fall back
/// to a byte comparison, which orders equal-precision stamps correctly.
fn stamp_at_most(first: &str, second: &str) -> bool {
    let parsed = |value: &str| {
        use time::format_description::well_known::Rfc3339;
        time::OffsetDateTime::parse(value, &Rfc3339).ok()
    };
    match (parsed(first), parsed(second)) {
        (Some(left), Some(right)) => left <= right,
        _ => first <= second,
    }
}
