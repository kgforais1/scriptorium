import { describe, expect, it } from "vitest";
import { GUTTER_FALLOFF, gutterShade, gutterShadeGlsl } from "./pageShade";
import { fsLit, type ShaderGeometry } from "./shaders";

// The shading term as shaders.ts read it before the extraction, kept as the golden text this
// chunk must reproduce byte for byte.
const OLD_TERM = "mix(uFlag>.5?.78:.58,1.,smoothstep(0.,.17,sdist))";
const OLD_LINE = `float sdist=uFlag>.5?vUV.x:abs(vL.x);col*=${OLD_TERM};`;
const g: ShaderGeometry = { W: 1, H: 1.4, MRG: 0.048, NV: 28 };

// GLSL's own definitions, written from the spec instead of through the module, so the parity
// test measures the CPU model against the GPU's semantics rather than restating its code.
const glslMix = (a: number, b: number, t: number) => a * (1 - t) + b * t;
const glslSmoothstep = (e0: number, e1: number, x: number) => {
  const t = Math.max(0, Math.min(1, (x - e0) / (e1 - e0)));
  return t * t * (3 - 2 * t);
};
const glslGutterShade = (sdist: number, leaf: boolean) =>
  glslMix(leaf ? 0.78 : 0.58, 1, glslSmoothstep(0, 0.17, sdist));

describe("gutterShadeGlsl", () => {
  it("emits the pre-extraction term byte for byte", () => {
    expect(gutterShadeGlsl("sdist", "uFlag>.5")).toBe(OLD_TERM);
  });

  it("splices its arguments in verbatim, so it stays a pure string builder", () => {
    expect(gutterShadeGlsl("d", "isLeaf")).toBe("mix(isLeaf?.78:.58,1.,smoothstep(0.,.17,d))");
  });

  it("leaves the emitted shader line byte-identical to the pre-extraction one", () => {
    expect(fsLit(g)).toContain(OLD_LINE);
  });
});

describe("gutterShade", () => {
  it("takes the branch constant at the fold", () => {
    expect(gutterShade(0, true)).toBe(0.78);
    expect(gutterShade(0, false)).toBe(0.58);
  });

  it("reaches full brightness at the falloff edge and keeps it beyond", () => {
    expect(gutterShade(GUTTER_FALLOFF, true)).toBe(1);
    expect(gutterShade(GUTTER_FALLOFF, false)).toBe(1);
    expect(gutterShade(GUTTER_FALLOFF * 2, true)).toBe(1);
  });

  it("still shades just inside the falloff edge", () => {
    const inner = gutterShade(GUTTER_FALLOFF - 1e-6, true);
    expect(inner).toBeGreaterThan(0.78);
    expect(inner).toBeLessThan(1);
  });

  it("matches the GLSL mix and smoothstep semantics across the band, both sides of the edge", () => {
    const eps = 1e-6;
    const xs = [0, GUTTER_FALLOFF / 2, GUTTER_FALLOFF - eps, GUTTER_FALLOFF + eps, GUTTER_FALLOFF * 2];
    for (const leaf of [true, false]) {
      for (const x of xs) expect(gutterShade(x, leaf)).toBeCloseTo(glslGutterShade(x, leaf), 12);
    }
  });
});

describe("landing step (the reported defect)", () => {
  // 2026-12-13 reader feedback: "shading on right side of the left page suddenly changes when
  // you let go of the mouse". The step is the difference between the leaf's curve and the
  // page block's at the same distance from the fold: while the pointer holds the drag the page
  // is drawn with the `.78` curve, and the frame that lands it redraws it as a static block
  // with the `.58` curve, so the reader sees exactly this jump at the release. The fix plan's
  // chunk 2 rewrites these assertions to step 0.
  const step = (x: number) => gutterShade(x, true) - gutterShade(x, false);

  it("steps 0.2 at the fold, the largest jump in the profile", () => {
    // 0.78 - 0.58 in doubles is 0.20000000000000007, hence the tolerance.
    expect(step(0)).toBeCloseTo(0.2, 12);
  });

  it("steps 0.1 mid-band, at the smoothstep half-way point", () => {
    expect(step(GUTTER_FALLOFF / 2)).toBeCloseTo(0.1, 12);
  });

  it("steps nothing at the band edge and beyond it", () => {
    expect(step(GUTTER_FALLOFF)).toBe(0);
    expect(step(GUTTER_FALLOFF * 2)).toBe(0);
  });

  it("keeps every point of the profile within the fold step and past the falloff at zero", () => {
    for (let x = 0; x <= 0.5; x += 0.01) {
      const s = step(x);
      expect(s).toBeGreaterThanOrEqual(0);
      expect(s).toBeLessThanOrEqual(0.2 + 1e-12);
      if (x >= GUTTER_FALLOFF) expect(s).toBe(0);
    }
  });
});
