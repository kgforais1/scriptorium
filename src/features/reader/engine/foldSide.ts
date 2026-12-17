// Which side of the spread a page block is drawn on, and the fold-relative distance its
// fragments measure. The shader builds that distance from `uFoldSide` (the `sdist` line in
// shaders.ts) and the renderer passes the uniform once per stack draw, so the GPU, the renderer,
// and the tests that pin the landing frame all have to agree on one convention. This module is
// that convention: the renderer imports the constants and draws each block with the side its
// own mesh was built from, and the tests measure the distance with the same helper the shader's
// branch implements. See pageShade.ts for the curve that consumes the distance.

/** A page block's side of the spread: -1 for the left block, +1 for the right. */
export type FoldSide = -1 | 1;

/**
 * The left page block's side. Its mesh runs `u` from the outer edge (`stackTop`'s `1 - s01`,
 * because the left page's texture is stored mirrored), so its distance from the fold is `1 - u`.
 */
export const FOLD_LEFT: FoldSide = -1;

/**
 * The right page block's side. Its mesh runs `u` from the fold (`stackTop`'s `s01`), so its
 * distance from the fold is `u`.
 */
export const FOLD_RIGHT: FoldSide = 1;

/**
 * The fold-relative material distance a page-block fragment measures: the CPU mirror of the
 * shader's `uFoldSide>0. ? vUV.x : 1.-vUV.x`, from a mesh column's `u` and the side its block is
 * drawn with. Lets a test predict the shading the GPU gives a landed page without a GPU.
 */
export function blockDistance(u: number, side: FoldSide): number {
  return side > 0 ? u : 1 - u;
}
