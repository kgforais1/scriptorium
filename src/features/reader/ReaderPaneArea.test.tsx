// @vitest-environment jsdom
import { act } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { PaneDock } from "../../lib/settings";
import { ReaderPaneArea } from "./ReaderPaneArea";
import type { PaneLayoutState } from "./paneLayout";

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let container: HTMLDivElement;
let root: Root;

type Options = {
  notes?: PaneLayoutState;
  text?: PaneLayoutState;
  viewportWidth?: number;
  viewportHeight?: number;
  barReserve?: number;
};

function render({
  notes = { open: false, dock: "right" },
  text = { open: false, dock: "right" },
  viewportWidth = 1200,
  viewportHeight = 800,
  barReserve = 120,
}: Options = {}) {
  act(() =>
    root.render(
      <ReaderPaneArea
        notes={notes}
        text={text}
        viewportWidth={viewportWidth}
        viewportHeight={viewportHeight}
        barReserve={barReserve}
        stage={<div data-testid="stage" />}
        renderText={({ mode, dock }) => (
          <div data-testid="text-pane" data-mode={mode} data-dock={dock} data-open={text.open} />
        )}
        renderNotes={({ mode, dock }) => (
          <div data-testid="notes-pane" data-mode={mode} data-dock={dock} data-open={notes.open} />
        )}
      />,
    ),
  );
}

const body = () => container.querySelector<HTMLElement>(".reader__body")!;
const dock = (side: PaneDock) =>
  container.querySelector<HTMLElement>(`.reader__dock--${side}`)!;
const pane = (id: "text-pane" | "notes-pane") =>
  container.querySelector<HTMLElement>(`[data-testid="${id}"]`);
const styleVar = (name: string) => body().style.getPropertyValue(name);

beforeEach(() => {
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
});

afterEach(() => {
  act(() => root.unmount());
  container.remove();
});

describe("ReaderPaneArea", () => {
  it("mounts the stage and keeps closed panes in their default right dock without space", () => {
    render();
    expect(container.querySelector('[data-testid="stage"]')).not.toBeNull();
    expect(dock("left").textContent).toBe("");
    expect(dock("right").contains(pane("text-pane"))).toBe(true);
    expect(dock("right").contains(pane("notes-pane"))).toBe(true);
    expect(dock("right").dataset.active).toBe("false");
    expect(dock("right").dataset.mode).toBe("in-flow");
    expect(dock("right").style.width).toBe("0px");
    expect(styleVar("--reader-bar-reserve")).toBe("120px");
    expect(styleVar("--reader-left-width")).toBe("0px");
    expect(styleVar("--reader-right-width")).toBe("0px");
  });

  it("orders Text above Notes when both share the right dock in-flow", () => {
    render({
      notes: { open: true, dock: "right" },
      text: { open: true, dock: "right" },
    });
    const right = dock("right");
    expect(right.dataset.active).toBe("true");
    expect(right.dataset.mode).toBe("in-flow");
    expect(right.style.width).toBe("460px");
    const panes = [...right.querySelectorAll<HTMLElement>("[data-testid]")];
    expect(panes.map((node) => node.dataset.testid)).toEqual(["text-pane", "notes-pane"]);
    expect(pane("text-pane")?.dataset.mode).toBe("in-flow");
    expect(pane("notes-pane")?.dataset.mode).toBe("in-flow");
    expect(styleVar("--reader-right-width")).toBe("460px");
  });

  it("places mixed left and bottom docks on their own edges", () => {
    render({
      notes: { open: true, dock: "left" },
      text: { open: true, dock: "bottom" },
    });
    expect(dock("left").contains(pane("notes-pane"))).toBe(true);
    expect(dock("bottom").contains(pane("text-pane"))).toBe(true);
    expect(dock("left").dataset.mode).toBe("in-flow");
    expect(dock("bottom").dataset.mode).toBe("in-flow");
    expect(styleVar("--reader-left-width")).toBe("384px");
    expect(styleVar("--reader-bottom-track")).toBe("320px");
    expect(styleVar("--reader-bottom-height")).toBe("320px");
    expect(styleVar("--reader-side-overlay-bottom")).toBe("440px");
  });

  it("marks narrow side docks as overlays with zero track width", () => {
    render({
      notes: { open: true, dock: "right" },
      viewportWidth: 500,
    });
    const right = dock("right");
    expect(right.dataset.mode).toBe("overlay");
    expect(right.dataset.active).toBe("true");
    expect(right.style.width).toBe("384px");
    expect(pane("notes-pane")?.dataset.mode).toBe("overlay");
    expect(styleVar("--reader-right-width")).toBe("0px");
  });

  it("clamps both side overlays to the viewport width", () => {
    render({
      notes: { open: true, dock: "left" },
      text: { open: true, dock: "right" },
      viewportWidth: 400,
    });
    expect(dock("left").dataset.mode).toBe("overlay");
    expect(dock("right").dataset.mode).toBe("overlay");
    const leftWidth = Number.parseFloat(dock("left").style.width);
    const rightWidth = Number.parseFloat(dock("right").style.width);
    expect(leftWidth + rightWidth).toBe(372);
    expect(styleVar("--reader-left-width")).toBe("0px");
    expect(styleVar("--reader-right-width")).toBe("0px");
  });

  it("overlays a bottom dock when the stage would get too short", () => {
    render({
      notes: { open: true, dock: "bottom" },
      viewportHeight: 600,
    });
    const bottom = dock("bottom");
    expect(bottom.dataset.mode).toBe("overlay");
    expect(bottom.style.height).toBe("240px");
    expect(pane("notes-pane")?.dataset.mode).toBe("overlay");
    expect(styleVar("--reader-bottom-track")).toBe("0px");
    expect(styleVar("--reader-bottom-height")).toBe("240px");
    expect(styleVar("--reader-side-overlay-bottom")).toBe("360px");
  });
});
