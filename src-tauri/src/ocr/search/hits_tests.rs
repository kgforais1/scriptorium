//! Focused tests for page entries, marks, snippets, and the snippet LRU.

use super::*;
use crate::ocr::published::{PublishedLine, PublishedWord};

fn word(text: &str) -> PublishedWord {
    PublishedWord {
        text: text.into(),
        bbox: None,
    }
}

fn line(index: usize, words: &[&str]) -> PublishedLine {
    PublishedLine {
        index,
        bbox: None,
        words: words.iter().map(|text| word(text)).collect(),
    }
}

fn layer(text: &str, lines: Vec<PublishedLine>) -> PublishedLayer {
    PublishedLayer {
        source: PublishedSource::Curator,
        text: text.into(),
        lines,
        lines_limited: false,
    }
}

fn entry(text: &str, lines: Vec<PublishedLine>) -> PageEntry {
    PageEntry::build(
        &layer(text, lines),
        "page:test".into(),
        usize::MAX,
        usize::MAX,
    )
    .unwrap()
}

fn texts(layer: &PublishedLayer) -> PageTexts {
    PageTexts::of(layer)
}

#[test]
fn an_intra_word_match_yields_the_exact_matched_substring() {
    let layer = layer("hello world", vec![line(0, &["hello", "world"])]);
    let entry = PageEntry::build(&layer, "page:test".into(), usize::MAX, usize::MAX).unwrap();
    let matches = entry.matches("ell");
    assert_eq!(matches, [(1, 4)]);
    let (before, matched, after) = entry.snippet("ell", 1, 4, Some(&texts(&layer)));
    assert_eq!(matched, "ell", "not the whole word");
    assert_eq!(before, "h");
    assert_eq!(after, "o world");
}

#[test]
fn a_hit_across_lines_emits_one_mark_per_touched_line() {
    let entry = entry("alpha beta", vec![line(0, &["alpha"]), line(1, &["beta"])]);
    let matches = entry.matches("alpha beta");
    assert_eq!(matches.len(), 1);
    let marks = entry.marks(matches[0].0, matches[0].1);
    assert_eq!(
        marks,
        [
            SearchMark {
                line: 0,
                word_start: 0,
                word_end: 0
            },
            SearchMark {
                line: 1,
                word_start: 0,
                word_end: 0
            },
        ]
    );
}

#[test]
fn a_stored_span_hit_preserves_the_original_hyphen_and_newline() {
    let layer = layer(
        "exam-\nple rest",
        vec![line(0, &["exam-"]), line(1, &["ple", "rest"])],
    );
    let entry = PageEntry::build(&layer, "page:test".into(), usize::MAX, usize::MAX).unwrap();
    let matches = entry.matches("example");
    assert_eq!(matches, [(0, 7)]);
    let (before, matched, after) = entry.snippet("example", 0, 7, Some(&texts(&layer)));
    assert_eq!(matched, "exam-\nple");
    assert_eq!(before, "");
    assert_eq!(after, " rest");
}

#[test]
fn an_unaligned_word_falls_back_to_the_joined_line_text() {
    // Empty stored text: no word can align, so the reread path supplies the snippet.
    let layer = layer("", vec![line(0, &["cat"])]);
    let entry = PageEntry::build(&layer, "page:test".into(), usize::MAX, usize::MAX).unwrap();
    let matches = entry.matches("cat");
    let (_, matched, _) = entry.snippet("cat", matches[0].0, matches[0].1, Some(&texts(&layer)));
    assert_eq!(matched, "cat");
}

#[test]
fn a_hit_mixing_aligned_and_unaligned_words_uses_the_reread_path() {
    // `cat` aligns; `dog` does not (the stored text stops after `cat`).
    let layer = layer("cat", vec![line(0, &["cat"]), line(1, &["dog"])]);
    let entry = PageEntry::build(&layer, "page:test".into(), usize::MAX, usize::MAX).unwrap();
    let matches = entry.matches("cat dog");
    assert_eq!(matches.len(), 1);
    let (_, matched, _) =
        entry.snippet("cat dog", matches[0].0, matches[0].1, Some(&texts(&layer)));
    assert_eq!(matched, "cat\ndog", "sliced from the re-joined line text");
}

#[test]
fn an_ambiguous_stored_alignment_is_rejected() {
    // `a` aligns to the first token; `ab` cannot align in order, so the hit rereads.
    let layer = layer("a a zz ab", vec![line(0, &["a"]), line(1, &["ab"])]);
    let entry = PageEntry::build(&layer, "page:test".into(), usize::MAX, usize::MAX).unwrap();
    let matches = entry.matches("a a");
    assert_eq!(matches.len(), 1);
    let (_, matched, _) = entry.snippet("a a", matches[0].0, matches[0].1, Some(&texts(&layer)));
    assert_eq!(
        matched, "a\na",
        "the joined text, not a guessed stored span"
    );
}

#[test]
fn without_snippet_texts_the_hit_degrades_to_the_haystack() {
    let entry = entry("Straße", vec![line(0, &["Straße"])]);
    let matches = entry.matches("strasse");
    let (before, matched, after) = entry.snippet("strasse", matches[0].0, matches[0].1, None);
    assert_eq!(before, "");
    assert_eq!(matched, "strasse", "normalized casing in the degraded case");
    assert_eq!(after, "");
}

#[test]
fn the_snippet_lru_evicts_at_the_cap_and_promotes_re_accessed_entries() {
    let make = |text: &str| PageTexts {
        stored: text.into(),
        joined: text.into(),
    };
    let mut cache = SnippetCache::with_cap(12);
    cache.insert((0, "a".into()), make("abc"));
    cache.insert((1, "b".into()), make("def"));
    assert_eq!(cache.len(), 2);
    assert_eq!(cache.bytes(), 12);
    // Touch the first entry so the second is now least recently used.
    assert!(cache.get(&(0, "a".into())).is_some());
    cache.insert((2, "c".into()), make("ghi"));
    assert_eq!(cache.len(), 2);
    assert!(cache.get(&(1, "b".into())).is_none(), "evicted");
    assert!(cache.get(&(0, "a".into())).is_some(), "promoted");
    assert!(cache.get(&(2, "c".into())).is_some());
    // An entry larger than the cap is not cached.
    cache.insert((3, "d".into()), make("0123456789abc"));
    assert!(cache.get(&(3, "d".into())).is_none());
}

#[test]
fn a_folded_match_keeps_every_scalar_of_its_original_cluster() {
    for (source, query) in [("e\u{301}", "é"), ("\u{1100}\u{1161}", "가")] {
        let layer = layer(source, vec![line(0, &[source])]);
        let entry = PageEntry::build(&layer, "page:test".into(), usize::MAX, usize::MAX).unwrap();
        assert_eq!(entry.matches(query), [(0, 1)]);
        assert_eq!(entry.snippet(query, 0, 1, Some(&texts(&layer))).1, source);
    }
}
