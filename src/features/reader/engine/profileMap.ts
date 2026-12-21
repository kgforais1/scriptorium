// Maps page-box coordinates onto the projected resting pages. The book's top surface follows
// the gutter curve, so a four-corner quad misses it near the spine; a point is placed by
// interpolating the sampled top and bottom edges of the page's profile instead. Pure functions
// over the buffers in corners.ts, so the mapping is unit tested without a GPU.

import { GEOMETRY_STRIDE, PROFILE_STRIDE } from "./corners";
import { fitRect } from "./fit";
import { NU } from "./geometry";
import { lerp } from "./math";

/** Drawing-buffer pixels per CSS pixel, one factor per axis. */
export type ScreenScale = { x: number; y: number };

/** A point in CSS pixels relative to the canvas origin. */
export type ScreenPoint = { x: number; y: number };

/** A page-box rectangle in fractions: x and y of its top-left, then width and height. */
export type PageRect = [number, number, number, number];

/**
 * The CSS scale of a canvas. The renderer rounds the drawing buffer and caps it at twice the
 * device pixel ratio, so this is read from the canvas itself, never from `devicePixelRatio`.
 */
export function canvasScale(
  bufferWidth: number,
  bufferHeight: number,
  cssWidth: number,
  cssHeight: number,
): ScreenScale {
  return {
    x: cssWidth > 0 ? bufferWidth / cssWidth : 1,
    y: cssHeight > 0 ? bufferHeight / cssHeight : 1,
  };
}

/**
 * One point of a resting page, from page-box fractions to CSS pixels.
 *
 * @param profile - The profile buffer written by `writeProfileSlot`.
 * @param slot - The resting slot, 0 (left) or 1 (right).
 * @param u - Across the page, 0 at the outer/inner start of the page's own reading direction.
 * @param v - Down the page, 0 at the top edge.
 * @param scale - The canvas scale.
 * @returns The point in CSS pixels relative to the canvas origin.
 */
export function profilePoint(
  profile: Float32Array,
  slot: number,
  u: number,
  v: number,
  scale: ScreenScale,
): ScreenPoint {
  const o = slot * PROFILE_STRIDE;
  // Clamp the fraction before scaling: clamping the sample index itself would let an
  // out-of-range u extrapolate past the last column instead of holding the page edge.
  const at = Math.min(1, Math.max(0, u)) * (NU - 1);
  const i = Math.min(NU - 2, Math.floor(at));
  const f = at - i;
  const a = o + 1 + i * 4;
  const b = a + 4;
  const topX = lerp(profile[a], profile[b], f) / scale.x;
  const topY = lerp(profile[a + 1], profile[b + 1], f) / scale.y;
  const bottomX = lerp(profile[a + 2], profile[b + 2], f) / scale.x;
  const bottomY = lerp(profile[a + 3], profile[b + 3], f) / scale.y;
  const w = Math.min(1, Math.max(0, v));
  return { x: lerp(topX, bottomX, w), y: lerp(topY, bottomY, w) };
}

/** The page box's mean width and height in CSS pixels, from its projected corners. */
export function pageBoxMetrics(
  corners: Float32Array,
  slot: number,
  scale: ScreenScale,
): { width: number; height: number } {
  const o = slot * GEOMETRY_STRIDE + 1;
  const point = (k: number): ScreenPoint => ({
    x: corners[o + 2 * k] / scale.x,
    y: corners[o + 2 * k + 1] / scale.y,
  });
  const tl = point(0), tr = point(1), br = point(2), bl = point(3);
  return {
    width: (Math.hypot(tr.x - tl.x, tr.y - tl.y) + Math.hypot(br.x - bl.x, br.y - bl.y)) / 2,
    height: (Math.hypot(bl.x - tl.x, bl.y - tl.y) + Math.hypot(br.x - tr.x, br.y - tr.y)) / 2,
  };
}

/**
 * The affine that maps a local box of `width` by `height` onto three projected corners.
 *
 * The matrix is [a, b, c, d, e, f] in CSS order: x' = a*x + c*y + e, y' = b*x + d*y + f, with
 * the top-left corner at (e, f). The span is laid out at its local origin with
 * `transform-origin: 0 0`, so there is no second offset to account for.
 */
export function boxMatrix(
  width: number,
  height: number,
  tl: ScreenPoint,
  tr: ScreenPoint,
  bl: ScreenPoint,
): [number, number, number, number, number, number] {
  const w = width || 1, h = height || 1;
  return [
    (tr.x - tl.x) / w,
    (tr.y - tl.y) / w,
    (bl.x - tl.x) / h,
    (bl.y - tl.y) / h,
    tl.x,
    tl.y,
  ];
}

/**
 * A normalised image box (as OCR and curator layers store it) in page-box fractions. The scan
 * is fitted inside the book's page box, so letterboxed pages shift and shrink their boxes.
 */
export function imageBoxToPageBox(
  bbox: readonly [number, number, number, number],
  pageWidth: number,
  pageHeight: number,
  boxAspect: number,
): PageRect {
  const f = fitRect(pageWidth, pageHeight, boxAspect);
  return [f.x + bbox[0] * f.w, f.y + bbox[1] * f.h, bbox[2] * f.w, bbox[3] * f.h];
}
