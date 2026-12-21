import { useCallback, useEffect, useRef, useState } from "react";
import { onOcrProgress, onOcrState, onTextChanged, textLayer } from "../../lib/api";
import type { CommandError, TextLayerPageView } from "../../lib/bookTypes";
import { toCommandError } from "../../lib/errors";

/** One visible page's text-layer state. */
export interface TextLayerHandle {
  /** The latest layer, or null before the first read or after a page change. */
  view: TextLayerPageView | null;
  /** The last read, listener, or poll failure. */
  error: CommandError | null;
  /** Whether a page read is in flight. */
  loading: boolean;
  /** Re-read the page now. */
  refresh: () => void;
}

/**
 * Loads one page's published text layer and keeps it fresh: same-instance OCR and text events,
 * window focus and visibility, and a 2-second poll of the page revision while visible. The
 * revision is a content hash, so writes from another app process are caught too.
 *
 * @param root - The book's canonical root.
 * @param page - The zero-based page to read, or null when no page applies.
 * @param active - Whether the overlay is on show and should subscribe and poll.
 * @returns The latest view, error, loading flag, and a refresh action.
 */
export function useTextLayer(
  root: string,
  page: number | null,
  active: boolean,
): TextLayerHandle {
  type LoadState = {
    key: string;
    view: TextLayerPageView | null;
    error: CommandError | null;
    loading: boolean;
  };
  // A generation per (root, page, active) visit keeps A -> B -> A distinct, so a late read
  // from the first visit cannot overwrite the second one's.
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
      : { key, view: null, error: null, loading: active && page !== null };
  const refreshRef = useRef<() => void>(() => undefined);
  // The revision this session displays, so a poll can tell an unchanged page from a write.
  const shownRevision = useRef<{ key: string; revision: string } | null>(null);

  useEffect(() => {
    if (!active || page === null) {
      return;
    }
    let cancelled = false;
    let inFlight = false;
    let queued: "force" | "poll" | null = null;
    let unlisten: Array<() => void> = [];

    const request = async (mode: "force" | "poll") => {
      if (inFlight) {
        queued = queued === "force" ? "force" : mode;
        return;
      }
      inFlight = true;
      // After a microtask, so an effect-triggered read reports through the subscription
      // instead of cascading a render during the effect itself.
      await Promise.resolve();
      if (cancelled) {
        inFlight = false;
        return;
      }
      setState((previous) =>
        previous.key === key ? { ...previous, loading: true } : previous,
      );
      try {
        const next = await textLayer(root, page);
        if (cancelled) {
          return;
        }
        const shownForThisSession =
          shownRevision.current !== null && shownRevision.current.key === key
            ? shownRevision.current.revision
            : null;
        if (mode === "poll" && next.pageRevision === shownForThisSession) {
          // The page did not move: clear an earlier poll's error, keep the view.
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
        if (!cancelled) {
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
  return { view: shown.view, error: shown.error, loading: shown.loading, refresh };
}
