//! The reader's OCR subscription: events first, then a query, then a five-second poll.

import { useCallback, useEffect, useState } from "react";
import {
  cancelOcr,
  ocrStatus,
  onOcrProgress,
  onOcrState,
  runOcr,
} from "../../lib/api";
import type { CommandError, OcrProgress, OcrStateEvent, OcrStatus } from "../../lib/bookTypes";
import { toCommandError } from "../../lib/errors";
import {
  applyProgress,
  applyQuery,
  applyState,
  shouldPoll,
  type OcrView,
} from "../../lib/ocrStatus";

/** What the reader header needs from the OCR subscription. */
export interface OcrStatusHandle {
  /** The latest view, or null before the first query. */
  view: OcrView | null;
  /** The last query, listener, poll, or action failure. */
  error: CommandError | null;
  /** Re-run every non-skipped page. */
  rerun: () => void;
  /** Ask the running job to stop. */
  stop: () => void;
  /** Run only unfinished pages. */
  resume: () => void;
}

type Incoming =
  | { kind: "progress"; event: OcrProgress }
  | { kind: "state"; event: OcrStateEvent };

function applyIncoming(view: OcrView | null, incoming: Incoming): OcrView | null {
  return incoming.kind === "progress"
    ? applyProgress(view, incoming.event)
    : applyState(view, incoming.event);
}

/**
 * Subscribe to a book's OCR events, query its status, and poll while it is idle, finished, or
 * busy. Events are buffered until the initial query lands, then replayed by `seq`.
 *
 * @param root - The `root` of the open `BookView`.
 * @returns The latest view, an error for the header, and the three Text actions.
 */
export function useOcrStatus(root: string): OcrStatusHandle {
  const [view, setView] = useState<OcrView | null>(null);
  const [error, setError] = useState<CommandError | null>(null);
  // The root whose listener setup failed, if any; polling is then the only update path.
  const [degradedRoot, setDegradedRoot] = useState<string | null>(null);

  const refresh = useCallback(async () => {
    try {
      const status = await ocrStatus(root);
      setView((current) => applyQuery(current, status));
      setError(null);
    } catch (error_) {
      setError(toCommandError(error_));
    }
  }, [root]);

  useEffect(() => {
    let cancelled = false;
    let failed = false;
    let unlisten: Array<() => void> = [];
    let querying = true;
    const buffered: Incoming[] = [];
    const push = (incoming: Incoming) => {
      if (querying) {
        buffered.push(incoming);
        return;
      }
      setView((current) => applyIncoming(current, incoming));
    };
    const keep = (stop: () => void) => {
      if (cancelled || failed) {
        stop();
      } else {
        unlisten.push(stop);
      }
    };
    const fail = (error_: unknown) => {
      failed = true;
      querying = false;
      unlisten.forEach((stop) => stop());
      unlisten = [];
      if (!cancelled) {
        setDegradedRoot(root);
        setError(toCommandError(error_));
      }
    };
    const progress = onOcrProgress((event) =>
      push({ kind: "progress", event }),
    )
      .then(keep)
      .catch(fail);
    const state = onOcrState((event) => push({ kind: "state", event }))
      .then(keep)
      .catch(fail);
    Promise.allSettled([progress, state])
      .then(async (results) => {
        if (
          cancelled ||
          failed ||
          results.some((result) => result.status === "rejected")
        ) {
          return;
        }
        try {
          const status = await ocrStatus(root);
          if (cancelled) {
            return;
          }
          querying = false;
          // Sort by seq outside the updater: React may run an updater twice, and a second
          // run must not see an emptied buffer. Replay order is seq, not arrival order.
          const replay = buffered
            .splice(0)
            .sort((left, right) => left.event.seq - right.event.seq);
          setView((current) => {
            let next: OcrView | null = applyQuery(current, status);
            for (const incoming of replay) {
              next = applyIncoming(next, incoming);
            }
            return next;
          });
          setError(null);
        } catch (error_) {
          querying = false;
          if (!cancelled) {
            setError(toCommandError(error_));
          }
        }
      })
      .catch(fail);
    return () => {
      cancelled = true;
      unlisten.forEach((stop) => stop());
      unlisten = [];
    };
  }, [root]);

  // Poll only after the first result (view or error); before that the subscribe/query
  // sequence is still in flight. Without listeners, poll in every state, or an update to
  // running/cancelling would never be seen to end.
  const poll =
    degradedRoot === root ||
    ((view !== null || error !== null) && shouldPoll(view));
  useEffect(() => {
    if (!poll) {
      return;
    }
    const timer = setInterval(() => {
      void refresh();
    }, 5000);
    return () => clearInterval(timer);
  }, [poll, refresh]);

  const applyAction = useCallback(
    async (action: Promise<OcrStatus>) => {
      try {
        const status = await action;
        setView((current) => applyQuery(current, status));
        setError(null);
      } catch (error_) {
        setError(toCommandError(error_));
      }
    },
    [],
  );

  return {
    view,
    error,
    rerun: () => void applyAction(runOcr(root, true)),
    stop: () => void applyAction(cancelOcr(root)),
    resume: () => void applyAction(runOcr(root, false)),
  };
}
