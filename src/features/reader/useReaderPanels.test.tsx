// @vitest-environment jsdom
import { act, useEffect } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useReaderPanels, type ReaderPanels } from "./useReaderPanels";

// React only treats `act` as the test scope when the environment says so.
(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let container: HTMLDivElement;
let root: Root;
let panels: ReaderPanels;

type Props = { searchOpen: boolean; closeSearch: () => void };

function Harness({ searchOpen, closeSearch }: Readonly<Props>) {
  const state = useReaderPanels("/r", "b", { open: searchOpen, close: closeSearch });
  useEffect(() => {
    panels = state;
  });
  return <output>{state.anyOpen ? "open" : "closed"}</output>;
}

function render(searchOpen: boolean, closeSearch: () => void) {
  act(() => root.render(<Harness searchOpen={searchOpen} closeSearch={closeSearch} />));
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

describe("useReaderPanels Escape order", () => {
  it("closes one surface per press: search results, notes, then the text panel", () => {
    const closeSearch = vi.fn();
    render(true, closeSearch);
    act(() => panels.closePanels());
    expect(closeSearch).toHaveBeenCalledTimes(1);

    render(false, closeSearch);
    act(() => panels.toggleNotes());
    expect(panels.notesOpen).toBe(true);
    act(() => panels.closePanels());
    expect(panels.notesOpen).toBe(false);

    act(() => panels.showText());
    expect(panels.textSettings.open).toBe(true);
    act(() => panels.closePanels());
    expect(panels.textSettings.open).toBe(false);
    expect(panels.anyOpen).toBe(false);
  });
});
