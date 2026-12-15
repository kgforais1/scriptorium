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

function textView(page: number, publishedText: string): TextView {
  return {
    root: "/r",
    page,
    pageRevision: `page:${page}`,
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
});
