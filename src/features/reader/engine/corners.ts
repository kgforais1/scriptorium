// Projected page corners for M2's text overlay and M6's hotspots. The engine writes them into
// one preallocated buffer, so publishing them costs no allocation.
//
// Layout: GEOMETRY_SLOTS slots of GEOMETRY_STRIDE floats each.
//   slot 0: the page on the left block, slot 1: the page on the right block,
//   slot 2: the visible face of the turning leaf (unused when nothing turns).
// A slot is [page, x0, y0, x1, y1, x2, y2, x3, y3]. `page` is the 0-based scan index, or -1 for
// a pastedown or an unused slot. The corners run top-left, top-right, bottom-right, bottom-left
// as the page reads. Coordinates are canvas pixels (the drawing buffer, CSS size times the
// device pixel ratio), origin top-left.

import { NU, NV, type Profile, type Book } from "./geometry";
import type { Mat4 } from "./math";

/** Slots in the buffer: left page, right page, turning leaf. */
export const GEOMETRY_SLOTS = 3;
/** Floats per slot: the page index plus four x, y pairs. */
export const GEOMETRY_STRIDE = 9;

/**
 * Resting slots with a sampled profile: the left page and the right page. The turning leaf has
 * no profile, because its text is hidden whenever a leaf is up.
 */
export const PROFILE_SLOTS = 2;
/**
 * Floats per profile slot: the page index, then NU columns in page-U order, each a top-edge
 * x, y pair followed by a bottom-edge x, y pair.
 */
export const PROFILE_STRIDE = 1 + NU * 4;

/** One geometry publish. Both buffers are reused, so copy anything kept past the callback. */
export type GeometryFrame = {
  /** Page corners, `GEOMETRY_SLOTS * GEOMETRY_STRIDE` floats. Layout above. */
  corners: Float32Array;
  /** Sampled resting profiles, `PROFILE_SLOTS * PROFILE_STRIDE` floats. Layout above. */
  profile: Float32Array;
};

/**
 * Allocates the corner buffer once. Every slot starts unused (page -1), so a buffer nobody has
 * written yet cannot be mistaken for page 0.
 */
export function createGeometryBuffer(): Float32Array {
  const out = new Float32Array(GEOMETRY_SLOTS * GEOMETRY_STRIDE);
  for (let slot = 0; slot < GEOMETRY_SLOTS; slot++) clearSlot(out, slot);
  return out;
}

/** Allocates the profile buffer once, with every slot marked unused. */
export function createProfileBuffer(): Float32Array {
  const out = new Float32Array(PROFILE_SLOTS * PROFILE_STRIDE);
  for (let slot = 0; slot < PROFILE_SLOTS; slot++) out[slot * PROFILE_STRIDE] = -1;
  return out;
}

/** Where to project to: the camera and the drawing-buffer size. */
export type Target = { VP: Mat4; w: number; h: number };

/** Projects a world point into canvas pixels and writes x, y at out[o], out[o + 1]. */
export function projectInto(out: Float32Array, o: number, t: Target, x: number, y: number, z: number) {
  const { VP, w, h } = t;
  const cx = VP[0] * x + VP[4] * y + VP[8] * z + VP[12];
  const cy = VP[1] * x + VP[5] * y + VP[9] * z + VP[13];
  const cw = VP[3] * x + VP[7] * y + VP[11] * z + VP[15] || 1;
  out[o] = ((cx / cw) * 0.5 + 0.5) * w;
  out[o + 1] = (1 - ((cy / cw) * 0.5 + 0.5)) * h;
}

/** Marks a slot unused. */
export function clearSlot(out: Float32Array, slot: number) {
  out.fill(0, slot * GEOMETRY_STRIDE + 1, (slot + 1) * GEOMETRY_STRIDE);
  out[slot * GEOMETRY_STRIDE] = -1;
}

/** Writes the resting page on one block. sig is -1 for the left block, +1 for the right. */
export function writeStackSlot(out: Float32Array, slot: number, page: number, prof: Profile, sig: number, b: Book, t: Target) {
  const o = slot * GEOMETRY_STRIDE;
  const zIn = prof.Z[0], zOut = prof.Z[NU - 1], xOut = sig * prof.X[NU - 1], top = b.H / 2, bot = -b.H / 2;
  // The gutter is the inner edge; "top-left" is the outer edge on the left block.
  const [xl, zl, xr, zr] = sig < 0 ? [xOut, zOut, 0, zIn] : [0, zIn, xOut, zOut];
  out[o] = page;
  projectInto(out, o + 1, t, xl, top, zl);
  projectInto(out, o + 3, t, xr, top, zr);
  projectInto(out, o + 5, t, xr, bot, zr);
  projectInto(out, o + 7, t, xl, bot, zl);
}

/**
 * Writes the sampled top and bottom edges of one resting block's live profile. Samples are
 * emitted in page-U order: the right block's U runs gutter to outer, but the left block's runs
 * outer to gutter, so its columns are reversed. That way the overlay maps U to a sample index
 * the same way on both pages.
 */
export function writeProfileSlot(out: Float32Array, slot: number, page: number, prof: Profile, sig: number, b: Book, t: Target) {
  const o = slot * PROFILE_STRIDE, top = b.H / 2, bot = -b.H / 2;
  out[o] = page;
  for (let column = 0; column < NU; column++) {
    const i = sig > 0 ? column : NU - 1 - column;
    const at = o + 1 + column * 4;
    projectInto(out, at, t, sig * prof.X[i], top, prof.Z[i]);
    projectInto(out, at + 2, t, sig * prof.X[i], bot, prof.Z[i]);
  }
}

/**
 * The face of the turning leaf that is on show, from where it lies. At t >= 0.5 the leaf is on the
 * left and shows its back, in either turn direction: a forward turn ends there at t = 1, and a
 * backward turn starts there. `slot` is the texture slot of that face.
 */
export function leafFace(leaf: number, t: number): { back: boolean; slot: number } {
  const back = t >= 0.5;
  return { back, slot: 2 * leaf + (back ? 2 : 1) };
}

/**
 * Writes the turning leaf's visible face from its vertex grid. The front face reads with the
 * hinge on the left, the back face with the hinge on the right.
 */
export function writeLeafSlot(out: Float32Array, slot: number, page: number, leafV: Float32Array, back: boolean, t: Target) {
  const o = slot * GEOMETRY_STRIDE;
  const hinge = 0, edge = NU - 1, tail = NV - 1;
  const at = (j: number, i: number, k: number) => {
    const v = (j * NU + i) * 8;
    projectInto(out, o + k, t, leafV[v], leafV[v + 1], leafV[v + 2]);
  };
  const [iL, iR] = back ? [edge, hinge] : [hinge, edge];
  out[o] = page;
  at(0, iL, 1);
  at(0, iR, 3);
  at(tail, iR, 5);
  at(tail, iL, 7);
}
