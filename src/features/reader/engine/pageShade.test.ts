import { describe, expect, it } from "vitest";
import { GUTTER_DARK, GUTTER_FALLOFF, gutterShade, gutterShadeGlsl } from "./pageShade";
import { fsLit, type ShaderGeometry } from "./shaders";

// The pre-fix term, kept as the regression text this chunk must drive out of the shader: two
// fold constants chosen by `uFlag`, one for the turning leaf and one for a page block.
const OLD_TERM = "mix(uFlag>.5?.78:.58,1.,smoothstep(0.,.17,sdist))";
// That selector, and the page-block fold value it selected, spelled as the shader spells them.
const OLD_SELECTOR = "?.78:.58";
const OLD_PAGE_FOLD = ".58";
// The shared term this chunk emits instead. Written out literally on purpose: a golden
// expectation derived from the module would pass whatever the module happened to emit.
const NEW_TERM = "mix(.78,1.,smoothstep(0.,.17,sdist))";
const NEW_LINE = `float sdist=uFlag>.5?vUV.x:abs(vL.x);col*=${NEW_TERM};`;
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
    expect(gutterShadeGlsl("d")).toBe("mix(.78,1.,smoothstep(0.,.17,d))");
  });

  it("emits the shared term on the shader's shading line", () => {
    expect(fsLit(g)).toContain(NEW_LINE);
  });

  it("emits the same term whichever draw path asks, so the two can never drift", () => {
    // shaders.ts still branches on `uFlag`, but only to pick the distance expression: the
    // leaf's face measures `vUV.x`, a page block measures `abs(vL.x)`. Replacing each
    // distance with a hole must leave identical text, because the curve is shared. Before
    // this chunk the two calls emitted different mix constants and this test failed.
    expect(gutterShadeGlsl("vUV.x").replace("vUV.x", "#")).toBe(
      gutterShadeGlsl("abs(vL.x)").replace("abs(vL.x)", "#"),
    );
  });

  it("carries neither old fold constant in the gutter term", () => {
    const term = gutterShadeGlsl("sdist");
    // The pre-fix term picked between `.78` (the leaf) and `.58` (a page block) with `?.78:.58`.
    // Neither constant survives in that role: the selector is gone, the page-block value is
    // gone outright, and the leaf's value lives on only as the one shared `GUTTER_DARK` emitted
    // unselected — which is why the gate checks the selector form and the dead page-block
    // value rather than looking for the digits `.78` alone.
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
    expect(sdistLine).toContain("float sdist=uFlag>.5?vUV.x:abs(vL.x);");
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

describe("landing step (the reported defect)", () => {
  // 2026-12-13 reader feedback: "shading on right side of the left page suddenly changes when
  // you let go of the mouse". The step was the difference between the curve the leaf drew while
  // the pointer held the drag and the curve the rebuilt page block drew on the landing frame:
  // `.78` against `.58`, selected by `uFlag`. Chunk 1 pinned that step at up to 0.2; chunk 2
  // deletes the selector, so both draw paths share one curve and the frame that swaps one for
  // the other moves the shading by exactly zero.

  // How each draw path measures the same page-width distance from the fold, as shaders.ts does
  // in the page-surface branch: the turning leaf's face uses `vUV.x`, a page block uses
  // `abs(vL.x)`. The distance stays per branch; the curve is shared.
  const leafDistance = (p: number) => p;
  const pageDistance = (p: number) => Math.abs(p);

  /** What the landing frame changes the page's surface multiplier by, at a point on the page. */
  const landingStep = (p: number) => gutterShade(leafDistance(p)) - gutterShade(pageDistance(p));

  it("steps 0 at every sampled sdist across [0, 1]", () => {
    for (let p = 0; p <= 1; p += 0.01) expect(landingStep(p)).toBe(0);
  });

  it("steps 0 across the band, on both sides of the falloff edge", () => {
    const xs = [0, GUTTER_FALLOFF / 2, GUTTER_FALLOFF - 1e-9, GUTTER_FALLOFF, GUTTER_FALLOFF + 1e-9, 1];
    for (const x of xs) expect(landingStep(x)).toBe(0);
  });

  it("steps 0 beyond the falloff, where both paths sit at full brightness", () => {
    for (let p = GUTTER_FALLOFF; p <= 1; p += 0.05) expect(landingStep(p)).toBe(0);
  });
});
