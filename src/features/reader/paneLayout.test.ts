import { describe, expect, it } from "vitest";
import {
  barReserveFor,
  computePaneLayout,
  READER_BAR_MIN_RESERVE,
  type PaneLayoutInput,
} from "./paneLayout";

const closed = { open: false, dock: "right" as const };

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

describe("barReserveFor", () => {
  it("keeps the minimum reserve and includes the bar offset and gap", () => {
    expect(barReserveFor(0)).toBe(READER_BAR_MIN_RESERVE);
    expect(barReserveFor(94)).toBe(120);
    expect(barReserveFor(100)).toBe(126);
  });
});

describe("computePaneLayout side docks", () => {
  it("returns no active slots and zero tracks when both panes are closed", () => {
    const model = computePaneLayout(input());
    expect(model.left).toMatchObject({ active: false, mode: "in-flow", width: 0 });
    expect(model.right).toMatchObject({ active: false, mode: "in-flow", width: 0 });
    expect(model.bottom).toMatchObject({ active: false, mode: "in-flow", height: 0 });
    expect(model.trackLeft).toBe(0);
    expect(model.trackRight).toBe(0);
    expect(model.trackBottom).toBe(0);
    expect(model.sideOverlayBottom).toBe(120);
  });

  it("uses the pane max widths for a single side dock", () => {
    const notes = computePaneLayout(
      input({ notes: { open: true, dock: "right" } }),
    );
    expect(notes.right).toMatchObject({ mode: "in-flow", width: 384 });
    expect(notes.trackRight).toBe(384);
    const text = computePaneLayout(
      input({ text: { open: true, dock: "left" } }),
    );
    expect(text.left).toMatchObject({ mode: "in-flow", width: 460 });
    expect(text.trackLeft).toBe(460);
    expect(text.trackRight).toBe(0);
  });

  it("overlays a single side dock when less than 240px is available", () => {
    const narrow = computePaneLayout(
      input({
        notes: { open: true, dock: "right" },
        viewportWidth: 587,
      }),
    );
    expect(narrow.right).toMatchObject({ active: true, mode: "overlay", width: 384 });
    expect(narrow.trackRight).toBe(0);
    const edge = computePaneLayout(
      input({
        notes: { open: true, dock: "right" },
        viewportWidth: 588,
      }),
    );
    expect(edge.right).toMatchObject({ active: true, mode: "in-flow", width: 240 });
    expect(edge.trackRight).toBe(240);
  });

  it("keeps both side docks in-flow only when the stage keeps 320px", () => {
    const both = computePaneLayout(
      input({
        notes: { open: true, dock: "left" },
        text: { open: true, dock: "right" },
      }),
    );
    expect(both.left).toMatchObject({ mode: "in-flow", width: 384 });
    expect(both.right).toMatchObject({ mode: "in-flow", width: 460 });
    expect(both.trackLeft).toBe(384);
    expect(both.trackRight).toBe(460);
    const tight = computePaneLayout(
      input({
        notes: { open: true, dock: "left" },
        text: { open: true, dock: "right" },
        viewportWidth: 1190,
      }),
    );
    expect(tight.left.mode).toBe("overlay");
    expect(tight.right.mode).toBe("overlay");
    expect(tight.trackLeft).toBe(0);
    expect(tight.trackRight).toBe(0);
  });

  it("clamps two overlay side docks so their widths fit the viewport", () => {
    const model = computePaneLayout(
      input({
        notes: { open: true, dock: "left" },
        text: { open: true, dock: "right" },
        viewportWidth: 400,
      }),
    );
    expect(model.left.mode).toBe("overlay");
    expect(model.right.mode).toBe("overlay");
    expect(model.left.width + model.right.width).toBe(400 - 28);
  });

  it("uses the wider open pane when both panes share one side", () => {
    const model = computePaneLayout(
      input({
        notes: { open: true, dock: "right" },
        text: { open: true, dock: "right" },
      }),
    );
    expect(model.right).toMatchObject({ mode: "in-flow", width: 460 });
    expect(model.trackRight).toBe(460);
    expect(model.left.active).toBe(false);
  });
});

describe("computePaneLayout bottom dock", () => {
  it("docks the bottom pane in-flow when the stage keeps its minimum height", () => {
    const model = computePaneLayout(
      input({
        notes: { open: true, dock: "bottom" },
        viewportHeight: 800,
      }),
    );
    expect(model.bottom).toMatchObject({ active: true, mode: "in-flow", height: 320 });
    expect(model.trackBottom).toBe(320);
    expect(model.sideOverlayBottom).toBe(120 + 320);
  });

  it("overlays the bottom pane when the stage would get too short", () => {
    const model = computePaneLayout(
      input({
        notes: { open: true, dock: "bottom" },
        viewportHeight: 600,
      }),
    );
    expect(model.bottom).toMatchObject({ active: true, mode: "overlay", height: 240 });
    expect(model.trackBottom).toBe(0);
    expect(model.sideOverlayBottom).toBe(120 + 240);
  });

  it("includes the measured bar reserve in the height split", () => {
    const withMeasured = computePaneLayout(
      input({
        text: { open: true, dock: "bottom" },
        viewportHeight: 700,
        barReserve: 160,
      }),
    );
    expect(withMeasured.barReserve).toBe(160);
    // body = 700 - 64 - 160 = 476; cap = min(280, 320) = 280; stage = 196 >= min(210, 240) = 210? no -> overlay
    expect(withMeasured.bottom.mode).toBe("overlay");
    expect(withMeasured.bottom.height).toBe(280);
    expect(withMeasured.sideOverlayBottom).toBe(160 + 280);
  });
});

describe("computePaneLayout inactive panes", () => {
  it("ignores closed panes when choosing slot modes and widths", () => {
    const model = computePaneLayout(
      input({
        notes: { ...closed, dock: "left" },
        text: { open: true, dock: "right" },
      }),
    );
    expect(model.left).toMatchObject({ active: false, width: 0, mode: "in-flow" });
    expect(model.right).toMatchObject({ active: true, width: 460, mode: "in-flow" });
  });
});
