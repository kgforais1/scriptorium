import type { PaneDock, PaneSizes } from "../../lib/settings";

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
  /** Sizes the reader chose; anything unset uses the defaults. */
  sizes?: PaneSizes;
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
/** A resized bottom dock keeps at least this height. */
export const BOTTOM_DOCK_MIN_HEIGHT = 120;
/** A shared bottom dock at least this wide puts its panes side by side instead of stacking them. */
export const BOTTOM_ROW_MIN_WIDTH = 560;
/** The smallest share, in CSS pixels, a pane keeps when two panes share a dock. */
export const SPLIT_MIN = { row: 200, column: 96 } as const;
/** Per-pane default widths. */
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

/**
 * The width a side dock asks for before it is fitted to the window: the reader's own size when
 * one is set, otherwise the widest assigned pane's default.
 *
 * @param input - Pane states, viewport dimensions, and sizes.
 * @param side - The side dock.
 * @param openOnly - Whether closed panes are ignored.
 * @returns The wanted width in CSS pixels; 0 when no pane qualifies.
 */
function wantedSideWidth(
  input: PaneLayoutInput,
  side: "left" | "right",
  openOnly: boolean,
): number {
  const fallback = slotMaxWidth(input, side, openOnly);
  const custom = input.sizes?.[side];
  if (fallback === 0 || custom === undefined) return fallback;
  return Math.max(MIN_OVERLAY_WIDTH, custom);
}

/** The width budgets shared by the layout and the resize limits. */
export interface SideBudgets {
  /** Width between the gutters. */
  available: number;
  /** Width left for side docks once the stage keeps its minimum. */
  inFlow: number;
  /** Width two side overlays share. */
  dualOverlay: number;
}

/**
 * The width budgets for side docks at a viewport width.
 *
 * @param viewportWidth - The viewport width in CSS pixels.
 * @returns The budgets, never negative.
 */
export function sideBudgets(viewportWidth: number): SideBudgets {
  const available = Math.max(0, viewportWidth - READER_SIDE_GUTTERS);
  const inFlow = Math.max(0, available - STAGE_MIN_WIDTH);
  // Preserve the stage minimum when the remaining budget still leaves two usable overlays;
  // otherwise let the two overlays share the width so neither becomes an unusable sliver.
  const dualOverlay = inFlow >= 2 * MIN_OVERLAY_WIDTH ? inFlow : available;
  return { available, inFlow, dualOverlay };
}

function sideSlot(
  side: "left" | "right",
  active: boolean,
  mode: PaneMode,
  width: number,
): PaneSlotModel {
  return { side, active, mode, width, height: 0 };
}

function inactiveSideSlot(
  input: PaneLayoutInput,
  side: "left" | "right",
  assigned: PaneLayoutState[],
  available: number,
): PaneSlotModel {
  if (assigned.length === 0) return sideSlot(side, false, "in-flow", 0);
  const max = wantedSideWidth(input, side, false);
  return sideSlot(side, false, "overlay", Math.min(max, available));
}

/**
 * Fits two side docks when the reader sized only one: that one gets its width, and the other
 * gives way down to the smallest usable pane. Null when this does not apply or cannot fit.
 */
function fitAroundChosen(
  input: PaneLayoutInput,
  budget: number,
  wanted: { left: number; right: number },
): { left: number; right: number } | null {
  const leftChosen = input.sizes?.left !== undefined;
  const rightChosen = input.sizes?.right !== undefined;
  if (leftChosen === rightChosen || budget < 2 * MIN_OVERLAY_WIDTH) return null;
  const chosen = Math.min(leftChosen ? wanted.left : wanted.right, budget - MIN_OVERLAY_WIDTH);
  const other = Math.min(leftChosen ? wanted.right : wanted.left, budget - chosen);
  return leftChosen ? { left: chosen, right: other } : { left: other, right: chosen };
}

/**
 * Fits two side docks beside the stage. Widths the reader enlarged give their extra back first;
 * null means even the default (or smaller) widths do not fit.
 */
function bothSidesInFlow(
  input: PaneLayoutInput,
  budget: number,
  wanted: { left: number; right: number },
): { left: number; right: number } | null {
  const left = Math.min(wanted.left, budget);
  const right = Math.min(wanted.right, budget);
  if (left + right <= budget) return { left, right };
  const around = fitAroundChosen(input, budget, wanted);
  if (around !== null) return around;
  const baseLeft = Math.min(left, slotMaxWidth(input, "left", true));
  const baseRight = Math.min(right, slotMaxWidth(input, "right", true));
  const spare = budget - baseLeft - baseRight;
  if (spare < 0) return null;
  const ratio = spare / (left - baseLeft + (right - baseRight));
  return {
    left: Math.floor(baseLeft + (left - baseLeft) * ratio),
    right: Math.floor(baseRight + (right - baseRight) * ratio),
  };
}

function computeSides(
  input: PaneLayoutInput,
  vw: number,
): Pick<PaneLayoutModel, "left" | "right"> {
  const { available, inFlow: sideAvailable, dualOverlay } = sideBudgets(vw);
  const canInFlow = sideAvailable >= SIDE_INFLOW_MIN_WIDTH;
  const leftAssigned = assignedPanes(input, "left");
  const rightAssigned = assignedPanes(input, "right");
  const leftActive = leftAssigned.some((pane) => pane.open);
  const rightActive = rightAssigned.some((pane) => pane.open);
  const leftMax = wantedSideWidth(input, "left", true);
  const rightMax = wantedSideWidth(input, "right", true);
  const activeSlot = (side: "left" | "right", max: number): PaneSlotModel => {
    const mode: PaneMode = canInFlow ? "in-flow" : "overlay";
    const limit = canInFlow ? sideAvailable : available;
    return sideSlot(side, true, mode, Math.min(max, limit));
  };
  const inactiveSlot = (side: "left" | "right", assigned: PaneLayoutState[]) =>
    canInFlow
      ? sideSlot(side, false, "in-flow", 0)
      : inactiveSideSlot(input, side, assigned, available);
  let left: PaneSlotModel;
  let right: PaneSlotModel;
  if (leftActive && rightActive) {
    const fit = canInFlow
      ? bothSidesInFlow(input, sideAvailable, { left: leftMax, right: rightMax })
      : null;
    if (fit) {
      return {
        left: sideSlot("left", true, "in-flow", fit.left),
        right: sideSlot("right", true, "in-flow", fit.right),
      };
    }
    left = sideSlot("left", true, "overlay", Math.min(leftMax, available));
    right = sideSlot("right", true, "overlay", Math.min(rightMax, available));
  } else {
    left = leftActive ? activeSlot("left", leftMax) : inactiveSlot("left", leftAssigned);
    right = rightActive ? activeSlot("right", rightMax) : inactiveSlot("right", rightAssigned);
  }
  if (left.mode === "overlay" && right.mode === "overlay") {
    const leftSource = left.active ? leftMax : wantedSideWidth(input, "left", false);
    const rightSource = right.active ? rightMax : wantedSideWidth(input, "right", false);
    const clamped =
      fitAroundChosen(input, dualOverlay, { left: leftSource, right: rightSource }) ??
      clampOverlayWidths(leftSource, rightSource, dualOverlay);
    left = { ...left, width: clamped.left };
    right = { ...right, width: clamped.right };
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
  const share = Math.floor((leftWant / total) * budget);
  // One side may be much wider than the other, so keep both usable whenever there is room.
  const left =
    budget >= 2 * MIN_OVERLAY_WIDTH
      ? Math.min(budget - MIN_OVERLAY_WIDTH, Math.max(MIN_OVERLAY_WIDTH, share))
      : share;
  return { left, right: Math.max(0, budget - left) };
}

/**
 * The height limits for a bottom dock.
 *
 * @param input - Pane states and viewport dimensions.
 * @param barReserve - The reserved bottom inset.
 * @returns The default height, and the smallest and largest heights the reader can choose.
 */
export function bottomLimits(
  input: PaneLayoutInput,
  barReserve: number,
): { base: number; min: number; max: number } {
  const viewportHeight = Math.max(0, input.viewportHeight);
  const bodyHeight = Math.max(0, viewportHeight - READER_TOP_INSET - barReserve);
  const base = Math.min(0.4 * viewportHeight, BOTTOM_DOCK_MAX_HEIGHT, bodyHeight);
  const besideStage = bodyHeight - stageMinHeight(viewportHeight);
  // In a window too short for the default height the dock floats, so it may use the whole body.
  const max = besideStage >= base ? besideStage : bodyHeight;
  const shared = [input.text, input.notes].every((pane) => pane.open && pane.dock === "bottom");
  const stacked =
    shared && splitArrangement("bottom", input.viewportWidth - READER_SIDE_GUTTERS) === "column";
  const smallest = stacked ? 2 * SPLIT_MIN.column : BOTTOM_DOCK_MIN_HEIGHT;
  return { base, min: Math.min(smallest, max), max };
}

function stageMinHeight(viewportHeight: number): number {
  return Math.min(STAGE_MIN_HEIGHT, 0.3 * viewportHeight);
}

/**
 * How two panes that share a dock are arranged: side by side in a wide bottom dock, where a
 * stack would leave each pane too short to read, and stacked everywhere else.
 *
 * @param dock - The shared dock.
 * @param width - The dock's width in CSS pixels.
 * @returns `row` for side by side, `column` for stacked.
 */
export function splitArrangement(dock: PaneDock, width: number): "row" | "column" {
  return dock === "bottom" && width >= BOTTOM_ROW_MIN_WIDTH ? "row" : "column";
}

function firstPaneExtent(
  split: number | undefined,
  extent: number,
  arrangement: "row" | "column",
): number {
  const min = SPLIT_MIN[arrangement];
  if (split === undefined || extent < 2 * min) return extent / 2;
  return Math.min(extent - min, Math.max(min, split * extent));
}

function splitRect(
  base: PaneRect,
  dock: PaneDock,
  split: number | undefined,
  first: boolean,
): PaneRect {
  const arrangement = splitArrangement(dock, base.width);
  if (arrangement === "row") {
    const lead = firstPaneExtent(split, base.width, arrangement);
    return first
      ? { ...base, width: lead }
      : { ...base, left: base.left + lead, width: base.width - lead };
  }
  const lead = firstPaneExtent(split, base.height, arrangement);
  return first
    ? { ...base, height: lead }
    : { ...base, top: base.top + lead, height: base.height - lead };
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
  const limits = bottomLimits(input, barReserve);
  const custom = input.sizes?.bottom;
  const height =
    Math.min(limits.max, Math.max(limits.min, custom ?? limits.base));
  const overlay = bodyHeight - height < stageMinHeight(vh);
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
      const rect = split
        ? splitRect(base, state.dock, input.sizes?.split, kind === "text")
        : base;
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
  return {
    barReserve,
    left: sides.left,
    right: sides.right,
    bottom,
    trackLeft,
    trackRight,
    trackBottom,
    ...placements,
  };
}
