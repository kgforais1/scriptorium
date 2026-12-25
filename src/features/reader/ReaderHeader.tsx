import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
} from "react";
import type { CommandError } from "../../lib/bookTypes";
import {
  menuAvailability,
  statusText,
  type OcrView,
} from "../../lib/ocrStatus";
import { SearchBar } from "./SearchBar";
import type { SearchHandle } from "./useSearch";

type Props = {
  title: string;
  /** The page indicator text, such as "pages 4–5 of 202". */
  indicator: string;
  /** The search state and actions. */
  search: SearchHandle;
  /** The display label of a page, from `labels.ts`. */
  labelForPage: (page: number) => string;
  /** The book's page count, for search coverage notes. */
  pageCount: number;
  closing: boolean;
  onClose: () => void;
  /** The OCR view, or null before the first query. */
  ocr: OcrView | null;
  /** A query, listener, poll, or action failure. */
  ocrError: CommandError | null;
  /** Whether the hidden text overlay accepts selection. */
  selectText: boolean;
  /** Toggle text selection on the visible pages. */
  onToggleSelectText: () => void;
  /** Open the text panel. */
  onShowText: () => void;
  /** Re-run every non-skipped page. */
  onRerun: () => void;
  /** Ask the running job to stop. */
  onStop: () => void;
  /** Run only unfinished pages. */
  onResume: () => void;
};

/** The top of the reader: title, page indicator, OCR status/actions, and **Close book**. */
export function ReaderHeader({
  title,
  indicator,
  search,
  labelForPage,
  pageCount,
  closing,
  onClose,
  ocr,
  ocrError,
  selectText,
  onToggleSelectText,
  onShowText,
  onRerun,
  onStop,
  onResume,
}: Readonly<Props>) {
  const titleRef = useRef<HTMLHeadingElement>(null);
  const buttonRef = useRef<HTMLButtonElement>(null);
  const menuRef = useRef<HTMLDivElement>(null);
  const items = useRef<Array<HTMLButtonElement | null>>([]);
  const [open, setOpen] = useState(false);
  // Focus the title when the book opens, so the change is announced and Tab starts here.
  useEffect(() => {
    titleRef.current?.focus();
  }, []);

  const closeMenu = useCallback((focusButton: boolean) => {
    const focusWasInside = menuRef.current?.contains(document.activeElement) ?? false;
    setOpen(false);
    if (focusButton || focusWasInside) {
      buttonRef.current?.focus();
    }
  }, []);

  // Menu pattern: opening moves focus to the first enabled item; arrows/Home/End move within.
  useEffect(() => {
    if (!open) {
      return;
    }
    const first = items.current.find(
      (item): item is HTMLButtonElement => item !== null && !item.disabled,
    );
    (first ?? menuRef.current)?.focus();
  }, [open]);

  const onMenuKey = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    const enabled = items.current.filter(
      (item): item is HTMLButtonElement => item !== null && !item.disabled,
    );
    if (
      event.key !== "ArrowDown" &&
      event.key !== "ArrowUp" &&
      event.key !== "Home" &&
      event.key !== "End"
    ) {
      return;
    }
    // Even with no enabled item, these keys belong to the menu; do not let them
    // reach the reader's window-level page handler.
    event.preventDefault();
    event.stopPropagation();
    if (enabled.length === 0) {
      return;
    }
    const at = enabled.indexOf(document.activeElement as HTMLButtonElement);
    let next: number;
    switch (event.key) {
      case "ArrowDown":
        next = at < 0 ? 0 : (at + 1) % enabled.length;
        break;
      case "ArrowUp":
        next = at < 0 ? enabled.length - 1 : (at - 1 + enabled.length) % enabled.length;
        break;
      case "Home":
        next = 0;
        break;
      case "End":
        next = enabled.length - 1;
        break;
      default:
        return;
    }
    enabled[next].focus();
  };

  useEffect(() => {
    if (!open) {
      return;
    }
    const onKey = (event: KeyboardEvent) => {
      // Only the focused menu consumes Escape. The button counts as part of it (Shift+Tab
      // back to it), and anything else is the reader's to close in its own order (search
      // results, notes, then panels), so this never double-closes.
      const focused =
        menuRef.current?.contains(document.activeElement) ||
        buttonRef.current === document.activeElement;
      if (event.key === "Escape" && focused) {
        event.stopPropagation();
        closeMenu(true);
      }
    };
    const onDown = (event: PointerEvent) => {
      const target = event.target as Node;
      if (
        !menuRef.current?.contains(target) &&
        !buttonRef.current?.contains(target)
      ) {
        closeMenu(false);
      }
    };
    // Tab out of the menu or its button (for example to Close book) leaves it open
    // otherwise, where Escape no longer reaches it. Close it without taking focus back.
    const menu = menuRef.current;
    const button = buttonRef.current;
    const onFocusOut = (event: FocusEvent) => {
      const next = event.relatedTarget as Node | null;
      if (next && (menu?.contains(next) || button?.contains(next))) return;
      setOpen(false);
    };
    document.addEventListener("keydown", onKey);
    document.addEventListener("pointerdown", onDown);
    menu?.addEventListener("focusout", onFocusOut);
    button?.addEventListener("focusout", onFocusOut);
    return () => {
      document.removeEventListener("keydown", onKey);
      document.removeEventListener("pointerdown", onDown);
      menu?.removeEventListener("focusout", onFocusOut);
      button?.removeEventListener("focusout", onFocusOut);
    };
  }, [closeMenu, open]);

  const actions = menuAvailability(ocr);
  const text = statusText(ocr);
  // A run (here or in another window) keeps adding pages, so search results can be partial.
  const ocrActive =
    ocr !== null &&
    (ocr.state === "running" || ocr.state === "cancelling" || ocr.state === "busy");
  const run = (action: () => void) => {
    closeMenu(true);
    action();
  };

  return (
    <header className="reader__header">
      <h1 className="reader__title" title={title} ref={titleRef} tabIndex={-1}>
        {title}
      </h1>
      <output className="reader__indicator" aria-live="polite">
        {indicator}
      </output>
      <SearchBar
        search={search}
        labelForPage={labelForPage}
        pageCount={pageCount}
        ocrActive={ocrActive}
      />
      {text !== null && (
        <output className="reader__ocr-status" aria-live="polite">
          {text}
        </output>
      )}
      {ocrError !== null && (
        <span className="reader__ocr-error" role="alert">
          {ocrError.message}
        </span>
      )}
      <div className="reader__ocr">
        <button
          ref={buttonRef}
          id="reader-text-trigger"
          type="button"
          className="reader__button reader__button--text"
          aria-haspopup="menu"
          aria-expanded={open}
          aria-controls="reader-ocr-menu"
          disabled={closing}
          onClick={() => setOpen((shown) => !shown)}
        >
          Text
        </button>
        {open && (
          <div
            ref={menuRef}
            id="reader-ocr-menu"
            className="reader__ocr-menu"
            role="menu"
            aria-label="Text recognition"
            tabIndex={-1}
            onKeyDown={onMenuKey}
          >
            <button
              ref={(item) => {
                items.current[0] = item;
              }}
              type="button"
              role="menuitem"
              className="reader__menu-item"
              onClick={() => run(onShowText)}
            >
              Show text
            </button>
            <button
              ref={(item) => {
                items.current[1] = item;
              }}
              type="button"
              role="menuitemcheckbox"
              aria-checked={selectText}
              aria-label="Select text"
              className="reader__menu-item"
              onClick={() => run(onToggleSelectText)}
            >
              Select text
            </button>
            <button
              ref={(item) => {
                items.current[2] = item;
              }}
              type="button"
              role="menuitem"
              className="reader__menu-item"
              disabled={!actions.rerun}
              onClick={() => run(onRerun)}
            >
              Recognise text again
            </button>
            <button
              ref={(item) => {
                items.current[3] = item;
              }}
              type="button"
              role="menuitem"
              className="reader__menu-item"
              disabled={!actions.stop}
              onClick={() => run(onStop)}
            >
              Stop
            </button>
            <button
              ref={(item) => {
                items.current[4] = item;
              }}
              type="button"
              role="menuitem"
              className="reader__menu-item"
              disabled={!actions.resume}
              onClick={() => run(onResume)}
            >
              Resume
            </button>
          </div>
        )}
      </div>
      <button type="button" className="reader__button reader__button--text" disabled={closing} onClick={onClose}>
        Close book
      </button>
    </header>
  );
}
