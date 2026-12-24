// @vitest-environment jsdom
// policy:file-size allow=420 reason=panel draft, picker, and cross-session error tests share one mock API
import { act, useState } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { OcrLayerView, TextView } from "../../lib/bookTypes";
import type { OcrView } from "../../lib/ocrStatus";
import { DEFAULT_TEXT_SETTINGS, type TextSettings } from "../../lib/settings";

const api = vi.hoisted(() => ({
  readText: vi.fn(),
  onOcrProgress: vi.fn(),
  onOcrState: vi.fn(),
  onTextChanged: vi.fn(),
  saveText: vi.fn(),
  restoreText: vi.fn(),
  importText: vi.fn(),
  pickTextFile: vi.fn(),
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

function ocrView(): OcrView {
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

const leaveRef: { current: ((leave: () => void) => void) | null } = { current: null };

function Harness(props: Readonly<{ spread?: number }>) {
  const [settings, setSettings] = useState<TextSettings>(DEFAULT_TEXT_SETTINGS);
  return (
    <TextPanel
      open
      root="/r"
      spread={props.spread ?? 0}
      pageCount={4}
      ocr={ocrView()}
      settings={settings}
      onSettingsChange={(patch) => setSettings((previous) => ({ ...previous, ...patch }))}
      onClose={() => undefined}
      leaveRef={leaveRef}
    />
  );
}

function mount(spread = 0) {
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  act(() => root.render(<Harness spread={spread} />));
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
});

describe("TextPanel edit sessions across pages", () => {
  it("keeps an unsaved draft when the selected page tab is clicked again", async () => {
    api.readText.mockImplementation((_root: string, page: number) =>
      Promise.resolve(textView({ page, ocr: ocrLayer([0.9, 0.9]), publishedText: "w0 w1" })),
    );
    mount(1);
    await flush();
    act(() => buttonByText("Edit").click());
    const input = container.querySelector<HTMLInputElement>(
      'input[aria-label="Word line 1 word 1"]',
    );
    if (input === null) throw new TypeError("word input missing");
    act(() => setInput(input, "typed"));
    // Clicking the already-selected tab (or Home on the first tab) changes no page, so it must
    // not cancel editing and drop the draft.
    act(() => buttonByText("Page 2").click());
    await flush();
    expect(container.querySelector<HTMLInputElement>(".reader__edit-input")?.value).toBe(
      "typed",
    );
    act(() => buttonByText("Page 3").click());
    await flush();
    expect(container.querySelector<HTMLInputElement>(".reader__edit-input")?.value).toBe(
      "typed",
    );
    act(() => buttonByText("Discard changes").click());
    await flush();
    expect(container.querySelector(".reader__edit-input")).toBeNull();
    expect(buttonByText("Page 3").getAttribute("aria-selected")).toBe("true");
  });

  it("asks before editing another page drops a draft left behind by a page turn", async () => {
    api.readText.mockImplementation((_root: string, page: number) =>
      Promise.resolve(textView({ page, ocr: ocrLayer([0.9, 0.9]), publishedText: "w0 w1" })),
    );
    mount(1);
    await flush();
    act(() => buttonByText("Edit").click());
    const input = container.querySelector<HTMLInputElement>(".reader__edit-input");
    if (input === null) throw new TypeError("word input missing");
    act(() => setInput(input, "typed"));
    act(() => root.render(<Harness spread={2} />));
    await flush();
    act(() => buttonByText("Edit").click());
    expect(container.querySelector('[role="alertdialog"]')?.textContent).toContain("page 2?");
    act(() => buttonByText("Keep editing").click());
    act(() => root.render(<Harness spread={1} />));
    await flush();
    expect(container.querySelector<HTMLInputElement>(".reader__edit-input")?.value).toBe(
      "typed",
    );
  });

  it("keeps a draft on another page when this page restores a revision", async () => {
    const curator = {
      text: "now",
      lines: [],
      reviewed: false,
      reviewedAt: null,
      skipped: null,
      legacy: false,
      lastChangeId: null,
      repair: null,
      history: [{ text: "before", lines: [], updatedAt: "2026-12-14T00:00:00Z" }],
    };
    api.readText.mockImplementation((_root: string, page: number) =>
      Promise.resolve(
        textView({ page, ocr: ocrLayer([0.9]), curator: page === 3 ? curator : null }),
      ),
    );
    api.restoreText.mockResolvedValue(textView({ page: 3, publishedText: "before" }));
    mount(1);
    await flush();
    act(() => buttonByText("Edit").click());
    const input = container.querySelector<HTMLInputElement>(".reader__edit-input");
    if (input === null) throw new TypeError("word input missing");
    act(() => setInput(input, "typed"));
    act(() => root.render(<Harness spread={2} />));
    await flush();
    act(() => buttonByText("Restore").click());
    await flush();
    expect(api.restoreText).toHaveBeenCalledTimes(1);
    act(() => root.render(<Harness spread={1} />));
    await flush();
    expect(container.querySelector<HTMLInputElement>(".reader__edit-input")?.value).toBe(
      "typed",
    );
  });

  it("drops a held page switch when the book turns, and keeps the draft", async () => {
    api.readText.mockImplementation((_root: string, page: number) =>
      Promise.resolve(textView({ page, ocr: ocrLayer([0.9]), publishedText: "w0" })),
    );
    mount(1);
    await flush();
    act(() => buttonByText("Edit").click());
    const input = container.querySelector<HTMLInputElement>(".reader__edit-input");
    if (input === null) throw new TypeError("word input missing");
    act(() => setInput(input, "typed"));
    act(() => buttonByText("Page 3").click());
    expect(container.querySelector('[role="alertdialog"]')).not.toBeNull();
    act(() => root.render(<Harness spread={2} />));
    await flush();
    expect(container.querySelector('[role="alertdialog"]')).toBeNull();
    act(() => root.render(<Harness spread={1} />));
    await flush();
    expect(container.querySelector<HTMLInputElement>(".reader__edit-input")?.value).toBe(
      "typed",
    );
  });

  it("asks before leaving the book with a draft, and leaves at once without one", async () => {
    api.readText.mockResolvedValue(textView({ ocr: ocrLayer([0.9]), publishedText: "w0" }));
    mount();
    await flush();
    const leave = vi.fn();
    act(() => leaveRef.current?.(leave));
    expect(leave).toHaveBeenCalledTimes(1);
    act(() => buttonByText("Edit").click());
    const input = container.querySelector<HTMLInputElement>(".reader__edit-input");
    if (input === null) throw new TypeError("word input missing");
    act(() => setInput(input, "typed"));
    act(() => leaveRef.current?.(leave));
    expect(leave).toHaveBeenCalledTimes(1);
    act(() => buttonByText("Discard changes").click());
    expect(leave).toHaveBeenCalledTimes(2);
  });

  it("goes ahead with a held leave once a save lands, but not when edits are undone", async () => {
    api.readText.mockResolvedValue(textView({ ocr: ocrLayer([0.9]), publishedText: "w0" }));
    api.saveText.mockResolvedValue(textView({ baseRevision: "rev-2", publishedText: "typed" }));
    mount();
    await flush();
    act(() => buttonByText("Edit").click());
    const input = container.querySelector<HTMLInputElement>(".reader__edit-input");
    if (input === null) throw new TypeError("word input missing");
    const original = input.value;
    const leave = vi.fn();
    act(() => setInput(input, "typed"));
    act(() => leaveRef.current?.(leave));
    act(() => setInput(input, original));
    await flush();
    expect(container.querySelector('[role="alertdialog"]')).toBeNull();
    expect(leave).not.toHaveBeenCalled();
    act(() => setInput(input, "typed"));
    act(() => leaveRef.current?.(leave));
    act(() => buttonByText("Save").click());
    await flush();
    expect(api.saveText).toHaveBeenCalledTimes(1);
    expect(leave).toHaveBeenCalledTimes(1);
  });

  it("keeps edits typed while the import picker is open and skips the import", async () => {
    api.readText.mockResolvedValue(
      textView({ publishedText: "One two", ocr: ocrLayer([0.9, 0.9]) }),
    );
    let pick: (path: string | null) => void = () => undefined;
    api.pickTextFile.mockReturnValue(
      new Promise((resolve) => {
        pick = resolve;
      }),
    );
    mount();
    await flush();
    act(() => buttonByText("Edit").click());
    act(() => buttonByText("Import text…").click());
    await flush();
    expect(api.pickTextFile).toHaveBeenCalledTimes(1);
    // The reader stays editable while the picker is open on platforms where it is not modal.
    const input = container.querySelector<HTMLInputElement>(
      'input[aria-label="Word line 1 word 1"]',
    );
    if (input === null) throw new TypeError("word input missing");
    act(() => setInput(input, "typed"));
    act(() => pick("/books/scan.txt"));
    await flush();
    expect(api.importText).not.toHaveBeenCalled();
    expect(container.querySelector<HTMLInputElement>(".reader__edit-input")?.value).toBe(
      "typed",
    );
  });

  it("does not show a mutation error from another page session", async () => {
    api.readText.mockImplementation((_root: string, page: number) =>
      Promise.resolve(textView({ page, ocr: ocrLayer([0.9, 0.9]), publishedText: "w0 w1" })),
    );
    let reject: (error: unknown) => void = () => undefined;
    api.saveText.mockReturnValue(
      new Promise((_resolve, rejecter) => {
        reject = rejecter;
      }),
    );
    mount(1);
    await flush();
    act(() => buttonByText("Edit").click());
    const input = container.querySelector<HTMLInputElement>(
      'input[aria-label="Word line 1 word 1"]',
    );
    if (input === null) throw new TypeError("word input missing");
    act(() => setInput(input, "typed"));
    act(() => buttonByText("Save").click());
    await flush();
    expect(api.saveText).toHaveBeenCalledTimes(1);
    // The book turns while the save is pending.
    act(() => root.render(<Harness spread={2} />));
    await flush();
    act(() =>
      reject({
        kind: "Conflict",
        message: "The text changed while you were editing. Reload and try again.",
      }),
    );
    await flush();
    expect(container.textContent).not.toContain("Reload and try again.");
    // The panel moved to the next spread's first page.
    expect(api.readText).toHaveBeenCalledWith("/r", 3);
  });
});
