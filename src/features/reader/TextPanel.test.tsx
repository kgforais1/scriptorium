// @vitest-environment jsdom
// policy:file-size allow=900 reason=panel read-only, refresh, editing, import, history, review, skip, repair, and focus tests share one mock API
import { act, useState } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type {
  OcrLayerView,
  TextChangedEvent,
  TextLayerView,
  TextView,
} from "../../lib/bookTypes";
import type { OcrView } from "../../lib/ocrStatus";
import { DEFAULT_TEXT_SETTINGS, type TextSettings } from "../../lib/settings";

const api = vi.hoisted(() => ({
  readText: vi.fn(),
  onOcrProgress: vi.fn(),
  onOcrState: vi.fn(),
  onTextChanged: vi.fn(),
  runOcr: vi.fn(),
  cancelOcr: vi.fn(),
  ocrStatus: vi.fn(),
  saveText: vi.fn(),
  importText: vi.fn(),
  pickTextFile: vi.fn(),
  restoreText: vi.fn(),
  setTextReviewed: vi.fn(),
  setTextSkipped: vi.fn(),
  repairTextPage: vi.fn(),
  newTextChangeId: vi.fn(),
}));
vi.mock("../../lib/api", () => api);

import { TextPanel } from "./TextPanel";

function ocrLayer(confs: number[]): OcrLayerView {
  return {
    engine: "test 1",
    generatedAt: "2026-12-14T00:00:00Z",
    runId: "run-1",
    imageSha256: "a".repeat(64),
    text: confs.map((_, index) => `w${index}`).join(" "),
    lines: [
      {
        bbox: [0.1, 0.1, 0.8, 0.1],
        words: confs.map((conf, index) => ({
          text: `w${index}`,
          bbox: [0.1 + index * 0.1, 0.1, 0.08, 0.1],
          conf,
        })),
      },
    ],
  };
}

function layer(overrides: Partial<TextLayerView> = {}): TextLayerView {
  return {
    text: "One two",
    lines: [
      {
        text: "One two",
        bbox: [0.1, 0.1, 0.8, 0.1],
        words: [
          { text: "One", bbox: [0.1, 0.1, 0.3, 0.1] },
          { text: "two", bbox: [0.5, 0.1, 0.4, 0.1] },
        ],
      },
    ],
    reviewed: false,
    reviewedAt: null,
    skipped: null,
    legacy: false,
    lastChangeId: null,
    repair: null,
    history: [],
    ...overrides,
  };
}

function setInput(input: HTMLInputElement, value: string) {
  const setter = Object.getOwnPropertyDescriptor(
    HTMLInputElement.prototype,
    "value",
  )?.set;
  setter?.call(input, value);
  input.dispatchEvent(new Event("input", { bubbles: true }));
}

function textView(overrides: Partial<TextView> = {}): TextView {
  return {
    root: "/r",
    page: 0,
    pageRevision: "page:1",
    baseRevision: "rev-1",
    ocrRevision: "ocr:token-1",
    publishedText: "Hello world",
    curator: null,
    ocr: null,
    pdfText: null,
    invalidReason: null,
    ...overrides,
  };
}

function ocrView(overrides: Partial<OcrView> = {}): OcrView {
  return {
    root: "/r",
    seq: 1,
    state: "finished",
    reason: null,
    done: 1,
    failed: 0,
    total: 2,
    pending: 0,
    skipped: 0,
    pages: {},
    ...overrides,
  };
}

let container: HTMLDivElement;
let root: Root;

function flush() {
  return act(async () => {
    for (let i = 0; i < 5; i += 1) {
      await Promise.resolve();
    }
  });
}

type HarnessProps = {
  open?: boolean;
  spread?: number;
  pageCount?: number;
  ocr?: OcrView | null;
  initial?: Partial<TextSettings>;
  onSettings?: (patch: Partial<TextSettings>) => void;
  onClose?: () => void;
};

function Harness(props: Readonly<HarnessProps>) {
  const [settings, setSettings] = useState<TextSettings>({
    ...DEFAULT_TEXT_SETTINGS,
    ...props.initial,
  });
  return (
    <TextPanel
      open={props.open ?? true}
      root="/r"
      spread={props.spread ?? 0}
      pageCount={props.pageCount ?? 2}
      ocr={props.ocr ?? ocrView()}
      settings={settings}
      onSettingsChange={(patch) => {
        props.onSettings?.(patch);
        setSettings((previous) => ({ ...previous, ...patch }));
      }}
      onClose={props.onClose ?? (() => undefined)}
    />
  );
}

function mount(props: HarnessProps = {}) {
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  act(() => root.render(<Harness {...props} />));
}

function rerender(props: HarnessProps = {}) {
  act(() => root.render(<Harness {...props} />));
}

function buttonByText(text: string): HTMLButtonElement {
  const button = [...container.querySelectorAll("button")].find(
    (candidate) => candidate.textContent === text,
  );
  if (!(button instanceof HTMLButtonElement)) {
    throw new TypeError(`button ${text} missing`);
  }
  return button;
}

beforeEach(() => {
  Object.values(api).forEach((fn) => fn.mockReset());
  api.readText.mockImplementation((_root: string, page: number) =>
    Promise.resolve(textView({ page })),
  );
  api.onOcrProgress.mockResolvedValue(vi.fn());
  api.onOcrState.mockResolvedValue(vi.fn());
  api.onTextChanged.mockResolvedValue(vi.fn());
  let change = 0;
  api.newTextChangeId.mockImplementation(() => {
    change += 1;
    return `change-${change}`;
  });
});

afterEach(() => {
  act(() => root.unmount());
  container.remove();
  vi.useRealTimers();
  Object.defineProperty(document, "visibilityState", {
    configurable: true,
    value: "visible",
  });
});

describe("TextPanel read-only view", () => {
  it("shows the current spread pages as tabs and switches pages", async () => {
    api.readText.mockImplementation((_root: string, page: number) =>
      Promise.resolve(
        textView({
          page,
          publishedText: page === 1 ? "First page" : "Second page",
        }),
      ),
    );
    mount({ spread: 1, pageCount: 4 });
    await flush();
    const tabs = [...container.querySelectorAll<HTMLButtonElement>('[role="tab"]')];
    expect(tabs.map((tab) => tab.textContent)).toEqual(["Page 2", "Page 3"]);
    expect(tabs[0].getAttribute("aria-selected")).toBe("true");
    expect(container.textContent).toContain("First page");
    expect(api.readText).toHaveBeenCalledWith("/r", 1);

    act(() => tabs[1].click());
    await flush();
    expect(tabs[1].getAttribute("aria-selected")).toBe("true");
    expect(container.textContent).toContain("Second page");
    expect(api.readText).toHaveBeenCalledWith("/r", 2);
  });

  it("navigates page tabs with arrow keys without turning the page", async () => {
    api.readText.mockImplementation((_root: string, page: number) =>
      Promise.resolve(textView({ page })),
    );
    mount({ spread: 1, pageCount: 4 });
    await flush();
    const tabs = [...container.querySelectorAll<HTMLButtonElement>('[role="tab"]')];
    tabs[0].focus();
    const pageKey = vi.fn();
    window.addEventListener("keydown", pageKey);
    act(() => {
      tabs[0].dispatchEvent(
        new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }),
      );
    });
    await flush();
    window.removeEventListener("keydown", pageKey);
    expect(pageKey).not.toHaveBeenCalled();
    expect(document.activeElement).toBe(tabs[1]);
    expect(tabs[1].getAttribute("aria-selected")).toBe("true");
    expect(api.readText).toHaveBeenCalledWith("/r", 2);
  });

  it("shows stored OCR words and confidence, flags below threshold only when enabled, and never calls OCR", async () => {
    api.readText.mockResolvedValue(
      textView({
        publishedText: "w0 w1 w2",
        ocr: ocrLayer([0.5, 0.95, 0.9]),
      }),
    );
    const onSettings = vi.fn();
    mount({ onSettings });
    await flush();
    act(() => buttonByText("Original OCR").click());
    await flush();
    expect(container.querySelectorAll('[data-flagged="true"]')).toHaveLength(0);
    expect(container.textContent).toContain("w0");
    expect(container.textContent).toContain("w2");

    const checkbox = container.querySelector<HTMLInputElement>(
      'input[type="checkbox"]',
    );
    if (checkbox === null) throw new TypeError("highlight checkbox missing");
    expect(checkbox.checked).toBe(false);
    act(() => checkbox.click());
    expect(onSettings).toHaveBeenCalledWith({ highlight: true });
    expect(container.querySelectorAll('[data-flagged="true"]')).toHaveLength(2);
    expect(container.textContent).toContain("2 of 3 words flagged (66.7%)");
    expect(container.textContent).toContain("Tinted and underlined");
    const flagged = container.querySelector('[data-flagged="true"]');
    expect(flagged?.getAttribute("aria-label")).toContain("below threshold");
    const slider = container.querySelector<HTMLInputElement>(
      'input[type="range"]',
    );
    if (slider === null) throw new TypeError("threshold slider missing");
    expect(slider.value).toBe("0.9313");
    act(() => {
      const setter = Object.getOwnPropertyDescriptor(
        HTMLInputElement.prototype,
        "value",
      )?.set;
      setter?.call(slider, "0.9");
      slider.dispatchEvent(new Event("input", { bubbles: true }));
    });
    expect(onSettings).toHaveBeenLastCalledWith({ threshold: 0.9 });
    expect(container.querySelectorAll('[data-flagged="true"]')).toHaveLength(1);
    expect(container.textContent).toContain("1 of 3 words flagged (33.3%)");
    expect(api.runOcr).not.toHaveBeenCalled();
    expect(api.cancelOcr).not.toHaveBeenCalled();
    expect(api.ocrStatus).not.toHaveBeenCalled();
  });

  it("announces the page loading message in a polite status region", async () => {
    api.readText.mockReturnValue(new Promise(() => undefined));
    mount();
    await flush();
    const loading = [...container.querySelectorAll("p")].find((paragraph) =>
      paragraph.textContent?.includes("Reading page text…"),
    );
    expect(loading?.getAttribute("role")).toBe("status");
  });

  it("identifies an empty OCR layer as the published source over PDF text", async () => {
    api.readText.mockResolvedValueOnce(
      textView({
        publishedText: "",
        ocr: { ...ocrLayer([0.9]), text: "", lines: [] },
        pdfText: "PDF words",
      }),
    );
    mount();
    await flush();
    expect(container.textContent).toContain("From the original OCR");
    expect(container.textContent).not.toContain("PDF text (view-only)");
    expect(container.textContent).toContain("No text on this page.");
  });

  it("has explicit invalid, failed, empty, legacy, and PDF-only states", async () => {
    api.readText.mockResolvedValueOnce(
      textView({ invalidReason: "fails the ocr v1 schema", publishedText: null }),
    );
    mount({ pageCount: 2 });
    await flush();
    expect(container.textContent).toContain(
      "This page file is invalid. fails the ocr v1 schema",
    );
    act(() => root.unmount());
    container.remove();

    api.readText.mockResolvedValueOnce(
      textView({ publishedText: null, ocr: null }),
    );
    mount({
      ocr: ocrView({
        pages: { "0": { status: "failed", error: "engine broke", failedAt: "t" } },
      }),
    });
    await flush();
    expect(container.textContent).toContain("Text recognition failed: engine broke");
    act(() => root.unmount());
    container.remove();

    api.readText.mockResolvedValueOnce(
      textView({ publishedText: null, ocr: null }),
    );
    mount({
      ocr: ocrView({
        pages: { "0": { status: "done", imageSha256: "a", runId: "r" } },
      }),
    });
    await flush();
    expect(container.textContent).toContain("No text was recognised on this page.");
    act(() => root.unmount());
    container.remove();

    api.readText.mockResolvedValueOnce(
      textView({
        publishedText: "Old text",
        curator: {
          text: "Old text",
          lines: [],
          reviewed: false,
          reviewedAt: null,
          skipped: null,
          legacy: true,
          lastChangeId: null,
          repair: null,
          history: [],
        },
      }),
    );
    mount();
    await flush();
    expect(container.textContent).toContain("Legacy text");
    expect(container.textContent).toContain("Old text");
    act(() => buttonByText("Original OCR").click());
    expect(container.textContent).toContain(
      "This page has legacy curator text and no OCR layer.",
    );
    act(() => root.unmount());
    container.remove();

    api.readText.mockResolvedValueOnce(
      textView({ publishedText: "PDF words", pdfText: "PDF words" }),
    );
    mount();
    await flush();
    expect(container.textContent).toContain("PDF text (view-only)");
    expect(container.textContent).toContain("PDF words");
    act(() => buttonByText("Original OCR").click());
    expect(container.textContent).toContain(
      "This page has PDF text only; there is no OCR layer.",
    );
  });
});

describe("TextPanel refresh", () => {
  it("refetches on same-instance text, OCR progress/state, and focus/visibility events", async () => {
    api.readText.mockResolvedValueOnce(textView({ publishedText: "A" }));
    mount();
    await flush();
    expect(container.textContent).toContain("A");
    const onTextChanged = api.onTextChanged.mock.calls[0][0] as (
      event: TextChangedEvent,
    ) => void;
    const onProgress = api.onOcrProgress.mock.calls[0][0] as (event: {
      root: string;
    }) => void;
    const onState = api.onOcrState.mock.calls[0][0] as (event: {
      root: string;
    }) => void;

    api.readText.mockResolvedValueOnce(textView({ publishedText: "B" }));
    act(() =>
      onTextChanged({
        root: "/r",
        page: 0,
        revision: "rev-2",
        pageRevision: "page:2",
      }),
    );
    await flush();
    expect(container.textContent).toContain("B");

    const beforeOtherPage = api.readText.mock.calls.length;
    act(() =>
      onTextChanged({
        root: "/r",
        page: 1,
        revision: "rev-x",
        pageRevision: "page:x",
      }),
    );
    await flush();
    expect(api.readText).toHaveBeenCalledTimes(beforeOtherPage);

    api.readText.mockResolvedValueOnce(textView({ publishedText: "C" }));
    act(() => onProgress({ root: "/r" }));
    await flush();
    expect(container.textContent).toContain("C");

    api.readText.mockResolvedValueOnce(textView({ publishedText: "D" }));
    act(() => onState({ root: "/r" }));
    await flush();
    expect(container.textContent).toContain("D");

    api.readText.mockResolvedValueOnce(textView({ publishedText: "E" }));
    act(() => window.dispatchEvent(new Event("focus")));
    await flush();
    expect(container.textContent).toContain("E");

    api.readText.mockResolvedValueOnce(textView({ publishedText: "F" }));
    act(() => document.dispatchEvent(new Event("visibilitychange")));
    await flush();
    expect(container.textContent).toContain("F");
  });

  it("polls the full page revision every 2 seconds and ignores unchanged or hidden polls", async () => {
    vi.useFakeTimers();
    api.readText.mockResolvedValueOnce(
      textView({ publishedText: "A", pageRevision: "page:1" }),
    );
    mount();
    await flush();
    expect(container.textContent).toContain("A");

    api.readText.mockResolvedValueOnce(
      textView({ publishedText: "STALE", pageRevision: "page:1" }),
    );
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2000);
    });
    await flush();
    expect(container.textContent).toContain("A");
    expect(container.textContent).not.toContain("STALE");

    api.readText.mockResolvedValueOnce(
      textView({
        publishedText: "replaced by another process OCR",
        pageRevision: "page:2",
        ocr: ocrLayer([0.9]),
      }),
    );
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2000);
    });
    await flush();
    expect(container.textContent).toContain("replaced by another process OCR");

    Object.defineProperty(document, "visibilityState", {
      configurable: true,
      value: "hidden",
    });
    const calls = api.readText.mock.calls.length;
    await act(async () => {
      await vi.advanceTimersByTimeAsync(4000);
    });
    expect(api.readText).toHaveBeenCalledTimes(calls);
  });

  it("shows the busy banner and updates when OCR finishes", async () => {
    api.readText.mockResolvedValueOnce(
      textView({ publishedText: null, ocr: null }),
    );
    const running = ocrView({
      state: "running",
      pages: { "0": { status: "pending" } },
    });
    mount({ ocr: running });
    await flush();
    expect(container.textContent).toContain(
      "Reading text… Editing resumes when it finishes.",
    );
    expect(container.textContent).toContain("Reading text…");
    const onState = api.onOcrState.mock.calls[0][0] as (event: {
      root: string;
    }) => void;
    api.readText.mockResolvedValueOnce(
      textView({ publishedText: "Recognised", ocr: ocrLayer([0.9]) }),
    );
    rerender({ ocr: ocrView({ state: "finished" }) });
    act(() => onState({ root: "/r" }));
    await flush();
    expect(container.textContent).not.toContain("Editing resumes");
    expect(container.textContent).toContain("Recognised");
  });
});

describe("TextPanel focus", () => {
  it("focuses the close button on open and returns focus to the Text menu button on close", async () => {
    const menuButton = document.createElement("button");
    menuButton.setAttribute("aria-haspopup", "menu");
    document.body.append(menuButton);
    menuButton.focus();
    mount({ open: false });
    await flush();
    rerender({ open: true });
    await flush();
    const close = container.querySelector<HTMLButtonElement>(
      'button[aria-label="Close text"]',
    );
    if (close === null) throw new TypeError("close button missing");
    expect(document.activeElement).toBe(close);
    act(() => close.focus());
    rerender({ open: false });
    expect(document.activeElement).toBe(menuButton);
    menuButton.remove();
  });
});

describe("TextPanel editing and mutations", () => {
  it("edits and saves curator text with base, changeId, and source keys", async () => {
    api.readText.mockResolvedValueOnce(
      textView({ publishedText: "One two", ocr: ocrLayer([0.9, 0.9]) }),
    );
    const saved = textView({
      publishedText: "Uno two",
      baseRevision: "rev-2",
      pageRevision: "page:2",
      curator: layer({ text: "Uno two", lastChangeId: "change-1" }),
    });
    api.saveText.mockResolvedValueOnce(saved);
    mount();
    await flush();
    act(() => buttonByText("Edit").click());
    expect(container.textContent).toContain("Editing from the original OCR");
    const input = container.querySelector<HTMLInputElement>(
      'input[aria-label="Word line 1 word 1"]',
    );
    if (input === null) throw new TypeError("word input missing");
    act(() => setInput(input, "Uno"));
    act(() => buttonByText("Save").click());
    await flush();
    expect(api.saveText).toHaveBeenCalledWith("/r", 0, {
      sourceBase: "ocr",
      baseRevision: "rev-1",
      ocrRevision: "ocr:token-1",
      changeId: "change-1",
      lines: [
        {
          words: [
            { text: "Uno", source: [[0, 0]] },
            { text: "w1", source: [[0, 1]] },
          ],
        },
      ],
    });
    expect(container.textContent).toContain("Uno two");
    expect(container.textContent).not.toContain("Import text…");
    expect(container.textContent).toContain("Edit");
  });

  it("warns when the OCR layer changed under an ocr-based draft even with the same base revision", async () => {
    api.readText.mockResolvedValueOnce(
      textView({ publishedText: "w0 w1", ocr: ocrLayer([0.9, 0.9]) }),
    );
    api.readText.mockResolvedValueOnce(
      textView({
        publishedText: "w0 w1",
        ocr: ocrLayer([0.9, 0.9]),
        ocrRevision: "ocr:token-2",
        pageRevision: "page:2",
      }),
    );
    mount();
    await flush();
    act(() => buttonByText("Edit").click());
    expect(container.textContent).not.toContain("This page changed elsewhere.");
    // A re-OCR replaced the layer while the curator revision stayed at rev-1.
    act(() => window.dispatchEvent(new Event("focus")));
    await flush();
    expect(container.textContent).toContain("This page changed elsewhere.");
  });

  it("splits, merges, adds, validates, and removes words in the editor", async () => {
    api.readText.mockResolvedValueOnce(
      textView({ publishedText: "One two", ocr: ocrLayer([0.9, 0.9]) }),
    );
    mount();
    await flush();
    act(() => buttonByText("Edit").click());
    act(() =>
      container
        .querySelector<HTMLButtonElement>('[aria-label="Split line 1 word 2"]')
        ?.click(),
    );
    const names = () =>
      [...container.querySelectorAll<HTMLInputElement>(".reader__edit-input")].map(
        (input) => input.value,
      );
    expect(names()).toEqual(["w0", "w", "1"]);
    act(() =>
      container
        .querySelector<HTMLButtonElement>('[aria-label="Merge line 1 word 2 with next"]')
        ?.click(),
    );
    expect(names()).toEqual(["w0", "w1"]);
    act(() =>
      container
        .querySelector<HTMLButtonElement>('[aria-label="Add word to line 1"]')
        ?.click(),
    );
    expect(names()).toEqual(["w0", "w1", ""]);
    expect(container.textContent).toContain("A word cannot be empty.");
    expect(buttonByText("Save").disabled).toBe(true);
    act(() =>
      container
        .querySelector<HTMLButtonElement>('[aria-label="Remove line 1 word 3"]')
        ?.click(),
    );
    expect(buttonByText("Save").disabled).toBe(false);
  });

  it("imports a text file from Edit and exits edit mode", async () => {
    api.readText.mockResolvedValueOnce(textView({ publishedText: null, ocr: null }));
    api.pickTextFile.mockResolvedValueOnce("/books/scan.txt");
    const imported = textView({
      publishedText: "Imported words",
      baseRevision: "rev-2",
      curator: layer({ text: "Imported words", lastChangeId: "change-1" }),
    });
    api.importText.mockResolvedValueOnce(imported);
    mount();
    await flush();
    act(() => buttonByText("Edit").click());
    act(() => buttonByText("Import text…").click());
    await flush();
    expect(api.pickTextFile).toHaveBeenCalledTimes(1);
    expect(api.importText).toHaveBeenCalledWith(
      "/r",
      0,
      "/books/scan.txt",
      "rev-1",
      "change-1",
    );
    expect(container.textContent).toContain("Imported words");
    expect(container.textContent).not.toContain("Import text…");
  });

  it("toggles reviewed and skip metadata without changing text", async () => {
    api.readText.mockResolvedValueOnce(
      textView({
        publishedText: "One two",
        curator: layer(),
      }),
    );
    const reviewed = textView({
      publishedText: "One two",
      baseRevision: "rev-2",
      curator: layer({ reviewed: true, reviewedAt: "2026-12-14T01:00:00Z" }),
    });
    api.setTextReviewed.mockResolvedValueOnce(reviewed);
    const skipped = textView({
      publishedText: "One two",
      baseRevision: "rev-3",
      curator: layer({
        reviewed: true,
        reviewedAt: "2026-12-14T01:00:00Z",
        skipped: true,
      }),
    });
    api.setTextSkipped.mockResolvedValueOnce(skipped);
    mount();
    await flush();
    act(() => buttonByText("Edit").click());
    act(() => buttonByText("Mark reviewed").click());
    await flush();
    expect(api.setTextReviewed).toHaveBeenCalledWith("/r", 0, true, {
      baseRevision: "rev-1",
      changeId: "change-1",
    });
    expect(container.textContent).toContain("Reviewed · 2026-12-14T01:00:00Z");
    expect(container.querySelector<HTMLInputElement>(".reader__edit-input")?.value).toBe(
      "One",
    );
    act(() => buttonByText("Do not OCR this page").click());
    await flush();
    expect(api.setTextSkipped).toHaveBeenCalledWith("/r", 0, true, {
      baseRevision: "rev-2",
      changeId: "change-2",
    });
    expect(container.textContent).toContain("Do not OCR");
    expect(container.textContent).toContain("Allow OCR");
  });

  it("lists history and restores a revision", async () => {
    api.readText.mockResolvedValueOnce(
      textView({
        publishedText: "One two",
        curator: layer({
          history: [
            {
              text: "Old text",
              lines: [],
              updatedAt: "2026-12-13T00:00:00Z",
              note: "Imported from scan.txt",
              reviewed: true,
            },
          ],
        }),
      }),
    );
    api.restoreText.mockResolvedValueOnce(
      textView({ publishedText: "Old text", baseRevision: "rev-2" }),
    );
    mount();
    await flush();
    expect(container.textContent).toContain("Revision 1");
    expect(container.textContent).toContain("Imported from scan.txt");
    expect(container.textContent).toContain("Old text");
    expect(container.textContent).not.toContain("Import text…");
    act(() =>
      container
        .querySelector<HTMLButtonElement>('[aria-label="Restore revision 1"]')
        ?.click(),
    );
    await flush();
    expect(api.restoreText).toHaveBeenCalledWith("/r", 0, {
      baseRevision: "rev-1",
      changeId: "change-1",
      historyIndex: 0,
    });
    expect(container.textContent).toContain("Old text");
    expect(container.textContent).not.toContain("Restore revision 1");
  });

  it("confirms repair, sends the invalid base, and shows the backup path", async () => {
    api.readText.mockResolvedValueOnce(
      textView({
        publishedText: null,
        invalidReason: "not JSON",
        baseRevision: "invalid:abc",
      }),
    );
    const repaired = textView({
      publishedText: null,
      baseRevision: "rev-1",
      curator: layer({
        text: null,
        lines: [],
        repair: {
          backup: "ocr/repair-backups/0001-2026-12-14.json",
          at: "2026-12-14T00:00:00Z",
          salvaged: [],
        },
      }),
    });
    api.repairTextPage.mockResolvedValueOnce(repaired);
    mount();
    await flush();
    expect(container.textContent).toContain("This page file is invalid. not JSON");
    act(() => buttonByText("Repair page file").click());
    expect(container.textContent).toContain("raw file is copied to ocr/repair-backups/");
    act(() => buttonByText("Confirm repair").click());
    await flush();
    expect(api.repairTextPage).toHaveBeenCalledWith(
      "/r",
      0,
      "invalid:abc",
      "change-1",
    );
    expect(container.textContent).toContain(
      "Repaired; backup saved at ocr/repair-backups/0001-2026-12-14.json.",
    );
    expect(container.querySelector('[aria-label="Close text"]')).not.toBeNull();
  });

  it("offers reload or discard on conflict and reloads the current text", async () => {
    api.readText.mockResolvedValueOnce(
      textView({ publishedText: "One two", ocr: ocrLayer([0.9, 0.9]) }),
    );
    api.saveText.mockRejectedValueOnce({
      kind: "Conflict",
      message: "The text changed while you were editing. Reload and try again.",
    });
    api.readText.mockResolvedValueOnce(
      textView({ publishedText: "External text", baseRevision: "rev-9" }),
    );
    mount();
    await flush();
    act(() => buttonByText("Edit").click());
    const input = container.querySelector<HTMLInputElement>(
      'input[aria-label="Word line 1 word 1"]',
    );
    if (input === null) throw new TypeError("word input missing");
    act(() => setInput(input, "Mine"));
    act(() => buttonByText("Save").click());
    await flush();
    expect(container.textContent).toContain("Reload and try again.");
    act(() => buttonByText("Reload text").click());
    await flush();
    expect(container.textContent).toContain("External text");
    expect(container.textContent).not.toContain("Reload text");
  });

  it("keeps the same changeId across a retry after a failed save", async () => {
    api.readText.mockResolvedValueOnce(
      textView({ publishedText: "One two", ocr: ocrLayer([0.9, 0.9]) }),
    );
    api.saveText
      .mockRejectedValueOnce(new Error("ipc failed"))
      .mockResolvedValueOnce(
        textView({ publishedText: "Uno two", baseRevision: "rev-2" }),
      );
    mount();
    await flush();
    act(() => buttonByText("Edit").click());
    const input = container.querySelector<HTMLInputElement>(
      'input[aria-label="Word line 1 word 1"]',
    );
    if (input === null) throw new TypeError("word input missing");
    act(() => setInput(input, "Uno"));
    act(() => buttonByText("Save").click());
    await flush();
    expect(container.textContent).toContain("ipc failed");
    act(() => buttonByText("Save").click());
    await flush();
    const first = api.saveText.mock.calls[0][2] as { changeId: string };
    const second = api.saveText.mock.calls[1][2] as { changeId: string };
    expect(second.changeId).toBe(first.changeId);
    expect(container.textContent).toContain("Uno two");
  });

  it("locks editing controls while OCR runs and allows cancel", async () => {
    api.readText.mockResolvedValueOnce(
      textView({ publishedText: "One two", ocr: ocrLayer([0.9, 0.9]) }),
    );
    mount();
    await flush();
    act(() => buttonByText("Edit").click());
    rerender({ ocr: ocrView({ state: "running" }) });
    const input = container.querySelector<HTMLInputElement>(".reader__edit-input");
    expect(input?.disabled).toBe(true);
    expect(buttonByText("Save").disabled).toBe(true);
    expect(buttonByText("Cancel").disabled).toBe(false);
    act(() => buttonByText("Cancel").click());
    expect(buttonByText("Edit").disabled).toBe(true);
  });
});
