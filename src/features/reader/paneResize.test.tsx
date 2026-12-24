// @vitest-environment jsdom
import { act, useState } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { PaneSizes } from "../../lib/settings";
import { computePaneLayout, type PaneLayoutInput } from "./paneLayout";
import { computeResizeHandles, resetSize, resizePanes, type ResizeKind } from "./paneResize";
import { ReaderPaneArea } from "./ReaderPaneArea";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

function input(overrides: Partial<PaneLayoutInput> = {}): PaneLayoutInput {
  return {
    notes: { open: false, dock: "right" },
    text: { open: false, dock: "right" },
    viewportWidth: 1200,
    viewportHeight: 800,
    barReserve: 120,
    ...overrides,
  };
}

function resize(state: PaneLayoutInput, kind: ResizeKind, size: number) {
  const model = computePaneLayout(state);
  const handle = computeResizeHandles(state, model).find((entry) => entry.kind === kind);
  if (handle === undefined) throw new Error(`no ${kind} handle`);
  const sizes = resizePanes(state, model, handle, size);
  return { handle, sizes, after: computePaneLayout({ ...state, sizes }) };
}

const kinds = (state: PaneLayoutInput) =>
  computeResizeHandles(state, computePaneLayout(state)).map((handle) => handle.kind);

describe("computeResizeHandles", () => {
  it("offers a divider per open dock and one between panes that share a dock", () => {
    expect(kinds(input())).toEqual([]);
    expect(kinds(input({ text: { open: true, dock: "left" } }))).toEqual(["left"]);
    expect(
      kinds(input({ text: { open: true, dock: "left" }, notes: { open: true, dock: "bottom" } })),
    ).toEqual(["left", "bottom"]);
    expect(
      kinds(input({ text: { open: true, dock: "right" }, notes: { open: true, dock: "right" } })),
    ).toEqual(["split", "right"]);
  });
});

describe("resizePanes", () => {
  it("clamps a side dock between a usable pane and the stage minimum", () => {
    const state = input({ text: { open: true, dock: "right" } });
    expect(resize(state, "right", 500).after.trackRight).toBe(500);
    expect(resize(state, "right", 1).after.trackRight).toBe(180);
    expect(resize(state, "right", 9999).after.trackRight).toBe(852);
  });

  it("stops a docked pane at the other dock's edge without moving it", () => {
    const state = input({
      text: { open: true, dock: "left" },
      notes: { open: true, dock: "right" },
      viewportWidth: 1300,
    });
    const { after, sizes } = resize(state, "left", 9999);
    expect(after.left).toMatchObject({ mode: "in-flow", width: 568 });
    expect(after.right).toMatchObject({ mode: "in-flow", width: 384 });
    expect(sizes).toEqual({ left: 568 });
  });

  it("gives the exact dragged width in narrow windows, pushing the other overlay", () => {
    const state = input({
      text: { open: true, dock: "left" },
      notes: { open: true, dock: "right" },
      viewportWidth: 500,
    });
    const { after } = resize(state, "left", 280);
    expect(after.left).toMatchObject({ mode: "overlay", width: 280 });
    expect(after.right).toMatchObject({ mode: "overlay", width: 192 });
  });

  it("resizes the bottom dock and the split", () => {
    const state = input({
      text: { open: true, dock: "bottom" },
      notes: { open: true, dock: "bottom" },
    });
    expect(resize(state, "bottom", 350).after.trackBottom).toBe(350);
    const split = resize(state, "split", 800).after;
    expect(split.text.rect.width).toBeCloseTo(800);
    expect(split.notes.rect.width).toBeCloseTo(372);
  });

  it("resets one size and keeps the others", () => {
    expect(resetSize(input({ sizes: { left: 300, split: 0.7 } }), "left")).toEqual({ split: 0.7 });
  });
});

describe("PaneResizeHandle", () => {
  let container: HTMLDivElement;
  let root: Root;

  function Harness() {
    const [sizes, setSizes] = useState<PaneSizes>({});
    return (
      <ReaderPaneArea
        {...input({ text: { open: true, dock: "right" } })}
        sizes={sizes}
        onSizesChange={setSizes}
        stage={<div />}
        renderText={() => <div />}
        renderNotes={() => <div />}
      />
    );
  }

  const handle = () => container.querySelector<HTMLElement>('[role="separator"]')!;
  const width = () => Number(handle().getAttribute("aria-valuenow"));
  const pointer = (type: string, clientX: number) =>
    act(() => {
      handle().dispatchEvent(
        new MouseEvent(type, { bubbles: true, cancelable: true, clientX, button: 0 }),
      );
    });

  beforeEach(() => {
    container = document.createElement("div");
    document.body.append(container);
    root = createRoot(container);
    act(() => root.render(<Harness />));
  });

  afterEach(() => {
    act(() => root.unmount());
    container.remove();
  });

  it("follows the pointer, stops on release, and resets on double-click", () => {
    expect(width()).toBe(460);
    pointer("pointerdown", 726);
    pointer("pointermove", 626);
    expect(width()).toBe(560);
    pointer("pointermove", 676);
    expect(width()).toBe(510);
    pointer("pointerup", 676);
    pointer("pointermove", 400);
    expect(width()).toBe(510);
    pointer("dblclick", 676);
    expect(width()).toBe(460);
  });

  it("moves with the arrow keys and keeps them from turning pages", () => {
    const pageKeys = vi.fn();
    window.addEventListener("keydown", pageKeys);
    const press = (key: string) =>
      act(() => {
        handle().dispatchEvent(new KeyboardEvent("keydown", { key, bubbles: true }));
      });
    press("ArrowLeft");
    expect(width()).toBe(476);
    press("Home");
    expect(width()).toBe(180);
    press("End");
    expect(width()).toBe(852);
    expect(pageKeys).not.toHaveBeenCalled();
    press("Escape");
    expect(pageKeys).toHaveBeenCalledTimes(1);
    window.removeEventListener("keydown", pageKeys);
  });
});
