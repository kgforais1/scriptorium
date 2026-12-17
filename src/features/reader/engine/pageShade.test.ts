import { describe, expect, it } from "vitest";
import { FOLD_LEFT, FOLD_RIGHT, blockDistance, type FoldSide } from "./foldSide";
import { settleFor, type Drag } from "./gesture";
import {
  LEAF_FLOATS, NU, NV, makeBook, restProfile, stackMeshes, updateLeaf,
  type Turn,
} from "./geometry";
import { GUTTER_DARK, GUTTER_FALLOFF, gutterShade, gutterShadeGlsl } from "./pageShade";
import { fsLit, type ShaderGeometry } from "./shaders";
import { restCounts, TurnMachine, type TurnHost } from "./turnMachine";

// The pre-fix term, kept as the regression text this chunk must drive out of the shader: two
// fold constants chosen by `uFlag`, one for the turning leaf and one for a page block.
const OLD_TERM = "mix(uFlag>.5?.78:.58,1.,smoothstep(0.,.17,sdist))";
// That selector, and the page-block fold value it selected, spelled as the shader spells them.
const OLD_SELECTOR = "?.78:.58";
const OLD_PAGE_FOLD = ".58";
// The shared term this chunk emits instead. Written out literally on purpose: a golden
// expectation derived from the module would pass whatever the module happened to emit.
// The retune settled on .8/.18; this is the term after the retune.
const NEW_TERM = "mix(.8,1.,smoothstep(0.,.18,sdist))";
// The fold-relative material distance the shader measures after the coordinate fix: the leaf's
// u runs from the fold; a page block's u runs from the outer edge on the left side only, so the
// renderer passes `uFoldSide` and the left block flips it back.
const NEW_SDIST = "float sdist=uFlag>.5?vUV.x:(uFoldSide>0.?vUV.x:1.-vUV.x);";
const NEW_LINE = `${NEW_SDIST}col*=${NEW_TERM};`;
const g: ShaderGeometry = { W: 1, H: 1.4, MRG: 0.048, NV: 28 };

// GLSL's own definitions, written from the spec instead of through the module, so the parity
// test measures the CPU model against the GPU's semantics rather than restating its code.
const glslMix = (a: number, b: number, t: number) => a * (1 - t) + b * t;
const glslSmoothstep = (e0: number, e1: number, x: number) => {
  const t = Math.max(0, Math.min(1, (x - e0) / (e1 - e0)));
  return t * t * (3 - 2 * t);
};
const glslGutterShade = (sdist: number) =>
  glslMix(GUTTER_DARK, 1, glslSmoothstep(0, GUTTER_FALLOFF, sdist));

describe("gutterShadeGlsl", () => {
  it("emits the one shared term, with no branch selector", () => {
    expect(gutterShadeGlsl("sdist")).toBe(NEW_TERM);
  });

  it("splices its argument in verbatim, so it stays a pure string builder", () => {
    expect(gutterShadeGlsl("d")).toBe("mix(.8,1.,smoothstep(0.,.18,d))");
  });

  it("emits the shared term on the shader's shading line", () => {
    expect(fsLit(g)).toContain(NEW_LINE);
  });

  it("owns the curve only: the emitted term references the spliced distance and nothing else", () => {
    // The distance coordinate lives in the shader (it is built from uFlag, uFoldSide, vUV), so
    // the curve module never invents one: the term mentions `sdist` and no other variable.
    const term = gutterShadeGlsl("sdist");
    expect(term).not.toContain("vUV");
    expect(term).not.toContain("vL");
    expect(term).not.toContain("uFlag");
  });

  it("carries neither old fold constant in the gutter term", () => {
    const term = gutterShadeGlsl("sdist");
    // The pre-fix term picked between `.78` (the leaf) and `.58` (a page block) with `?.78:.58`.
    // Neither constant survives in that role: the selector is gone and the page-block value is
    // gone outright, and the retune moved the shared value off the leaf's `.78` as well — so
    // the gate checks the selector form and the dead page-block value.
    expect(term).not.toContain("?");
    expect(term).not.toContain(OLD_SELECTOR);
    expect(term).not.toContain(OLD_PAGE_FOLD);
    expect(term).toBe(NEW_TERM);
  });

  it("carries neither old fold constant in the term the shader actually compiles", () => {
    // The same gate read off `fsLit`, scoped to the shading term after `col*=` on the sdist
    // line. The scope matters: shaders.ts keeps an unrelated `.78` in `lampPool`, which is not
    // part of the gutter term and must neither satisfy nor break this assertion.
    const src = fsLit(g);
    const sdistLine = src.split("\n").find((l) => l.includes("float sdist=")) ?? "";
    expect(sdistLine).toContain(NEW_SDIST);
    const term = sdistLine.slice(sdistLine.indexOf("col*="));
    expect(term).toBe(`col*=${NEW_TERM};`);
    expect(term).not.toContain("?");
    expect(term).not.toContain(OLD_SELECTOR);
    expect(term).not.toContain(OLD_PAGE_FOLD);
    expect(src).not.toContain(OLD_TERM);
  });
});

describe("gutterShade", () => {
  it("takes GUTTER_DARK at the fold", () => {
    expect(gutterShade(0)).toBe(GUTTER_DARK);
  });

  it("reaches full brightness at the falloff edge and keeps it beyond", () => {
    expect(gutterShade(GUTTER_FALLOFF)).toBe(1);
    expect(gutterShade(GUTTER_FALLOFF * 2)).toBe(1);
  });

  it("still shades just inside the falloff edge", () => {
    const inner = gutterShade(GUTTER_FALLOFF - 1e-6);
    expect(inner).toBeGreaterThan(GUTTER_DARK);
    expect(inner).toBeLessThan(1);
  });

  it("matches the GLSL mix and smoothstep semantics across the band, both sides of the edge", () => {
    const eps = 1e-6;
    const xs = [0, GUTTER_FALLOFF / 2, GUTTER_FALLOFF - eps, GUTTER_FALLOFF + eps, GUTTER_FALLOFF * 2];
    for (const x of xs) expect(gutterShade(x)).toBeCloseTo(glslGutterShade(x), 12);
  });

  it("stays inside [GUTTER_DARK, 1], so the band never inverts or over-brightens", () => {
    for (let x = 0; x <= 1; x += 0.005) {
      const v = gutterShade(x);
      expect(v).toBeGreaterThanOrEqual(GUTTER_DARK);
      expect(v).toBeLessThanOrEqual(1);
    }
  });

  it("is monotone non-decreasing as the distance from the fold grows", () => {
    let prev = gutterShade(0);
    for (let x = 0.005; x <= 1; x += 0.005) {
      const v = gutterShade(x);
      expect(v).toBeGreaterThanOrEqual(prev);
      prev = v;
    }
  });

  it("is continuous across the falloff edge, with no kink at the band's end", () => {
    const eps = 1e-9;
    expect(gutterShade(GUTTER_FALLOFF - eps)).toBeCloseTo(gutterShade(GUTTER_FALLOFF), 12);
    expect(gutterShade(GUTTER_FALLOFF)).toBeCloseTo(gutterShade(GUTTER_FALLOFF + eps), 12);
  });
});

// The retune's gate (plan Chunk 3): the curve the reader sees is softer than *both* historical
// curves — the page block's `.58`/`.17` and the turning leaf's `.78`/`.17` — because the
// feedback's "slightly less prominent" has to hold for the leaf too, not only for the page
// blocks. Both old curves are written out from their two historical constants, so the
// comparisons measure against the pre-fix look rather than against whatever the module emits
// today.
const OLD_PAGE_DARK = 0.58;
const OLD_PAGE_FALLOFF = 0.17;
const OLD_LEAF_DARK = 0.78;
const OLD_LEAF_FALLOFF = 0.17;
const oldShade = (dark: number, falloff: number) => (x: number) =>
  glslMix(dark, 1, glslSmoothstep(0, falloff, x));
const oldPageShade = oldShade(OLD_PAGE_DARK, OLD_PAGE_FALLOFF);
const oldLeafShade = oldShade(OLD_LEAF_DARK, OLD_LEAF_FALLOFF);
// Total darkening energy of a curve: ∫₀¹ (1 - shade(x)) dx, the total darkening the band adds
// across a page. Midpoint quadrature, honest to six places against the closed forms
// (1 - dark) * falloff / 2 that the comments quote.
const darkeningEnergy = (shade: (x: number) => number) => {
  const n = 20000;
  let sum = 0;
  for (let i = 0; i < n; i++) sum += 1 - shade((i + 0.5) / n);
  return sum / n;
};
// The steepest slope a curve reaches anywhere in the band: a smoothstep's slope peaks at
// 1.5 / falloff halfway across, so a band's peak slope is (1 - dark) * 1.5 / falloff. Compared
// numerically, so neither side of the comparison restates this form.
const maxSlope = (shade: (x: number) => number) => {
  const eps = 1e-6;
  let m = 0;
  for (let x = 0; x <= 1; x += 0.0005) m = Math.max(m, Math.abs(shade(x + eps) - shade(x)) / eps);
  return m;
};

describe("prominence (the retune)", () => {
  it("peaks below both historical curves' darkening at the fold", () => {
    // 1 - GUTTER_DARK must sit under the 0.42 the page blocks lost and the 0.22 the leaf lost.
    expect(1 - GUTTER_DARK).toBeLessThan(1 - OLD_PAGE_DARK);
    expect(1 - GUTTER_DARK).toBeLessThan(1 - OLD_LEAF_DARK);
    expect(1 - GUTTER_DARK).toBeGreaterThan(0);
  });

  it("carries less total darkening energy than both historical curves, but at least half the smaller", () => {
    const energy = darkeningEnergy(gutterShade);
    expect(energy).toBeLessThan(darkeningEnergy(oldLeafShade));
    expect(energy).toBeLessThan(darkeningEnergy(oldPageShade));
    // Not erased: the band is softer, still unmistakably there.
    expect(energy).toBeGreaterThanOrEqual(darkeningEnergy(oldLeafShade) / 2);
    // The references are the integrals they are quoted as, so the bounds above are honest:
    // 0.22 * 0.17 / 2 = 0.0187 for the leaf, 0.42 * 0.17 / 2 = 0.0357 for the page block.
    expect(darkeningEnergy(oldLeafShade)).toBeCloseTo(0.0187, 6);
    expect(darkeningEnergy(oldPageShade)).toBeCloseTo(0.0357, 6);
  });

  it("is no sharper than either historical curve anywhere in the band", () => {
    // A sharper band reads as a step even when it is shallower, so the gentler-fade ask bounds
    // the slope too: under the leaf's 1.94 and the page block's 3.71.
    expect(maxSlope(gutterShade)).toBeLessThan(maxSlope(oldLeafShade));
    expect(maxSlope(gutterShade)).toBeLessThan(maxSlope(oldPageShade));
  });

  it("keeps GUTTER_FALLOFF a band, and no narrower than the historical fade", () => {
    // Design constraint, not a tuned value: the fade may widen from the historical 0.17 but may
    // never dissolve into the page. Bounded below and above so neither a token gesture nor a
    // page-wide wash passes.
    expect(GUTTER_FALLOFF).toBeGreaterThanOrEqual(0.17);
    expect(GUTTER_FALLOFF).toBeLessThanOrEqual(0.3);
  });
});

// The landing step, measured against the real meshes rather than against restated expressions.
// A forward turn ends with the leaf lying on the left page block; a backward turn ends with it
// lying on the right one. The tests below drive a held release through the real path — a
// `TurnMachine` (no GL needed), `settleFor` choosing the settle exactly as `PointerInput.onRelease`
// does, then `step` until `finishTurn` swaps the leaf for the rebuilt stacks — and compare the two
// frames either side of that swap: the leaf's own vertex buffer, and the destination stack the
// host was told to draw at rest. (The pre-fix version of this block compared two CPU closures
// that were the identity on both sides, so it could not see the meshes at all.)
//
// Two things are read from the production path rather than restated here: the landing spread comes
// from the machine, and the stack counts come from `restCounts` — the same formula
// `engine.restStacks` uses — so a spread or page count the engine stops drawing moves this test
// too. The fold-relative distance a page block measures is `blockDistance`, the CPU mirror of the
// shader's `uFoldSide` branch over the side the renderer draws that block with (foldSide.ts).
const heldDrag: Drag = { id: 1, sx: 0, sy: 0, x0: 0.9, lx: 0.9, lt: 0, vx: 0, moved: true };

// A turn held at its far end and released: the landing pose `finishTurn` saw, the spread it
// opened, the spread the host redrew at rest, and whether the turn really ended.
function releasedAtTarget(nLeaf: number, K: number, dir: 1 | -1) {
  const b = makeBook(1.4, nLeaf);
  let rested = -1;
  const host: TurnHost = {
    stacks: () => {},
    rest: (s) => {
      rested = s;
    },
    changed: () => {},
    settled: () => {},
    fade: () => {},
  };
  const m = new TurnMachine(b, nLeaf, host, false, K);
  const T = m.beginTurn(dir, "drag")!;
  // The pointer held the page past the far edge, so dragProgress's clamp put t at the target
  // before the release: the settle animates from the target to itself.
  T.t = dir > 0 ? 1 : 0;
  const s = settleFor(T, heldDrag, "pointerup");
  m.animateTo(s.target, s.dur, s.ease);
  for (let i = 0; i < 12 && m.turn; i++) m.step(0.05);
  return { b, T, landed: m.spread, rested, ended: m.turn === null };
}
// One row of a mesh's per-vertex data: the vertex's u coordinate and its book-local x.
type Column = { u: number; x: number };
const leafColumns = (b: ReturnType<typeof makeBook>, T: Turn): Column[] => {
  const V = new Float32Array(LEAF_FLOATS);
  updateLeaf(b, T, V, new Float32Array(NV * 4));
  return Array.from({ length: NU }, (_, i) => ({ u: V[i * 8 + 6], x: V[i * 8] }));
};
const stackColumn = (top: { V: number[] }, i: number): Column => ({ u: top.V[i * 8 + 6], x: top.V[i * 8] });

describe("landing step (the reported defect)", () => {
  // 2026-12-13 reader feedback: "shading on right side of the left page suddenly changes when
  // you let go of the mouse". The step was the difference between the curve the leaf drew while
  // the pointer held the drag and the curve the rebuilt page block drew on the landing frame:
  // `.78` against `.58`, selected by `uFlag`. Chunk 1 pinned that step at up to 0.2; chunk 2
  // deletes the selector, and the review round unified the distance coordinate on top of it,
  // so both draw paths shade a landing column by exactly the same amount.

  for (const dir of [1, -1] as const) {
    it(`steps 0 at every column for a ${dir > 0 ? "forward" : "backward"} landing`, () => {
      const nLeaf = 40;
      const K = 10;
      const { b, T, landed, rested, ended } = releasedAtTarget(nLeaf, K, dir);
      // The release completed the turn onto the spread the host redrew at rest — the very frame
      // the defect happened on. If the engine's stack counts or the landing spread changed, this
      // is where it shows: the assertions below build the stack they imply from `restCounts`.
      expect(ended).toBe(true);
      expect(landed).toBe(K + dir);
      expect(rested).toBe(landed);
      const side: FoldSide = dir > 0 ? FOLD_LEFT : FOLD_RIGHT; // the side the leaf lands on
      const { Ln, Rn } = restCounts(landed, nLeaf);
      const count = dir > 0 ? Ln : Rn;
      const stack = stackMeshes(b, side, count);
      const P = restProfile(b, count);
      for (let i = 0; i < NU; i++) {
        const leaf = leafColumns(b, T)[i];
        const block = stackColumn(stack.top, i);
        // The leaf seats onto the destination stack's curve: its column matches the block's
        // column, and the block's column matches the resting profile. The meshes coincide, so
        // per-column distances from each mesh describe the same page point.
        expect(Math.abs(leaf.x - block.x)).toBeLessThan(1e-6);
        expect(Math.abs(Math.abs(block.x) - P.X[i])).toBeLessThan(1e-6);
        // Both draw paths measure the fold-relative material distance, so the landing frame
        // does not move the shading at all. The leaf's buffer is Float32 (it is the array the
        // GPU uploads), so the two distances agree to mesh precision — about 1e-10 here, against
        // a defect that measured 0.04.
        const step = gutterShade(leaf.u) - gutterShade(blockDistance(block.u, side));
        expect(Math.abs(step)).toBeLessThan(1e-6);
      }
    });
  }

  it("would step by the gutter sagitta if the page blocks kept the world-x coordinate", () => {
    // Why the coordinate is the fold-relative material distance and not `abs(vL.x)`: the leaf
    // seats onto the destination stack's gutter curve, so its material arc runs longer than its
    // world-x span. Measuring the landing page by world x instead steps the shading by that
    // difference — up to ~0.04 with the final curve on a tall book (0.06 under the earlier
    // .72/.20 candidate), a fifth of the original 0.2 defect, and invisible to a test that
    // compares two identity expressions.
    const nLeaf = 40;
    const K = 10;
    const { b, T } = releasedAtTarget(nLeaf, K, 1);
    let worst = 0;
    for (const leaf of leafColumns(b, T)) {
      worst = Math.max(worst, Math.abs(gutterShade(leaf.u) - gutterShade(Math.abs(leaf.x))));
    }
    expect(worst).toBeGreaterThan(0.01);
  });

  it("has the shader select the fold-relative distance per side, not world x", () => {
    const src = fsLit(g);
    const sdistLine = src.split("\n").find((l) => l.includes("float sdist=")) ?? "";
    expect(sdistLine).toContain(NEW_SDIST);
    expect(sdistLine).not.toContain("abs(vL.x)");
  });

  it("spells the two sides out, because the renderer draws each block by the constant here", () => {
    // The renderer builds each block with one of these constants and draws it with the same one
    // (renderer.ts stores it on the block), so a value changed here is a value the GPU sees: this
    // pins them against a silent edit, and the mesh test below pins the convention they stand for.
    expect([FOLD_LEFT, FOLD_RIGHT]).toEqual([-1, 1]);
  });

  it("has the left page block's u run from the outer edge and the right block's from the fold", () => {
    // The flip in the shader rests on this mesh convention, so it is pinned here rather than
    // assumed: the fold column (i = 0) carries u = 1 on the left block and u = 0 on the right, and
    // both measure distance 0 at the fold and 1 at the outer edge through `blockDistance` — the
    // same helper the shader's `uFoldSide>0. ? vUV.x : 1.-vUV.x` branch implements on the GPU.
    const b = makeBook(1.4, 40);
    const left = stackMeshes(b, FOLD_LEFT, 20);
    const right = stackMeshes(b, FOLD_RIGHT, 20);
    // The side comes back with the meshes (renderer.ts stores it on the block), so the uniform a
    // block is drawn with is the side its own mesh was built from.
    expect(left.side).toBe(FOLD_LEFT);
    expect(right.side).toBe(FOLD_RIGHT);
    expect(stackColumn(left.top, 0).u).toBe(1);
    expect(stackColumn(right.top, 0).u).toBe(0);
    expect(blockDistance(stackColumn(left.top, 0).u, FOLD_LEFT)).toBe(0);
    expect(blockDistance(stackColumn(right.top, 0).u, FOLD_RIGHT)).toBe(0);
    expect(blockDistance(stackColumn(left.top, NU - 1).u, FOLD_LEFT)).toBe(1);
    expect(blockDistance(stackColumn(right.top, NU - 1).u, FOLD_RIGHT)).toBe(1);
    // The CPU helper agrees with the GLSL the shader compiles — transcribed from the spec here
    // rather than restated from the module — so a landing measurement in this file is a
    // measurement of what the draw path shades.
    const glslFoldDistance = (u: number, foldSide: FoldSide) => (foldSide > 0 ? u : 1 - u);
    for (const u of [0, 0.25, 0.5, 0.75, 1]) {
      expect(blockDistance(u, FOLD_RIGHT)).toBe(glslFoldDistance(u, FOLD_RIGHT));
      expect(blockDistance(u, FOLD_LEFT)).toBe(glslFoldDistance(u, FOLD_LEFT));
    }
  });
});
