//! The reader's OCR view and its event/query ordering, kept pure so it is unit-testable.

import type { OcrPageStatus, OcrState, OcrStatus } from "./bookTypes";

/** The reduced OCR state the header renders. */
export interface OcrView {
  /** The book, simplified like `BookView.root`. */
  root: string;
  /** The last applied event or query number. */
  seq: number;
  /** The lifecycle state. */
  state: OcrState;
  /** Why OCR is unavailable, or null. */
  reason: string | null;
  /** Pages whose layer is current. */
  done: number;
  /** Pages whose last attempt failed. */
  failed: number;
  /** Every page in the book. */
  total: number;
  /** Pages not attempted yet or stale. */
  pending: number;
  /** Pages the curator skipped. */
  skipped: number;
  /** Per-page statuses from the last query. */
  pages: Record<string, OcrPageStatus>;
}

/** Reduce a command/query snapshot. */
export function viewFromStatus(status: OcrStatus): OcrView {
  return {
    root: status.root,
    seq: status.seq,
    state: status.state,
    reason: status.reason ?? null,
    done: status.summary.done,
    failed: status.summary.failed,
    total: status.summary.pages,
    pending: status.summary.pending,
    skipped: status.summary.skipped,
    pages: status.pages,
  };
}

/** Apply a query result unless a newer local state already exists. */
export function applyQuery(
  current: OcrView | null,
  status: OcrStatus,
): OcrView {
  const next = viewFromStatus(status);
  if (current === null) {
    return next;
  }
  if (next.root !== current.root) {
    return current;
  }
  if (next.seq < current.seq) {
    return current;
  }
  if (
    next.state === "busy" &&
    (current.state === "running" || current.state === "cancelling")
  ) {
    return current;
  }
  return next;
}

/** Apply a throttled progress event. */
export function applyProgress(
  current: OcrView | null,
  event: { root: string; seq: number; done: number; failed: number; total: number },
): OcrView | null {
  if (current === null) {
    return current;
  }
  if (event.root !== current.root || event.seq <= current.seq) {
    return current;
  }
  return {
    ...current,
    seq: event.seq,
    done: event.done,
    failed: event.failed,
    total: event.total,
    pending: Math.max(
      0,
      event.total - event.done - event.failed - current.skipped,
    ),
  };
}

/** Apply a lifecycle event. */
export function applyState(
  current: OcrView | null,
  event: { root: string; seq: number; state: OcrState; reason?: string },
): OcrView | null {
  if (current === null) {
    return current;
  }
  if (event.root !== current.root || event.seq <= current.seq) {
    return current;
  }
  return {
    ...current,
    seq: event.seq,
    state: event.state,
    reason: event.reason ?? null,
    // Keep the count: a stop can finish with pages still pending, and the final progress
    // event already reports the true count for a complete run. Zeroing here would disable
    // Resume until the next poll.
    pending: current.pending,
  };
}

/** Whether the hook should poll while showing this state. */
export function shouldPoll(view: OcrView | null): boolean {
  return (
    view === null ||
    view.state === "idle" ||
    view.state === "finished" ||
    view.state === "busy"
  );
}

/** Whether Resume should offer to run unfinished pages. */
export function canResume(view: OcrView | null): boolean {
  if (view === null) {
    return false;
  }
  const waits =
    view.state === "idle" ||
    view.state === "finished" ||
    view.state === "unavailable";
  return waits && (view.pending > 0 || view.failed > 0);
}

/** Which Text-menu actions are available. */
export function menuAvailability(view: OcrView | null): {
  rerun: boolean;
  stop: boolean;
  resume: boolean;
} {
  return {
    rerun:
      view !== null && view.state !== "busy" && view.state !== "cancelling",
    stop:
      view !== null &&
      (view.state === "running" || view.state === "cancelling"),
    resume: canResume(view),
  };
}

/** The status line for the header, or null when there is nothing to say. */
export function statusText(view: OcrView | null): string | null {
  if (view === null) {
    return null;
  }
  switch (view.state) {
    case "running":
      return `Reading text… ${view.done + view.failed} of ${view.total}`;
    case "cancelling":
      return "Stopping…";
    case "finished": {
      if (view.pending > 0) {
        const suffix = view.pending === 1 ? "" : "s";
        return `Text incomplete, ${view.pending} page${suffix} left`;
      }
      if (view.failed === 0) {
        return "Text ready";
      }
      const suffix = view.failed === 1 ? "" : "s";
      return `Text ready, ${view.failed} page${suffix} failed`;
    }
    case "busy":
      return "Reading text in another window";
    case "unavailable":
      if (view.reason === null) {
        return "Text recognition unavailable";
      }
      return `Text recognition unavailable: ${view.reason}`;
    case "idle":
      return null;
  }
}

/** Whether an OCR job or another window currently owns the book's write lock. */
export function isOcrBusy(view: OcrView | null): boolean {
  return (
    view !== null &&
    (view.state === "running" ||
      view.state === "cancelling" ||
      view.state === "busy")
  );
}

/** The read-only note shown in the text panel while OCR works, or null. */
export function panelBusyText(view: OcrView | null): string | null {
  if (view === null) {
    return null;
  }
  switch (view.state) {
    case "running":
      return "Reading text… Editing resumes when it finishes.";
    case "cancelling":
      return "Stopping text recognition… Editing resumes when it finishes.";
    case "busy":
      return "Reading text in another window. Editing resumes when it finishes.";
    default:
      return null;
  }
}

/** Short wording for a page's reviewed state. */
export function reviewedStatus(reviewed: boolean): string {
  return reviewed ? "Reviewed" : "Not reviewed";
}

/** Short wording for a page's skip marker. */
export function skipStatus(skipped: boolean | null): string {
  return skipped === true ? "Do not OCR" : "OCR allowed";
}
