// @vitest-environment jsdom
import { act, useState } from "react";
import { createRoot, type Root } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { PaneSizes } from "../../lib/settings";
import type { PaneLayoutState } from "./paneLayout";
import { ReaderPaneArea } from "./ReaderPaneArea";

function StatefulPane() {
  const [value, setValue] = useState(0);
  return (
    <button data-testid="stateful" type="button" onClick={() => setValue((v) => v + 1)}>
      {value}
    </button>
  );
}

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let container: HTMLDivElement;
let root: Root;

type Options = {
  notes?: PaneLayoutState;
  text?: PaneLayoutState;
  viewportWidth?: number;
  viewportHeight?: number;
  barReserve?: number;
  sizes?: PaneSizes;
  onSizesChange?: (sizes: PaneSizes) => void;
};

function render({
  notes = { open: false, dock: "right" },
  text = { open: false, dock: "right" },
  viewportWidth = 1200,
  viewportHeight = 800,
  barReserve = 120,
  sizes,
  onSizesChange,
}: Options = {}) {
  act(() =>
    root.render(
      <ReaderPaneArea
        notes={notes}
        text={text}
        viewportWidth={viewportWidth}
        viewportHeight={viewportHeight}
        barReserve={barReserve}
        sizes={sizes}
        onSizesChange={onSizesChange}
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
const host = (pane: "text" | "notes") =>
  container.querySelector<HTMLElement>(`.reader__pane-host[data-pane="${pane}"]`)!;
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
  it("mounts the stage and stable pane hosts for closed panes", () => {
    render();
    expect(container.querySelector('[data-testid="stage"]')).not.toBeNull();
    const textHost = host("text");
    const notesHost = host("notes");
    expect(textHost.classList.contains("reader__pane-host--right")).toBe(true);
    expect(notesHost.classList.contains("reader__pane-host--right")).toBe(true);
    expect(textHost.style.width).toBe("0px");
    expect(textHost.style.height).toBe("616px");
    expect(pane("text-pane")?.dataset.mode).toBe("in-flow");
    expect(pane("text-pane")?.dataset.open).toBe("false");
    expect(styleVar("--reader-bar-reserve")).toBe("120px");
    expect(styleVar("--reader-left-width")).toBe("0px");
    expect(styleVar("--reader-right-width")).toBe("0px");
    expect(styleVar("--reader-bottom-height")).toBe("0px");
  });

  it("keeps the text host before the notes host across dock changes", () => {
    render({
      notes: { open: true, dock: "left" },
      text: { open: true, dock: "bottom" },
    });
    const hosts = [...container.querySelectorAll<HTMLElement>(".reader__pane-host")];
    expect(hosts.map((node) => node.dataset.pane)).toEqual(["text", "notes"]);
    render({
      notes: { open: true, dock: "right" },
      text: { open: true, dock: "left" },
    });
    const moved = [...container.querySelectorAll<HTMLElement>(".reader__pane-host")];
    expect(moved.map((node) => node.dataset.pane)).toEqual(["text", "notes"]);
  });

  it("splits a shared right dock 50/50, Text above Notes", () => {
    render({
      notes: { open: true, dock: "right" },
      text: { open: true, dock: "right" },
    });
    const textHost = host("text");
    const notesHost = host("notes");
    expect(textHost.style.left).toBe("726px");
    expect(textHost.style.top).toBe("64px");
    expect(textHost.style.width).toBe("460px");
    expect(textHost.style.height).toBe("308px");
    expect(notesHost.style.top).toBe("372px");
    expect(notesHost.style.height).toBe("308px");
    expect(pane("text-pane")?.dataset.mode).toBe("in-flow");
    expect(pane("notes-pane")?.dataset.mode).toBe("in-flow");
    expect(styleVar("--reader-right-width")).toBe("460px");
  });

  it("places mixed left and bottom docks on their own edges", () => {
    render({
      notes: { open: true, dock: "left" },
      text: { open: true, dock: "bottom" },
    });
    expect(host("notes").classList.contains("reader__pane-host--left")).toBe(true);
    expect(host("notes").style.left).toBe("14px");
    expect(host("notes").style.width).toBe("384px");
    expect(host("notes").style.height).toBe("616px");
    expect(host("text").classList.contains("reader__pane-host--bottom")).toBe(true);
    expect(host("text").style.left).toBe("398px");
    expect(host("text").style.top).toBe("360px");
    expect(host("text").style.width).toBe("788px");
    expect(host("text").style.height).toBe("320px");
    expect(styleVar("--reader-left-width")).toBe("384px");
    expect(styleVar("--reader-bottom-track")).toBe("320px");
  });

  it("marks narrow side docks as overlays with zero track width", () => {
    render({
      notes: { open: true, dock: "right" },
      viewportWidth: 500,
    });
    const notesHost = host("notes");
    expect(notesHost.dataset.mode).toBe("overlay");
    expect(notesHost.style.left).toBe("102px");
    expect(notesHost.style.width).toBe("384px");
    expect(pane("notes-pane")?.dataset.mode).toBe("overlay");
    expect(styleVar("--reader-right-width")).toBe("0px");
  });

  it("clamps both side overlays while preserving the stage minimum", () => {
    render({
      notes: { open: true, dock: "left" },
      text: { open: true, dock: "right" },
      viewportWidth: 400,
    });
    expect(host("notes").dataset.mode).toBe("overlay");
    expect(host("text").dataset.mode).toBe("overlay");
    const total = Number.parseFloat(host("notes").style.width) + Number.parseFloat(host("text").style.width);
    expect(total).toBe(372);
    expect(Number.parseFloat(host("notes").style.width)).toBeGreaterThanOrEqual(180);
    expect(Number.parseFloat(host("text").style.width)).toBeGreaterThanOrEqual(180);
    expect(styleVar("--reader-left-width")).toBe("0px");
    expect(styleVar("--reader-right-width")).toBe("0px");
  });

  it("overlays a bottom dock when the stage would get too short", () => {
    render({
      notes: { open: true, dock: "bottom" },
      viewportHeight: 600,
    });
    const notesHost = host("notes");
    expect(notesHost.dataset.mode).toBe("overlay");
    expect(notesHost.style.top).toBe("240px");
    expect(notesHost.style.height).toBe("240px");
    expect(pane("notes-pane")?.dataset.mode).toBe("overlay");
    expect(styleVar("--reader-bottom-track")).toBe("0px");
    expect(styleVar("--reader-bottom-height")).toBe("240px");
  });

  it("stops side overlays above an active bottom dock", () => {
    render({
      notes: { open: true, dock: "right" },
      text: { open: true, dock: "bottom" },
      viewportWidth: 500,
    });
    const notesHost = host("notes");
    expect(notesHost.dataset.mode).toBe("overlay");
    expect(Number.parseFloat(notesHost.style.top) + Number.parseFloat(notesHost.style.height)).toBe(360);
    expect(host("text").style.top).toBe("360px");
  });

  it("exposes the full bottom slot height so stacked closed overlays slide fully off screen", () => {
    render({
      notes: { open: true, dock: "bottom" },
      text: { open: false, dock: "bottom" },
      viewportWidth: 420,
      viewportHeight: 600,
    });
    expect(styleVar("--reader-bottom-height")).toBe("240px");
    expect(styleVar("--reader-bar-reserve")).toBe("120px");
    const textHost = host("text");
    expect(textHost.dataset.mode).toBe("overlay");
    expect(textHost.style.top).toBe("240px");
    expect(textHost.style.height).toBe("120px");
    expect(Number.parseFloat(textHost.style.top) + 240 + 120 + 30).toBeGreaterThanOrEqual(600);
  });

  it("keeps pane state when its dock changes", () => {
    const paint = (dock: "left" | "right") => (
      <ReaderPaneArea
        notes={{ open: false, dock: "right" }}
        text={{ open: true, dock }}
        viewportWidth={1200}
        viewportHeight={800}
        barReserve={120}
        stage={<div />}
        renderText={() => <StatefulPane />}
        renderNotes={() => <span />}
      />
    );
    act(() => root.render(paint("right")));
    const button = () =>
      container.querySelector<HTMLButtonElement>('[data-testid="stateful"]')!;
    act(() => button().click());
    expect(button().textContent).toBe("1");
    act(() => root.render(paint("left")));
    expect(button().textContent).toBe("1");
  });
});
