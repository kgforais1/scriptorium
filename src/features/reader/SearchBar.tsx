// The reader's search field and results list. The field sits in the header beside the page
// indicator; the list is a listbox of hits with the snippet, page label, and count. Focus stays
// in the field while typing, and moves into the list with the arrow keys.

import {
  useEffect,
  useRef,
  type KeyboardEvent as ReactKeyboardEvent,
} from "react";
import type { CommandError, SearchResponse } from "../../lib/bookTypes";
import { isTypingTarget } from "../../lib/dom";
import { errorHeading } from "../../lib/errors";
import type { SearchHandle } from "./useSearch";

type Props = {
  /** The search state and actions, from `useSearch`. */
  search: SearchHandle;
  /** The display label of a hit's page, from `labels.ts`. */
  labelForPage: (page: number) => string;
  /** The book's page count, for the coverage note. */
  pageCount: number;
  /** Whether text recognition is still running, so results may be incomplete. */
  ocrActive: boolean;
};

const optionId = (index: number) => `reader-search-hit-${index}`;

/** Keys the reader turns pages or jumps with; search controls must not let them through. */
const PAGE_KEYS = new Set(["ArrowLeft", "ArrowRight", "PageUp", "PageDown", "Home", "End"]);

/** The option a navigation key moves to, or null for a key the list does not use. */
function nextOptionIndex(key: string, active: number, hits: number): number | null {
  switch (key) {
    case "ArrowDown":
      return active < 0 ? 0 : (active + 1) % hits;
    case "ArrowUp":
      return active <= 0 ? hits - 1 : active - 1;
    case "Home":
      return 0;
    case "End":
      return hits - 1;
    default:
      return null;
  }
}

function plural(count: number, one: string, many: string): string {
  return count === 1 ? one : many;
}

/** The coverage and truncation notes shown under the count. */
function coverageNotes(result: SearchResponse, pageCount: number): string[] {
  const notes: string[] = [];
  if (result.indexTruncated) {
    notes.push(`Search covers the first ${result.indexedPages} of ${pageCount} pages.`);
  }
  if (result.unreadablePages > 0) {
    notes.push(
      `${result.unreadablePages} ${plural(result.unreadablePages, "page", "pages")} could not be read.`,
    );
  }
  if (result.truncated) {
    notes.push(`Showing the first ${result.hits.length} matches.`);
  }
  return notes;
}

/** Whether the raw query has anything the normalizer keeps; spaces and soft hyphens go. */
function hasSearchChars(query: string): boolean {
  return /[^\s\u00AD]/.test(query);
}

/** The message for a finished query with nothing to list, or null. */
function emptyMessage(result: SearchResponse, pageCount: number): string | null {
  if (result.total > 0) {
    return null;
  }
  if (!hasSearchChars(result.query)) {
    // An all-whitespace query normalizes to nothing; the book's text is not the reason.
    return "Type a word to search.";
  }
  if (result.indexTruncated) {
    return `No matches in the first ${result.indexedPages} of ${pageCount} pages.`;
  }
  if (result.textPages === 0) {
    return "This book has no searchable text yet.";
  }
  return "No matches.";
}

/** The short text a live region announces after each result. */
function announcement(result: SearchResponse | null, active: number): string {
  if (!result) {
    return "";
  }
  if (result.hits.length === 0) {
    return result.total === 0 ? "no matches" : "";
  }
  return `${active + 1} of ${result.total}`;
}

function errorText(error: CommandError): string {
  return error.kind === "queryTooLong"
    ? error.message
    : `${errorHeading(error.kind)}: ${error.message}`;
}

/**
 * The header search field with its results dropdown.
 *
 * It owns the document-level Ctrl/Cmd+F shortcut, which focuses and selects the field unless
 * another typing target has the key. Escape is scoped per focus: the list returns focus to the
 * field, the field clears or closes, and anything left bubbles to the reader's global handler.
 */
export function SearchBar({ search, labelForPage, pageCount, ocrActive }: Readonly<Props>) {
  const boxRef = useRef<HTMLDivElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const options = useRef<Array<HTMLButtonElement | null>>([]);
  const { open, openResults, close, clear, select, jump, active, query, result, error, loading } =
    search;

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (
        event.altKey ||
        event.shiftKey ||
        !(event.metaKey || event.ctrlKey) ||
        event.key.toLowerCase() !== "f"
      ) {
        return;
      }
      const input = inputRef.current;
      // Find stays local to whatever field the reader is typing in, except this one.
      if (isTypingTarget(event.target) && event.target !== input) {
        return;
      }
      event.preventDefault();
      input?.focus();
      input?.select();
      openResults();
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [openResults]);

  useEffect(() => {
    if (!open) {
      return;
    }
    const onDown = (event: PointerEvent) => {
      if (!boxRef.current?.contains(event.target as Node)) {
        close();
      }
    };
    document.addEventListener("pointerdown", onDown);
    return () => document.removeEventListener("pointerdown", onDown);
  }, [close, open]);

  const focusInput = () => inputRef.current?.focus();

  const onInputKey = (event: ReactKeyboardEvent<HTMLInputElement>) => {
    if (event.key === "Escape") {
      if (query !== "") {
        event.preventDefault();
        event.stopPropagation();
        clear();
        return;
      }
      if (open) {
        event.preventDefault();
        event.stopPropagation();
        close();
      }
      return;
    }
    if (!open) {
      return;
    }
    if (event.key === "ArrowDown" && (result?.hits.length ?? 0) > 0) {
      event.preventDefault();
      const next = Math.max(active, 0);
      select(next);
      options.current[next]?.focus();
    } else if (event.key === "Enter" && active >= 0) {
      event.preventDefault();
      jump(active);
    }
  };

  const onListKey = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    const hits = result?.hits.length ?? 0;
    if (hits === 0) {
      return;
    }
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      focusInput();
      return;
    }
    const next = nextOptionIndex(event.key, active, hits);
    if (next === null) {
      // Without this the reader's window handler would turn the page under the list.
      if (PAGE_KEYS.has(event.key)) {
        event.preventDefault();
        event.stopPropagation();
      }
      return;
    }
    event.preventDefault();
    event.stopPropagation();
    select(next);
    options.current[next]?.focus();
  };

  // The step buttons sit outside the listbox, so they need the same page-key guard, and
  // Escape returns focus to the field instead of closing the results out from under it.
  const onStepKey = (event: ReactKeyboardEvent<HTMLButtonElement>) => {
    if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      focusInput();
      return;
    }
    if (PAGE_KEYS.has(event.key)) {
      event.preventDefault();
      event.stopPropagation();
    }
  };

  const notes = result ? coverageNotes(result, pageCount) : [];
  const empty = result ? emptyMessage(result, pageCount) : null;

  return (
    <div className="reader__search" ref={boxRef}>
      <span className="reader__search-icon" aria-hidden="true">
        <svg className="reader__icon" viewBox="0 0 20 20">
          <circle cx="9" cy="9" r="5.5" />
          <path d="m13.2 13.2 3.6 3.6" />
        </svg>
      </span>
      <input
        ref={inputRef}
        type="search"
        className="reader__search-input"
        value={query}
        placeholder="Search text"
        aria-label="Search book text"
        role="combobox"
        aria-autocomplete="list"
        aria-haspopup="listbox"
        aria-controls="reader-search-results"
        aria-expanded={open}
        aria-activedescendant={active >= 0 ? optionId(active) : undefined}
        autoComplete="off"
        spellCheck={false}
        onChange={(event) => search.setQuery(event.target.value)}
        onKeyDown={onInputKey}
      />
      <output className="reader__sr-only" aria-live="polite">
        {announcement(result, active)}
      </output>
      {open && (
        <div className="reader__search-results">
          {error !== null && (
            <p className="reader__search-error" role="alert">
              {errorText(error)}
            </p>
          )}
          {ocrActive && (
            <p className="reader__search-note">
              Text recognition is still running, so results may be incomplete.
            </p>
          )}
          {loading && result === null && error === null && (
            <p className="reader__search-note">Searching…</p>
          )}
          {result !== null && result.hits.length > 0 && (
            <div className="reader__search-summary">
              <span className="reader__search-count">
                {active + 1} of {result.total}
              </span>
              <button
                type="button"
                className="reader__search-step"
                aria-label="Previous match"
                onKeyDown={onStepKey}
                onClick={search.previous}
              >
                ‹
              </button>
              <button
                type="button"
                className="reader__search-step"
                aria-label="Next match"
                onKeyDown={onStepKey}
                onClick={search.next}
              >
                ›
              </button>
            </div>
          )}
          {notes.map((note) => (
            <p key={note} className="reader__search-note">
              {note}
            </p>
          ))}
          {empty !== null && <p className="reader__search-note">{empty}</p>}
          <div
            id="reader-search-results"
            className="reader__search-list"
            role="listbox"
            aria-label="Search results"
            tabIndex={-1}
            onKeyDown={onListKey}
          >
            {result?.hits.map((hit, index) => (
              <button
                key={`${hit.page}-${index}`}
                ref={(node) => {
                  options.current[index] = node;
                }}
                id={optionId(index)}
                type="button"
                role="option"
                aria-selected={index === active}
                tabIndex={index === active ? 0 : -1}
                className="reader__search-hit"
                onClick={() => jump(index)}
              >
                <span className="reader__search-page">{labelForPage(hit.page)}</span>
                <span className="reader__search-snippet">
                  {hit.before}
                  <mark>{hit.matched}</mark>
                  {hit.after}
                </span>
              </button>
            ))}
          </div>
        </div>
      )}
    </div>
  );
}
