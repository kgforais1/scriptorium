import type { PaneDock } from "../../lib/settings";

/** How a reader pane is rendered: taking layout space or floating over the stage. */
export type PaneMode = "in-flow" | "overlay";

/** One pane's open flag and dock edge, as needed for layout. */
export interface PaneLayoutState {
  /** Whether the pane is open. */
  open: boolean;
  /** Which edge the pane docks to. */
  dock: PaneDock;
}

/** The computed placement for one dock edge. */
export interface PaneSlotModel {
  /** Which edge this slot belongs to. */
  side: PaneDock;
  /** Whether any open pane uses this edge. */
  active: boolean;
  /** Whether this slot takes layout space or overlays the stage. */
  mode: PaneMode;
  /** The slot width in CSS pixels; 0 when inactive. */
  width: number;
  /** The slot height in CSS pixels for the bottom edge; 0 otherwise. */
  height: number;
}

/** The reader layout metrics derived from the viewport, bar reserve, and pane states. */
export interface PaneLayoutModel {
  /** The reserved bottom space for the floating bar. */
  barReserve: number;
  /** The left dock slot. */
  left: PaneSlotModel;
  /** The right dock slot. */
  right: PaneSlotModel;
  /** The bottom dock slot. */
  bottom: PaneSlotModel;
  /** The bottom inset for side overlays (bar reserve plus any bottom dock). */
  sideOverlayBottom: number;
  /** The grid track width for an in-flow left dock. */
  trackLeft: number;
  /** The grid track width for an in-flow right dock. */
  trackRight: number;
  /** The grid track height for an in-flow bottom dock. */
  trackBottom: number;
}

/** Everything that determines the reader pane layout. */
export interface PaneLayoutInput {
  /** Notes pane state. */
  notes: PaneLayoutState;
  /** Text pane state. */
  text: PaneLayoutState;
  /** Viewport width in CSS pixels. */
  viewportWidth: number;
  /** Viewport height in CSS pixels. */
  viewportHeight: number;
  /** Reserved bottom inset for the fixed bar, in CSS pixels. */
  barReserve: number;
}

/** Header min-height reserved above the body. */
export const READER_TOP_INSET = 64;
/** Left/right gutter on each side of the body. */
export const READER_SIDE_GUTTER = 14;
/** Both side gutters together. */
export const READER_SIDE_GUTTERS = READER_SIDE_GUTTER * 2;
/** Minimum bottom reserve when the bar has no measured height. */
export const READER_BAR_MIN_RESERVE = 120;
/** The bar's fixed bottom offset. */
export const READER_BAR_BOTTOM_OFFSET = 18;
/** Gap between the bar and docked content. */
export const READER_BAR_GAP = 8;
/** The stage must keep at least this width before side docks overlay. */
export const STAGE_MIN_WIDTH = 320;
/** The stage must keep at least this height before a bottom dock overlays. */
export const STAGE_MIN_HEIGHT = 240;
/** A side dock stays in-flow only when at least this much width is available. */
export const SIDE_INFLOW_MIN_WIDTH = 240;
/** Maximum bottom dock height cap. */
export const BOTTOM_DOCK_MAX_HEIGHT = 320;
/** Per-pane maximum widths. */
export const PANE_MAX_WIDTH = { notes: 384, text: 460 } as const;

/**
 * The bar reserve required for a measured bar height (including the bar's bottom offset and gap).
 *
 * @param measuredBarHeight - The bar's measured height in CSS pixels, or 0 when unknown.
 * @returns At least {@link READER_BAR_MIN_RESERVE} CSS pixels.
 */
export function barReserveFor(measuredBarHeight: number): number {
  return Math.max(
    READER_BAR_MIN_RESERVE,
    measuredBarHeight + READER_BAR_BOTTOM_OFFSET + READER_BAR_GAP,
  );
}

function panesOnSide(input: PaneLayoutInput, side: PaneDock): PaneLayoutState[] {
  const panes: PaneLayoutState[] = [];
  if (input.notes.dock === side) panes.push(input.notes);
  if (input.text.dock === side) panes.push(input.text);
  return panes;
}

function activeOnSide(input: PaneLayoutInput, side: PaneDock): boolean {
  return panesOnSide(input, side).some((pane) => pane.open);
}

function slotMaxWidth(input: PaneLayoutInput, side: "left" | "right"): number {
  let max = 0;
  if (input.notes.dock === side && input.notes.open) max = Math.max(max, PANE_MAX_WIDTH.notes);
  if (input.text.dock === side && input.text.open) max = Math.max(max, PANE_MAX_WIDTH.text);
  return max;
}

function inactiveSlot(side: PaneDock): PaneSlotModel {
  return { side, active: false, mode: "in-flow", width: 0, height: 0 };
}

function clampOverlayWidths(leftMax: number, rightMax: number, available: number) {
  const leftWant = Math.min(leftMax, available);
  const rightWant = Math.min(rightMax, available);
  if (leftWant + rightWant <= available) {
    return { left: leftWant, right: rightWant };
  }
  const total = leftWant + rightWant;
  if (total === 0) return { left: 0, right: 0 };
  const left = Math.floor((leftWant / total) * available);
  return { left, right: Math.max(0, available - left) };
}

function computeSides(
  input: PaneLayoutInput,
  vw: number,
): Pick<
  PaneLayoutModel,
  "left" | "right" | "trackLeft" | "trackRight"
> {
  const sideAvailable = vw - READER_SIDE_GUTTERS - STAGE_MIN_WIDTH;
  const canInFlow = sideAvailable >= SIDE_INFLOW_MIN_WIDTH;
  const leftActive = activeOnSide(input, "left");
  const rightActive = activeOnSide(input, "right");
  const leftMax = slotMaxWidth(input, "left");
  const rightMax = slotMaxWidth(input, "right");
  let left = inactiveSlot("left");
  let right = inactiveSlot("right");
  if (leftActive && rightActive) {
    const leftInFlow = Math.min(leftMax, sideAvailable);
    const rightInFlow = Math.min(rightMax, sideAvailable);
    const available =
      vw - leftInFlow - rightInFlow - READER_SIDE_GUTTERS;
    if (canInFlow && available >= STAGE_MIN_WIDTH) {
      left = { side: "left", active: true, mode: "in-flow", width: leftInFlow, height: 0 };
      right = { side: "right", active: true, mode: "in-flow", width: rightInFlow, height: 0 };
    } else {
      const overlay = clampOverlayWidths(
        leftMax,
        rightMax,
        Math.max(0, vw - READER_SIDE_GUTTERS),
      );
      left = { side: "left", active: true, mode: "overlay", width: overlay.left, height: 0 };
      right = { side: "right", active: true, mode: "overlay", width: overlay.right, height: 0 };
    }
  } else if (leftActive) {
    if (canInFlow) {
      left = {
        side: "left",
        active: true,
        mode: "in-flow",
        width: Math.min(leftMax, sideAvailable),
        height: 0,
      };
    } else {
      left = {
        side: "left",
        active: true,
        mode: "overlay",
        width: Math.min(leftMax, Math.max(0, vw - READER_SIDE_GUTTERS)),
        height: 0,
      };
    }
  } else if (rightActive) {
    if (canInFlow) {
      right = {
        side: "right",
        active: true,
        mode: "in-flow",
        width: Math.min(rightMax, sideAvailable),
        height: 0,
      };
    } else {
      right = {
        side: "right",
        active: true,
        mode: "overlay",
        width: Math.min(rightMax, Math.max(0, vw - READER_SIDE_GUTTERS)),
        height: 0,
      };
    }
  }
  return {
    left,
    right,
    trackLeft: left.mode === "in-flow" ? left.width : 0,
    trackRight: right.mode === "in-flow" ? right.width : 0,
  };
}

function computeBottom(
  input: PaneLayoutInput,
  vh: number,
  barReserve: number,
): PaneSlotModel {
  const bottomActive = activeOnSide(input, "bottom");
  if (!bottomActive) return inactiveSlot("bottom");
  const height = Math.min(0.4 * vh, BOTTOM_DOCK_MAX_HEIGHT);
  const bodyHeight = Math.max(0, vh - READER_TOP_INSET - barReserve);
  const stageMinHeight = Math.min(STAGE_MIN_HEIGHT, 0.3 * vh);
  const mode: PaneMode = bodyHeight - height < stageMinHeight ? "overlay" : "in-flow";
  return { side: "bottom", active: true, mode, width: 0, height };
}

/**
 * Computes the dock slots, modes, and grid tracks for the reader panes.
 *
 * @param input - Pane states, viewport dimensions, and bar reserve.
 * @returns The computed pane layout model.
 */
export function computePaneLayout(input: PaneLayoutInput): PaneLayoutModel {
  const vw = Math.max(0, input.viewportWidth);
  const vh = Math.max(0, input.viewportHeight);
  const barReserve = Math.max(READER_BAR_MIN_RESERVE, input.barReserve);
  const sides = computeSides(input, vw);
  const bottom = computeBottom(input, vh, barReserve);
  return {
    barReserve,
    ...sides,
    bottom,
    sideOverlayBottom: barReserve + (bottom.active ? bottom.height : 0),
    trackBottom: bottom.mode === "in-flow" ? bottom.height : 0,
  };
}
