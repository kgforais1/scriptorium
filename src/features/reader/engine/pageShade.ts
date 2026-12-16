// The lit-page gutter shading: the dark band a page shows along the fold. The term is
// computed once per fragment in the page-surface branch of the fragment shader (shaders.ts
// `fsLit`), and this module is the only place the curve lives, so the turning leaf and the
// static page blocks can never drift apart again. See
// plans/2026-12-16-page-shading-release-fix.md.
//
// **Invariant:** the leaf and the page blocks share *one* curve of the distance from the fold,
// so a landing frame is continuous. A held drag lands when `finishTurn` swaps the turning leaf
// for the rebuilt static stacks in a single frame; while the two draw paths scaled the page by
// two different fold constants (`.78` on the leaf, `.58` on a page block) that frame stepped the
// shading by up to 0.2 — the 2026-12-13 reader feedback, "shading on right side of the left page
// suddenly changes when you let go of the mouse". One curve makes that step zero by
// construction, with no new uniform and no GPU cost.
//
// The curve is mirrored on the GPU and the CPU: `gutterShadeGlsl` builds the GLSL the shader
// compiles out of GLSL expressions, and `gutterShade` evaluates the same curve at a distance.
// The tests pin the emitted bytes and the evaluated values.

import { lerp, smooth } from "./math";

/**
 * How dark the fold is: the multiplier the page's surface is scaled by at the fold itself,
 * where the distance from the fold is 0. The interim value is the turning leaf's, so static
 * pages get lighter gutters while the leaf keeps the value it always had; the retune to a
 * softer band is a later chunk of the plan.
 */
export const GUTTER_DARK = 0.78;

/**
 * How far the band reaches from the fold, in page widths. Both draw paths measure the same
 * distance: the leaf's face uses `vUV.x`, a page block uses `abs(vL.x)`.
 */
export const GUTTER_FALLOFF = 0.17;

/**
 * Builds the GLSL that scales a page's surface by the gutter shading. The argument is a GLSL
 * expression spliced in verbatim, so the emitter stays a pure string builder: `sdist` is the
 * fragment's distance from the fold in page widths.
 *
 * One curve for every draw path: the term takes no flag, because the leaf and the page blocks
 * emit it identically. That is what keeps a landing frame continuous — a second fold constant
 * here would be the reported release step again.
 */
export function gutterShadeGlsl(sdist: string): string {
  const falloff = glslNum(GUTTER_FALLOFF);
  return `mix(${glslNum(GUTTER_DARK)},1.,smoothstep(0.,${falloff},${sdist}))`;
}

/**
 * The CPU mirror of `gutterShadeGlsl`: the multiplier the shader applies to a page's surface
 * `sdist` page widths from the fold. Single-valued, like the emitted GLSL — `GUTTER_DARK` is the
 * fold value the shared curve starts from.
 */
export function gutterShade(sdist: number): number {
  return lerp(GUTTER_DARK, 1, smooth(0, GUTTER_FALLOFF, sdist));
}

// The shader's hand-written GLSL drops the leading zero (`.17`, `.78`), so the emitter
// formats the constant the same way and the emitted line reads like the rest of the shader.
const glslNum = (x: number) => String(x).replace(/^0(?=\.)/, "");
