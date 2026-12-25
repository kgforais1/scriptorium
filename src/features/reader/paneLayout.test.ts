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
  });

  it("uses the pane max widths for a single side dock", () => {
    const notes = computePaneLayout(input({ notes: { open: true, dock: "right" } }));
    expect(notes.right).toMatchObject({ mode: "in-flow", width: 384 });
    expect(notes.trackRight).toBe(384);
    expect(notes.notes).toEqual({
      dock: "right",
      mode: "in-flow",
      rect: { left: 1200 - 14 - 384, top: 64, width: 384, height: 616 },
    });
    const text = computePaneLayout(input({ text: { open: true, dock: "left" } }));
    expect(text.left).toMatchObject({ mode: "in-flow", width: 460 });
    expect(text.trackLeft).toBe(460);
    expect(text.text.rect).toEqual({ left: 14, top: 64, width: 460, height: 616 });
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
    expect(narrow.notes.rect).toEqual({ left: 587 - 14 - 384, top: 64, width: 384, height: 616 });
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

  it("preserves the 320px stage when both side overlays stay usable", () => {
    const wide = computePaneLayout(
      input({
        notes: { open: true, dock: "left" },
        text: { open: true, dock: "right" },
        viewportWidth: 1000,
      }),
    );
    expect(wide.left.mode).toBe("overlay");
    expect(wide.right.mode).toBe("overlay");
    expect(1000 - 28 - wide.left.width - wide.right.width).toBeGreaterThanOrEqual(320);
    expect(wide.left.width + wide.right.width).toBe(1000 - 28 - 320);
    const tight = computePaneLayout(
      input({
        notes: { open: true, dock: "left" },
        text: { open: true, dock: "right" },
        viewportWidth: 400,
      }),
    );
    // Two usable overlays cannot coexist with a 320px stage, so they share the width instead.
    expect(tight.left.width + tight.right.width).toBe(400 - 28);
    expect(tight.left.width).toBeGreaterThanOrEqual(180);
    expect(tight.right.width).toBeGreaterThanOrEqual(180);
  });

  it("jointly clamps an active side overlay and an inactive overlay on the other side", () => {
    const model = computePaneLayout(
      input({
        notes: { open: false, dock: "left" },
        text: { open: true, dock: "right" },
        viewportWidth: 500,
      }),
    );
    expect(model.left.mode).toBe("overlay");
    expect(model.right.mode).toBe("overlay");
    expect(model.left.width + model.right.width).toBe(500 - 28);
    expect(model.left.width).toBeGreaterThanOrEqual(180);
    expect(model.right.width).toBeGreaterThanOrEqual(180);
    expect(model.notes.rect.width).toBe(model.left.width);
    expect(model.text.rect.width).toBe(model.right.width);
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

  it("splits a shared side slot 50/50 vertically, Text above Notes", () => {
    const model = computePaneLayout(
      input({
        notes: { open: true, dock: "right" },
        text: { open: true, dock: "right" },
      }),
    );
    expect(model.text.rect).toEqual({ left: 726, top: 64, width: 460, height: 308 });
    expect(model.notes.rect).toEqual({ left: 726, top: 372, width: 460, height: 308 });
  });

  it("keeps overlay mode for a closed narrow pane so it can slide out", () => {
    const model = computePaneLayout(
      input({
        notes: { open: false, dock: "right" },
        viewportWidth: 500,
      }),
    );
    expect(model.right.active).toBe(false);
    expect(model.right.mode).toBe("overlay");
    expect(model.trackRight).toBe(0);
    expect(model.notes).toMatchObject({ dock: "right", mode: "overlay" });
    // Both panes default to the right dock, so the shared closed slot uses the wider pane.
    expect(model.notes.rect.width).toBe(460);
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
    expect(model.notes.rect).toEqual({ left: 14, top: 360, width: 1172, height: 320 });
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
  });

  it("clamps overlay height to the safe area on a very short viewport", () => {
    const model = computePaneLayout(
      input({
        notes: { open: true, dock: "bottom" },
        viewportHeight: 250,
      }),
    );
    expect(model.bottom).toMatchObject({ mode: "overlay", height: 66 });
    expect(model.notes.rect.top).toBe(64);
    expect(model.notes.rect.height).toBe(66);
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
    expect(withMeasured.bottom.mode).toBe("overlay");
    expect(withMeasured.bottom.height).toBe(280);
  });

  it("puts a shared bottom slot side by side, Text before Notes, at full height", () => {
    const model = computePaneLayout(
      input({
        notes: { open: true, dock: "bottom" },
        text: { open: true, dock: "bottom" },
      }),
    );
    expect(model.text.rect).toEqual({ left: 14, top: 360, width: 586, height: 320 });
    expect(model.notes.rect).toEqual({ left: 600, top: 360, width: 586, height: 320 });
  });

  it("stacks a shared bottom slot that is too narrow for two columns", () => {
    const model = computePaneLayout(
      input({
        notes: { open: true, dock: "bottom" },
        text: { open: true, dock: "bottom" },
        viewportWidth: 420,
      }),
    );
    expect(model.text.rect).toEqual({ left: 14, top: 360, width: 392, height: 160 });
    expect(model.notes.rect).toEqual({ left: 14, top: 520, width: 392, height: 160 });
  });

  it("does not let a bottom dock push window chrome off screen", () => {
    const model = computePaneLayout(
      input({
        notes: { open: true, dock: "bottom" },
        viewportHeight: 100,
      }),
    );
    expect(model.bottom.mode).toBe("overlay");
    expect(model.bottom.height).toBe(0);
  });
});

describe("computePaneLayout placements", () => {
  it("places a bottom dock between in-flow side docks", () => {
    const model = computePaneLayout(
      input({
        notes: { open: true, dock: "left" },
        text: { open: true, dock: "bottom" },
      }),
    );
    expect(model.trackLeft).toBe(384);
    expect(model.trackBottom).toBe(320);
    expect(model.notes.rect).toEqual({ left: 14, top: 64, width: 384, height: 616 });
    expect(model.text.rect).toEqual({ left: 398, top: 360, width: 788, height: 320 });
  });

  it("keeps a closing overlay pane in its stacked half while its sibling stays open", () => {
    const model = computePaneLayout(
      input({
        notes: { open: false, dock: "right" },
        text: { open: true, dock: "right" },
        viewportWidth: 500,
      }),
    );
    expect(model.right.mode).toBe("overlay");
    expect(model.text.rect).toEqual({ left: 26, top: 64, width: 460, height: 616 });
    expect(model.notes.rect).toEqual({ left: 26, top: 372, width: 460, height: 308 });
  });

  it("stops side overlays above an active bottom dock", () => {
    const model = computePaneLayout(
      input({
        notes: { open: true, dock: "right" },
        text: { open: true, dock: "bottom" },
        viewportWidth: 500,
      }),
    );
    expect(model.right.mode).toBe("overlay");
    expect(model.bottom.mode).toBe("in-flow");
    expect(model.notes.rect.top + model.notes.rect.height).toBe(model.text.rect.top);
  });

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

describe("computePaneLayout chosen sizes", () => {
  const left = { open: true, dock: "left" as const };
  const right = { open: true, dock: "right" as const };

  it("uses chosen dock sizes and split", () => {
    const side = computePaneLayout(input({ text: right, sizes: { right: 600 } }));
    expect(side.trackRight).toBe(600);
    const shared = computePaneLayout(
      input({ text: right, notes: right, sizes: { split: 0.75 } }),
    );
    expect(shared.text.rect.height).toBe(462);
    expect(shared.notes.rect).toMatchObject({ top: 526, height: 154 });
  });

  it("keeps the stage minimum when a chosen size is too big for the window", () => {
    const side = computePaneLayout(input({ text: right, sizes: { right: 5000 } }));
    expect(side.right).toMatchObject({ mode: "in-flow", width: 1200 - 28 - 320 });
    const bottom = computePaneLayout(
      input({ text: { open: true, dock: "bottom" }, sizes: { bottom: 5000 } }),
    );
    expect(bottom.bottom).toMatchObject({ mode: "in-flow", height: 616 - 240 });
  });

  it("fits the unsized dock around a chosen width before floating either", () => {
    const model = computePaneLayout(
      input({ text: left, notes: right, viewportWidth: 1300, sizes: { left: 700 } }),
    );
    expect(model.left).toMatchObject({ mode: "in-flow", width: 700 });
    expect(model.right).toMatchObject({ mode: "in-flow", width: 252 });
    const wide = computePaneLayout(
      input({ text: left, notes: right, viewportWidth: 1600, sizes: { left: 700 } }),
    );
    expect(wide.right.width).toBe(384);
  });

  it("scales two chosen widths back toward their defaults", () => {
    const model = computePaneLayout(
      input({ text: left, notes: right, viewportWidth: 1300, sizes: { left: 700, right: 600 } }),
    );
    expect(model.left.mode).toBe("in-flow");
    expect(model.right.mode).toBe("in-flow");
    expect(model.left.width + model.right.width).toBeLessThanOrEqual(952);
    expect(model.left.width).toBeGreaterThanOrEqual(460);
    expect(model.right.width).toBeGreaterThanOrEqual(384);
  });

  it("keeps both floating docks usable when their chosen widths are far apart", () => {
    for (const sizes of [{ left: 1000, right: 180 }, { left: 180, right: 1000 }]) {
      const model = computePaneLayout(
        input({ text: left, notes: right, viewportWidth: 900, sizes }),
      );
      expect(Math.min(model.left.width, model.right.width)).toBe(180);
      expect(model.left.width + model.right.width).toBe(552);
    }
  });

  it("ignores sizes smaller than a usable pane", () => {
    const model = computePaneLayout(input({ text: right, sizes: { right: 5 } }));
    expect(model.trackRight).toBe(180);
  });
});
