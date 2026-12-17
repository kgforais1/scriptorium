// The turning leaf's cast shadow on the page blocks — the shader's `leafShadow` (shaders.ts) —
// and how it leaves. The term is on only while a leaf is in the air: the renderer passes
// `uShadow = turn ? 1 : 0` and `finishTurn` clears the turn, so the frame that swaps the leaf for
// the rebuilt stacks also cuts the shadow off. Measured against the real meshes (plan Chunk 3), a
// leaf lying flat on a long book still reads up to ~0.3 of the page multiplier at the fold, so
// that hard cut is a release-time step of its own — the same frame as the shading handoff this
// plan fixed, and the residue it deliberately left to the manual pass.
//
// The fade below removes the cut using state the turn already has: the settle animation's own
// clock. Nothing new is stored, per-frame work stays one multiply, and the strength is 1 for the
// whole flight (see the tests), so the shadow the reader watches mid-turn is untouched — it only
// leaves as the leaf settles onto its page, which is when a real contact shadow would.

import type { Turn } from "./geometry";

/**
 * How long, in seconds, the in-air leaf's shadow takes to leave as a settle ends. Chosen against
 * the shortest settle there is (a held-release completion, `settleFor`'s 0.3 s): the fade starts
 * once `easeOut` has carried the leaf past ~97% of its travel, so the leaf is on its page before
 * its shadow starts to go.
 */
export const SHADOW_SETTLE_FADE = 0.2;

/**
 * The strength the leaf's cast shadow reads at this frame: 1 while the pointer holds the leaf,
 * while a peek hovers, and through the flight of a settle; then a smoothstep down to 0 across the
 * last `SHADOW_SETTLE_FADE` seconds of the settle. Renders as the `uShadow` uniform the shader
 * scales its shadow by, so the frame `finishTurn` removes the leaf finds little left to cut.
 */
export function shadowStrength(T: Pick<Turn, "anim"> | null): number {
  const A = T?.anim;
  // A drag or a peek runs no settle: the leaf is under the pointer, so its shadow is at full.
  if (!A) return 1;
  const left = A.dur - A.el;
  if (left <= 0) return 0;
  // Smoothstep, not linear: the shadow barely moves while there is time left and drops fast at
  // the end, so the last frame before `finishTurn` carries almost nothing.
  const k = Math.min(1, left / SHADOW_SETTLE_FADE);
  return k * k * (3 - 2 * k);
}
