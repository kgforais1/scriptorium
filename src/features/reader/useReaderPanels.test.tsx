// @vitest-environment jsdom
import { act, useEffect } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  DEFAULT_TEXT_SETTINGS,
  layoutSettingsKey,
  saveTextSettings,
} from "../../lib/settings";
import { useReaderPanels, type ReaderPanels } from "./useReaderPanels";

// React only treats `act` as the test scope when the environment says so.
(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let container: HTMLDivElement;
let root: Root;
let panels: ReaderPanels;

type Props = {
  searchOpen: boolean;
  closeSearch: () => void;
  requestCloseText?: () => boolean;
  bookId?: string;
};

function Harness({
  searchOpen,
  closeSearch,
  requestCloseText,
  bookId = "b",
}: Readonly<Props>) {
  const state = useReaderPanels(
    "/r",
    bookId,
    { open: searchOpen, close: closeSearch },
    requestCloseText,
  );
  useEffect(() => {
    panels = state;
  });
  return <output>{state.anyOpen ? "open" : "closed"}</output>;
}

function render(props: Props) {
  act(() => root.render(<Harness key={props.bookId ?? "b"} {...props} />));
}

beforeEach(() => {
  localStorage.clear();
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
});

afterEach(() => {
  act(() => root.unmount());
  container.remove();
});

describe("useReaderPanels state", () => {
  it("starts with both panes closed on the right and lets both open at once", () => {
    render({ searchOpen: false, closeSearch: vi.fn() });
    expect(panels.notesOpen).toBe(false);
    expect(panels.textOpen).toBe(false);
    expect(panels.notesDock).toBe("right");
    expect(panels.textDock).toBe("right");
    act(() => panels.toggleNotes());
    expect(panels.notesOpen).toBe(true);
    act(() => panels.showText());
    expect(panels.notesOpen).toBe(true);
    expect(panels.textOpen).toBe(true);
    act(() => panels.toggleNotes());
    expect(panels.notesOpen).toBe(false);
    expect(panels.textOpen).toBe(true);
    expect(panels.anyOpen).toBe(true);
  });

  it("persists docks and open state per package", () => {
    render({ searchOpen: false, closeSearch: vi.fn() });
    act(() => panels.setNotesDock("left"));
    act(() => panels.setTextDock("bottom"));
    act(() => panels.showText());
    expect(JSON.parse(localStorage.getItem(layoutSettingsKey("/r", "b")) ?? "{}")).toEqual({
      notes: { open: false, dock: "left" },
      text: { open: true, dock: "bottom" },
    });
    render({ searchOpen: false, closeSearch: vi.fn(), bookId: "other" });
    expect(panels.textOpen).toBe(false);
    expect(panels.notesDock).toBe("right");
    render({ searchOpen: false, closeSearch: vi.fn() });
    expect(panels.textOpen).toBe(true);
    expect(panels.textDock).toBe("bottom");
    expect(panels.notesDock).toBe("left");
  });

  it("migrates legacy text open into the layout on first load", () => {
    saveTextSettings("/r", "b", { ...DEFAULT_TEXT_SETTINGS, open: true });
    render({ searchOpen: false, closeSearch: vi.fn() });
    expect(panels.textOpen).toBe(true);
    expect(panels.notesOpen).toBe(false);
    expect(JSON.parse(localStorage.getItem(layoutSettingsKey("/r", "b")) ?? "{}")).toEqual({
      notes: { open: false, dock: "right" },
      text: { open: true, dock: "right" },
    });
  });

  it("persists notes open state across remount and leaves layout open untouched by text setting changes", () => {
    render({ searchOpen: false, closeSearch: vi.fn() });
    act(() => panels.toggleNotes());
    act(() => panels.updateTextSettings({ highlight: true }));
    expect(panels.textOpen).toBe(false);
    expect(JSON.parse(localStorage.getItem(layoutSettingsKey("/r", "b")) ?? "{}")).toEqual({
      notes: { open: true, dock: "right" },
      text: { open: false, dock: "right" },
    });
    act(() => root.unmount());
    root = createRoot(container);
    render({ searchOpen: false, closeSearch: vi.fn() });
    expect(panels.notesOpen).toBe(true);
    expect(panels.textOpen).toBe(false);
    expect(panels.textSettings.highlight).toBe(true);
  });
});

describe("useReaderPanels Escape order", () => {
  it("closes one surface per press: search results, notes, then the text panel", () => {
    const closeSearch = vi.fn();
    render({ searchOpen: true, closeSearch });
    act(() => panels.closePanels());
    expect(closeSearch).toHaveBeenCalledTimes(1);

    render({ searchOpen: false, closeSearch });
    act(() => panels.toggleNotes());
    expect(panels.notesOpen).toBe(true);
    act(() => panels.closePanels());
    expect(panels.notesOpen).toBe(false);

    act(() => panels.showText());
    expect(panels.textOpen).toBe(true);
    act(() => panels.closePanels());
    expect(panels.textOpen).toBe(false);
    expect(panels.anyOpen).toBe(false);
  });

  it("closes search, then notes, then text when all three surfaces are open", () => {
    const closeSearch = vi.fn();
    const requestCloseText = vi.fn();
    render({ searchOpen: true, closeSearch, requestCloseText });
    act(() => panels.toggleNotes());
    act(() => panels.showText());
    act(() => panels.closePanels());
    expect(closeSearch).toHaveBeenCalledTimes(1);
    expect(panels.notesOpen).toBe(true);
    expect(panels.textOpen).toBe(true);
    render({ searchOpen: false, closeSearch, requestCloseText });
    act(() => panels.closePanels());
    expect(panels.notesOpen).toBe(false);
    expect(panels.textOpen).toBe(true);
    expect(requestCloseText).not.toHaveBeenCalled();
    act(() => panels.closePanels());
    expect(requestCloseText).toHaveBeenCalledTimes(1);
    expect(panels.textOpen).toBe(false);
    expect(panels.anyOpen).toBe(false);
  });

  it("routes explicit closeText through requestCloseText and still closes the layout", () => {
    const requestCloseText = vi.fn();
    render({ searchOpen: false, closeSearch: vi.fn(), requestCloseText });
    act(() => panels.showText());
    act(() => panels.closeText());
    expect(requestCloseText).toHaveBeenCalledTimes(1);
    expect(panels.textOpen).toBe(false);
  });
});
