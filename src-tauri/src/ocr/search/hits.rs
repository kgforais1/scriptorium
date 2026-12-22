//! Matching, marks, and snippets over one page's normalized entry.
//!
//! An entry keeps the normalized haystack and one compact record per word: its char range
//! in the haystack, its char range in the stored text when alignment finds one, and its
//! `(line, word)` position. Boxes are not kept; hit marks resolve through `text_layer`.
//! Snippets are sliced from the stored text or the re-joined line text, never from the
//! normalized haystack, except the documented degraded case.

use super::normalize::{self, NO_WORD};
use super::SearchMark;
use crate::ocr::published::{PublishedLayer, PublishedSource};
use std::collections::{BTreeMap, HashMap};

/// Chars of context on each side of a snippet.
pub(crate) const SNIPPET_CONTEXT: usize = 48;

/// Why a page entry could not be built.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BuildError {
    /// The page does not fit the remaining per-book budget.
    OverBudget,
}

/// One word of a page entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WordRecord {
    /// First char in the normalized haystack.
    pub norm_start: u32,
    /// One past the last char in the normalized haystack.
    pub norm_end: u32,
    /// First char in the stored text, or [`NO_WORD`] when unaligned.
    pub stored_start: u32,
    /// One past the last char in the stored text, or [`NO_WORD`] when unaligned.
    pub stored_end: u32,
    /// Original line index.
    pub line: u32,
    /// Word index within the line.
    pub word: u32,
}

impl WordRecord {
    /// The stored-text range, when the word is aligned.
    pub fn stored(&self) -> Option<(u32, u32)> {
        (self.stored_start != NO_WORD).then_some((self.stored_start, self.stored_end))
    }
}

/// One page's searchable text.
#[derive(Debug)]
pub(crate) struct PageEntry {
    /// The layer the text came from.
    pub source: PublishedSource,
    /// `page:<sha256>` of the bytes this entry was built from.
    pub revision: String,
    /// The normalized search text.
    pub haystack: String,
    /// One record per non-empty word, in reading order.
    pub words: Vec<WordRecord>,
    /// Chars in `haystack`.
    pub chars: usize,
}

impl PageEntry {
    /// Build an entry from the published layer, aborting once either budget axis would
    /// exceed its remaining allowance.
    pub(crate) fn build(
        layer: &PublishedLayer,
        revision: String,
        remaining_chars: usize,
        remaining_records: usize,
    ) -> Result<Self, BuildError> {
        let lines: Vec<Vec<&str>> = layer
            .lines
            .iter()
            .map(|line| line.words.iter().map(|word| word.text.as_str()).collect())
            .collect();
        let assembled =
            normalize::assemble_with_limit(&lines, Some(remaining_chars), Some(remaining_records))
                .ok_or(BuildError::OverBudget)?;
        let stored = align_words(&layer.text, &layer.lines);
        let mut words = Vec::new();
        let mut flat = 0usize;
        for (line_index, line) in layer.lines.iter().enumerate() {
            for word_index in 0..line.words.len() {
                if let Some((norm_start, norm_end)) = assembled.ranges[flat] {
                    if words.len() >= remaining_records {
                        return Err(BuildError::OverBudget);
                    }
                    let (stored_start, stored_end) = stored[flat].unwrap_or((NO_WORD, NO_WORD));
                    words.push(WordRecord {
                        norm_start,
                        norm_end,
                        stored_start,
                        stored_end,
                        line: line_index as u32,
                        word: word_index as u32,
                    });
                }
                flat += 1;
            }
        }
        Ok(Self {
            source: layer.source,
            revision,
            haystack: assembled.text,
            words,
            chars: assembled.chars,
        })
    }

    /// Every match of the normalized `query`, as char ranges in the haystack.
    ///
    /// Byte offsets become char offsets in one interleaved pass over the haystack.
    pub(crate) fn match_ranges<'a>(
        &'a self,
        query: &'a str,
    ) -> impl Iterator<Item = (u32, u32)> + 'a {
        let query_chars = query.chars().count() as u32;
        let mut chars = 0u32;
        let mut cursor = 0usize;
        self.haystack.match_indices(query).map(move |(byte, _)| {
            let start = chars + self.haystack[cursor..byte].chars().count() as u32;
            chars = start + query_chars;
            cursor = byte + query.len();
            (start, chars)
        })
    }

    #[cfg(test)]
    fn matches(&self, query: &str) -> Vec<(u32, u32)> {
        self.match_ranges(query).collect()
    }

    /// One mark per line the match touches, with inclusive word indices.
    pub(crate) fn marks(&self, start: u32, end: u32) -> Vec<SearchMark> {
        let first = self.words.partition_point(|word| word.norm_end <= start);
        let last = self.words.partition_point(|word| word.norm_start < end);
        let mut marks: Vec<SearchMark> = Vec::new();
        for word in &self.words[first..last] {
            match marks.last_mut() {
                Some(mark) if mark.line == word.line as usize => {
                    mark.word_end = word.word as usize;
                }
                _ => marks.push(SearchMark {
                    line: word.line as usize,
                    word_start: word.word as usize,
                    word_end: word.word as usize,
                }),
            }
        }
        marks
    }

    /// The `before`/`matched`/`after` snippet for a match, from stored text or re-joined
    /// line text when available, else the documented degraded form.
    pub(crate) fn snippet(
        &self,
        query: &str,
        start: u32,
        end: u32,
        texts: Option<&PageTexts>,
    ) -> (String, String, String) {
        if let Some(texts) = texts {
            if let Some(found) = self.stored_snippet(query, start, end, &texts.stored) {
                return found;
            }
            if let Some(found) = self.joined_snippet(query, start, end, texts) {
                return found;
            }
        }
        (
            String::new(),
            char_range(&self.haystack, start, end).to_string(),
            String::new(),
        )
    }

    /// Locate the match in the stored-text span of its overlapped words.
    ///
    /// The span is re-normalized with a temporary origin map; the query must sit at the
    /// projected offset and every matched char must map inside its word's stored range.
    fn stored_snippet(
        &self,
        query: &str,
        start: u32,
        end: u32,
        stored: &str,
    ) -> Option<(String, String, String)> {
        let first = self.words.partition_point(|word| word.norm_end <= start);
        let last = self
            .words
            .partition_point(|word| word.norm_start < end)
            .checked_sub(1)?;
        if first > last {
            return None;
        }
        let mut span_start = u32::MAX;
        let mut span_end = 0u32;
        for word in &self.words[first..=last] {
            let (word_start, word_end) = word.stored()?;
            span_start = span_start.min(word_start);
            span_end = span_end.max(word_end);
        }
        let atoms = stored
            .chars()
            .enumerate()
            .skip(span_start as usize)
            .take((span_end - span_start) as usize)
            .map(|(offset, ch)| {
                let absolute = offset as u32;
                (ch, self.word_at(absolute, first, last), absolute)
            });
        let mapped = normalize::mapped(atoms);
        let projected = (start - self.words[first].norm_start) as usize;
        let at = char_offset(&mapped.text, projected as u32);
        if !mapped.text[at..].starts_with(query) {
            return None;
        }
        let query_chars = query.chars().count();
        for q in projected..projected + query_chars {
            let absolute = start + (q - projected) as u32;
            let word = self.words.partition_point(|word| word.norm_end <= absolute);
            let expected = self
                .words
                .get(word)
                .filter(|record| record.norm_start <= absolute)
                .map_or(NO_WORD, |_| word as u32);
            if *mapped.word.get(q)? != expected {
                return None;
            }
        }
        let origin_start = mapped.origin[projected];
        let origin_end = mapped.origin_end[projected + query_chars - 1];
        Some(context(stored, origin_start, origin_end))
    }

    /// The word at stored char `absolute`, searched only within the overlapped words.
    fn word_at(&self, absolute: u32, first: usize, last: usize) -> u32 {
        let slice = &self.words[first..=last];
        let position = slice.partition_point(|word| word.stored_start <= absolute);
        let Some(word) = position.checked_sub(1).map(|i| &slice[i]) else {
            return NO_WORD;
        };
        if absolute < word.stored_end {
            (first + position - 1) as u32
        } else {
            NO_WORD
        }
    }

    /// Locate the match in the re-joined line text.
    ///
    /// The joined text is the same words and separators as the haystack, so the match's
    /// haystack char offset is the projected offset here too.
    fn joined_snippet(
        &self,
        query: &str,
        start: u32,
        _end: u32,
        texts: &PageTexts,
    ) -> Option<(String, String, String)> {
        let mapped = texts.joined_mapped();
        let at = char_offset(&mapped.text, start);
        if !mapped.text[at..].starts_with(query) {
            return None;
        }
        let query_chars = query.chars().count();
        let origin_start = *mapped.origin.get(start as usize)?;
        let origin_end = *mapped.origin_end.get(start as usize + query_chars - 1)?;
        Some(context(&texts.joined, origin_start, origin_end))
    }
}

/// The texts a page's snippets may be sliced from, cached per `(page, revision)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PageTexts {
    /// The published string verbatim.
    pub stored: String,
    /// The layer's words re-joined: words by spaces, lines by newlines.
    pub joined: String,
}

impl PageTexts {
    /// Build the snippet texts from a published layer.
    pub(crate) fn of(layer: &PublishedLayer) -> Self {
        let mut joined = String::new();
        for (line_index, line) in layer.lines.iter().enumerate() {
            if line_index > 0 {
                joined.push('\n');
            }
            for (word_index, word) in line.words.iter().enumerate() {
                if word_index > 0 {
                    joined.push(' ');
                }
                joined.push_str(&word.text);
            }
        }
        Self {
            stored: layer.text.clone(),
            joined,
        }
    }

    /// Bytes this entry charges to the snippet cache.
    pub(crate) fn bytes(&self) -> usize {
        self.stored.len() + self.joined.len()
    }

    /// The joined text with per-char origin offsets, built for one lookup.
    fn joined_mapped(&self) -> normalize::Mapped {
        normalize::mapped(
            self.joined
                .chars()
                .enumerate()
                .map(|(index, ch)| (ch, NO_WORD, index as u32)),
        )
    }
}

/// Align each word with its char range in the stored text, ignoring whitespace runs.
///
/// Words whose tokens cannot be found in order are left unaligned; the snippet then falls
/// back to the re-joined line text.
fn align_words(
    text: &str,
    lines: &[crate::ocr::published::PublishedLine],
) -> Vec<Option<(u32, u32)>> {
    let mut rest = text;
    let mut cursor = 0u32;
    let mut out = Vec::new();
    for line in lines {
        for word in &line.words {
            let mut start = None;
            let mut end = None;
            let mut aligned = true;
            for token in word.text.split_whitespace() {
                let trimmed = rest.trim_start_matches(char::is_whitespace);
                cursor += rest[..rest.len() - trimmed.len()].chars().count() as u32;
                rest = trimmed;
                let Some(after) = rest.strip_prefix(token) else {
                    aligned = false;
                    break;
                };
                start.get_or_insert(cursor);
                cursor += token.chars().count() as u32;
                rest = after;
                end = Some(cursor);
            }
            out.push(match (aligned, start, end) {
                (true, Some(start), Some(end)) => Some((start, end)),
                _ => None,
            });
        }
    }
    out
}

/// The `before`/`matched`/`after` triple around a char range of `text`.
fn context(text: &str, start: u32, end: u32) -> (String, String, String) {
    let before_start = start.saturating_sub(SNIPPET_CONTEXT as u32);
    let after_end = end.saturating_add(SNIPPET_CONTEXT as u32);
    (
        char_range(text, before_start, start).to_string(),
        char_range(text, start, end).to_string(),
        char_range(text, end, after_end).to_string(),
    )
}

/// The char range `start..end` of `text`.
fn char_range(text: &str, start: u32, end: u32) -> &str {
    let from = char_offset(text, start);
    let to = char_offset(text, end).max(from);
    &text[from..to]
}

/// The byte offset of char `index`, or the text length past the end.
fn char_offset(text: &str, index: u32) -> usize {
    text.char_indices()
        .nth(index as usize)
        .map_or(text.len(), |(byte, _)| byte)
}

/// A true LRU of snippet texts, byte-capped.
#[derive(Debug, Default)]
pub(crate) struct SnippetCache {
    cap: usize,
    bytes: usize,
    tick: u64,
    order: BTreeMap<u64, (usize, String)>,
    items: HashMap<(usize, String), (u64, PageTexts)>,
}

impl SnippetCache {
    /// A cache holding at most `cap` bytes.
    pub(crate) fn with_cap(cap: usize) -> Self {
        Self {
            cap,
            ..Self::default()
        }
    }

    /// Fetch `key`, marking it most recently used.
    pub(crate) fn get(&mut self, key: &(usize, String)) -> Option<&PageTexts> {
        let tick = self.next_tick();
        let (old, _) = self.items.get_mut(key)?;
        self.order.remove(old);
        self.order.insert(tick, key.clone());
        let entry = self.items.get_mut(key)?;
        entry.0 = tick;
        Some(&entry.1)
    }

    /// Insert `texts` for `key`, evicting least recently used entries over the cap.
    ///
    /// An entry larger than the whole cap is not cached.
    pub(crate) fn insert(&mut self, key: (usize, String), texts: PageTexts) {
        let size = texts.bytes();
        if size > self.cap {
            return;
        }
        let tick = self.next_tick();
        if let Some((old, previous)) = self.items.remove(&key) {
            self.order.remove(&old);
            self.bytes -= previous.bytes();
        }
        self.bytes += size;
        self.order.insert(tick, key.clone());
        self.items.insert(key, (tick, texts));
        while self.bytes > self.cap {
            let Some((_, evicted)) = self.order.pop_first() else {
                break;
            };
            if let Some((_, texts)) = self.items.remove(&evicted) {
                self.bytes -= texts.bytes();
            }
        }
    }

    /// Bytes currently held.
    #[cfg(test)]
    pub(crate) fn bytes(&self) -> usize {
        self.bytes
    }

    /// Entries currently held.
    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.items.len()
    }

    /// Drop every entry.
    pub(crate) fn clear(&mut self) {
        self.items.clear();
        self.order.clear();
        self.bytes = 0;
    }

    /// Take the next recency number.
    fn next_tick(&mut self) -> u64 {
        self.tick += 1;
        self.tick
    }
}

#[cfg(test)]
#[path = "hits_tests.rs"]
mod tests;
