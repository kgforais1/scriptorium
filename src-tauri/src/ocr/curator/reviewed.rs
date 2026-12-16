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
    match layer.reviewed_run_id.as_deref() {
        // The mark records the OCR run it was set on. A replacement run writes a new `runId`
        // and clears the mark; the identical transcript keeps it. The two clocks never have to
        // agree, so a package whose `generatedAt` is ahead of the local clock still reads
        // reviewed. The recorded run only counts while its layer is still published: a gone
        // OCR layer means a gone transcript, so the mark falls.
        Some(run_id) => ocr_layer(page).is_some_and(|ocr| ocr.run_id == run_id),
        // No OCR run was recorded, so the mark was set on the non-OCR transcript.
        None => match ocr_layer(page) {
            Some(ocr) => match layer.reviewed_pdf_sha256.as_deref() {
                // The mark records the PDF text it was set on. An OCR layer the mark never
                // named has replaced that transcript, so the mark falls whatever the clocks
                // say — a first run stamped before the review is still a new transcript.
                Some(_) => false,
                // A mark stored before identities were recorded keeps the stamp-order rule.
                None => stamp_at_most(&ocr.generated_at, reviewed_at),
            },
            // No OCR layer: the mark still covers the PDF text it was set on, so only
            // replaced PDF text clears it.
            None => match layer.reviewed_pdf_sha256.as_deref() {
                Some(hash) => pdf_text_sha256(page) == hash,
                None => true,
            },
        },
    }
}

/// The identity of the non-OCR transcript the page publishes: the sha256 of the `pdf` layer's
/// text, or of nothing when the page has no `pdf` layer.
pub(super) fn pdf_text_sha256(page: &Value) -> String {
    let text = page
        .get("layers")
        .and_then(|layers| layers.get("pdf"))
        .and_then(|pdf| pdf.get("text"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    crate::library::sha256_bytes(text.as_bytes())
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
