// @vitest-environment jsdom
import { act, useEffect } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { SearchResponse } from "../../lib/bookTypes";

// React only treats `act` as the test scope when the environment says so.
(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const api = vi.hoisted(() => ({
  searchText: vi.fn(),
  bookTextRevision: vi.fn(),
  onOcrProgress: vi.fn(),
  onOcrState: vi.fn(),
  onTextChanged: vi.fn(),
}));
vi.mock("../../lib/api", () => api);

import { marksForHits, marksForSearch, useSearch, type SearchHandle } from "./useSearch";

function hit(page: number, wordStart = 0, wordEnd = 0) {
  return {
    page,
    source: "ocr" as const,
    pageRevision: `page:${page}`,
    before: "a ",
    matched: "needle",
    after: " b",
    marks: [{ line: 0, wordStart, wordEnd }],
  };
}

function response(overrides: Partial<SearchResponse> = {}): SearchResponse {
  return {
    query: "needle",
    total: 1,
    truncated: false,
    indexTruncated: false,
    indexedPages: 10,
    textPages: 10,
    unreadablePages: 0,
    bookTextRevision: "rev-1",
    hits: [hit(3)],
    ...overrides,
  };
}

function flush() {
  return act(async () => {
    for (let i = 0; i < 6; i += 1) {
      await Promise.resolve();
    }
  });
}

async function advance(ms: number) {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(ms);
  });
  await flush();
}

let container: HTMLDivElement;
let root: Root;
let handle: SearchHandle;
let jumps: number[];

function Harness() {
  const state = useSearch("/r", (page) => jumps.push(page));
  useEffect(() => {
    handle = state;
  });
  return <output>{state.result?.total ?? "none"}</output>;
}

function mount() {
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  act(() => root.render(<Harness />));
}

function type(query: string) {
  act(() => handle.setQuery(query));
}

beforeEach(() => {
  jumps = [];
  vi.useFakeTimers();
  Object.values(api).forEach((fn) => fn.mockReset());
  api.onOcrProgress.mockResolvedValue(vi.fn());
  api.onOcrState.mockResolvedValue(vi.fn());
  api.onTextChanged.mockResolvedValue(vi.fn());
  api.bookTextRevision.mockResolvedValue("rev-1");
  api.searchText.mockResolvedValue(response());
});

afterEach(() => {
  act(() => root.unmount());
  container.remove();
  vi.useRealTimers();
});

describe("useSearch query flow", () => {
  it("debounces typing and drops a response the newer query superseded", async () => {
    let settleFirst!: (value: SearchResponse) => void;
    api.searchText
      .mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            settleFirst = resolve;
          }),
      )
      .mockResolvedValueOnce(response({ total: 2 }));
    mount();

    type("nee");
    await advance(200);
    expect(api.searchText).toHaveBeenCalledTimes(1);
    expect(api.searchText).toHaveBeenLastCalledWith("/r", "nee");

    type("needle");
    await advance(200);
    expect(api.searchText).toHaveBeenCalledTimes(2);
    expect(handle.result?.total).toBe(2);

    // The first query now answers late; it must not overwrite the newer result.
    await act(async () => {
      settleFirst(response({ total: 9 }));
      await Promise.resolve();
    });
    expect(handle.result?.total).toBe(2);
  });

  it("clears the results for an empty query", async () => {
    mount();
    type("needle");
    await advance(200);
    expect(handle.result?.total).toBe(1);
    expect(handle.open).toBe(true);

    type("");
    await flush();
    expect(handle.result).toBeNull();
    expect(handle.open).toBe(false);
    expect(handle.active).toBe(-1);
  });
});

describe("useSearch freshness", () => {
  it("re-runs only when the polled book text revision moves", async () => {
    mount();
    type("needle");
    await advance(200);
    expect(api.searchText).toHaveBeenCalledTimes(1);

    api.bookTextRevision.mockResolvedValue("rev-1");
    await advance(2000);
    expect(api.searchText).toHaveBeenCalledTimes(1);

    api.bookTextRevision.mockResolvedValue("rev-2");
    await advance(2000);
    expect(api.searchText).toHaveBeenCalledTimes(2);
  });

  it("seeds the poll baseline after an error instead of retrying forever", async () => {
    api.searchText.mockRejectedValueOnce({ kind: "queryTooLong", message: "too long" });
    mount();
    type("x");
    await advance(200);
    expect(handle.error?.kind).toBe("queryTooLong");

    // No response ever applied, so the poll has no baseline. It must adopt one, not re-run.
    await advance(2000);
    await advance(2000);
    expect(api.searchText).toHaveBeenCalledTimes(1);
  });

  it("re-runs on same-instance text and OCR events for its own book", async () => {
    mount();
    type("needle");
    await advance(200);
    expect(api.searchText).toHaveBeenCalledTimes(1);

    const changed = api.onTextChanged.mock.calls[0][0] as (event: unknown) => void;
    act(() =>
      changed({ root: "/other", page: 0, revision: "r", pageRevision: "page:0" }),
    );
    await flush();
    expect(api.searchText).toHaveBeenCalledTimes(1);

    act(() =>
      changed({ root: "/r", page: 0, revision: "r", pageRevision: "page:0" }),
    );
    await flush();
    expect(api.searchText).toHaveBeenCalledTimes(2);

    const progress = api.onOcrProgress.mock.calls[0][0] as (event: unknown) => void;
    act(() => progress({ root: "/r", seq: 1, done: 1, failed: 0, total: 2 }));
    await flush();
    expect(api.searchText).toHaveBeenCalledTimes(3);

    const state = api.onOcrState.mock.calls[0][0] as (event: unknown) => void;
    act(() => state({ root: "/r", seq: 2, state: "finished" }));
    await flush();
    expect(api.searchText).toHaveBeenCalledTimes(4);
  });
});

describe("useSearch active hit", () => {
  it("restarts at the first hit when a refresh carries a newer query", async () => {
    api.searchText
      .mockResolvedValueOnce(response({ total: 2, hits: [hit(3), hit(7)] }))
      .mockResolvedValueOnce(
        response({ query: "other", total: 2, hits: [hit(5), hit(8)] }),
      );
    mount();
    type("needle");
    await advance(200);
    act(() => handle.select(1));
    expect(handle.active).toBe(1);

    // A text event refreshes the newly typed query before its debounce fires.
    type("other");
    const changed = api.onTextChanged.mock.calls[0][0] as (event: unknown) => void;
    act(() =>
      changed({ root: "/r", page: 0, revision: "r", pageRevision: "page:0" }),
    );
    await flush();
    expect(handle.result?.query).toBe("other");
    expect(handle.active).toBe(0);
  });
});

describe("useSearch hit navigation", () => {
  it("does not navigate through hits of an older query", async () => {
    api.searchText.mockResolvedValueOnce(response({ total: 1, hits: [hit(3)] }));
    mount();
    type("needle");
    await advance(200);

    // The new query has no response yet; the old hits must not activate.
    type("other");
    act(() => handle.jump(0));
    act(() => handle.next());
    expect(jumps).toEqual([]);
  });

  it("cycles hits in order and wraps", async () => {
    api.searchText.mockResolvedValue(
      response({ total: 2, hits: [hit(3), hit(7)] }),
    );
    mount();
    type("needle");
    await advance(200);

    // The first hit is active on arrival but the reader has not moved yet.
    act(() => handle.next());
    act(() => handle.next());
    act(() => handle.next());
    act(() => handle.previous());
    expect(jumps).toEqual([7, 3, 7, 3]);
  });
});

describe("useSearch marks", () => {
  it("keeps marks after the dropdown closes and drops them for a newer query", async () => {
    mount();
    type("needle");
    await advance(200);
    expect(handle.open).toBe(true);
    expect(handle.marks.active).toHaveLength(1);

    act(() => handle.close());
    expect(handle.open).toBe(false);
    expect(handle.marks.active).toHaveLength(1);

    // A newer typed query hides the old result's marks until its own response lands.
    type("other");
    expect(handle.marks).toEqual({});

    act(() => handle.clear());
    expect(handle.marks).toEqual({});
  });
});

describe("marksForSearch", () => {
  it("hides marks without a result or while the query is ahead of it", () => {
    const result = response({ total: 1, hits: [hit(3)] });
    expect(marksForSearch(null, "needle", 0)).toEqual({});
    expect(marksForSearch(result, "other", 0)).toEqual({});
  });

  it("returns the active and other hits for the applied query", () => {
    const result = response({ total: 2, hits: [hit(3), hit(4)] });
    const marks = marksForSearch(result, result.query, 0);
    expect(marks.active).toHaveLength(1);
    expect(marks.other).toHaveLength(1);
  });
});

describe("marksForHits", () => {
  it("marks the active hit and only visible other hits, keeping revisions", () => {
    const result = response({ total: 3, hits: [hit(3), hit(4, 1, 2), hit(9)] });
    const marks = marksForHits(result, 0, [3, 4]);
    expect(marks.active).toEqual([
      { page: 3, pageRevision: "page:3", line: 0, wordStart: 0, wordEnd: 0 },
    ]);
    expect(marks.other).toEqual([
      { page: 4, pageRevision: "page:4", line: 0, wordStart: 1, wordEnd: 2 },
    ]);
  });

  it("keeps every other hit when no visible pages are given", () => {
    const result = response({ total: 2, hits: [hit(3), hit(9)] });
    expect(marksForHits(result, 0).other).toEqual([
      { page: 9, pageRevision: "page:9", line: 0, wordStart: 0, wordEnd: 0 },
    ]);
  });

  it("returns no marks without a result", () => {
    expect(marksForHits(null, 0, [0, 1])).toEqual({});
  });
});
