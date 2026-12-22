//! The per-book search index: scanning, stamps, budgets, and page entries.
//!
//! The index is in memory and per app session. It scans page files in order through the
//! capped reader, keeps one compact entry per page, and stops at a dual budget (normalized
//! chars and word records). `meta.json` is re-read only when its stat stamp changes, and
//! only its text-relevant fingerprint (page count plus ordered page file names) can force a
//! rebuild, so a progress-only rewrite does not move the book text revision.

use super::hits::{BuildError, PageEntry, PageTexts, SnippetCache};
use super::revision::{meta_fingerprint, read_meta_fingerprint, text_revision};
use super::slot::{PageSlot, PageState, ReadOutcome};
use super::stamp::Stamp;
use super::{SearchHit, SearchResponse, MAX_HITS};
use crate::library::load::{parse_meta, read_meta_text};
use crate::library::BookError;
use crate::ocr::published::published_layer;
use crate::ocr::store::{page_path, read_page_capped, CappedPage, CappedReadError, PageRead};
use std::path::Path;

/// Retained normalized chars per book.
pub(crate) const BOOK_CHAR_BUDGET: usize = 8_000_000;
/// Retained word records per book.
pub(crate) const BOOK_WORD_BUDGET: usize = 1_500_000;
/// Snippet cache bytes per book.
pub(crate) const SNIPPET_CACHE_BYTES: usize = 16 * 1024 * 1024;

/// Per-book limits, configurable in tests.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Limits {
    /// Normalized chars.
    pub chars: usize,
    /// Word records.
    pub records: usize,
    /// Snippet cache bytes.
    pub snippet_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            chars: BOOK_CHAR_BUDGET,
            records: BOOK_WORD_BUDGET,
            snippet_bytes: SNIPPET_CACHE_BYTES,
        }
    }
}

/// One book's index.
#[derive(Debug)]
pub(crate) struct BookIndex {
    limits: Limits,
    meta_stamp: Option<Stamp>,
    meta_fingerprint: Option<String>,
    /// The meta stamp and fingerprint an outside poll last read. Kept apart from the
    /// applied pair above so a poll can never hide a pending reset from `observe_meta`.
    poll_meta_stamp: Option<Stamp>,
    poll_meta_fingerprint: Option<String>,
    dir_stamp: Option<Stamp>,
    pages: Vec<PageSlot>,
    /// Last fully processed page.
    cutoff: Option<usize>,
    /// First excluded page when truncated.
    boundary: Option<usize>,
    truncated: bool,
    used_chars: usize,
    used_records: usize,
    snippets: SnippetCache,
    /// Recency rank in the book map.
    pub(super) last_used: u64,
    /// Page files read by the scan, for tests that assert the cache's work.
    #[cfg(test)]
    pub(super) reads: usize,
}

impl BookIndex {
    /// An empty index.
    pub(super) fn new(limits: Limits) -> Self {
        Self {
            limits,
            meta_stamp: None,
            meta_fingerprint: None,
            poll_meta_stamp: None,
            poll_meta_fingerprint: None,
            dir_stamp: None,
            pages: Vec::new(),
            cutoff: None,
            boundary: None,
            truncated: false,
            used_chars: 0,
            used_records: 0,
            snippets: SnippetCache::with_cap(limits.snippet_bytes),
            last_used: 0,
            #[cfg(test)]
            reads: 0,
        }
    }

    /// Bring the index up to date with the book on disk.
    pub(super) fn refresh(&mut self, root: &Path) -> Result<(), BookError> {
        self.observe_meta(root)?;
        let dir = Stamp::of(&root.join("ocr"));
        let missing = dir.is_missing();
        self.dir_stamp = Some(dir);
        if missing {
            self.clear_pages();
            return Ok(());
        }
        self.rescan(root);
        Ok(())
    }

    /// Re-read `meta.json` only when its stamp moved, resetting on a fingerprint change.
    fn observe_meta(&mut self, root: &Path) -> Result<(), BookError> {
        let path = root.join("meta.json");
        let stamp = Stamp::of(&path);
        if stamp.stable
            && self.meta_stamp.as_ref() == Some(&stamp)
            && self.meta_fingerprint.is_some()
        {
            return Ok(());
        }
        let text = read_meta_text(&path)?;
        let meta = parse_meta(&text)?;
        let fingerprint = meta_fingerprint(&meta);
        if self.meta_fingerprint.as_ref() != Some(&fingerprint)
            || self.pages.len() != meta.pages.len()
        {
            self.reset(meta.pages.len());
        }
        self.meta_fingerprint = Some(fingerprint);
        self.meta_stamp = Some(stamp);
        Ok(())
    }

    /// Drop every cached page but keep the page count.
    fn reset(&mut self, page_count: usize) {
        self.pages = (0..page_count).map(|_| PageSlot::unscanned()).collect();
        self.cutoff = None;
        self.boundary = None;
        self.truncated = false;
        self.used_chars = 0;
        self.used_records = 0;
        self.snippets.clear();
    }

    /// Drop cached pages without changing the page count (a missing `ocr/`).
    fn clear_pages(&mut self) {
        for slot in &mut self.pages {
            *slot = PageSlot::unscanned();
        }
        self.cutoff = None;
        self.boundary = None;
        self.truncated = false;
        self.used_chars = 0;
        self.used_records = 0;
        self.snippets.clear();
    }

    /// Pages fully processed in order.
    fn processed(&self) -> usize {
        self.cutoff.map_or(0, |cutoff| cutoff + 1)
    }

    /// The furthest page whose stamp can affect results.
    fn bound(&self) -> Option<usize> {
        self.boundary.or(self.cutoff)
    }

    /// Rescan from the earliest changed page within the indexed prefix plus boundary.
    ///
    /// Unchanged pages keep their cached entries; only changed pages (and the boundary, which
    /// may now fit) are read again. A page whose read fails is retried next query even with an
    /// unchanged stamp.
    fn rescan(&mut self, root: &Path) {
        let page_count = self.pages.len();
        if page_count == 0 {
            return;
        }
        let scan_end = self.bound().unwrap_or(page_count - 1).min(page_count - 1);
        let Some(start) = (0..=scan_end).find(|&page| self.changed(root, page)) else {
            return;
        };
        self.cutoff = start.checked_sub(1);
        (self.used_chars, self.used_records) = self.usage_before(start);
        let mut page = start;
        while page < page_count {
            let path = page_path(root, page, page_count);
            let stamp = Stamp::of(&path);
            let reusable = page <= scan_end
                && stamp.stable
                && !self.pages[page].failed
                && self.pages[page].stamp.as_ref() == Some(&stamp)
                && !matches!(
                    self.pages[page].state,
                    PageState::Unscanned | PageState::OverBudget | PageState::TooLarge
                );
            if reusable {
                if let PageState::Indexed(entry) = &self.pages[page].state {
                    if entry.chars > self.limits.chars.saturating_sub(self.used_chars)
                        || entry.words.len() > self.limits.records.saturating_sub(self.used_records)
                    {
                        self.truncate_at(page);
                        self.pages[page] = PageSlot::over_budget(stamp);
                        break;
                    }
                    self.used_chars += entry.chars;
                    self.used_records += entry.words.len();
                }
                self.cutoff = Some(page);
                page += 1;
                continue;
            }
            self.pages[page] = PageSlot::unscanned();
            #[cfg(test)]
            {
                self.reads += 1;
            }
            let outcome = self.read_into(page, &path, stamp);
            page += 1;
            if outcome == ReadOutcome::Boundary {
                break;
            }
        }
    }

    /// Whether a page needs its entry rebuilt.
    fn changed(&self, root: &Path, page: usize) -> bool {
        let stamp = Stamp::of(&page_path(root, page, self.pages.len()));
        let slot = &self.pages[page];
        !stamp.stable
            || slot.stamp.as_ref() != Some(&stamp)
            || slot.failed
            || matches!(slot.state, PageState::Unscanned)
    }

    /// The character and record usage of the prefix before `page`.
    fn usage_before(&self, page: usize) -> (usize, usize) {
        self.pages[..page]
            .iter()
            .fold((0, 0), |(chars, words), slot| match &slot.state {
                PageState::Indexed(entry) => (chars + entry.chars, words + entry.words.len()),
                _ => (chars, words),
            })
    }

    /// Forget slots from `start` on and reset usage to the retained prefix.
    fn drop_from(&mut self, start: usize) {
        for slot in &mut self.pages[start..] {
            *slot = PageSlot::unscanned();
        }
        (self.used_chars, self.used_records) = self.usage_before(start);
    }

    /// Read one page into its slot. Returns whether the scan must stop at it.
    fn read_into(&mut self, page: usize, path: &Path, stamp: Stamp) -> ReadOutcome {
        if self.boundary == Some(page) {
            self.boundary = None;
            self.truncated = false;
        }
        let (stamp, read) = match observed_read(path, stamp) {
            Ok(observed) => observed,
            Err(stamp) => {
                self.pages[page] = PageSlot::failed(stamp);
                self.cutoff = Some(page);
                return ReadOutcome::Continue;
            }
        };
        match read {
            Ok(CappedPage {
                page: PageRead::Missing,
                ..
            }) => {
                self.pages[page] = PageSlot::empty(stamp);
            }
            Ok(CappedPage {
                revision,
                page: PageRead::Valid(value),
            }) => {
                let Some(layer) = published_layer(&value) else {
                    self.pages[page] = PageSlot::empty(stamp);
                    self.cutoff = Some(page);
                    return ReadOutcome::Continue;
                };
                if layer.lines_limited {
                    // Too large to expand safely: the same outcome as a page over the read
                    // cap, so the response reports incomplete coverage instead of silence.
                    self.pages[page] = PageSlot::too_large(stamp);
                    self.boundary = Some(page);
                    self.truncated = true;
                    self.drop_from(page + 1);
                    return ReadOutcome::Boundary;
                }
                let chars = self.limits.chars.saturating_sub(self.used_chars);
                let records = self.limits.records.saturating_sub(self.used_records);
                match PageEntry::build(&layer, revision, chars, records) {
                    Ok(entry) => {
                        self.used_chars += entry.chars;
                        self.used_records += entry.words.len();
                        self.pages[page] = PageSlot::indexed(stamp, entry);
                    }
                    Err(BuildError::OverBudget) => {
                        self.pages[page] = PageSlot::over_budget(stamp);
                        self.boundary = Some(page);
                        self.truncated = true;
                        self.drop_from(page + 1);
                        return ReadOutcome::Boundary;
                    }
                }
            }
            Ok(CappedPage {
                page: PageRead::Invalid(_),
                ..
            }) => {
                self.pages[page] = PageSlot::invalid(stamp);
            }
            Err(CappedReadError::TooLarge) => {
                self.pages[page] = PageSlot::too_large(stamp);
                self.boundary = Some(page);
                self.truncated = true;
                self.drop_from(page + 1);
                return ReadOutcome::Boundary;
            }
            Err(CappedReadError::Invalid(_)) => {
                self.pages[page] = PageSlot::invalid(stamp);
            }
            Err(CappedReadError::Io(_)) => {
                self.pages[page] = PageSlot::failed(stamp);
            }
        }
        self.cutoff = Some(page);
        ReadOutcome::Continue
    }

    /// The book text revision from the observations this index has made.
    pub(super) fn revision(&self) -> String {
        let fingerprint = self.meta_fingerprint.as_deref().unwrap_or_default();
        let stamps = match &self.dir_stamp {
            Some(dir) if !dir.is_missing() => self.bound().map_or_else(Vec::new, |bound| {
                (0..=bound)
                    .map(|page| {
                        self.pages[page]
                            .stamp
                            .clone()
                            .unwrap_or_else(Stamp::unstable)
                    })
                    .collect()
            }),
            _ => Vec::new(),
        };
        text_revision(fingerprint, self.dir_stamp.as_ref(), stamps)
    }

    /// The revision as an outside poll sees it. Page stamps are always re-read (the poll
    /// exists to see them move), but a freshly read meta fingerprint is cached under its
    /// stamp in the poll pair so a progress-only `meta.json` rewrite is parsed once, not on
    /// every tick. The applied pair is never touched here: a poll that sees a text-relevant
    /// change must leave `observe_meta` to apply the reset on the next search.
    pub(super) fn observed_revision(&mut self, root: &Path) -> Result<String, BookError> {
        let meta_path = root.join("meta.json");
        let meta_stamp = Stamp::of(&meta_path);
        let fingerprint = if meta_stamp.stable && self.meta_stamp.as_ref() == Some(&meta_stamp) {
            self.meta_fingerprint.clone().unwrap_or_default()
        } else if meta_stamp.stable && self.poll_meta_stamp.as_ref() == Some(&meta_stamp) {
            self.poll_meta_fingerprint.clone().unwrap_or_default()
        } else {
            let fingerprint = read_meta_fingerprint(root)?.0;
            if meta_stamp.stable {
                self.poll_meta_stamp = Some(meta_stamp);
                self.poll_meta_fingerprint = Some(fingerprint.clone());
            }
            fingerprint
        };
        let dir = Stamp::of(&root.join("ocr"));
        let stamps = if dir.is_missing() {
            Vec::new()
        } else {
            let page_count = self.pages.len();
            self.bound()
                .filter(|_| page_count > 0)
                .map_or_else(Vec::new, |bound| {
                    (0..=bound.min(page_count - 1))
                        .map(|page| Stamp::of(&page_path(root, page, page_count)))
                        .collect()
                })
        };
        Ok(text_revision(&fingerprint, Some(&dir), stamps))
    }

    /// Match `query` across the indexed prefix and build the response.
    pub(super) fn search(&mut self, root: &Path, raw: &str, query: &str) -> SearchResponse {
        let mut hits = Vec::new();
        let mut total = 0usize;
        let mut text_pages = 0usize;
        let mut unreadable = 0usize;
        let mut page = 0usize;
        while page < self.processed() {
            let mut slot = std::mem::replace(&mut self.pages[page], PageSlot::unscanned());
            match &slot.state {
                PageState::Indexed(_) => {
                    total += self.collect_page(root, page, &mut slot, query, &mut hits);
                    // Count from the slot the snippet verification left: a page it moved
                    // to TooLarge belongs to unreadable, not to text pages.
                    if matches!(&slot.state, PageState::Indexed(entry) if !entry.words.is_empty()) {
                        text_pages += 1;
                    }
                }
                PageState::Invalid | PageState::TooLarge => unreadable += 1,
                PageState::Unscanned if slot.failed => unreadable += 1,
                _ => {}
            }
            self.pages[page] = slot;
            page += 1;
        }
        // A boundary page that was attempted and failed the read cap is unreadable; an
        // over-budget boundary was read fine and is not.
        if let Some(boundary) = self.boundary {
            if matches!(
                self.pages.get(boundary).map(|slot| &slot.state),
                Some(PageState::TooLarge)
            ) {
                unreadable += 1;
            }
        }
        SearchResponse {
            query: raw.to_string(),
            total,
            truncated: total > MAX_HITS,
            index_truncated: self.truncated,
            indexed_pages: self.processed(),
            text_pages,
            unreadable_pages: unreadable,
            book_text_revision: self.revision(),
            hits,
        }
    }

    /// Count and collect one page's matches, verifying snippets against the page revision.
    fn collect_page(
        &mut self,
        root: &Path,
        page: usize,
        slot: &mut PageSlot,
        query: &str,
        hits: &mut Vec<SearchHit>,
    ) -> usize {
        let PageState::Indexed(entry) = &slot.state else {
            return 0;
        };
        if hits.len() >= MAX_HITS {
            return entry.haystack.match_indices(query).count();
        }
        if !entry.haystack.contains(query) {
            return 0;
        }
        let texts = match self.page_texts(root, page, slot) {
            PageTextsOutcome::Available(texts) => Some(texts),
            PageTextsOutcome::Degraded => None,
            PageTextsOutcome::Excluded => return 0,
        };
        let entry = match &slot.state {
            PageState::Indexed(entry) => entry,
            _ => return 0,
        };
        let mut total = 0;
        for (start, end) in entry.match_ranges(query) {
            total += 1;
            if hits.len() < MAX_HITS {
                let (before, matched, after) = entry.snippet(query, start, end, texts.as_ref());
                hits.push(SearchHit {
                    page,
                    source: entry.source,
                    page_revision: entry.revision.clone(),
                    before,
                    matched,
                    after,
                    marks: entry.marks(start, end),
                });
            }
        }
        total
    }

    /// The snippet texts for a hit page, from the LRU or one verified capped read.
    fn page_texts(&mut self, root: &Path, page: usize, slot: &mut PageSlot) -> PageTextsOutcome {
        let revision = match &slot.state {
            PageState::Indexed(entry) => entry.revision.clone(),
            _ => return PageTextsOutcome::Excluded,
        };
        let key = (page, revision.clone());
        if let Some(texts) = self.snippets.get(&key) {
            return PageTextsOutcome::Available(texts.clone());
        }
        let path = page_path(root, page, self.pages.len());
        let (stamp, read) = match observed_read(&path, Stamp::of(&path)) {
            Ok((stamp, Ok(read))) => (stamp, read),
            Ok((_, Err(_))) => return PageTextsOutcome::Degraded,
            Err(_) => return PageTextsOutcome::Excluded,
        };
        if read.revision != revision {
            // The page changed under the index: rebuild once, then verify again.
            match self.rebuild(page, slot, read, stamp) {
                Rebuild::Usable(new_revision) => {
                    let second = match read_page_capped(&path) {
                        Ok(second) if second.revision == new_revision => second,
                        _ => return PageTextsOutcome::Excluded,
                    };
                    return self.cache_texts(page, second);
                }
                Rebuild::Excluded => return PageTextsOutcome::Excluded,
            }
        }
        self.cache_texts(page, read)
    }

    /// Build snippet texts from a verified read and put them in the LRU.
    fn cache_texts(&mut self, page: usize, read: CappedPage) -> PageTextsOutcome {
        let revision = read.revision;
        let layer = match read.page {
            PageRead::Valid(value) => published_layer(&value),
            _ => None,
        };
        let Some(layer) = layer else {
            return PageTextsOutcome::Degraded;
        };
        let texts = PageTexts::of(&layer);
        self.snippets.insert((page, revision), texts.clone());
        PageTextsOutcome::Available(texts)
    }

    /// Replace one page entry after a revision mismatch.
    fn rebuild(
        &mut self,
        page: usize,
        slot: &mut PageSlot,
        read: CappedPage,
        stamp: Stamp,
    ) -> Rebuild {
        if let PageState::Indexed(entry) = &slot.state {
            self.used_chars -= entry.chars;
            self.used_records -= entry.words.len();
        }
        let revision = read.revision.clone();
        let layer = match read.page {
            PageRead::Valid(value) => published_layer(&value),
            _ => None,
        };
        let Some(layer) = layer else {
            *slot = PageSlot::empty(stamp);
            return Rebuild::Excluded;
        };
        if layer.lines_limited {
            *slot = PageSlot::too_large(stamp);
            self.truncate_at(page);
            return Rebuild::Excluded;
        }
        // The prefix before this page is what limits it: later pages must not crowd out
        // an earlier one that the plan gives priority.
        let (chars_before, records_before) = self.usage_before(page);
        let chars = self.limits.chars.saturating_sub(chars_before);
        let records = self.limits.records.saturating_sub(records_before);
        match PageEntry::build(&layer, revision.clone(), chars, records) {
            Ok(entry) => {
                let chars = entry.chars;
                let records = entry.words.len();
                *slot = PageSlot::indexed(stamp, entry);
                // The old entry was already subtracted, so this is the whole book's usage.
                if self.used_chars + chars <= self.limits.chars
                    && self.used_records + records <= self.limits.records
                {
                    self.used_chars += chars;
                    self.used_records += records;
                    return Rebuild::Usable(revision);
                }
                // The rebuilt prefix page wins the budget. Drop the suffix and mark the
                // next page as the boundary, so the following refresh rescans it in order
                // instead of leaving it permanently unindexed. The poll sees a revision
                // mismatch at that boundary once; that rerun is what resumes the suffix
                // while the results stay open, and it converges after one pass.
                self.drop_from(page + 1);
                self.used_chars = chars_before + chars;
                self.used_records = records_before + records;
                self.cutoff = Some(page);
                let suffix = page + 1 < self.pages.len();
                self.boundary = suffix.then_some(page + 1);
                self.truncated = suffix;
                Rebuild::Usable(revision)
            }
            Err(BuildError::OverBudget) => {
                *slot = PageSlot::over_budget(stamp);
                self.truncate_at(page);
                Rebuild::Excluded
            }
        }
    }

    /// Move the scan boundary to `page`, dropping the pages after it.
    fn truncate_at(&mut self, page: usize) {
        self.drop_from(page);
        self.cutoff = page.checked_sub(1);
        self.boundary = Some(page);
        self.truncated = true;
    }
}

/// What a snippet lookup produced.
enum PageTextsOutcome {
    /// Texts are ready.
    Available(PageTexts),
    /// The read failed; hits keep degraded snippets.
    Degraded,
    /// The page changed twice or left the budget; exclude its hits.
    Excluded,
}

/// What a revision-mismatch rebuild produced.
enum Rebuild {
    /// The entry now matches this revision.
    Usable(String),
    /// The page has no usable text any more, or no longer fits.
    Excluded,
}

#[cfg(test)]
#[path = "index_tests.rs"]
mod tests;

/// Pair a read with its pre-read observation, retrying when the path changes during the read.
fn observed_read(
    path: &Path,
    before: Stamp,
) -> Result<(Stamp, Result<CappedPage, CappedReadError>), Stamp> {
    let read = read_page_capped(path);
    let after = Stamp::of(path);
    if before == after {
        return Ok((before, read));
    }
    let read = read_page_capped(path);
    if after == Stamp::of(path) {
        Ok((after, read))
    } else {
        Err(after)
    }
}
