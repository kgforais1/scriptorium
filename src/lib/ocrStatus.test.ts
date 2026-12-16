import { describe, expect, it } from "vitest";
import type { OcrStatus } from "./bookTypes";
import {
  applyProgress,
  applyQuery,
  applyState,
  canResume,
  menuAvailability,
  shouldPoll,
  statusText,
  viewFromStatus,
  isOcrBusy,
  panelBusyText,
  reviewedStatus,
  skipStatus,
} from "./ocrStatus";

function status(overrides: Partial<OcrStatus> = {}): OcrStatus {
  return {
    root: "/r",
    seq: 3,
    state: "running",
    reason: null,
    pages: { "0": { status: "done", imageSha256: "a", runId: "r1" } },
    summary: { pages: 5, done: 2, failed: 1, pending: 1, skipped: 1, withText: 2 },
    ...overrides,
  };
}

describe("viewFromStatus", () => {
  it("maps every summary count", () => {
    expect(viewFromStatus(status())).toEqual({
      root: "/r",
      seq: 3,
      state: "running",
      reason: null,
      done: 2,
      failed: 1,
      total: 5,
      pending: 1,
      skipped: 1,
      pages: { "0": { status: "done", imageSha256: "a", runId: "r1" } },
    });
  });
});

describe("text panel wording", () => {
  it("marks running, cancelling, and busy as read-only and explains why", () => {
    for (const state of ["running", "cancelling", "busy"] as const) {
      const view = viewFromStatus(status({ state }));
      expect(isOcrBusy(view)).toBe(true);
      expect(panelBusyText(view)).not.toBeNull();
    }
    for (const state of ["idle", "finished", "unavailable"] as const) {
      const view = viewFromStatus(status({ state }));
      expect(isOcrBusy(view)).toBe(false);
      expect(panelBusyText(view)).toBeNull();
    }
    expect(isOcrBusy(null)).toBe(false);
    expect(panelBusyText(null)).toBeNull();
  });

  it("uses reviewed and skip wording that does not depend on colour", () => {
    expect(reviewedStatus(true)).toBe("Reviewed");
    expect(reviewedStatus(false)).toBe("Not reviewed");
    expect(skipStatus(true)).toBe("Do not OCR");
    expect(skipStatus(false)).toBe("OCR allowed");
    expect(skipStatus(null)).toBe("OCR allowed");
  });
});

describe("applyQuery", () => {
  it("accepts the first query", () => {
    expect(applyQuery(null, status()).state).toBe("running");
  });

  it("ignores a lower seq", () => {
    const current = viewFromStatus(status());
    expect(applyQuery(current, status({ seq: 2 }))).toBe(current);
  });

  it("accepts an equal seq", () => {
    const current = viewFromStatus(status());
    expect(applyQuery(current, status({ state: "finished", seq: 3 })).state).toBe(
      "finished",
    );
  });

  it("never lets busy replace a local running or cancelling state", () => {
    const running = viewFromStatus(status({ state: "running" }));
    expect(applyQuery(running, status({ state: "busy", seq: 4 }))).toBe(running);
    const cancelling = viewFromStatus(status({ state: "cancelling" }));
    expect(applyQuery(cancelling, status({ state: "busy", seq: 4 }))).toBe(
      cancelling,
    );
  });

  it("ignores a query for another root", () => {
    const current = viewFromStatus(status());
    expect(applyQuery(current, status({ root: "/other", seq: 9 }))).toBe(current);
  });

  it("lets busy replace idle", () => {
    const idle = viewFromStatus(status({ state: "idle" }));
    expect(applyQuery(idle, status({ state: "busy", seq: 4 })).state).toBe("busy");
  });
});

describe("applyProgress", () => {
  it("updates counts and derives pending without counting skipped pages", () => {
    const current = viewFromStatus(status({ state: "running" }));
    const next = applyProgress(current, {
      root: "/r",
      seq: 4,
      done: 3,
      failed: 1,
      total: 5,
    });
    expect(next).toMatchObject({ seq: 4, done: 3, failed: 1, pending: 0 });
  });

  it("ignores another root or a non-higher seq", () => {
    const current = viewFromStatus(status());
    expect(applyProgress(current, { root: "/x", seq: 9, done: 1, failed: 0, total: 5 })).toBe(current);
    expect(applyProgress(current, { root: "/r", seq: 3, done: 1, failed: 0, total: 5 })).toBe(current);
  });
});

describe("applyState", () => {
  it("adopts a higher state and clears a stale reason on running", () => {
    const unavailable = viewFromStatus(
      status({ state: "unavailable", reason: "missing engine", seq: 2 }),
    );
    const running = applyState(unavailable, {
      root: "/r",
      seq: 3,
      state: "running",
    });
    expect(running?.reason).toBeNull();
    expect(running?.state).toBe("running");
  });

  it("keeps an unavailable reason and pending pages on finished", () => {
    const current = viewFromStatus(status({ state: "running" }));
    const unavailable = applyState(current, {
      root: "/r",
      seq: 4,
      state: "unavailable",
      reason: "disk",
    });
    expect(unavailable?.reason).toBe("disk");
    const finished = applyState(current, { root: "/r", seq: 5, state: "finished" });
    expect(finished?.pending).toBe(1);
    expect(canResume(finished)).toBe(true);
  });

  it("ignores a lower seq or another root", () => {
    const current = viewFromStatus(status());
    expect(applyState(current, { root: "/r", seq: 2, state: "finished" })).toBe(current);
    expect(applyState(current, { root: "/x", seq: 9, state: "finished" })).toBe(current);
  });
});

describe("polling and actions", () => {
  it("polls only in idle, finished, or busy", () => {
    expect(shouldPoll(null)).toBe(true);
    for (const state of ["idle", "finished", "busy"] as const) {
      expect(shouldPoll(viewFromStatus(status({ state })))).toBe(true);
    }
    for (const state of ["running", "cancelling", "unavailable"] as const) {
      expect(shouldPoll(viewFromStatus(status({ state })))).toBe(false);
    }
  });

  it("offers Resume only with unfinished work in a waiting state", () => {
    expect(canResume(viewFromStatus(status({ state: "idle" })))).toBe(true);
    expect(canResume(viewFromStatus(status({ state: "running" })))).toBe(false);
    expect(
      canResume(
        viewFromStatus(
          status({
            state: "finished",
            summary: { pages: 2, done: 2, failed: 0, pending: 0, skipped: 0, withText: 2 },
          }),
        ),
      ),
    ).toBe(false);
  });

  it("disables Recognise again while busy or cancelling and Stop outside running or cancelling", () => {
    expect(menuAvailability(viewFromStatus(status({ state: "busy" })))).toEqual({
      rerun: false,
      stop: false,
      resume: false,
    });
    expect(menuAvailability(viewFromStatus(status({ state: "running" })))).toEqual({
      rerun: true,
      stop: true,
      resume: false,
    });
    expect(menuAvailability(viewFromStatus(status({ state: "cancelling" })))).toEqual({
      rerun: false,
      stop: true,
      resume: false,
    });
  });
});

describe("statusText", () => {
  it("renders each state", () => {
    expect(statusText(null)).toBeNull();
    expect(statusText(viewFromStatus(status({ state: "idle" })))).toBeNull();
    expect(statusText(viewFromStatus(status({ state: "running" })))).toBe(
      "Reading text… 3 of 5",
    );
    expect(statusText(viewFromStatus(status({ state: "cancelling" })))).toBe("Stopping…");
    expect(statusText(viewFromStatus(status({ state: "busy" })))).toBe(
      "Reading text in another window",
    );
    expect(
      statusText(
        viewFromStatus(
          status({
            state: "finished",
            summary: { pages: 5, done: 4, failed: 1, pending: 0, skipped: 0, withText: 4 },
          }),
        ),
      ),
    ).toBe("Text ready, 1 page failed");
    expect(
      statusText(
        viewFromStatus(
          status({
            state: "finished",
            summary: { pages: 5, done: 3, failed: 0, pending: 2, skipped: 0, withText: 3 },
          }),
        ),
      ),
    ).toBe("Text incomplete, 2 pages left");
    expect(
      statusText(
        viewFromStatus(status({ state: "unavailable", reason: "missing engine" })),
      ),
    ).toBe("Text recognition unavailable: missing engine");
  });
});
