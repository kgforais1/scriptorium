// @vitest-environment jsdom
import { act, useEffect } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { TextView } from "../../lib/bookTypes";

const api = vi.hoisted(() => ({
  readText: vi.fn(),
  onOcrProgress: vi.fn(),
  onOcrState: vi.fn(),
  onTextChanged: vi.fn(),
}));
vi.mock("../../lib/api", () => api);

import { usePageText, type PageTextHandle } from "./usePageText";

function textView(
  page: number,
  publishedText: string,
  pageRevision = `page:${page}`,
): TextView {
  return {
    root: "/r",
    page,
    pageRevision,
    baseRevision: `rev-${page}`,
    ocrRevision: "",
    publishedText,
    curator: null,
    ocr: null,
    pdfText: null,
    invalidReason: null,
  };
}

function flush() {
  return act(async () => {
    for (let i = 0; i < 5; i += 1) {
      await Promise.resolve();
    }
  });
}

let container: HTMLDivElement;
let root: Root;
let handle: PageTextHandle;

function Harness(props: Readonly<{ page: number }>) {
  const state = usePageText("/r", props.page, true);
  useEffect(() => {
    handle = state;
  });
  return <button type="button">{state.view?.publishedText ?? "none"}</button>;
}

function mount(page: number) {
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  act(() => root.render(<Harness page={page} />));
}

function rerender(page: number) {
  act(() => root.render(<Harness page={page} />));
}

beforeEach(() => {
  Object.values(api).forEach((fn) => fn.mockReset());
  api.onOcrProgress.mockResolvedValue(vi.fn());
  api.onOcrState.mockResolvedValue(vi.fn());
  api.onTextChanged.mockResolvedValue(vi.fn());
});

afterEach(() => {
  act(() => root.unmount());
  container.remove();
  vi.useRealTimers();
});

describe("usePageText replace guard", () => {
  it("ignores a late save result for page A after the panel switched to page B", async () => {
    api.readText.mockImplementation((_root: string, page: number) =>
      Promise.resolve(textView(page, page === 0 ? "Page A" : "Page B")),
    );
    mount(0);
    await flush();
    expect(handle.view?.page).toBe(0);
    expect(handle.view?.publishedText).toBe("Page A");
    // The save for page A captured this replace callback before the switch.
    const lateReplace = handle.replace;

    rerender(1);
    await flush();
    expect(handle.view?.page).toBe(1);
    expect(handle.view?.publishedText).toBe("Page B");

    act(() => lateReplace(textView(0, "Saved on page A")));
    await flush();
    expect(handle.view?.page).toBe(1);
    expect(handle.view?.publishedText).toBe("Page B");
  });

  it("ignores a late save result after A -> B -> A once the fresh read of page A applied", async () => {
    let readsOfPageZero = 0;
    api.readText.mockImplementation((_root: string, page: number) => {
      if (page === 0) {
        readsOfPageZero += 1;
        return Promise.resolve(
          textView(0, readsOfPageZero === 1 ? "Page A" : "Page A fresh"),
        );
      }
      return Promise.resolve(textView(page, `Page ${page}`));
    });
    mount(0);
    await flush();
    expect(handle.view?.publishedText).toBe("Page A");
    // The save for page A captured this replace during the *first* visit to page A.
    const lateReplace = handle.replace;

    rerender(1);
    await flush();
    expect(handle.view?.publishedText).toBe("Page 1");

    rerender(0);
    await flush();
    expect(handle.view?.publishedText).toBe("Page A fresh");

    act(() => lateReplace(textView(0, "Saved during the first visit")));
    await flush();
    expect(handle.view?.publishedText).toBe("Page A fresh");
  });

  it("ignores a mutation result for another page even through the current replace", async () => {
    api.readText.mockImplementation((_root: string, page: number) =>
      Promise.resolve(textView(page, `Page ${page}`)),
    );
    mount(0);
    await flush();
    act(() => handle.replace(textView(1, "Wrong page")));
    await flush();
    expect(handle.view?.page).toBe(0);
    expect(handle.view?.publishedText).toBe("Page 0");
  });

  it("clears a read error when an unchanged poll succeeds", async () => {
    vi.useFakeTimers();
    api.readText
      .mockResolvedValueOnce(textView(0, "A"))
      .mockRejectedValueOnce(new Error("poll failed"))
      .mockResolvedValueOnce(textView(0, "STALE"));
    mount(0);
    await flush();
    expect(handle.error).toBeNull();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2000);
    });
    expect(handle.error?.message).toContain("poll failed");
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2000);
    });
    await flush();
    expect(handle.error).toBeNull();
    expect(handle.view?.publishedText).toBe("A");
  });

  it("drops a poll that started before a mutation replacement", async () => {
    vi.useFakeTimers();
    let releasePoll: (view: TextView) => void = () => undefined;
    api.readText
      .mockResolvedValueOnce(textView(0, "R0", "page:1"))
      .mockImplementationOnce(
        () =>
          new Promise<TextView>((resolve) => {
            releasePoll = resolve;
          }),
      )
      .mockResolvedValue(textView(0, "R1", "page:2"));
    mount(0);
    await flush();
    expect(handle.view?.publishedText).toBe("R0");

    // The 2-second poll issues its read before the save returns.
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2000);
    });

    // The save lands and displays R1 while the poll is still in flight.
    act(() => handle.replace(textView(0, "R1", "page:2")));
    await flush();
    expect(handle.view?.publishedText).toBe("R1");

    // The pre-save poll resolves with the pre-save page: it must not overwrite R1.
    await act(async () => {
      releasePoll(textView(0, "R0", "page:1"));
    });
    await flush();
    expect(handle.view?.publishedText).toBe("R1");
  });

  it("drops a failing poll that started before a mutation replacement", async () => {
    vi.useFakeTimers();
    let releasePoll: (error: unknown) => void = () => undefined;
    api.readText
      .mockResolvedValueOnce(textView(0, "R0", "page:1"))
      .mockImplementationOnce(
        () =>
          new Promise<TextView>((_resolve, reject) => {
            releasePoll = reject;
          }),
      )
      .mockResolvedValue(textView(0, "R1", "page:2"));
    mount(0);
    await flush();
    expect(handle.view?.publishedText).toBe("R0");

    // The 2-second poll issues its read before the save returns.
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2000);
    });

    // The save lands and displays R1 while the poll is still in flight.
    act(() => handle.replace(textView(0, "R1", "page:2")));
    await flush();
    expect(handle.view?.publishedText).toBe("R1");

    // The pre-save poll rejects after the replacement: it must neither overwrite
    // the view nor surface a stale error banner.
    await act(async () => {
      releasePoll(new Error("poll failed"));
    });
    await flush();
    expect(handle.view?.publishedText).toBe("R1");
    expect(handle.error).toBeNull();
  });

  it("retains a replacement when a pre-replace read resolves before the updater runs", async () => {
    vi.useFakeTimers();
    let releaseForce: (view: TextView) => void = () => undefined;
    api.readText
      .mockResolvedValueOnce(textView(0, "R0", "page:1"))
      .mockImplementationOnce(
        () =>
          new Promise<TextView>((resolve) => {
            releaseForce = resolve;
          }),
      )
      .mockResolvedValue(textView(0, "R1", "page:2"));
    mount(0);
    await flush();
    expect(handle.view?.publishedText).toBe("R0");

    // A foreground refresh starts its read and holds it open: it captured the pre-save page.
    act(() => {
      handle.refresh();
    });

    // The save returns R1 and calls replace, but React has not run the queued updater yet.
    // The held read then resolves into the same batch, after the replacement was queued: the
    // read must be dropped, not applied on top of R1.
    await act(async () => {
      handle.replace(textView(0, "R1", "page:2"));
      releaseForce(textView(0, "R0", "page:1"));
      await Promise.resolve();
      await Promise.resolve();
    });
    await flush();
    expect(handle.view?.publishedText).toBe("R1");
    expect(handle.view?.pageRevision).toBe("page:2");
  });

  it("shows a restored earlier revision after replace moved the displayed one", async () => {
    vi.useFakeTimers();
    // The text-event subscription fails, so only the poll can notice external changes.
    api.onTextChanged.mockRejectedValue(new Error("no events"));
    api.readText.mockResolvedValueOnce(textView(0, "R0", "page:1"));
    mount(0);
    await flush();
    expect(handle.view?.publishedText).toBe("R0");

    // A save returns R1; replace displays it while the effect's read state is untouched.
    act(() => handle.replace(textView(0, "R1", "page:2")));
    await flush();
    expect(handle.view?.publishedText).toBe("R1");

    // Another process restores the byte-identical R0 file, so the poll sees the earlier
    // revision again and must display it.
    api.readText.mockResolvedValue(textView(0, "R0 restored", "page:1"));
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2000);
    });
    await flush();
    expect(handle.view?.publishedText).toBe("R0 restored");
  });
});
