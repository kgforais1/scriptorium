//! The book map that owns every open book's search index.
//!
//! The registry is keyed by canonical package root and capped at [`BOOK_MAP_CAP`] books,
//! evicting the least recently used. Its lock is held through the whole index operation so
//! concurrent builds serialize and a close cannot be followed by a reinserted entry.

use super::index::{BookIndex, Limits};
use super::{SearchError, SearchResponse};
use crate::library::BookError;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Books kept in memory; the least recently used is evicted past this.
pub(crate) const BOOK_MAP_CAP: usize = 8;

/// The shared search-index state managed by Tauri.
#[derive(Debug)]
pub(crate) struct SearchIndexes {
    registry: Mutex<Registry>,
}

/// The book map and its recency clock.
#[derive(Debug)]
struct Registry {
    books: HashMap<PathBuf, BookIndex>,
    /// Roots closed since they were last open: an in-flight search that lands after
    /// `evict` must not resurrect one. `reopen` clears it.
    closed: HashSet<PathBuf>,
    tick: u64,
    book_cap: usize,
    limits: Limits,
}

impl Default for SearchIndexes {
    fn default() -> Self {
        Self::new()
    }
}

impl SearchIndexes {
    /// An empty registry with the production limits.
    pub(crate) fn new() -> Self {
        Self::with_limits(BOOK_MAP_CAP, Limits::default())
    }

    /// A registry with explicit caps, for tests.
    pub(crate) fn with_limits(book_cap: usize, limits: Limits) -> Self {
        Self {
            registry: Mutex::new(Registry {
                books: HashMap::new(),
                closed: HashSet::new(),
                tick: 0,
                book_cap,
                limits,
            }),
        }
    }

    /// Search one book, building or refreshing its index as needed.
    pub(crate) fn search(
        &self,
        root: &Path,
        raw_query: &str,
    ) -> Result<SearchResponse, SearchError> {
        let query = super::normalize::query(raw_query);
        if super::normalize::too_long(&query) {
            return Err(SearchError::QueryTooLong);
        }
        let key = canonical(root)?;
        let mut registry = lock(&self.registry);
        if query.is_empty() {
            // An all-whitespace query still reports the book's real revision, so an open
            // empty result is not re-run on every poll; it never builds an index.
            let revision = match registry.books.get_mut(&key) {
                Some(index) => index.observed_revision(&key)?,
                None => super::revision::cold_revision(&key)?,
            };
            return Ok(SearchResponse::empty(raw_query, revision));
        }
        if registry.closed.contains(&key) {
            // The book was closed while this search was on its way; do not resurrect it.
            return Ok(SearchResponse::empty(
                raw_query,
                super::revision::cold_revision(&key)?,
            ));
        }
        let limits = registry.limits;
        let index = registry.entry(&key, limits);
        index.refresh(&key)?;
        let mut response = index.search(&key, raw_query, &query);
        response.book_text_revision = index.revision();
        registry.evict_to_cap();
        Ok(response)
    }

    /// The book text revision without building an index.
    pub(crate) fn book_text_revision(&self, root: &Path) -> Result<String, BookError> {
        let key = canonical(root)?;
        let mut registry = lock(&self.registry);
        match registry.books.get_mut(&key) {
            Some(index) => index.observed_revision(&key),
            None => super::revision::cold_revision(&key),
        }
    }

    /// Drop one book's index and snippet cache, and refuse to reinsert it until reopened.
    pub(crate) fn evict(&self, root: &Path) {
        // close_book passes a canonical root. If the folder vanished since, the canonical
        // path is still the map key, so fall back to it rather than leaking the entry.
        let key = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        let mut registry = lock(&self.registry);
        registry.books.remove(&key);
        registry.closed.insert(key);
    }

    /// Allow a book that was closed to be indexed again when it is reopened.
    pub(crate) fn reopen(&self, root: &Path) {
        let Ok(key) = root.canonicalize() else {
            return;
        };
        lock(&self.registry).closed.remove(&key);
    }

    /// Books currently cached, for eviction tests.
    #[cfg(test)]
    pub(crate) fn cached_books(&self) -> usize {
        lock(&self.registry).books.len()
    }

    /// Page files the scan has read for `root`, for cache tests.
    #[cfg(test)]
    pub(crate) fn page_reads(&self, root: &Path) -> usize {
        let Ok(key) = root.canonicalize() else {
            return 0;
        };
        lock(&self.registry)
            .books
            .get(&key)
            .map_or(0, |index| index.reads)
    }
}

impl Registry {
    /// The book's index, marked most recently used.
    fn entry(&mut self, key: &Path, limits: Limits) -> &mut BookIndex {
        self.tick += 1;
        let tick = self.tick;
        let index = self
            .books
            .entry(key.to_path_buf())
            .or_insert_with(|| BookIndex::new(limits));
        index.last_used = tick;
        index
    }

    /// Evict least recently used books past the cap.
    fn evict_to_cap(&mut self) {
        while self.books.len() > self.book_cap {
            let Some(oldest) = self
                .books
                .iter()
                .min_by_key(|(_, index)| index.last_used)
                .map(|(key, _)| key.clone())
            else {
                break;
            };
            self.books.remove(&oldest);
        }
    }
}

/// Lock without letting a panic elsewhere disable search.
fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// Canonicalize the book root, mapping the I/O error like the rest of the library.
fn canonical(root: &Path) -> Result<PathBuf, BookError> {
    root.canonicalize()
        .map_err(|error| crate::library::io_error(root, &error))
}
