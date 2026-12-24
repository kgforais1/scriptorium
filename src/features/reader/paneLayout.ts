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

/** A rectangle in viewport CSS pixels. */
export interface PaneRect {
  /** Left offset in CSS pixels. */
  left: number;
  /** Top offset in CSS pixels. */
  top: number;
  /** Width in CSS pixels. */
  width: number;
  /** Height in CSS pixels. */
  height: number;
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

/** The computed placement for one pane (text or notes). */
export interface PanePlacement {
  /** Which edge the pane is docked to. */
  dock: PaneDock;
  /** Whether the pane takes layout space or overlays the stage. */
  mode: PaneMode;
  /** The pane host rectangle relative to the reader body. */
  rect: PaneRect;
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
  /** The text pane placement. */
  text: PanePlacement;
  /** The notes pane placement. */
  notes: PanePlacement;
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
/** A side overlay stays usable only when it is at least this wide. */
export const MIN_OVERLAY_WIDTH = 180;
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

function assignedPanes(input: PaneLayoutInput, side: PaneDock): PaneLayoutState[] {
  const panes: PaneLayoutState[] = [];
  if (input.notes.dock === side) panes.push(input.notes);
  if (input.text.dock === side) panes.push(input.text);
  return panes;
}

function slotMaxWidth(
  input: PaneLayoutInput,
  side: PaneDock,
  openOnly: boolean,
): number {
  let max = 0;
  if (input.notes.dock === side && (!openOnly || input.notes.open)) {
    max = Math.max(max, PANE_MAX_WIDTH.notes);
  }
  if (input.text.dock === side && (!openOnly || input.text.open)) {
    max = Math.max(max, PANE_MAX_WIDTH.text);
  }
  return max;
}

function computeSides(
  input: PaneLayoutInput,
  vw: number,
): Pick<PaneLayoutModel, "left" | "right"> {
  const sideAvailable = vw - READER_SIDE_GUTTERS - STAGE_MIN_WIDTH;
  const canInFlow = sideAvailable >= SIDE_INFLOW_MIN_WIDTH;
  const leftAssigned = assignedPanes(input, "left");
  const rightAssigned = assignedPanes(input, "right");
  const leftActive = leftAssigned.some((pane) => pane.open);
  const rightActive = rightAssigned.some((pane) => pane.open);
  const leftMax = slotMaxWidth(input, "left", true);
  const rightMax = slotMaxWidth(input, "right", true);
  const available = Math.max(0, vw - READER_SIDE_GUTTERS);
  const stageBudget = Math.max(0, available - STAGE_MIN_WIDTH);
  // Preserve the stage minimum when the remaining budget still leaves two usable overlays;
  // otherwise let the two overlays share the width so neither becomes an unusable sliver.
  const dualBudget =
    stageBudget >= 2 * MIN_OVERLAY_WIDTH ? stageBudget : available;
  const singleOverlayWidth = (max: number) => Math.min(max, available);
  const inactive = (side: "left" | "right", assigned: PaneLayoutState[]): PaneSlotModel => {
    if (assigned.length === 0) {
      return { side, active: false, mode: "in-flow", width: 0, height: 0 };
    }
    if (canInFlow) {
      return { side, active: false, mode: "in-flow", width: 0, height: 0 };
    }
    const max = slotMaxWidth(input, side, false);
    return {
      side,
      active: false,
      mode: "overlay",
      width: singleOverlayWidth(max),
      height: 0,
    };
  };
  if (leftActive && rightActive) {
    const leftInFlow = Math.min(leftMax, sideAvailable);
    const rightInFlow = Math.min(rightMax, sideAvailable);
    const stage = vw - leftInFlow - rightInFlow - READER_SIDE_GUTTERS;
    if (canInFlow && stage >= STAGE_MIN_WIDTH) {
      return {
        left: { side: "left", active: true, mode: "in-flow", width: leftInFlow, height: 0 },
        right: { side: "right", active: true, mode: "in-flow", width: rightInFlow, height: 0 },
      };
    }
    const clamped = clampOverlayWidths(leftMax, rightMax, dualBudget);
    return {
      left: { side: "left", active: true, mode: "overlay", width: clamped.left, height: 0 },
      right: { side: "right", active: true, mode: "overlay", width: clamped.right, height: 0 },
    };
  }
  if (leftActive) {
    return {
      left: canInFlow
        ? { side: "left", active: true, mode: "in-flow", width: Math.min(leftMax, sideAvailable), height: 0 }
        : { side: "left", active: true, mode: "overlay", width: singleOverlayWidth(leftMax), height: 0 },
      right: inactive("right", rightAssigned),
    };
  }
  if (rightActive) {
    return {
      left: inactive("left", leftAssigned),
      right: canInFlow
        ? { side: "right", active: true, mode: "in-flow", width: Math.min(rightMax, sideAvailable), height: 0 }
        : { side: "right", active: true, mode: "overlay", width: singleOverlayWidth(rightMax), height: 0 },
    };
  }
  const left = inactive("left", leftAssigned);
  const right = inactive("right", rightAssigned);
  if (left.mode === "overlay" && right.mode === "overlay") {
    const clamped = clampOverlayWidths(
      slotMaxWidth(input, "left", false),
      slotMaxWidth(input, "right", false),
      dualBudget,
    );
    left.width = clamped.left;
    right.width = clamped.right;
  }
  return { left, right };
}

function clampOverlayWidths(leftMax: number, rightMax: number, budget: number) {
  const leftWant = Math.min(leftMax, Math.max(0, budget));
  const rightWant = Math.min(rightMax, Math.max(0, budget));
  if (leftWant + rightWant <= budget) {
    return { left: leftWant, right: rightWant };
  }
  const total = leftWant + rightWant;
  if (total === 0) return { left: 0, right: 0 };
  const left = Math.floor((leftWant / total) * budget);
  return { left, right: Math.max(0, budget - left) };
}

function computeBottom(
  input: PaneLayoutInput,
  vh: number,
  barReserve: number,
): PaneSlotModel {
  const assigned = assignedPanes(input, "bottom");
  if (assigned.length === 0) {
    return { side: "bottom", active: false, mode: "in-flow", width: 0, height: 0 };
  }
  const active = assigned.some((pane) => pane.open);
  const bodyHeight = Math.max(0, vh - READER_TOP_INSET - barReserve);
  const height = Math.min(Math.min(0.4 * vh, BOTTOM_DOCK_MAX_HEIGHT), bodyHeight);
  const stageMinHeight = Math.min(STAGE_MIN_HEIGHT, 0.3 * vh);
  const overlay = bodyHeight - height < stageMinHeight;
  return {
    side: "bottom",
    active,
    mode: overlay ? "overlay" : "in-flow",
    width: 0,
    height,
  };
}

function computePlacements(
  input: PaneLayoutInput,
  sides: Pick<PaneLayoutModel, "left" | "right" | "bottom">,
  trackLeft: number,
  trackRight: number,
  vw: number,
  vh: number,
  barReserve: number,
): { text: PanePlacement; notes: PanePlacement } {
  const bodyHeight = Math.max(0, vh - READER_TOP_INSET - barReserve);
  const bottomHeight = sides.bottom.active ? sides.bottom.height : 0;
  const sideOverlayHeight = Math.max(0, bodyHeight - bottomHeight);
  const sideRect = (side: "left" | "right"): PaneRect => {
    const slot = sides[side];
    const height = slot.mode === "overlay" ? sideOverlayHeight : bodyHeight;
    const left =
      side === "left" ? READER_SIDE_GUTTER : Math.max(0, vw - READER_SIDE_GUTTER - slot.width);
    return { left, top: READER_TOP_INSET, width: slot.width, height };
  };
  const bottomRect = (): PaneRect => ({
    left: READER_SIDE_GUTTER + trackLeft,
    top: Math.max(READER_TOP_INSET, vh - barReserve - sides.bottom.height),
    width: Math.max(0, vw - READER_SIDE_GUTTERS - trackLeft - trackRight),
    height: sides.bottom.height,
  });
  const place = (): { text: PanePlacement; notes: PanePlacement } => {
    const build = (kind: "text" | "notes"): PanePlacement => {
      const state = input[kind];
      const slot = sides[state.dock];
      const side: "left" | "right" = state.dock === "left" ? "left" : "right";
      const base = state.dock === "bottom" ? bottomRect() : sideRect(side);
      const sibling = kind === "text" ? input.notes : input.text;
      const shareDock = sibling.dock === state.dock;
      const split =
        shareDock && ((state.open && sibling.open) || (!state.open && sibling.open));
      let rect = base;
      if (split) {
        const first = kind === "text";
        rect = {
          ...base,
          top: base.top + (first ? 0 : base.height / 2),
          height: base.height / 2,
        };
      }
      return { dock: state.dock, mode: slot.mode, rect };
    };
    return { text: build("text"), notes: build("notes") };
  };
  return place();
}

/**
 * Computes the dock slots, per-pane placements, modes, and grid tracks for the reader panes.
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
  const trackLeft = sides.left.mode === "in-flow" && sides.left.active ? sides.left.width : 0;
  const trackRight =
    sides.right.mode === "in-flow" && sides.right.active ? sides.right.width : 0;
  const trackBottom = bottom.mode === "in-flow" && bottom.active ? bottom.height : 0;
  const placements = computePlacements(
    input,
    { left: sides.left, right: sides.right, bottom },
    trackLeft,
    trackRight,
    vw,
    vh,
    barReserve,
  );
  const sideOverlayBottom = Math.min(
    barReserve + (bottom.active ? bottom.height : 0),
    Math.max(0, vh - READER_TOP_INSET),
  );
  return {
    barReserve,
    left: sides.left,
    right: sides.right,
    bottom,
    sideOverlayBottom,
    trackLeft,
    trackRight,
    trackBottom,
    ...placements,
  };
}
