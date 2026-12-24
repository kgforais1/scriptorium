// @vitest-environment jsdom
import { act, useCallback, useMemo, useRef } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { OcrLayerView, TextView } from "../../lib/bookTypes";
import type { OcrView } from "../../lib/ocrStatus";
import { useEscape } from "./useReaderKeys";
import { useReaderPanels } from "./useReaderPanels";
import { TextPanel } from "./TextPanel";

const api = vi.hoisted(() => ({
  readText: vi.fn(),
  onOcrProgress: vi.fn(),
  onOcrState: vi.fn(),
  onTextChanged: vi.fn(),
  saveText: vi.fn(),
  importText: vi.fn(),
  pickTextFile: vi.fn(),
  newTextChangeId: vi.fn(),
}));
vi.mock("../../lib/api", () => api);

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
    total: 1,
    pending: 0,
    skipped: 0,
    pages: {},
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

let container: HTMLDivElement;
let root: Root;
let closeCount = 0;

function flush() {
  return act(async () => {
    for (let i = 0; i < 6; i += 1) {
      await Promise.resolve();
    }
  });
}

function Harness() {
  const closeRef = useRef<(() => void) | null>(null);
  const requestCloseText = useCallback(() => {
    if (!closeRef.current) return false;
    closeRef.current();
    return true;
  }, []);
  const search = useMemo(() => ({ open: false, close: () => undefined }), []);
  const panels = useReaderPanels("/r", "b", search, requestCloseText);
  useEscape(panels.anyOpen, panels.closePanels);
  return (
    <>
      <button type="button" onClick={panels.showText}>
        Open text
      </button>
      <TextPanel
        open={panels.textOpen}
        root="/r"
        spread={0}
        pageCount={1}
        ocr={ocrView()}
        settings={panels.textSettings}
        onSettingsChange={panels.updateTextSettings}
        onClose={() => {
          closeCount += 1;
          panels.hideText();
        }}
        closeRef={closeRef}
      />
    </>
  );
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

function aside() {
  return container.querySelector<HTMLElement>("aside#reader-text")!;
}

async function openAndEdit() {
  act(() => buttonByText("Open text").click());
  await flush();
  act(() => buttonByText("Edit").click());
  const input = container.querySelector<HTMLInputElement>(
    'input[aria-label="Word line 1 word 1"]',
  );
  if (input === null) throw new TypeError("word input missing");
  act(() => setInput(input, "typed"));
  expect(container.querySelector<HTMLInputElement>(".reader__edit-input")).not.toBeNull();
}

beforeEach(() => {
  localStorage.clear();
  closeCount = 0;
  Object.values(api).forEach((fn) => fn.mockReset());
  api.onOcrProgress.mockResolvedValue(vi.fn());
  api.onOcrState.mockResolvedValue(vi.fn());
  api.onTextChanged.mockResolvedValue(vi.fn());
  api.readText.mockResolvedValue(textView({ ocr: ocrLayer([0.9, 0.9]), publishedText: "w0 w1" }));
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  act(() => root.render(<Harness />));
});

afterEach(() => {
  act(() => root.unmount());
  container.remove();
});

describe("TextPanel Escape close wiring", () => {
  it("Escape asks before discarding a draft, and a second Escape keeps it", async () => {
    await openAndEdit();
    const input = container.querySelector<HTMLInputElement>(".reader__edit-input");
    act(() => input?.focus());
    act(() => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    });
    await flush();
    expect(aside().dataset.open).toBe("true");
    expect(container.querySelector('[role="alertdialog"]')?.textContent).toContain("page 1?");
    expect(document.activeElement).toBe(buttonByText("Keep editing"));
    act(() => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    });
    expect(container.querySelector('[role="alertdialog"]')).toBeNull();
    expect(closeCount).toBe(0);
    expect(container.querySelector<HTMLInputElement>(".reader__edit-input")?.value).toBe("typed");
    expect(document.activeElement).toBe(input);
  });

  it("Escape closes at once when the draft has no changes", async () => {
    act(() => buttonByText("Open text").click());
    await flush();
    act(() => buttonByText("Edit").click());
    act(() => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    });
    expect(aside().dataset.open).toBe("false");
    expect(closeCount).toBe(1);
  });

  it("the Close button asks too, and Discard closes once", async () => {
    await openAndEdit();
    const close = container.querySelector<HTMLButtonElement>(
      'button[aria-label="Close text"]',
    );
    act(() => close?.click());
    await flush();
    expect(aside().dataset.open).toBe("true");
    act(() => buttonByText("Discard changes").click());
    await flush();
    expect(aside().dataset.open).toBe("false");
    expect(closeCount).toBe(1);
    expect(container.querySelector(".reader__edit-input")).toBeNull();
    act(() => buttonByText("Open text").click());
    await flush();
    expect(buttonByText("Edit")).not.toBeNull();
  });
});
