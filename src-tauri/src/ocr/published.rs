//! The published layer: the one layer a reader sees, resolved to lines and words.
//!
//! `published_text` in [`super::store`] returns only the winning layer's string, which is what
//! the OCR index counts. Search and the hidden text layer also need the winning layer's lines
//! and word boxes, normalised to one shape, so both go through [`winning_layer`] here.

use super::curator::synthesised_lines_within;
use serde::Serialize;
use serde_json::Value;

/// Which layer published a page's text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum PublishedSource {
    /// The curator's correction or transcription (M2c).
    Curator,
    /// The OCR engine's transcript.
    Ocr,
    /// Text extracted from the PDF at ingest.
    Pdf,
}

impl PublishedSource {
    /// The layer's key in a page file.
    fn name(self) -> &'static str {
        match self {
            Self::Curator => "curator",
            Self::Ocr => "ocr",
            Self::Pdf => "pdf",
        }
    }
}

/// The winning layer of a page: its source and raw value.
///
/// The winner is the first layer in `curator`, `ocr`, `pdf` order whose `text` is a string,
/// empty included. This is the one precedence rule shared by `published_text` and
/// [`published_layer`].
pub(crate) fn winning_layer(page: &Value) -> Option<(PublishedSource, &Value)> {
    let layers = page.get("layers")?;
    [
        PublishedSource::Curator,
        PublishedSource::Ocr,
        PublishedSource::Pdf,
    ]
    .into_iter()
    .find_map(|source| {
        let layer = layers.get(source.name())?;
        layer.get("text")?.as_str()?;
        Some((source, layer))
    })
}

/// One word of the published layer, with its box when one is usable.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PublishedWord {
    /// The word text.
    pub text: String,
    /// The normalised box, or null.
    pub bbox: Option<[f64; 4]>,
}

/// One line of the published layer.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PublishedLine {
    /// The line's original position in the winning layer.
    pub index: usize,
    /// The line's box, or null.
    pub bbox: Option<[f64; 4]>,
    /// The line's words.
    pub words: Vec<PublishedWord>,
}

/// The winning layer of a page, resolved to the shape search and the text overlay use.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PublishedLayer {
    /// Which layer won.
    pub source: PublishedSource,
    /// The same string [`super::store::published_text`] returns.
    pub text: String,
    /// The layer's lines, synthesised when it has text but no usable line data.
    pub lines: Vec<PublishedLine>,
    /// The text was too large to expand into lines safely, so `lines` is empty. Callers
    /// that can report coverage (search) treat it like a page over the read cap; the
    /// overlay keeps the text as its fallback block.
    pub lines_limited: bool,
}

/// Resolve the winning layer's lines and words.
///
/// Synthesis fills in null-box lines when the winning layer has text but no usable line data.
/// For nonempty text the stored string stays authoritative: when its words disagree with the
/// line data, every published word is kept with no box rather than marking unreliable
/// geometry. Empty text keeps lines that carry words, matching the TextPanel.
pub(crate) fn published_layer(page: &Value) -> Option<PublishedLayer> {
    let (source, layer) = winning_layer(page)?;
    let text = layer
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let mut limited = false;
    let mut lines = match source {
        PublishedSource::Curator => curator_lines(layer, &text),
        PublishedSource::Ocr => ocr_lines(layer),
        PublishedSource::Pdf => synthesised_or(&text, &mut limited),
    };
    let needs_synthesis =
        !has_words(&lines) || (!text.is_empty() && !words_match_text(&text, &lines));
    if needs_synthesis && source != PublishedSource::Pdf {
        // Keep every word of the stored text; drop geometry the text does not back. The PDF
        // path already synthesised, and an over-limit text must not be expanded twice.
        lines = synthesised_or(&text, &mut limited);
    }
    Some(PublishedLayer {
        source,
        text,
        lines,
        lines_limited: limited,
    })
}

/// Synthesised lines, or none when the text is too large to expand safely.
fn synthesised_or(text: &str, limited: &mut bool) -> Vec<PublishedLine> {
    match synthesised(text) {
        Some(lines) => lines,
        None => {
            *limited = true;
            Vec::new()
        }
    }
}

/// A normalised box: four finite numbers from 0 to 1. Anything else is null.
fn normalized_box(value: Option<&Value>) -> Option<[f64; 4]> {
    let items = value?.as_array()?;
    if items.len() != 4 {
        return None;
    }
    let mut bbox = [0.0; 4];
    for (slot, item) in bbox.iter_mut().zip(items) {
        let number = item.as_f64()?;
        if !number.is_finite() || !(0.0..=1.0).contains(&number) {
            return None;
        }
        *slot = number;
    }
    let [x, y, width, height] = bbox;
    // Tolerate floating-point rounding at an edge of an otherwise valid box.
    (width > 0.0
        && height > 0.0
        && x + width <= 1.0 + f64::EPSILON
        && y + height <= 1.0 + f64::EPSILON)
        .then_some(bbox)
}

/// The words of one curator line.
///
/// A `curator-v1` line may carry text with an empty words array (the schema allows it), so
/// that text is split into null-box words instead of being dropped.
fn curator_line_words(line: &Value) -> Vec<PublishedWord> {
    match line.get("words").and_then(Value::as_array) {
        Some(words) if !words.is_empty() => words
            .iter()
            .map(|word| PublishedWord {
                text: word
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                bbox: normalized_box(word.get("bbox")),
            })
            .collect(),
        _ => split_words(line.get("text").and_then(Value::as_str).unwrap_or_default()),
    }
}

/// Split text into null-box words on whitespace.
fn split_words(text: &str) -> Vec<PublishedWord> {
    text.split_whitespace()
        .map(|word| PublishedWord {
            text: word.to_string(),
            bbox: None,
        })
        .collect()
}

/// The curator layer's lines: v1 lines keep their positions, a legacy object synthesises
/// from its text exactly like the M2c editor.
fn curator_lines(layer: &Value, text: &str) -> Vec<PublishedLine> {
    let is_v1 = layer.get("format").and_then(Value::as_str) == Some("curator-v1");
    let lines = layer.get("lines").and_then(Value::as_array);
    match lines {
        Some(lines) if is_v1 && !lines.is_empty() => lines
            .iter()
            .enumerate()
            .map(|(index, line)| PublishedLine {
                index,
                bbox: normalized_box(line.get("bbox")),
                words: curator_line_words(line),
            })
            .collect(),
        _ => synthesised(text).unwrap_or_default(),
    }
}

/// The OCR layer's lines. Confidence is dropped: the overlay does not use it.
fn ocr_lines(layer: &Value) -> Vec<PublishedLine> {
    let Some(lines) = layer.get("lines").and_then(Value::as_array) else {
        return Vec::new();
    };
    lines
        .iter()
        .enumerate()
        .map(|(index, line)| PublishedLine {
            index,
            bbox: normalized_box(line.get("bbox")),
            words: line
                .get("words")
                .and_then(Value::as_array)
                .map(|words| {
                    words
                        .iter()
                        .map(|word| PublishedWord {
                            text: word
                                .get("text")
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .to_string(),
                            bbox: normalized_box(word.get("bbox")),
                        })
                        .collect()
                })
                .unwrap_or_default(),
        })
        .collect()
}

/// Null-box lines from a string, reusing the M2c editor's synthesis so the panel, copy, and
/// search all see the same paragraph-break shape.
/// Null-box lines from a string; None when the text is too large to expand safely.
fn synthesised(text: &str) -> Option<Vec<PublishedLine>> {
    // Below the byte cap but far too large to expand safely: the caller keeps the text
    // (the overlay's fallback block shows it) and gives up the line data.
    let lines = synthesised_lines_within(text)?;
    Some(
        lines
            .into_iter()
            .enumerate()
            .map(|(index, line)| PublishedLine {
                index,
                bbox: None,
                words: line
                    .words
                    .into_iter()
                    .map(|word| PublishedWord {
                        text: word.text,
                        bbox: None,
                    })
                    .collect(),
            })
            .collect(),
    )
}

/// Whether any line carries a non-blank word.
fn has_words(lines: &[PublishedLine]) -> bool {
    lines
        .iter()
        .any(|line| line.words.iter().any(|word| !word.text.trim().is_empty()))
}

/// Whether the ordered words equal the stored text, ignoring only whitespace runs.
fn words_match_text(text: &str, lines: &[PublishedLine]) -> bool {
    let mut stored = text.split_whitespace();
    for word in lines.iter().flat_map(|line| &line.words) {
        for token in word.text.split_whitespace() {
            if stored.next() != Some(token) {
                return false;
            }
        }
    }
    stored.next().is_none()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ocr::store::published_text;
    use serde_json::json;

    fn page_of(layers: Value) -> Value {
        json!({ "schema": 1, "layers": layers })
    }

    fn words(line: &PublishedLine) -> Vec<&str> {
        line.words.iter().map(|word| word.text.as_str()).collect()
    }

    fn all_words(layer: &PublishedLayer) -> Vec<&str> {
        layer
            .lines
            .iter()
            .flat_map(|line| line.words.iter())
            .map(|word| word.text.as_str())
            .collect()
    }

    #[test]
    fn the_two_resolvers_agree_on_every_layer_combination() {
        let sources = [
            (
                "curator",
                json!({ "text": "cur" }),
                PublishedSource::Curator,
                "cur",
            ),
            ("ocr", json!({ "text": "ocr" }), PublishedSource::Ocr, "ocr"),
            ("pdf", json!({ "text": "pdf" }), PublishedSource::Pdf, "pdf"),
        ];
        for mask in 0..8 {
            let mut layers = serde_json::Map::new();
            for (bit, (name, layer, _, _)) in sources.iter().enumerate() {
                if mask & (1 << bit) != 0 {
                    layers.insert((*name).into(), layer.clone());
                }
            }
            let page = page_of(Value::Object(layers));
            let text = published_text(&page);
            let resolved = published_layer(&page);
            assert_eq!(
                text,
                resolved.as_ref().map(|layer| layer.text.as_str()),
                "mask {mask}"
            );
            let winner = (0..3).find(|bit| mask & (1 << bit) != 0);
            assert_eq!(text, winner.map(|bit| sources[bit].3), "mask {mask}");
            match (winner, resolved) {
                (Some(bit), Some(layer)) => assert_eq!(layer.source, sources[bit].2),
                (None, None) => {}
                other => panic!("mask {mask}: winner and layer disagree: {other:?}"),
            }
        }
    }

    #[test]
    fn an_enormous_text_keeps_its_text_but_not_its_lines() {
        // Below the 64 MB read cap, but far past what is safe to expand line by line.
        let text = "\n".repeat(500_001);
        let page = page_of(json!({ "pdf": { "text": text } }));
        let layer = published_layer(&page).expect("a pdf layer publishes");
        assert_eq!(layer.source, PublishedSource::Pdf);
        assert_eq!(layer.text.len(), 500_001);
        assert!(layer.lines.is_empty());
        assert!(layer.lines_limited);
    }

    #[test]
    fn a_metadata_only_curator_layer_does_not_win() {
        let page = page_of(json!({
            "curator": { "format": "curator-v1", "updatedAt": "2026-12-20T00:00:00Z", "reviewed": true },
            "ocr": { "text": "ocr text" }
        }));
        assert_eq!(published_text(&page), Some("ocr text"));
        let layer = published_layer(&page).unwrap();
        assert_eq!(layer.source, PublishedSource::Ocr);
        assert_eq!(layer.text, "ocr text");
        assert!(published_layer(&page_of(json!({ "curator": { "reviewed": true } }))).is_none());
        assert_eq!(
            published_text(&page_of(json!({ "curator": { "reviewed": true } }))),
            None
        );
    }

    #[test]
    fn curator_v1_lines_keep_positions_boxes_and_wordless_text() {
        let page = page_of(json!({
            "curator": {
                "format": "curator-v1",
                "updatedAt": "2026-12-20T00:00:00Z",
                "text": "one two\nbreak\n",
                "lines": [
                    { "text": "one two", "bbox": [0.1, 0.1, 0.5, 0.1], "words": [
                        { "text": "one", "bbox": [0.1, 0.1, 0.2, 0.1] },
                        { "text": "two", "bbox": [0.4, 0.1, 0.2, 0.1] }
                    ] },
                    { "text": "break", "bbox": null, "words": [] },
                    { "text": "", "bbox": null, "words": [] }
                ]
            }
        }));
        let layer = published_layer(&page).unwrap();
        assert_eq!(layer.source, PublishedSource::Curator);
        assert_eq!(layer.text, "one two\nbreak\n");
        assert_eq!(
            layer
                .lines
                .iter()
                .map(|line| line.index)
                .collect::<Vec<_>>(),
            [0, 1, 2]
        );
        assert_eq!(layer.lines[0].bbox, Some([0.1, 0.1, 0.5, 0.1]));
        assert_eq!(words(&layer.lines[0]), ["one", "two"]);
        assert_eq!(layer.lines[0].words[1].bbox, Some([0.4, 0.1, 0.2, 0.1]));
        assert_eq!(
            words(&layer.lines[1]),
            ["break"],
            "a wordless line keeps its text searchable"
        );
        assert_eq!(layer.lines[1].words[0].bbox, None);
        assert!(layer.lines[2].words.is_empty());
    }

    #[test]
    fn unusable_boxes_read_as_null_without_dropping_positions() {
        let page = page_of(json!({
            "curator": {
                "format": "curator-v1",
                "updatedAt": "2026-12-20T00:00:00Z",
                "text": "a b c",
                "lines": [
                    { "text": "a", "bbox": [1.2, 0.0, 0.1, 0.1], "words": [{ "text": "a", "bbox": [-0.1, 0.0, 0.1, 0.1] }] },
                    { "text": "b", "bbox": [0.0, 0.0, 1.0], "words": [{ "text": "b", "bbox": [0.0, 0.0, 1.0, 1.0] }] },
                    { "text": "c", "bbox": [0.8, 0.0, 0.3, 0.1], "words": [{ "text": "c", "bbox": [0.0, 0.0, 0.0, 0.1] }] }
                ]
            }
        }));
        let layer = published_layer(&page).unwrap();
        assert_eq!(layer.lines.len(), 3, "every line keeps its position");
        assert_eq!(layer.lines[0].bbox, None);
        assert_eq!(layer.lines[0].words[0].bbox, None);
        assert_eq!(layer.lines[1].bbox, None, "a three-number box is not a box");
        assert_eq!(layer.lines[1].words[0].bbox, Some([0.0, 0.0, 1.0, 1.0]));
        assert_eq!(
            layer.lines[2].bbox, None,
            "a box extending off-page is invalid"
        );
        assert_eq!(layer.lines[2].words[0].bbox, None, "zero width is unusable");
    }

    #[test]
    fn legacy_curator_text_synthesises_null_box_lines() {
        let page = page_of(json!({ "curator": { "text": "Old text\n\nNext", "lines": 5 } }));
        let layer = published_layer(&page).unwrap();
        assert_eq!(layer.source, PublishedSource::Curator);
        assert_eq!(layer.lines.len(), 3);
        assert_eq!(words(&layer.lines[0]), ["Old", "text"]);
        assert!(layer.lines[0].bbox.is_none());
        // A blank line is the schema's paragraph-break shape: no words, no box.
        assert!(layer.lines[1].words.is_empty());
        assert!(layer.lines[1].bbox.is_none());
        assert_eq!(words(&layer.lines[2]), ["Next"]);
        assert!(layer
            .lines
            .iter()
            .flat_map(|line| &line.words)
            .all(|word| word.bbox.is_none()));
    }

    #[test]
    fn curator_v1_with_text_but_no_lines_synthesises_from_text() {
        let page = page_of(json!({
            "curator": { "format": "curator-v1", "updatedAt": "2026-12-20T00:00:00Z", "text": "a b" }
        }));
        let layer = published_layer(&page).unwrap();
        assert_eq!(words(&layer.lines[0]), ["a", "b"]);
        assert!(layer.lines[0].words.iter().all(|word| word.bbox.is_none()));
    }

    #[test]
    fn pdf_text_synthesises_lines_and_words() {
        let page = page_of(json!({ "pdf": { "text": "one two\n\nthree" } }));
        let layer = published_layer(&page).unwrap();
        assert_eq!(layer.source, PublishedSource::Pdf);
        assert_eq!(
            layer
                .lines
                .iter()
                .map(|line| line.index)
                .collect::<Vec<_>>(),
            [0, 1, 2]
        );
        assert_eq!(words(&layer.lines[0]), ["one", "two"]);
        assert!(layer.lines[1].words.is_empty());
        assert_eq!(words(&layer.lines[2]), ["three"]);
        assert!(layer.lines.iter().all(|line| line.bbox.is_none()));
        assert!(layer
            .lines
            .iter()
            .flat_map(|line| &line.words)
            .all(|word| word.bbox.is_none()));
    }

    #[test]
    fn ocr_lines_keep_boxes_and_confidence_is_dropped() {
        let page = page_of(json!({ "ocr": {
            "text": "one two",
            "lines": [{ "bbox": [0.0, 0.1, 1.0, 0.1], "words": [
                { "text": "one", "bbox": [0.0, 0.1, 0.4, 0.1], "conf": 0.9 },
                { "text": "two", "bbox": [0.5, 0.1, 0.4, 0.1], "conf": 0.8 }
            ] }]
        } }));
        let layer = published_layer(&page).unwrap();
        assert_eq!(layer.source, PublishedSource::Ocr);
        assert_eq!(layer.lines[0].bbox, Some([0.0, 0.1, 1.0, 0.1]));
        assert_eq!(
            layer.lines[0].words[0],
            PublishedWord {
                text: "one".into(),
                bbox: Some([0.0, 0.1, 0.4, 0.1])
            }
        );
    }

    #[test]
    fn ocr_with_text_but_no_lines_synthesises() {
        let page = page_of(json!({ "ocr": { "text": "solo", "lines": [] } }));
        let layer = published_layer(&page).unwrap();
        assert_eq!(layer.source, PublishedSource::Ocr);
        assert_eq!(words(&layer.lines[0]), ["solo"]);
        assert!(layer.lines[0].words[0].bbox.is_none());
    }

    #[test]
    fn text_that_disagrees_with_the_words_wins_with_null_boxes() {
        let page = page_of(json!({ "ocr": {
            "text": "cat dog",
            "lines": [{ "bbox": [0.1, 0.1, 0.2, 0.1], "words": [
                { "text": "cat", "bbox": [0.1, 0.1, 0.2, 0.1], "conf": 1.0 }
            ] }]
        } }));
        let layer = published_layer(&page).unwrap();
        assert_eq!(layer.text, "cat dog");
        assert_eq!(
            all_words(&layer),
            ["cat", "dog"],
            "both terms stay searchable and selectable"
        );
        assert!(layer.lines.iter().all(|line| line.bbox.is_none()));
        assert!(
            layer
                .lines
                .iter()
                .flat_map(|line| &line.words)
                .all(|word| word.bbox.is_none()),
            "no marks on unreliable geometry"
        );
    }

    #[test]
    fn whitespace_differences_alone_keep_the_stored_boxes() {
        let page = page_of(json!({ "ocr": {
            "text": " one\n\n two ",
            "lines": [{ "bbox": [0.0, 0.0, 1.0, 0.1], "words": [
                { "text": "one", "bbox": [0.0, 0.0, 0.4, 0.1], "conf": 1.0 },
                { "text": "two", "bbox": [0.5, 0.0, 0.4, 0.1], "conf": 1.0 }
            ] }]
        } }));
        let layer = published_layer(&page).unwrap();
        assert_eq!(layer.lines[0].bbox, Some([0.0, 0.0, 1.0, 0.1]));
        assert_eq!(layer.lines[0].words[1].bbox, Some([0.5, 0.0, 0.4, 0.1]));
    }

    #[test]
    fn empty_text_keeps_lines_and_still_reports_the_winning_source() {
        let page = page_of(json!({ "curator": {
            "format": "curator-v1",
            "updatedAt": "2026-12-20T00:00:00Z",
            "text": "",
            "lines": [{ "text": "kept", "bbox": [0.1, 0.2, 0.3, 0.1], "words": [
                { "text": "kept", "bbox": [0.1, 0.2, 0.3, 0.1] }
            ] }]
        } }));
        let layer = published_layer(&page).unwrap();
        assert_eq!(layer.source, PublishedSource::Curator);
        assert_eq!(layer.text, "");
        assert_eq!(
            layer.lines[0].words[0].bbox,
            Some([0.1, 0.2, 0.3, 0.1]),
            "lines win over empty text"
        );

        // A blank plate has neither text nor lines, but its source still mirrors the winner.
        let plate = page_of(json!({ "ocr": { "text": "", "lines": [] } }));
        assert_eq!(published_text(&plate), Some(""));
        let layer = published_layer(&plate).unwrap();
        assert_eq!(layer.source, PublishedSource::Ocr);
        assert_eq!(layer.text, "");
        assert!(layer.lines.is_empty());
    }

    #[test]
    fn whitespace_only_text_has_no_words() {
        let page = page_of(json!({ "pdf": { "text": "  \n " } }));
        let layer = published_layer(&page).unwrap();
        assert_eq!(layer.text, "  \n ");
        assert_eq!(layer.lines.len(), 2);
        assert!(
            layer.lines.iter().all(|line| line.words.is_empty()),
            "blank lines are paragraph breaks"
        );

        // Whitespace-only text is nonempty, so it stays authoritative over words that disagree.
        let page = page_of(
            json!({ "ocr": { "text": "  ", "lines": [{ "bbox": [0.0, 0.0, 1.0, 1.0], "words": [
            { "text": "x", "bbox": [0.0, 0.0, 1.0, 1.0], "conf": 1.0 }
        ] }] } }),
        );
        let layer = published_layer(&page).unwrap();
        assert!(layer.lines.iter().all(|line| line.words.is_empty()));
    }

    #[test]
    fn published_source_serialises_as_the_wire_values() {
        let value = |source| serde_json::to_value(source).unwrap();
        assert_eq!(value(PublishedSource::Curator), json!("curator"));
        assert_eq!(value(PublishedSource::Ocr), json!("ocr"));
        assert_eq!(value(PublishedSource::Pdf), json!("pdf"));
    }
}
