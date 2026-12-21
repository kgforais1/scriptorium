// Search state for the reader. One debounced, superseding query feeds the results list; while
// the results are open, same-instance text/OCR events and a poll of the book text revision
// re-run the active query so a response cannot outlive the text it describes.

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  bookTextRevision,
  onOcrProgress,
  onOcrState,
  onTextChanged,
  searchText,
} from "../../lib/api";
import type { CommandError, SearchHit, SearchResponse } from "../../lib/bookTypes";
import { toCommandError } from "../../lib/errors";
import type { TextLayerMark, TextLayerMarks } from "./TextLayer";

/** How long typing settles before a query runs. */
const DEBOUNCE_MS = 200;

/** How often open results check the book text revision. */
const POLL_MS = 2000;

/** The search surface's state and actions. */
export interface SearchHandle {
  /** The raw query as typed. */
  query: string;
  /** Replace the query; empty clears the results. */
  setQuery: (query: string) => void;
  /** Whether the results are open. */
  open: boolean;
  /** The latest applied response, or null before the first result or after an error. */
  result: SearchResponse | null;
  /** The last search failure. */
  error: CommandError | null;
  /** Whether a query is in flight. */
  loading: boolean;
  /** The active hit index, or -1 when there is none. */
  active: number;
  /** Clear the query and close the results. */
  clear: () => void;
  /** Close the results, keeping the query. */
  close: () => void;
  /** Open the results for the current query, if it has one. */
  openResults: () => void;
  /** Make one hit active without moving the reader. */
  select: (index: number) => void;
  /** Make one hit active and jump to its page. */
  jump: (index: number) => void;
  /** Jump to the next hit, wrapping. */
  next: () => void;
  /** Jump to the previous hit, wrapping. */
  previous: () => void;
  /** The marks to show: the applied result's hits while its query is still the typed one. */
  marks: TextLayerMarks;
}

/**
 * Runs a book's full-text search: debounced and superseded queries, revision-aware refreshes,
 * and hit selection.
 *
 * @param root - The book's canonical root.
 * @param onJump - Called with the page index of a hit the reader should show.
 * @returns The search state and actions.
 */
export function useSearch(root: string, onJump: (page: number) => void): SearchHandle {
  const [query, setQuery] = useState("");
  const [open, setOpen] = useState(false);
  const [result, setResult] = useState<SearchResponse | null>(null);
  const [error, setError] = useState<CommandError | null>(null);
  const [loading, setLoading] = useState(false);
  const [active, setActive] = useState(-1);

  const queryRef = useRef("");
  const activeRef = useRef(-1);
  const resultRef = useRef<SearchResponse | null>(null);
  // The revision of the latest applied response; a poll that reads a different one re-runs.
  const revisionRef = useRef<string | null>(null);
  // Every request takes a number; a response whose number is no longer current is dropped.
  const seq = useRef(0);
  // The raw query the active hit belongs to, so a response for a newer query starts at 0.
  const appliedQuery = useRef<string | null>(null);
  const jumpRef = useRef(onJump);

  useEffect(() => {
    jumpRef.current = onJump;
  });

  // Keeps the ref and the rendered state together, so async callbacks read the latest.
  const moveActive = useCallback((index: number) => {
    activeRef.current = index;
    setActive(index);
  }, []);

  const applyResult = useCallback(
    (response: SearchResponse) => {
      resultRef.current = response;
      revisionRef.current = response.bookTextRevision;
      setResult(response);
      setError(null);
      if (response.hits.length === 0) {
        moveActive(-1);
      } else if (response.query !== appliedQuery.current || activeRef.current < 0) {
        // A different query (even one refreshed through an event) starts at its first hit.
        moveActive(0);
      } else {
        moveActive(Math.min(activeRef.current, response.hits.length - 1));
      }
      appliedQuery.current = response.query;
    },
    [moveActive],
  );

  const run = useCallback(
    async (raw: string) => {
      const mine = ++seq.current;
      setLoading(true);
      try {
        const response = await searchText(root, raw);
        if (mine === seq.current) {
          applyResult(response);
        }
      } catch (error_) {
        if (mine === seq.current) {
          resultRef.current = null;
          revisionRef.current = null;
          setResult(null);
          setError(toCommandError(error_));
          moveActive(-1);
        }
      } finally {
        if (mine === seq.current) {
          setLoading(false);
        }
      }
    },
    [applyResult, root, moveActive],
  );

  // Drops any in-flight response and empties the surface. Callers also reset the query.
  const resetResults = useCallback(() => {
    seq.current += 1;
    resultRef.current = null;
    revisionRef.current = null;
    appliedQuery.current = null;
    setOpen(false);
    setResult(null);
    setError(null);
    setLoading(false);
    moveActive(-1);
  }, [moveActive]);

  const changeQuery = useCallback(
    (next: string) => {
      // A newer query supersedes an older one even before its debounce fires, and an old
      // error must not keep showing while it runs.
      seq.current += 1;
      queryRef.current = next;
      setQuery(next);
      setError(null);
      if (next === "") {
        resetResults();
      } else {
        setOpen(true);
      }
    },
    [resetResults],
  );

  const clear = useCallback(() => changeQuery(""), [changeQuery]);

  // Runs the typed query once it settles. The sequence bump in setQuery already dropped
  // any older request, and the cleanup cancels a debounce a newer keystroke replaced.
  useEffect(() => {
    if (query === "") {
      return;
    }
    const timer = window.setTimeout(() => {
      void run(query);
    }, DEBOUNCE_MS);
    return () => window.clearTimeout(timer);
  }, [query, run]);

  // While results are open, keep them fresh: text and OCR events in this instance, and a
  // revision poll that also catches other app processes. The query itself is read fresh.
  useEffect(() => {
    if (!open) {
      return;
    }
    let cancelled = false;
    let unlisten: Array<() => void> = [];
    const rerun = () => {
      const raw = queryRef.current;
      if (raw !== "") {
        void run(raw);
      }
    };
    const safeListen = (promise: Promise<() => void>) => {
      promise
        .then((stop) => {
          if (cancelled) {
            stop();
          } else {
            unlisten.push(stop);
          }
        })
        .catch(() => undefined);
    };
    safeListen(
      onTextChanged((event) => {
        if (event.root === root) {
          rerun();
        }
      }),
    );
    safeListen(
      onOcrProgress((event) => {
        if (event.root === root) {
          rerun();
        }
      }),
    );
    safeListen(
      onOcrState((event) => {
        if (event.root === root) {
          rerun();
        }
      }),
    );
    const timer = window.setInterval(() => {
      if (document.visibilityState !== "visible") {
        return;
      }
      bookTextRevision(root)
        .then((revision) => {
          if (cancelled) {
            return;
          }
          // With no applied response there is no baseline to compare against, so seed it
          // instead of re-running on every tick (an errored query would retry forever).
          if (revisionRef.current === null) {
            revisionRef.current = revision;
            return;
          }
          if (revision !== revisionRef.current) {
            rerun();
          }
        })
        .catch(() => undefined);
    }, POLL_MS);
    return () => {
      cancelled = true;
      unlisten.forEach((stop) => stop());
      unlisten = [];
      window.clearInterval(timer);
    };
  }, [open, root, run]);

  const close = useCallback(() => setOpen(false), []);

  const openResults = useCallback(() => {
    if (queryRef.current !== "") {
      setOpen(true);
    }
  }, []);

  const select = useCallback(
    (index: number) => {
      if (index >= 0) {
        moveActive(index);
      }
    },
    [moveActive],
  );

  const jump = useCallback(
    (index: number) => {
      const current = resultRef.current;
      // Hits of an older query are not navigable while a newer one loads.
      if (current?.query !== queryRef.current) {
        return;
      }
      const hit = current.hits[index];
      if (!hit) {
        return;
      }
      moveActive(index);
      jumpRef.current(hit.page);
    },
    [moveActive],
  );

  const step = useCallback(
    (delta: number) => {
      const current = resultRef.current;
      if (current?.query !== queryRef.current) {
        return;
      }
      const hits = current.hits;
      if (hits.length === 0) {
        return;
      }
      // From no active hit, next starts before the first and previous before the last.
      const base = Math.max(activeRef.current, delta > 0 ? -1 : 0);
      jump((base + delta + hits.length) % hits.length);
    },
    [jump],
  );

  const next = useCallback(() => step(1), [step]);
  const previous = useCallback(() => step(-1), [step]);

  // Independent of whether the dropdown is open, so dismissing it keeps the marks.
  const marks = useMemo(
    () => marksForSearch(result, query, active),
    [result, query, active],
  );

  return {
    query,
    setQuery: changeQuery,
    open,
    result,
    error,
    loading,
    active,
    clear,
    close,
    openResults,
    select,
    jump,
    next,
    previous,
    marks,
  };
}

function hitMarks(hit: SearchHit): TextLayerMark[] {
  return hit.marks.map((mark) => ({
    page: hit.page,
    pageRevision: hit.pageRevision,
    line: mark.line,
    wordStart: mark.wordStart,
    wordEnd: mark.wordEnd,
  }));
}

/**
 * The marks to show for the typed query. A result that answered an older query is hidden,
 * so marks never describe text the field no longer shows; dismissing the list keeps them.
 *
 * @param result - The applied response, or null.
 * @param query - The raw query in the field.
 * @param active - The active hit index, or -1.
 * @returns The marks grouped for `TextLayer`, or an empty object.
 */
export function marksForSearch(
  result: SearchResponse | null,
  query: string,
  active: number,
): TextLayerMarks {
  if (!result || result.query !== query) {
    return {};
  }
  return marksForHits(result, active);
}

/**
 * The text-layer marks for a search result: the active hit, and the other hits (optionally
 * only those on visible pages). Every mark carries the page revision it was computed from,
 * so the layer drops it when the page text has changed since.
 *
 * @param result - The applied response, or null.
 * @param active - The active hit index, or -1.
 * @param visiblePages - Restrict other hits to these pages; omit to keep them all, since the
 * layer filters by page anyway and the result is then memoizable on stable values.
 * @returns The active and other marks, grouped for `TextLayer`.
 */
export function marksForHits(
  result: SearchResponse | null,
  active: number,
  visiblePages?: readonly number[],
): TextLayerMarks {
  if (!result) {
    return {};
  }
  const visible = visiblePages ? new Set(visiblePages) : null;
  const activeHit = result.hits[active];
  return {
    active: activeHit ? hitMarks(activeHit) : [],
    other: result.hits.flatMap((hit, index) =>
      index !== active && (visible === null || visible.has(hit.page)) ? hitMarks(hit) : [],
    ),
  };
}
