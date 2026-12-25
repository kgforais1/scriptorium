// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { OcrView } from "../../lib/ocrStatus";
import { ReaderHeader } from "./ReaderHeader";
import type { SearchHandle } from "./useSearch";

const base: OcrView = {
  root: "/r",
  seq: 3,
  state: "running",
  reason: null,
  done: 1,
  failed: 0,
  total: 4,
  pending: 3,
  skipped: 0,
  pages: {},
};

let container: HTMLDivElement;
let root: Root;
const handlers = { showText: vi.fn(), selectText: vi.fn(), rerun: vi.fn(), stop: vi.fn(), resume: vi.fn(), close: vi.fn() };

function searchHandle(): SearchHandle {
  return {
    query: "",
    setQuery: vi.fn(),
    open: false,
    result: null,
    error: null,
    loading: false,
    active: -1,
    clear: vi.fn(),
    close: vi.fn(),
    openResults: vi.fn(),
    select: vi.fn(),
    jump: vi.fn(),
    next: vi.fn(),
    previous: vi.fn(),
    marks: {},
  };
}

function mount(ocr: OcrView | null, error: string | null = null, selectText = false) {
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  act(() =>
    root.render(
      <ReaderHeader
        title="Book"
        indicator="pages 1–2 of 4"
        search={searchHandle()}
        labelForPage={(page) => String(page + 1)}
        pageCount={4}
        closing={false}
        onClose={handlers.close}
        ocr={ocr}
        ocrError={error === null ? null : { kind: "OcrUnavailable", message: error }}
        selectText={selectText}
        onToggleSelectText={handlers.selectText}
        onShowText={handlers.showText}
        onRerun={handlers.rerun}
        onStop={handlers.stop}
        onResume={handlers.resume}
      />,
    ),
  );
}

function textButton(): HTMLButtonElement {
  const button = [...container.querySelectorAll("button")].find(
    (candidate) => candidate.textContent === "Text",
  );
  if (!(button instanceof HTMLButtonElement)) {
    throw new TypeError("Text button missing");
  }
  return button;
}

beforeEach(() => {
  Object.values(handlers).forEach((fn) => fn.mockReset());
});

afterEach(() => {
  act(() => root.unmount());
  container.remove();
});

describe("ReaderHeader OCR menu", () => {
  it("shows progress and exposes only the actions that apply", () => {
    mount(base);
    expect(container.textContent).toContain("Reading text… 1 of 4");
    act(() => textButton().click());
    const items = [...container.querySelectorAll('[role="menuitem"]')];
    expect(items.map((item) => item.textContent)).toEqual([
      "Show text",
      "Recognise text again",
      "Stop",
      "Resume",
    ]);
    expect((items[0] as HTMLButtonElement).disabled).toBe(false);
    expect((items[1] as HTMLButtonElement).disabled).toBe(false);
    expect((items[2] as HTMLButtonElement).disabled).toBe(false);
    expect((items[3] as HTMLButtonElement).disabled).toBe(true);
  });

  it("focuses the first enabled item and moves with arrow keys", () => {
    mount(base);
    const button = textButton();
    act(() => button.click());
    const items = [
      ...container.querySelectorAll<HTMLButtonElement>(
        '[role="menuitem"], [role="menuitemcheckbox"]',
      ),
    ];
    expect(document.activeElement).toBe(items[0]);
    act(() => {
      items[0].dispatchEvent(
        new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }),
      );
    });
    expect(document.activeElement).toBe(items[1]);
    act(() => {
      items[1].dispatchEvent(
        new KeyboardEvent("keydown", { key: "ArrowUp", bubbles: true }),
      );
    });
    expect(document.activeElement).toBe(items[0]);
    act(() => {
      items[0].dispatchEvent(
        new KeyboardEvent("keydown", { key: "End", bubbles: true }),
      );
    });
    // Resume is disabled while a job runs, so End lands on Stop.
    expect(document.activeElement).toBe(items[3]);
    expect(button.getAttribute("aria-expanded")).toBe("true");
  });

  it("keeps handled menu keys from reaching the page handler", () => {
    mount(base);
    act(() => textButton().click());
    const items = [
      ...container.querySelectorAll<HTMLButtonElement>(
        '[role="menuitem"], [role="menuitemcheckbox"]',
      ),
    ];
    const pageHandler = vi.fn();
    window.addEventListener("keydown", pageHandler);
    act(() => {
      items[0].dispatchEvent(
        new KeyboardEvent("keydown", { key: "End", bubbles: true }),
      );
    });
    window.removeEventListener("keydown", pageHandler);
    expect(pageHandler).not.toHaveBeenCalled();
    expect(document.activeElement).toBe(items[3]);
  });

  it("keeps navigation keys from the page handler when only Show text is enabled", () => {
    mount(null);
    act(() => textButton().click());
    const items = [
      ...container.querySelectorAll<HTMLButtonElement>(
        '[role="menuitem"], [role="menuitemcheckbox"]',
      ),
    ];
    expect(items[0].disabled).toBe(false);
    expect(items.slice(2).every((item) => item.disabled)).toBe(true);
    const pageHandler = vi.fn();
    window.addEventListener("keydown", pageHandler);
    act(() => {
      items[0].dispatchEvent(
        new KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true }),
      );
    });
    window.removeEventListener("keydown", pageHandler);
    expect(pageHandler).not.toHaveBeenCalled();
    expect(document.activeElement).toBe(items[1]);
  });

  it("toggles text selection from the Text menu", () => {
    mount(base, null, true);
    act(() => textButton().click());
    const toggle = container.querySelector<HTMLButtonElement>(
      '[role="menuitemcheckbox"]',
    );
    expect(toggle?.textContent).toBe("Select text");
    expect(toggle?.getAttribute("aria-checked")).toBe("true");
    act(() => toggle?.click());
    expect(handlers.selectText).toHaveBeenCalledTimes(1);
  });

  it("closes on Escape and returns focus to the Text button", () => {
    mount(base);
    const button = textButton();
    act(() => button.click());
    expect(button.getAttribute("aria-expanded")).toBe("true");
    act(() => {
      document.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    });
    expect(button.getAttribute("aria-expanded")).toBe("false");
    expect(document.activeElement).toBe(button);
  });

  it("closes when focus leaves the menu", () => {
    mount(base);
    const button = textButton();
    act(() => button.click());
    const close = [...container.querySelectorAll("button")].find(
      (candidate) => candidate.textContent === "Close book",
    );
    act(() => close?.focus());
    expect(button.getAttribute("aria-expanded")).toBe("false");
  });

  it("closes when a pointer lands outside the menu", () => {
    mount(base);
    const button = textButton();
    act(() => button.click());
    act(() => {
      document.body.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true }));
    });
    expect(button.getAttribute("aria-expanded")).toBe("false");
    expect(document.activeElement).toBe(button);
  });

  it("disables Recognise again while busy and shows the OCR error", () => {
    mount({ ...base, state: "busy" }, "no engine");
    expect(container.textContent).toContain("Reading text in another window");
    expect(container.textContent).toContain("no engine");
    act(() => textButton().click());
    const rerun = container.querySelectorAll('[role="menuitem"]')[1];
    expect((rerun as HTMLButtonElement).disabled).toBe(true);
  });

  it("calls Show text, Recognise text again, Stop, and Resume from their items", () => {
    mount(base);
    const button = textButton();
    act(() => button.click());
    let items = [...container.querySelectorAll('[role="menuitem"]')];
    act(() => (items[0] as HTMLButtonElement).click());
    expect(handlers.showText).toHaveBeenCalledTimes(1);
    expect(button.getAttribute("aria-expanded")).toBe("false");

    act(() => button.click());
    items = [...container.querySelectorAll('[role="menuitem"]')];
    act(() => (items[1] as HTMLButtonElement).click());
    expect(handlers.rerun).toHaveBeenCalledTimes(1);
    expect(button.getAttribute("aria-expanded")).toBe("false");

    act(() => button.click());
    items = [...container.querySelectorAll('[role="menuitem"]')];
    act(() => (items[2] as HTMLButtonElement).click());
    expect(handlers.stop).toHaveBeenCalledTimes(1);

    act(() => root.unmount());
    mount({ ...base, state: "finished", failed: 1, pending: 0 });
    const resumeButton = textButton();
    act(() => resumeButton.click());
    items = [...container.querySelectorAll('[role="menuitem"]')];
    act(() => (items[3] as HTMLButtonElement).click());
    expect(handlers.resume).toHaveBeenCalledTimes(1);
    expect(resumeButton.getAttribute("aria-expanded")).toBe("false");
  });

  it("gives the Text trigger a stable id for focus return", () => {
    mount(base);
    expect(textButton().id).toBe("reader-text-trigger");
  });
});
