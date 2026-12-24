import type { PaneSizes } from "../../lib/settings";
import {
  bottomLimits,
  MIN_OVERLAY_WIDTH,
  sideBudgets,
  SPLIT_MIN,
  splitArrangement,
  wantedSideWidth,
  type PaneLayoutInput,
  type PaneLayoutModel,
  type PaneRect,
} from "./paneLayout";

/** What a resize handle changes: a dock's size, or how two panes share one dock. */
export type ResizeKind = keyof PaneSizes;

/** One draggable divider. */
export interface ResizeHandle {
  /** What the divider changes. */
  kind: ResizeKind;
  /** The pointer axis it follows. */
  axis: "x" | "y";
  /** 1 when moving right or down grows the size, -1 when it shrinks it. */
  direction: 1 | -1;
  /** The current size in CSS pixels. */
  value: number;
  /** The smallest allowed size. */
  min: number;
  /** The largest allowed size. */
  max: number;
  /** Where the divider sits, relative to the reader body. */
  rect: PaneRect;
}

/** The divider's hit thickness in CSS pixels, centred on the edge it moves. */
export const RESIZE_HANDLE_SIZE = 10;

type Side = "left" | "right";

const opposite = (side: Side): Side => (side === "left" ? "right" : "left");

/** The smallest rectangle around the open panes in a dock, or null when none is open. */
function dockRect(
  input: PaneLayoutInput,
  model: PaneLayoutModel,
  dock: Side | "bottom",
): PaneRect | null {
  const rects = (["text", "notes"] as const)
    .filter((pane) => input[pane].open && input[pane].dock === dock)
    .map((pane) => model[pane].rect);
  if (rects.length === 0) return null;
  const left = Math.min(...rects.map((rect) => rect.left));
  const top = Math.min(...rects.map((rect) => rect.top));
  return {
    left,
    top,
    width: Math.max(...rects.map((rect) => rect.left + rect.width)) - left,
    height: Math.max(...rects.map((rect) => rect.top + rect.height)) - top,
  };
}

const verticalAt = (x: number, rect: PaneRect): PaneRect => ({
  left: x - RESIZE_HANDLE_SIZE / 2,
  top: rect.top,
  width: RESIZE_HANDLE_SIZE,
  height: rect.height,
});

const horizontalAt = (y: number, rect: PaneRect): PaneRect => ({
  left: rect.left,
  top: y - RESIZE_HANDLE_SIZE / 2,
  width: rect.width,
  height: RESIZE_HANDLE_SIZE,
});

function sideBudget(input: PaneLayoutInput, model: PaneLayoutModel, side: Side): number {
  const budgets = sideBudgets(input.viewportWidth);
  if (model[side].mode === "in-flow") return budgets.inFlow;
  return model[opposite(side)].active ? budgets.dualOverlay : budgets.available;
}

function sideHandle(
  input: PaneLayoutInput,
  model: PaneLayoutModel,
  side: Side,
): ResizeHandle | null {
  const rect = dockRect(input, model, side);
  if (rect === null) return null;
  const slot = model[side];
  const other = model[opposite(side)];
  // Docked panes stop at the stage's minimum. Floating ones already fill their shared width, so
  // growing one pushes the other down to its own minimum.
  const otherWidth = slot.mode === "overlay" ? Math.min(MIN_OVERLAY_WIDTH, other.width) : other.width;
  const max = sideBudget(input, model, side) - (other.active ? otherWidth : 0);
  return {
    kind: side,
    axis: "x",
    direction: side === "left" ? 1 : -1,
    value: slot.width,
    min: Math.min(MIN_OVERLAY_WIDTH, slot.width),
    max: Math.max(max, slot.width),
    rect: verticalAt(side === "left" ? rect.left + rect.width : rect.left, rect),
  };
}

function bottomHandle(input: PaneLayoutInput, model: PaneLayoutModel): ResizeHandle | null {
  const rect = dockRect(input, model, "bottom");
  if (rect === null) return null;
  const { min, max } = bottomLimits(input.viewportHeight, model.barReserve);
  return {
    kind: "bottom",
    axis: "y",
    direction: -1,
    value: model.bottom.height,
    min,
    max,
    rect: horizontalAt(rect.top, rect),
  };
}

function splitHandle(input: PaneLayoutInput, model: PaneLayoutModel): ResizeHandle | null {
  const { text, notes } = input;
  if (!text.open || !notes.open || text.dock !== notes.dock) return null;
  const rect = dockRect(input, model, text.dock);
  if (rect === null) return null;
  const arrangement = splitArrangement(text.dock, rect.width);
  const row = arrangement === "row";
  const extent = row ? rect.width : rect.height;
  const min = SPLIT_MIN[arrangement];
  if (extent < 2 * min) return null;
  const value = row ? model.text.rect.width : model.text.rect.height;
  return {
    kind: "split",
    axis: row ? "x" : "y",
    direction: 1,
    value,
    min,
    max: extent - min,
    rect: row ? verticalAt(rect.left + value, rect) : horizontalAt(rect.top + value, rect),
  };
}

/**
 * The dividers for the open panes: one per open dock, and one between panes that share a dock.
 *
 * @param input - The layout input.
 * @param model - The layout computed from it.
 * @returns The dividers, with their limits at this window size.
 */
export function computeResizeHandles(
  input: PaneLayoutInput,
  model: PaneLayoutModel,
): ResizeHandle[] {
  // Later dividers sit on top, so the edge divider wins where the split divider meets it.
  return [
    splitHandle(input, model),
    sideHandle(input, model, "left"),
    sideHandle(input, model, "right"),
    bottomHandle(input, model),
  ].filter((handle) => handle !== null);
}

/**
 * The pane sizes after a divider moves.
 *
 * @param input - The layout input the divider was computed from.
 * @param model - The layout computed from it.
 * @param handle - The divider that moved.
 * @param size - The requested size in CSS pixels; it is clamped to the divider's limits.
 * @returns The new sizes to store.
 */
export function resizePanes(
  input: PaneLayoutInput,
  model: PaneLayoutModel,
  handle: ResizeHandle,
  size: number,
): PaneSizes {
  const value = Math.round(Math.min(handle.max, Math.max(handle.min, size)));
  const { kind } = handle;
  if (kind === "split") {
    return { ...input.sizes, split: value / (handle.min + handle.max) };
  }
  const next: PaneSizes = { ...input.sizes, [kind]: value };
  if (kind === "bottom") return next;
  const side = opposite(kind);
  const other = model[side];
  if (!other.active) return next;
  // Pin the other dock when it is not at its wanted width; otherwise it would move too.
  const width = Math.min(other.width, sideBudget(input, model, kind) - value);
  if (width !== wantedSideWidth(input, side, true)) next[side] = width;
  return next;
}

/**
 * The pane sizes with one size back at its default.
 *
 * @param input - The layout input.
 * @param kind - The size to reset.
 * @returns The new sizes to store.
 */
export function resetSize(input: PaneLayoutInput, kind: ResizeKind): PaneSizes {
  const next = { ...input.sizes };
  delete next[kind];
  return next;
}
