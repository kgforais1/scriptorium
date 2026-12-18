// The lit-page gutter shading: the dark band a page shows along the fold. The term is
// computed once per fragment in the page-surface branch of the fragment shader (shaders.ts
// `fsLit`), and this module is the only place the curve lives, so the turning leaf and the
// static page blocks can never drift apart again. See
// plans/archive/completed/2026-12-16-page-shading-release-fix.md.
//
// **Invariant:** every draw path shares *one* curve of *one* distance: the fold-relative
// material distance along the page (the shader builds it from `uFoldSide`; see the comment on
// the `sdist` line in `shaders.ts`, and `foldSide.ts` for the side constants behind it). A held
// drag lands when `finishTurn` swaps the turning leaf
// for the rebuilt static stacks in a single frame, so the two draw paths shading one page by two
// curves stepped it by up to 0.2 — the 2026-12-13 reader feedback, "shading on right side of the
// left page suddenly changes when you let go of the mouse". Sharing the curve makes that step
// zero; sharing the *coordinate* is what makes it stay zero, because the landed leaf seats onto
// the destination stack's gutter curve and its material arc runs longer than its world-x span
// by the profile's sagitta (up to ~0.03 page widths — measuring the page blocks by `abs(vL.x)`
// instead steps the landing frame by that much).
//
// The curve is mirrored on the GPU and the CPU: `gutterShadeGlsl` builds the GLSL the shader
// compiles out of GLSL expressions, and `gutterShade` evaluates the same curve at a distance.
// The tests pin the emitted bytes, the evaluated values, and the landing step against the real
// leaf and page-block meshes.

import { lerp, smooth } from "./math";

/**
 * How dark the fold is: the multiplier the page's surface is scaled by at the fold itself,
 * where the distance from the fold is 0. The retuned value softens the 2026-12-13 reader
 * feedback ("slightly less prominent and fade in more smoothly as the page turns") against
 * *both* historical curves — the page block's `.58` and the turning leaf's `.78`: the fold
 * darkening drops from 42% (page block) and 22% (leaf) to 20%, and the band's total darkening
 * energy from 0.0357 and 0.0187 to 0.018. Softer, not erased.
 */
export const GUTTER_DARK = 0.8;

/**
 * How far the band reaches from the fold, in page widths, measured along the page's material.
 * Every draw path measures the same distance: the leaf's face uses `vUV.x`, a page block uses
 * `vUV.x` on the right and `1 - vUV.x` on the left (the mesh's u runs from the outer edge there).
 *
 * The range is a design constraint, not a tuned value (the tests assert it): the band must
 * stay a band, so the fade may widen from the historical 0.17 but the shading may never
 * dissolve into the page. Both historical curves are 0.17 wide; this one is wider so the fade
 * reads as a ramp rather than a step.
 */
export const GUTTER_FALLOFF = 0.18;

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

// The shader's hand-written GLSL drops the leading zero — 0.19 reads as `.19` next to the
// `.5`s and `.17`s already there — so the emitter formats its constants the same way and the
// emitted line reads like the rest of the shader.
const glslNum = (x: number) => String(x).replace(/^0(?=\.)/, "");
