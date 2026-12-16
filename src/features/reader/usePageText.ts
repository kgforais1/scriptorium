import { useCallback, useEffect, useRef, useState } from "react";
import { onOcrProgress, onOcrState, onTextChanged, readText } from "../../lib/api";
import type { CommandError, TextView } from "../../lib/bookTypes";
import { toCommandError } from "../../lib/errors";

/** The text panel's page-loading state. */
export interface PageTextHandle {
  /** The latest page text, or null before the first read or after a page change. */
  view: TextView | null;
  /** The last read, listener, or poll failure. */
  error: CommandError | null;
  /** Whether a page read is in flight. */
  loading: boolean;
  /** Re-read the current page now. */
  refresh: () => void;
  /** Apply a fresh view returned by a mutation immediately. */
  replace: (view: TextView) => void;
}

/**
 * Loads one page's text and keeps it fresh: same-instance OCR and text events, window focus and
 * visibility, and a 2-second poll of the full page revision while visible. Reads only; it never
 * starts OCR.
 *
 * @param root - The book's canonical root.
 * @param page - The zero-based page to read, or null when no page applies.
 * @param active - Whether the panel is open and should subscribe and poll.
 * @returns The latest view, error, loading flag, and a refresh action.
 */
export function usePageText(
  root: string,
  page: number | null,
  active: boolean,
): PageTextHandle {
  type LoadState = {
    key: string;
    view: TextView | null;
    error: CommandError | null;
    loading: boolean;
  };
  // A generation that increments on every (root, page, active) visit makes the session key
  // unique, so `A -> B -> A` cannot reuse A's first key and let a late result from that visit
  // overwrite the newer read. This is React's documented render-phase state adjustment, so the
  // key changes in the same render that shows the new page.
  const [session, setSession] = useState({ page, root, active, gen: 0 });
  if (session.page !== page || session.root !== root || session.active !== active) {
    setSession({ page, root, active, gen: session.gen + 1 });
  }
  const key = `${root}\u0000${page ?? "none"}\u0000${active ? "1" : "0"}\u0000${session.gen}`;
  const [state, setState] = useState<LoadState>({
    key: "",
    view: null,
    error: null,
    loading: false,
  });
  const shown: LoadState =
    state.key === key
      ? state
      : {
          key,
          view: null,
          error: null,
          loading: active && page !== null,
        };
  const refreshRef = useRef<() => void>(() => undefined);
  // The revision this session is displaying, shared with `replace` so a poll compares against the
  // view a mutation applied rather than the one the effect last read. Without it, an external
  // process restoring a revision the panel already showed would be ignored as unchanged.
  const shownRevision = useRef<{ key: string; revision: string } | null>(null);
  // The read epoch of this session, shared with `replace`: applying a mutation result bumps it,
  // so a read that started before the replacement is dropped instead of overwriting it. A fresh
  // read still compares against the shared `shownRevision` baseline, so it can still notice an
  // external restoration of a revision the panel already showed.
  const readEpoch = useRef<{ key: string; epoch: number } | null>(null);

  const epochFor = (sessionKey: string) => {
    if (readEpoch.current?.key !== sessionKey) {
      readEpoch.current = { key: sessionKey, epoch: 0 };
    }
    return readEpoch.current.epoch;
  };

  useEffect(() => {
    if (!active || page === null) {
      return;
    }
    let cancelled = false;
    let inFlight = false;
    let queued: "force" | "poll" | null = null;
    let unlisten: Array<() => void> = [];

    const shownForThisSession = () =>
      shownRevision.current !== null && shownRevision.current.key === key
        ? shownRevision.current.revision
        : null;

    const request = async (mode: "force" | "poll") => {
      if (inFlight) {
        queued = queued === "force" ? "force" : mode;
        return;
      }
      inFlight = true;
      // The epoch when this read was issued. A `replace` that applies a mutation result while
      // the read is in flight bumps it, so this read's answer is stale on arrival and dropped.
      const startedEpoch = epochFor(key);
      try {
        const next = await readText(root, page);
        if (cancelled || epochFor(key) !== startedEpoch) {
          return;
        }
        if (mode === "poll" && next.pageRevision === shownForThisSession()) {
          // The poll succeeded against an unchanged page: a read error recorded by an earlier
          // failed poll has recovered, so clear it while keeping the readable view.
          setState((previous) =>
            previous.key === key && (previous.error !== null || previous.loading)
              ? { ...previous, error: null, loading: false }
              : previous,
          );
          return;
        }
        shownRevision.current = { key, revision: next.pageRevision };
        setState({ key, view: next, error: null, loading: false });
      } catch (error_) {
        // A read that started before a mutation replacement must not surface its failure
        // either: the panel already shows the newer saved text.
        if (!cancelled && epochFor(key) === startedEpoch) {
          const error = toCommandError(error_);
          setState((previous) =>
            previous.key === key
              ? { ...previous, error, loading: false }
              : { key, view: null, error, loading: false },
          );
        }
      } finally {
        inFlight = false;
        if (!cancelled && queued !== null) {
          const nextMode = queued;
          queued = null;
          void request(nextMode);
        }
      }
    };

    const force = () => void request("force");
    refreshRef.current = force;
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
        if (event.root === root && event.page === page) {
          force();
        }
      }),
    );
    safeListen(
      onOcrProgress((event) => {
        if (event.root === root) {
          force();
        }
      }),
    );
    safeListen(
      onOcrState((event) => {
        if (event.root === root) {
          force();
        }
      }),
    );
    force();

    const onFocus = () => force();
    const onVisibility = () => {
      if (document.visibilityState === "visible") {
        force();
      }
    };
    window.addEventListener("focus", onFocus);
    document.addEventListener("visibilitychange", onVisibility);
    const timer = window.setInterval(() => {
      if (document.visibilityState === "visible") {
        void request("poll");
      }
    }, 2000);

    return () => {
      cancelled = true;
      unlisten.forEach((stop) => stop());
      unlisten = [];
      window.removeEventListener("focus", onFocus);
      document.removeEventListener("visibilitychange", onVisibility);
      window.clearInterval(timer);
    };
  }, [active, key, page, root]);

  const refresh = useCallback(() => refreshRef.current(), []);
  const replace = useCallback(
    (next: TextView) => {
      // A mutation started on another page (or before a newer read) must not clobber the
      // state this session is already showing: drop late results outright.
      if (next.page !== page) return;
      // The displayed view now shows `next`, so the poll revision follows it and every read
      // issued before this replacement is invalidated. Both refs are updated here, before the
      // state update is queued: a read that resolves after `replace` returns but before React
      // runs the updater must still see the bumped epoch, or it would overwrite the
      // replacement with its pre-save answer. The updater itself stays pure and keeps the
      // session-key guard, so a late mutation from an earlier visit writes nothing.
      shownRevision.current = { key, revision: next.pageRevision };
      readEpoch.current = { key, epoch: epochFor(key) + 1 };
      setState((previous) =>
        previous.key === key ? { key, view: next, error: null, loading: false } : previous,
      );
    },
    [key, page],
  );
  return {
    view: shown.view,
    error: shown.error,
    loading: shown.loading,
    refresh,
    replace,
  };
}
