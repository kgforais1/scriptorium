// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { PageView, SearchResponse } from "../../lib/bookTypes";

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

import { pageLabel } from "./labels";
import { SearchBar } from "./SearchBar";
import { useSearch } from "./useSearch";

const PAGES: PageView[] = [0, 1, 2, 3].map((page) => ({
  path: `/r/${page}.png`,
  width: 100,
  height: 150,
  pageLabel: page === 2 ? "xiv" : null,
}));

function hit(page: number) {
  return {
    page,
    source: "ocr" as const,
    pageRevision: `page:${page}`,
    before: "a ",
    matched: "needle",
    after: " b",
    marks: [{ line: 0, wordStart: 0, wordEnd: 0 }],
  };
}

function response(overrides: Partial<SearchResponse> = {}): SearchResponse {
  return {
    query: "needle",
    total: 2,
    truncated: false,
    indexTruncated: false,
    indexedPages: 4,
    textPages: 4,
    unreadablePages: 0,
    bookTextRevision: "rev-1",
    hits: [hit(2), hit(3)],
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
let jumps: number[];

function Harness({ ocrActive = false }: Readonly<{ ocrActive?: boolean }>) {
  const search = useSearch("/r", (page) => jumps.push(page));
  return (
    <SearchBar
      search={search}
      labelForPage={(page) => pageLabel(PAGES[page]?.pageLabel, page)}
      pageCount={PAGES.length}
      ocrActive={ocrActive}
    />
  );
}

function mount(ocrActive = false) {
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  act(() => root.render(<Harness ocrActive={ocrActive} />));
}

const input = () => container.querySelector<HTMLInputElement>(".reader__search-input")!;
const options = () => [...container.querySelectorAll<HTMLButtonElement>('[role="option"]')];

function type(value: string) {
  const field = input();
  const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set;
  act(() => {
    setter?.call(field, value);
    field.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

function press(target: Element, key: string) {
  act(() => {
    target.dispatchEvent(
      new KeyboardEvent("keydown", { key, bubbles: true, cancelable: true }),
    );
  });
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

describe("SearchBar shortcut", () => {
  it("focuses and selects the field on Ctrl/Cmd+F, unless another field has the key", () => {
    mount();
    const textarea = document.createElement("textarea");
    document.body.append(textarea);
    textarea.focus();
    const inField = new KeyboardEvent("keydown", {
      key: "f",
      ctrlKey: true,
      bubbles: true,
      cancelable: true,
    });
    act(() => textarea.dispatchEvent(inField));
    expect(inField.defaultPrevented).toBe(false);
    expect(document.activeElement).toBe(textarea);

    type("needle");
    const shortcut = new KeyboardEvent("keydown", {
      key: "f",
      metaKey: true,
      bubbles: true,
      cancelable: true,
    });
    act(() => document.dispatchEvent(shortcut));
    expect(shortcut.defaultPrevented).toBe(true);
    expect(document.activeElement).toBe(input());
    // The field is focused and its text selected, ready to be replaced.
    expect(input().selectionStart).toBe(0);
    expect(input().selectionEnd).toBe("needle".length);
    textarea.remove();
  });
});

describe("SearchBar results", () => {
  it("lists hits with their page labels and the matched span marked", async () => {
    mount();
    type("needle");
    await advance(200);

    const items = options();
    expect(items).toHaveLength(2);
    expect(items[0].textContent).toContain("xiv");
    expect(items[1].textContent).toContain("4");
    expect(container.querySelector(".reader__search-snippet mark")?.textContent).toBe(
      "needle",
    );
    expect(container.querySelector(".reader__search-count")?.textContent).toBe(
      "1 of 2",
    );
  });

  it("shows incomplete coverage, no text, and no matches separately", async () => {
    api.searchText
      .mockResolvedValueOnce(
        response({ total: 0, hits: [], indexTruncated: true, indexedPages: 2 }),
      )
      .mockResolvedValueOnce(response({ total: 0, hits: [], textPages: 0 }))
      .mockResolvedValueOnce(response({ total: 0, hits: [] }));
    mount();

    type("a");
    await advance(200);
    expect(container.textContent).toContain("Search covers the first 2 of 4 pages.");
    expect(container.textContent).toContain("No matches in the first 2 of 4 pages.");

    type("ab");
    await advance(200);
    expect(container.textContent).toContain("This book has no searchable text yet.");

    type("abc");
    await advance(200);
    expect(container.textContent).toContain("No matches.");
    // aria-controls must point at a real element even with nothing to list.
    const controls = input().getAttribute("aria-controls");
    expect(controls).not.toBeNull();
    expect(document.getElementById(controls!)).not.toBeNull();
  });

  it("warns that results may be incomplete while recognition runs", async () => {
    mount(true);
    type("needle");
    await advance(200);
    expect(container.textContent).toContain(
      "Text recognition is still running, so results may be incomplete.",
    );

    // The same search once recognition has finished shows no warning.
    act(() => root.render(<Harness ocrActive={false} />));
    expect(container.textContent).not.toContain("Text recognition is still running");
  });

  it("does not call a whitespace-only query a book with no text", async () => {
    api.searchText.mockResolvedValueOnce(
      response({ query: " ", total: 0, hits: [], textPages: 0 }),
    );
    mount();
    type(" ");
    await advance(200);
    expect(container.textContent).toContain("Type a word to search.");
    expect(container.textContent).not.toContain("no searchable text");
  });

  it("renders a query-too-long error inline", async () => {
    api.searchText.mockRejectedValueOnce({
      kind: "queryTooLong",
      message: "query too long — 200 characters after normalization",
    });
    mount();
    type("x");
    await advance(200);
    expect(container.querySelector('[role="alert"]')?.textContent).toBe(
      "query too long — 200 characters after normalization",
    );

    // The next keystroke clears the old error before its own query runs.
    type("xy");
    expect(container.querySelector('[role="alert"]')).toBeNull();
  });
});

describe("SearchBar keyboard", () => {
  it("moves into the list, returns on Escape, and jumps on activation", async () => {
    mount();
    type("needle");
    await advance(200);
    input().focus();

    press(input(), "ArrowDown");
    expect(document.activeElement).toBe(options()[0]);

    press(options()[0], "Escape");
    expect(document.activeElement).toBe(input());

    // Page-turn keys must not reach the reader while the list has focus.
    press(input(), "ArrowDown");
    const pageHandler = vi.fn();
    window.addEventListener("keydown", pageHandler);
    press(options()[0], "ArrowRight");
    press(options()[0], "PageDown");
    window.removeEventListener("keydown", pageHandler);
    expect(pageHandler).not.toHaveBeenCalled();

    // The step buttons sit outside the listbox but get the same guard.
    const step = container.querySelector<HTMLButtonElement>('[aria-label="Next match"]')!;
    step.focus();
    const stepHandler = vi.fn();
    window.addEventListener("keydown", stepHandler);
    press(step, "ArrowRight");
    press(step, "Home");
    press(step, "End");
    window.removeEventListener("keydown", stepHandler);
    expect(stepHandler).not.toHaveBeenCalled();
    press(step, "Escape");
    expect(document.activeElement).toBe(input());

    act(() => options()[1].click());
    expect(jumps).toEqual([3]);
    expect(options()[1].getAttribute("aria-selected")).toBe("true");
  });

  it("clears the query on Escape in the field and stops the event", async () => {
    mount();
    type("needle");
    await advance(200);
    const field = input();
    field.focus();
    const escape = new KeyboardEvent("keydown", {
      key: "Escape",
      bubbles: true,
      cancelable: true,
    });
    const windowKey = vi.fn();
    window.addEventListener("keydown", windowKey);
    act(() => field.dispatchEvent(escape));
    window.removeEventListener("keydown", windowKey);
    expect(windowKey).not.toHaveBeenCalled();
    expect(escape.defaultPrevented).toBe(true);
    expect(field.value).toBe("");
    expect(options()).toHaveLength(0);
  });
});
