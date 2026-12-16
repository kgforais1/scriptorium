// The lit-page gutter shading: the dark band a page shows along the fold. The term is
// computed once per fragment in the page-surface branch of the fragment shader (shaders.ts
// `fsLit`), and this module is the only place the curve lives, so the turning leaf and the
// static page blocks can never drift apart again. See
// plans/2026-12-16-page-shading-release-fix.md.
//
// The curve is mirrored on the GPU and the CPU: `gutterShadeGlsl` builds the GLSL the shader
// compiles out of GLSL expressions, and `gutterShade` evaluates the same curve at a distance.
// The tests pin the emitted bytes and the evaluated values, which is what makes this
// extraction behaviour-preserving.

import { lerp, smooth } from "./math";

/**
 * How far the band reaches from the fold, in page widths. Both draw paths measure the same
 * distance: the leaf's face uses `vUV.x`, a page block uses `abs(vL.x)`.
 */
export const GUTTER_FALLOFF = 0.17;

/**
 * Builds the GLSL that scales a page's surface by the gutter shading. Both arguments are GLSL
 * expressions spliced in verbatim, so the emitter stays a pure string builder: `sdist` is the
 * fragment's distance from the fold in page widths, and `isLeaf` is a GLSL boolean expression
 * that is true for the turning leaf's face.
 *
 * Characterization only: `isLeaf` reproduces today's two fold constants, `.78` on the leaf
 * and `.58` on a static page block. The handoff between them is the step the fix plan
 * removes; until then both branches must emit exactly as they did.
 */
export function gutterShadeGlsl(sdist: string, isLeaf: string): string {
  const falloff = glslNum(GUTTER_FALLOFF);
  return `mix(${isLeaf}?.78:.58,1.,smoothstep(0.,${falloff},${sdist}))`;
}

/**
 * The CPU mirror of `gutterShadeGlsl`: the multiplier the shader applies to a page's surface
 * `sdist` page widths from the fold. `leaf` selects the leaf's curve exactly as the emitted
 * `<isLeaf>?` branch does: `0.78` here is the GLSL `.78`, and `0.58` the `.58`. See
 * `gutterShadeGlsl` for why both curves still exist.
 */
export function gutterShade(sdist: number, leaf: boolean): number {
  return lerp(leaf ? 0.78 : 0.58, 1, smooth(0, GUTTER_FALLOFF, sdist));
}

// The shader's hand-written GLSL drops the leading zero (`.17`, `.78`), so the emitter
// formats the constant the same way and the emitted line stays byte-identical.
const glslNum = (x: number) => String(x).replace(/^0(?=\.)/, "");
