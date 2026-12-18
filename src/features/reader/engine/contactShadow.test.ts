import { describe, expect, it } from "vitest";
import { SHADOW_SETTLE_FADE, shadowStrength } from "./contactShadow";
import { LEAF_FLOATS, NV, makeBook, updateLeaf, type Turn } from "./geometry";
import { fsLit, type ShaderGeometry } from "./shaders";
import { easeOut, smooth } from "./math";
import { settleFor, type Drag } from "./gesture";
import { TurnMachine, type TurnHost } from "./turnMachine";

const g: ShaderGeometry = { W: 1, H: 1.4, MRG: 0.048, NV: 28 };
// A settle in flight: `el` seconds into a `dur` second settle, as `TurnMachine.step` leaves it.
const settle = (el: number, dur: number): Pick<Turn, "anim"> => ({
  anim: { t0: 0, t1: 1, el, dur, ease: easeOut },
});
const heldDrag: Drag = { id: 1, sx: 0, sy: 0, x0: 0.9, lx: 0.9, lt: 0, vx: 0, moved: true };
// A host that only has to exist: these tests read turn state, and the stacks it would build need
// a GPU the tests do not have.
const host: TurnHost = { stacks: () => {}, rest: () => {}, changed: () => {}, settled: () => {}, fade: () => {} };

// The shader's own contact-shadow coefficients, read out of the generated GLSL. The test prices
// the shadow with these rather than hand-copied numbers, so a retune that forgets the test (or
// vice versa) fails here instead of silently drifting apart.
function shaderShadowTerms(): {
  lo: number; hi: number; peak: number; trough: number; scale: number;
} {
  // `float str=smoothstep(0.,.045,h)*mix(.64,.42,clamp(h/.9,0.,1.))` in the generated GLSL.
  // The shader spells its numbers GLSL-style (`.045`, `0.`), and `Number` reads those as-is.
  const term =
    /float str=smoothstep\(([.0-9]+),([.0-9]+),h\)\*mix\(([.0-9]+),([.0-9]+),clamp\(h\/([.0-9]+),0\.,1\.\)\)/.exec(
      fsLit(g),
    );
  // A renamed variable, moved whitespace, or a recomposed term throws here rather than silently
  // parsing nothing and passing.
  if (!term) throw new Error("the shader's contact-shadow strength term was not found");
  const [lo, hi, peak, trough, scale] = term.slice(1, 6).map(Number);
  return { lo, hi, peak, trough, scale };
}

/** The multiplier the shader's `leafShadow` term would apply at height `h` above the desk. */
function shaderShadowStrength(h: number): number {
  const { lo, hi, peak, trough, scale } = shaderShadowTerms();
  return smooth(lo, hi, h) * (peak - (peak - trough) * Math.min(1, h / scale));
}

describe("shadowStrength", () => {
  it("keeps the shadow at full strength while the pointer holds the leaf", () => {
    // A drag and a hover peek run no settle, so `anim` is null: the leaf is under the pointer and
    // its shadow on the page blocks is exactly what it was.
    expect(shadowStrength(null)).toBe(1);
    expect(shadowStrength({ anim: null })).toBe(1);
  });

  it("keeps it at full strength while a settle has time left to run", () => {
    // The whole flight of a keyboard turn (1.05 s) is untouched until the last fifth of it, so the
    // shadow the reader watches mid-turn is the shadow they always saw.
    for (const dur of [0.3, 0.575, 0.74, 1.05]) {
      expect(shadowStrength(settle(0, dur))).toBe(1);
      expect(shadowStrength(settle(dur - SHADOW_SETTLE_FADE, dur))).toBe(1);
    }
  });

  it("ramps to 0 across the last part of the settle", () => {
    const dur = 1.05;
    expect(shadowStrength(settle(dur - SHADOW_SETTLE_FADE / 2, dur))).toBeCloseTo(0.5, 12);
    expect(shadowStrength(settle(dur - 0.02, dur))).toBeLessThan(0.05);
    expect(shadowStrength(settle(dur, dur))).toBe(0);
    expect(shadowStrength(settle(dur + 1, dur))).toBe(0);
  });

  it("leaves the last frame before the turn ends with almost no shadow to cut", () => {
    // `finishTurn` runs on the frame the settle completes, and the renderer stops passing the
    // shadow that frame. The residual step is one frame of fade, so at 60 fps and at a 20 fps
    // worst case it is a fraction of what the hard cut used to be.
    for (const dt of [1 / 60, 1 / 30, 0.05]) {
      const left = shadowStrength(settle(1.05 - dt, 1.05));
      expect(left).toBeLessThan(0.2);
    }
  });

  it("holds the strength high while time is left and low by the end", () => {
    const dur = 1.05;
    // Smoothstep, not linear: the shadow barely moves while the fade still has time, then drops.
    const early = shadowStrength(settle(dur - SHADOW_SETTLE_FADE * 0.9, dur));
    const mid = shadowStrength(settle(dur - SHADOW_SETTLE_FADE * 0.5, dur));
    const late = shadowStrength(settle(dur - SHADOW_SETTLE_FADE * 0.1, dur));
    expect(early).toBeGreaterThan(0.95);
    expect(mid).toBeCloseTo(0.5, 12);
    expect(late).toBeLessThan(0.05);
  });

  it("only weakens the shadow after the leaf has nearly reached its page", () => {
    // The one thing this must not do: thin the shadow while the leaf is still in the air. Walk the
    // frames of every settle a release can pick and check that once the fade has begun, the leaf is
    // already within a few percent of the page it is landing on.
    const book = makeBook(1.4, 6);
    for (const [t, dir] of [[0.5, 1], [0.1, 1], [0.9, -1]] as [number, 1 | -1][]) {
      const m = new TurnMachine(book, 6, host, false, 2);
      const T = m.beginTurn(dir, "drag")!;
      T.t = t;
      const s = settleFor(T, heldDrag, "pointerup");
      m.animateTo(s.target, s.dur, s.ease);
      for (let i = 0; i < 40; i++) {
        m.step(0.02);
        const now = m.turn;
        if (!now) break;
        const A = now.anim;
        if (shadowStrength(now) < 1) expect(Math.abs(now.t - (A ? A.t1 : now.t))).toBeLessThan(0.05);
      }
    }
  });

  it("reads the shadow strength off the turn state, so a release at the target fades it", () => {
    // The reported case: a drag held past the far edge releases at the target, so the 0.3 s settle
    // moves nothing and the shadow's last frames are a fade rather than a cut.
    const book = makeBook(1.4, 6);
    const m = new TurnMachine(book, 6, host, false, 2);
    const T = m.beginTurn(1, "drag")!;
    T.t = 1;
    const s = settleFor(T, heldDrag, "pointerup");
    expect(s).toMatchObject({ target: 1, dur: 0.3, ease: easeOut });
    m.animateTo(s.target, s.dur, s.ease);
    const seen: number[] = [];
    for (let i = 0; i < 40 && m.turn; i++) {
      m.step(1 / 60);
      if (m.turn) seen.push(shadowStrength(m.turn));
    }
    expect(seen.length).toBeGreaterThan(10);
    expect(seen[0]).toBe(1);
    expect(seen[seen.length - 1]).toBeLessThan(0.03);
    expect(m.turn).toBeNull();
  });

  it("restores the shadow in full when the pointer takes the page again mid-settle", () => {
    // A release can be interrupted by another grab (dragMove clears `anim`); the shadow comes back
    // with the leaf.
    const T: Pick<Turn, "anim"> = { anim: { t0: 0, t1: 1, el: 0.29, dur: 0.3, ease: easeOut } };
    expect(shadowStrength(T)).toBeLessThan(0.2);
    expect(shadowStrength({ anim: null })).toBe(1);
  });

  it("compiles the shadow coefficients this plan tuned", () => {
    // Every constant is asserted exactly, so none of them can drift without this failing: the
    // peak `.64` and the spill falloff `1.6` were tuned down from `.72`/`1.4` in PR #125.
    expect(shaderShadowTerms()).toEqual({ lo: 0, hi: 0.045, peak: 0.64, trough: 0.42, scale: 0.9 });
  });

  it("prices the shadow with the coefficients the shader actually compiles", () => {
    // The behavioural side of the same pin, so the curve reads as the shader computes it rather
    // than as a second opinion about the constants: nothing at the fold, saturated just past the
    // smoothstep edge, the trough at the scale height, and the midpoint halfway there.
    const { hi, peak, trough, scale } = shaderShadowTerms();
    expect(shaderShadowStrength(0)).toBe(0);
    expect(shaderShadowStrength(hi / 2)).toBeLessThan(shaderShadowStrength(hi));
    expect(shaderShadowStrength(hi)).toBeGreaterThan(0.6);
    expect(shaderShadowStrength(scale / 2)).toBeCloseTo((peak + trough) / 2, 5);
    expect(shaderShadowStrength(scale)).toBeCloseTo(trough, 5);
    expect(shaderShadowStrength(scale * 2)).toBe(trough);
  });

  it("cuts the release-time step to a fraction of the shadow the flat leaf still casts", () => {
    // The end-to-end version of the fix, measured against the real leaf: drive a held release at
    // 60 fps, read the landing pose's `foot` on the last held frame, and price the shadow the
    // shader would darken by (`smoothstep(0,.045,h)*mix(.64,.42,h/.9)`, read from the generated
    // GLSL by `shaderShadowStrength` above, not hand-copied). The hard cut this replaces
    // left the whole of it; the fade leaves the last frame's share.
    for (const nLeaf of [12, 40, 101]) {
      const b = makeBook(1.4, nLeaf);
      const m = new TurnMachine(b, nLeaf, host, false, Math.floor(nLeaf / 4));
      const T = m.beginTurn(1, "drag")!;
      T.t = 1;
      const s = settleFor(T, heldDrag, "pointerup");
      m.animateTo(s.target, s.dur, s.ease);
      const V = new Float32Array(LEAF_FLOATS), foot = new Float32Array(NV * 4);
      let strength = 1;
      let worst = 0;
      for (let i = 0; i < 60 && m.turn; i++) {
        m.step(1 / 60);
        const now = m.turn;
        if (!now) break;
        strength = shadowStrength(now);
        updateLeaf(b, now, V, foot);
      }
      for (let j = 0; j < NV; j++) worst = Math.max(worst, shaderShadowStrength(foot[j * 4 + 2]));
      // The fixture matters: a thick book's flat leaf really does cast this much, so the bound
      // below is not satisfied by a book that casts nothing.
      expect(worst).toBeGreaterThan(0.05);
      // The landing frame draws no shadow, so the step is `strength * worst`, not the whole of it.
      expect(strength).toBeLessThan(0.05);
      expect(strength * worst).toBeLessThan(worst / 10);
    }
  });
});

describe("leafShadow in the shader", () => {
  it("scales the shadow by uShadow instead of switching it at .5", () => {
    // The fade only reaches the GPU if a fractional uShadow darkens by that fraction: a branch at
    // `.5` (what this term had) would keep the shadow at full until the last frame and cut it then.
    const src = fsLit(g);
    const fn = src.slice(src.indexOf("float leafShadow"), src.indexOf("void main"));
    expect(fn).toContain("if(uShadow<=0.)return 1.");
    expect(fn).toContain("1.-str*s*uShadow");
    expect(fn).not.toContain("uShadow<.5");
  });

  it("still darkens by the full amount at strength 1, and not at all at 0", () => {
    // The CPU mirror of the term's shape, so the two endpoints the engine passes today are pinned:
    // 1 is the old `1.-str*s` and 0 is the old early-out.
    const shade = (str: number, s: number, uShadow: number) => 1 - str * s * uShadow;
    expect(shade(0.48, 1, 1)).toBeCloseTo(0.52, 12);
    expect(shade(0.48, 1, 0)).toBe(1);
    expect(shade(0.48, 1, 0.25)).toBeCloseTo(0.88, 12);
  });
});
