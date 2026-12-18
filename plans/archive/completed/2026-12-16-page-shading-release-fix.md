# Plan: Fix the page-shading jump on page-turn release

Last reviewed: 2026-12-18
Date: 2026-12-16
Author: agent (plan author on `fix/page-shading-release`, branched from `main` 936e5d1)
Status: complete
Linked issue/PR: [#124](https://github.com/kgforais1/scriptorium/pull/124) (the fix itself),
[#125](https://github.com/kgforais1/scriptorium/pull/125) (the manual pass and this archive).
The tracker is the
[2026-12-13 reader feedback assessment](../../../assessments/2026-12-13-reader-feedback.md) and the
[M1 follow-ups checklist](../../2026-11-02-m1-followups.md) item that owned it (now ticked)

## Goal

A reader who drags a page all the way over, holds the button, and releases sees the shading on the
gutter side of the page that just landed change in a single frame — a visible step, not a smooth
continuation. Fix that step (in both directions), then make the lit-page gutter shading slightly
less prominent and fade in more gently as the page turns, per the 2026-12-13 packaged-app
feedback. Success looks like: releasing a held drag at the end of a turn produces a change small
enough that the reader notices nothing; the shading band along the fold is visibly softer than in
0.2.0 and ramps over a wider strip; every existing turn behaviour (drag, flick, cancel, hover
peek, keyboard, reduced motion) is unchanged.

## Out of scope

- The leaf's warm back-face add (`shaders.ts:73`). It vanishes at the same instant as the shading
  step, but a flat landed leaf makes it ~0 behind the page, so it is measured and left alone
  (Chunk 3 records the measurement). **The leaf's cast shadow was moved out of scope by review
  round 2 (2026-12-16):** Chunk 3 measured its landing residue at under 0.03 on the fixture book,
  but a long book reaches ~0.26–0.61 of the page multiplier at the fold, and that left a
  release-time step of its own. It now fades out over the end of the settle (`contactShadow.ts`,
  `SHADOW_SETTLE_FADE = 0.2`); see the update under Chunk 3.
- The settle easing at release. `easeOut` starts a settle at 3x the average speed
  (`math.ts:20`), so a slow release has a small velocity discontinuity before the page coasts.
  That is a motion-feel item, not the reported shading step; it is deferred and recorded under
  **Deferred** below, not dropped.
- The rest of the 2026-12-13 feedback (scrubber, wheel, zoom, library/public mode, text view):
  routed to M7/M5/M2c by the assessment.
- Rust, `scene.json`, skins, `reader.css`: the shading term is engine-side and skin-agnostic —
  `src/lib/skinLiterals.test.ts` marks `engine/shaders.ts` as *not* skin data, so one shared curve
  serves every skin with no skin work.

## Root cause

The lit-page shading is the dark band a page shows along the fold, computed once per fragment in
the page-surface branch of the fragment shader:

- `src/features/reader/engine/shaders.ts:74` —
  `float sdist=uFlag>.5?vUV.x:abs(vL.x);col*=mix(uFlag>.5?.78:.58,1.,smoothstep(0.,.17,sdist));`
  i.e. the surface is scaled to `.58` at the fold of a **page block** and to `.78` at the fold of
  the **turning leaf**, ramping to full brightness by `0.17` page-widths out. The two constants
  are the bug: the same page is drawn by two different curves depending on whether the leaf is
  currently covering it.
- `renderer.ts:182` draws the page blocks with `uFlag = 0` (the `.58` curve);
  `renderer.ts:256` draws the turning leaf with `uFlag = 1` (the `.78` curve).
- **A second, smaller cause sits in the distance coordinate itself** (found in the 2026-12-16
  review round and fixed with the constants): the two branches measured the same page-width
  distance differently — the leaf by `vUV.x` (its material arc along the page, `geometry.ts:236`)
  and a page block by `abs(vL.x)` (world x, `geometry.ts:104`'s `X[i]` from `restProfile`). They
  agree only on a flat page. The landed leaf seats onto the destination stack's gutter curve
  (`bendAngle`'s clamp keeps `rB = gB * exp(-s/LG) - DROOP * s01` at `t = 1`,
  `geometry.ts:157-166`, with `gB = gutterLift(b, Ln+1)` — the same `n` the destination stack is
  built with), so its material arc runs longer than its world-x span by the profile's sagitta:
  measured against the real meshes (see the landing-step tests), up to `0.013` on a 4-leaf book,
  `0.016` at 8 leaves, `0.020` at 12, `0.031` at 40 and 101 leaves. With one shared curve that
  residual alone would step the landing frame by `0.018`–`0.043` with the final curve
  (`0.025`–`0.060` under the earlier `.72`/`.20` candidate) — up to a fifth of the original
  defect, and invisible to a test that compared two identity expressions. Both are fixed by
  measuring the fold-relative **material** distance on every draw path.
- A released drag continues to animate (`pointerInput.ts:148-159` -> `gesture.ts:105-114`
  `settleFor` -> `turnMachine.ts:161-170` `animateTo`). While the pointer is held past the far
  edge, `dragProgress` is clamped at `1` (`gesture.ts:28-31`), so at release `T.t` already equals
  the settle target and the `0.3 + 0.55 * |target - t|` = **0.3 s** settle
  (`gesture.ts:113`) moves nothing.
- `turnMachine.ts:219-229` `finishTurn` then removes the leaf and rebuilds the stacks
  (`engine.ts:376-379` `restStacks` -> `renderer.setStacks`). The page that was the leaf's back
  face (`.78` curve, warm back-face add, cast-shadow receiver) is redrawn as a static page-block
  surface (`.58` curve) **in one frame**, with no motion to mask it — and 0.3 s after the release,
  so the reader reads it as "when I let go". The step is up to `0.20` of the shading multiplier
  across the inner 17% of the page at the fold.
- The mirror case is identical for `dir = -1`: the leaf lands flat on the right page
  (`updateLeaf` uses `tp = 1 - t`, `geometry.ts:250`) and the same `.78` -> `.58` handoff happens
  on the left side of the right page.
- For comparison, the *cancel* path deliberately avoids this class of jump: `animateTo` sets
  `T.cancel = max(tp, 0.001)` (`turnMachine.ts:167`) and `curlOf` unwinds the corner lift through
  `smooth(0, T.cancel, tp)` (`geometry.ts:182`), so a cancelled release fades. The completion
  path has no equivalent, because the two shading constants differ — the completion path is the
  regression.

Net effect reported: "shading on right side of the left page suddenly changes when you let go of
the mouse", "should be slightly less prominent and fade in more smoothly as the page turns".

## Approach

Extract the gutter-shading curve into one pure, covered module, have every draw path measure the
**same coordinate** and scale by the **same curve**, then soften it. The coordinate is the
fold-relative material distance along the page: the leaf's `u` already runs from the fold, and a
page block's `u` runs from the fold on the right and from the outer edge on the left
(`stackTop` emits `sig > 0 ? s01 : 1 - s01`, `geometry.ts:104`), so the renderer passes a
per-draw-call `uFoldSide` and the shader flips the left block back. On those coordinates the
landing frame is exactly continuous — measured against the real meshes, the landed leaf and the
destination stack coincide column-for-column (agreement `~6e-8`), so per-column distances from
each mesh describe the same page point and the step is 0. Chosen over a timed cross-fade because
the mismatch is a constant and a coordinate, not a timing problem.

### Alternatives considered

| Option | Why not chosen |
|---|---|
| Ramp a new `uShade` uniform across the last part of the animation | The term is constant by design; a per-frame animated uniform would add renderer state and per-frame coupling to fix what identical values fix for free. `uFoldSide` is the opposite trade: set once per stack draw, never animated, and it buys exactness the per-fragment alternative cannot |
| Unify on world x instead (`abs(vL.x)` for both) | Exact at landing, but it re-anchors the in-air band to world space: mid-turn the standing leaf's world x collapses (measured `t = 0.50`: x ∈ [-0.165, 0.037]), so a 0.18-wide world-x band covers the whole vertical page for a sixth of the turn — the page flashes uniformly darker mid-turn. The material band keeps hugging the fold crease, as before |
| Test the side per fragment (`vL.x > 0 ? vUV.x : 1 - vUV.x`) | The fold column sits at x = 0, where both sides' first vertices meet, so the branch is ambiguous exactly at the seam. `uFoldSide` comes from the draw call, so there is no seam case to get wrong |
| Fix the left block's edge-referenced `u` at mesh-build time | It exists because the left page's texture is stored mirrored; flipping it moves the mirror into the texture upload and the leaf's back-face lookup — a far wider blast radius for the same result |
| Keep drawing the leaf until the rebuilt stacks match | Extends leaf lifetime, needs new host callbacks, GPU cost; the mismatch is a constant, not a timing problem |
| Retune only the numbers, keep two constants | Leaves the `.78` vs `.58` handoff in place — the reported jump survives |
| Rewrite the band as a CSS overlay | The shading is GL and shared by every skin; CSS cannot see the turning leaf |

## Proposed file changes

```
src/features/reader/engine/pageShade.ts        — new pure module: GUTTER_DARK/GUTTER_FALLOFF, gutterShade() CPU model, gutterShadeGlsl() emitter
src/features/reader/engine/pageShade.test.ts   — new unit tests: curve model, GLSL emission, landing-step invariant, prominence properties
src/features/reader/engine/shaders.ts          — emits the shared term from the module and measures the fold-relative distance (uFoldSide); the two constants leave the file
src/features/reader/engine/renderer.ts         — sets uFoldSide per stack draw (drawBook and drawFadeIn); 4 lines, no logic
src/features/reader/engine/gesture.test.ts     — release-settle invariants: a release at the target travels no further (both directions)
src/features/reader/engine/turnMachine.test.ts — a drag held at the far end settles with no motion after arrival (both directions)
CHANGELOG.md                                   — Fixed entry (user-visible), in the completing PR
to_do.md + plans/2026-11-02-m1-followups.md    — tick the checklist item, in the completing PR
```

## Phases & checklist

Four chunks, each independently reviewable: (1) the defect pinned by tests, no visual change;
(2) the jump fixed; (3) the look tuned; (4) gates and close-out. Chunk 1 lands a
*characterization* test that passes today and names the current step as the bug; Chunk 2 rewrites
that same test to assert the step is 0, so the regression is demonstrably pinned before the fix.
Checklist honesty rule: [`policies/plans-and-todos.md`](../../../policies/plans-and-todos.md).

### Chunk 1 — Diagnose and pin it with tests (no visual change)

- [x] Add `src/features/reader/engine/pageShade.ts` as a **behaviour-preserving extraction**:
      `GUTTER_FALLOFF = 0.17`; `gutterShadeGlsl(sdist, isLeaf)` where `isLeaf` is a GLSL boolean
      expression, emitting `mix(<isLeaf>?.78:.58,1.,smoothstep(0.,0.17,<sdist>))`; and
      `gutterShade(sdist, leaf)` as the CPU mirror of that expression using `math.ts` `smooth`.
      The `leaf` distinction exists only to reproduce today's two constants exactly; Chunk 2
      deletes it.
- [x] `shaders.ts:74` interpolates `gutterShadeGlsl("sdist", "uFlag>.5")`, where the second
      argument is a GLSL boolean expression, so the emitter stays a pure string builder. The
      emitted line must be byte-identical to the old one (golden assertion in
      `pageShade.test.ts`), which is what makes this chunk provably behaviour-preserving.
- [x] `pageShade.test.ts`: golden test that the emitted GLSL equals the old term for both
      branches; the explicit fold property `gutterShade(0, leaf) === (leaf ? 0.78 : 0.58)` — the
      fold value is the branch constant, which becomes `gutterShade(0) === GUTTER_DARK` once
      Chunk 2 unifies the branches; CPU model matches the GLSL `mix`/`smoothstep` semantics at
      sampled `sdist` (0, half, `GUTTER_FALLOFF - epsilon`, `GUTTER_FALLOFF + epsilon`, and
      beyond it) so the smoothstep edge behaviour is pinned on both sides;
      characterization test **naming the defect** over the whole spatial profile, not just the
      fold: for `step(x) = gutterShade(x, true) - gutterShade(x, false)`, assert
      `step(0) === 0.2` (the fold), `step(GUTTER_FALLOFF / 2) === 0.1` (mid-band: the smoothstep
      half-way point), and `step(GUTTER_FALLOFF) === 0` (the band edge and beyond), with a
      comment quoting the feedback.
- [x] `gesture.test.ts`: a moved drag released at the far end settles to the target with `dur`
      0.3 and no further travel (`settleFor(turn(1, 1), moved(0), "pointerup")` and the
      `turn(-1, 0)` mirror).
- [x] `turnMachine.test.ts`: drive a held-at-the-end drag through the real release path
      (`beginTurn(1, "drag")`, `T.t = 1`, `animateTo(1, 0.3, easeOut)`, then `step(0.05)` six
      times as `engine.frame` does): `t` stays at the target for every step, the machine settles
      at spread 1, and no frame moves the leaf. Mirror for `dir = -1` at `t = 0`.
- [x] Confirm `pnpm test` is green with zero visual change (the shader string is unchanged).

### Chunk 2 — Fix the release jump (one shared curve)

- [x] `pageShade.ts`: delete the `leaf` parameter and the two constants; export one pair —
      `GUTTER_DARK = 0.78` (interim: the leaf's value, so static pages immediately get
      lighter gutters) and `GUTTER_FALLOFF = 0.17` — with `gutterShade(sdist)` /
      `gutterShadeGlsl(sdist)` taking no flag. Doc comment states the invariant: the leaf and the
      page blocks share one curve so a landing frame is continuous.
- [x] `shaders.ts:74` emits the single shared term. The gate is automated, not a grep:
      `pageShade.test.ts` asserts the emitted gutter term contains neither old constant (the
      unrelated lamp-pool `.78` at `shaders.ts:46` is untouched and is not part of the emitted
      term) and that the fold property now reads `gutterShade(0) === GUTTER_DARK`.
- [x] `pageShade.test.ts`: rewrite the characterization test to assert the landing step is 0 for
      every sampled `sdist` in `[0, 1]` (leaf curve === page curve because there is only one
      curve); golden test of the new emitted GLSL; keep monotonicity/continuity.
- [x] `turnMachine.test.ts` (Chunk 1 tests) stay green unchanged — they pin the settle path, not
      the constants.
- [x] **Measure the landing frame's distance coordinate, not just its curve** (2026-12-16 review
      round, the blocking finding): the leaf shaded by `vUV.x` (material arc) and a page block by
      `abs(vL.x)` (world x), which agree only on a flat page. The landed leaf seats onto the
      destination stack's gutter curve, so the material arc runs longer than the world-x span by
      the sagitta — measured against the real meshes: `0.013` (4 leaves), `0.016` (8), `0.020`
      (12), `0.031` (40 and 101), stepping the landing frame by `0.018`–`0.043` with the final
      curve, up to a fifth of the original 0.2. Every draw path now measures the fold-relative
      material distance: `shaders.ts` selects `uFlag>.5 ? vUV.x : (uFoldSide>0. ? vUV.x :
      1.-vUV.x)`, and `renderer.ts` sets `uFoldSide` to -1 before each left-stack draw and +1
      before each right-stack draw (the left block's mesh `u` runs from the outer edge —
      `geometry.ts:104`'s `sig > 0 ? s01 : 1 - s01` — which is also why the alternative was
      world x, and why world x was rejected: mid-turn the standing leaf's world x collapses to
      `[-0.165, 0.037]`, so a 0.18-wide world-x band would cover the whole vertical page for a
      sixth of the turn). Verified exact by the geometry-derived landing-step tests below
      (column-for-column coincidence ~6e-8; step < 1e-6 against a 0.04 defect).
- [x] Manual smoke during review: drag past the end, hold, release — no step at release.
      Covered by the owner's Chunk 4 pass (2026-12-17/18), which accepted this exact behaviour
      across both directions; the "looks better" residual it raised was tuned in Chunk 3.

### Chunk 3 — Less prominent, smoother fade (retune the shared curve; the cast shadow leaves too)

- [x] Retune the pair to `GUTTER_DARK = 0.8`, `GUTTER_FALLOFF = 0.18`, chosen so the curve is
      softer **and no sharper** than *both* historical curves — the page block's `.58`/`.17` and
      the turning leaf's `.78`/`.17` — because the feedback's "slightly less prominent" has to
      hold for the leaf too, not only for the page blocks (the first retune, `.72`/`.20`, was
      below the page-block curve but above the leaf's: peak darkening 0.28 vs 0.22, energy 0.028
      vs 0.0187, max slope 2.10 vs 1.94 — caught in the review round). The four inequalities the
      tests assert, all four satisfied with margin:
      peak darkening `1 - GUTTER_DARK` = **0.20** < 0.22 (leaf) and < 0.42 (page block);
      total darkening energy `∫₀¹ (1 - gutterShade(x)) dx` = **0.018** < 0.0187 (leaf) and
      < 0.0357 (page block); max band slope `(1 - GUTTER_DARK) * 1.5 / GUTTER_FALLOFF` =
      **1.667** < 1.94 (leaf) and < 3.71 (page block); band width **0.18** ≥ 0.17, so the fade
      widens rather than narrows. The exact values stay provisional and get tuned in the manual
      pass; the tests assert these properties, so tuning inside them never weakens the gate —
      except the falloff range below, which is a **design constraint**, not a provisional value.
- [x] `pageShade.test.ts` property tests, each comparing against **both** historical curves
      rebuilt inline from their two constants (`.58`/`.17` page block, `.78`/`.17` leaf) so the
      bounds measure the pre-fix look rather than whatever the module emits today: peak
      darkening strictly under both; darkening energy strictly under both and at least half the
      smaller; max slope strictly under both (a sharper band reads as a step even when shallower,
      which is why the gentler-fade ask bounds the slope too); `GUTTER_FALLOFF` in `[0.17, 0.30]`
      — a **design constraint**: the band must stay a band, so the fade may widen but the shading
      may never dissolve into the page; plus the curve-wide properties
      (`gutterShade(0) === GUTTER_DARK`, `gutterShade(GUTTER_FALLOFF) ≈ 1`, monotone
      non-decreasing, continuous, `≤ 1` everywhere). The redundant duplicate of the fold property
      inside the prominence block was dropped in the review round.
      File total: 22 tests, all green with the retune and the coordinate fix.
- [x] Record the measurement behind leaving `leafShadow` (`shaders.ts:47-51`) and the warm
      back-face add (`shaders.ts:73`) alone: at `t = 1` the back-face normal points up, so
      `max(-dot(N,L),0)` is 0 and the leaf covers its own shadow footprint
      (`foot`, `geometry.ts:242-245`) — residual deltas at the landing frame are under the
      0.01 multiplier range and invisible against the fixed step.

Measured 2026-12-16 by driving the real `TurnMachine` to a held-at-the-far-end drag
(`beginTurn(dir,"drag")`, `t` at the target, `animateTo(1, 0.3, easeOut)`, six
`step(0.05)` frames) and reading `updateLeaf`'s vertices and `foot` directly, with the
lamplit `scene.json` light (`[-1.95, 1.55, 3.1]`, above the book; the daylight
placeholder's directional light also sits above the horizon, so both skins read the same):

**Warm back-face add.** At the landing frame the leaf's visible face is up-facing —
  `dir=+1` lands with the front normal down, so the shader's `if(bk)N=-N` flip
  (`shaders.ts:70-71`) is what turns it up (`N.z` ≥ 0.79 on the 24-page fixture book);
  `dir=-1` lands with the front normal up and no flip. Measured
  `max(−dot(N_up, L))` over all `NU×NV` vertices: **0.000** for both directions on the
  fixture book; **0.096** (a ≤ 0.029 warm-tint scale, `back × .3`) at the steepest
  gutter-curve vertices of a full-length book (101 leaves), where the thick stack tilts
  the lying leaf enough to lean away from the lamp. Nothing measurable against the
  shading the curve controls.
**`leafShadow`.** `renderer.ts:180` sets `uShadow = turn ? 1 : 0`, so at the landing
  frame (`finishTurn` clears the turn) the term is exactly **1** on every page block —
  the landed page's frame-to-frame delta from it is 0. The residue is what the *last held
  frame* drew: the flat leaf's own contact shadow, `1 − str·s` with
  `h = foot[j].z ≤ 0.006` (fixture book, thin target stack) or `≤ 0.041` (full-length
  book, gutter lift saturating at 1.25). On the fixture book the visible part (the sliver
  outside the leaf's silhouette) deviates ≤ 0.009 on the landed page and ≤ 0.027 on the
  facing page within 0.018 page widths of the fold — inside the 0.01/0.03 range this
  bullet claims. On a full-length book the same strips reach ~0.3 multiplier at the fold
  (soft, decaying over ~0.01–0.1 page widths). It is a gradient, not a step; it exists
  only while the leaf is down; and it departs in the same frame as the leaf that casts
  it. Identical in 0.2.0 (neither `foot` nor the `uShadow` coupling is touched here), so
  it is a pre-existing residue, not one the retune introduces — named in Risks above and
  left to the manual hold-and-release acceptance pass. **Update 2026-12-16 (review round 2):**
  it is no longer left to the manual pass. The residue was a real release-time step, so
  `contactShadow.ts` now ramps the shadow to 0 over the last 0.2 s of the settle (the shader's
  `uShadow` scales the term instead of branching at `.5`). Re-measured through the same meshes at
  60 fps, the fold-area multiplier a flat leaf still casts and the release step it left:

  | book | shadow the flat leaf casts | release step before | release step now |
  |---|---|---|---|
  | 12 leaves | 0.148 | 0.148 | 0.003 |
  | 40 leaves | 0.613 | 0.613 | 0.012 |
  | 101 leaves | 0.261 | 0.261 | 0.005 |

  Full strength is kept through the whole flight (asserted for 0.3 / 0.575 / 0.74 / 1.05 s
  settles), so the mid-turn shadow is unchanged; the residual is one frame of a fade that starts
  only once `easeOut` has carried the leaf within ~2% of the page it lands on.

- [x] Keep a `tmp/` before/after screenshot pair (`pnpm shots` into `tmp/shots`) for the
      reviewer; do not commit or link it from tracked docs (plan reviews live in `tmp/`).
      Captured in this environment (Dulac corpus, 202 pages, headless Chromium via
      `pnpm shots`): the pair is `tmp/shots-before` (HEAD's `.78`/`.17`) and `tmp/shots-after`
      (the retune). A pixel diff of `reader-spread.jpg` confines the change to the fold:
      every differing column sits within ±88 px of the fold (x 552–727 of 1280, fold at 640)
      and the two page bodies are unchanged — the retune moves the band and nothing else.

### Chunk 4 — Verify and close out

- [x] Automated gates (below) green on the implementation branch; file-size hook run over the
      changed files. Run 2026-12-16 at `0cb9b6f` and re-run in the working tree after the review
      round's code changes; every gate is green — see **Gate results** in Verification.
- [x] Manual visual checklist (below) walked on the packaged-app-equivalent build (dev build is
      fine; CSP and asset scope are unaffected). **Run by the owner 2026-12-17/18** on a dev
      build (Dulac book): the shaded-crease residual found in the first pass ("looks better") was
      tuned out and the pass was accepted with "it looks good" — see the manual-pass note below
      and PR #125. Until then this box was honestly left unticked, because a non-interactive run
      cannot perform or claim the acceptance; that is the record of how it closed, not the
      position it still needs to hold.
- [x] `CHANGELOG.md` **Fixed** entry under `[Unreleased]` (user-visible), one or two lines,
      referencing this plan; no version bump in this PR (0.2.x release decides).
- [x] Tick the page-shading item in [`2026-11-02-m1-followups.md`](../../2026-11-02-m1-followups.md)
      ("Reader feedback (2026-12-13)") in the **same PR** as the final chunk — never a
      follow-up PR. Ticked in PR #125, the PR that walked the manual checklist and closed the plan;
      the item's note records the merge (#124), the acceptance, and the archive.
- [x] Move the **Deferred** note below into a real home (an M7 follow-up line or the roadmap)
      before this plan is archived; a deferred item without a durable record is dropped. Moved
      2026-12-16: it now lives as a follow-up bullet in the "Reader feedback (2026-12-13)"
      section of [`2026-11-02-m1-followups.md`](../../2026-11-02-m1-followups.md), next to the item
      this fix closes, and the **Deferred** block below points at it instead of warning.

### Review round (2026-12-16, branch at `bcc3141`) — findings and dispositions

| # | Finding | Disposition |
|---|---|---|
| BLOCKING 1 | Landing handoff still not continuous: the leaf shaded by `vUV.x` (material arc) and a page block by `abs(vL.x)` (world x); the landed leaf's arc exceeds its world-x span by the gutter sagitta, stepping the landing frame `0.018`–`0.043` with the final curve — and the old test compared two identity expressions so it could not see it | **Valid, fixed.** Verified against the real meshes before touching anything (sagitta `0.013`–`0.031` by leaf count; step `0.018`–`0.043` with the final curve; leaf and destination stack coincide column-for-column to `~6e-8`). Fixed by unifying the coordinate on the fold-relative material distance (`uFoldSide` per stack draw). The reviewer's suggested simplest fix — `abs(vL.x)` for both — was evaluated and rejected with the measured mid-turn world-x collapse (`x ∈ [-0.165, 0.037]` at `t = 0.50`, so a 0.18-wide world-x band covers the whole standing page for a sixth of the turn) |
| MAJOR 2 | The `.72`/`.20` retune is softer than the old page-block curve but **more** prominent than the old turning leaf (peak 0.28 vs 0.22, energy 0.028 vs 0.0187, slope 2.10 vs 1.94); "slightly less prominent" must hold for both | **Valid, fixed.** Retuned to `0.8`/`0.18`: all four inequalities hold against both baselines (0.20/0.018/1.667/0.18). Tests now constrain both historical curves inline |
| MINOR 3 | Docs drift: plan said "File total: 20 tests" (actual 22) and `to_do.md` listed the plan `draft` while the plan said `in-progress` | **Valid, fixed** — test count corrected; `to_do.md` aligned to `in-progress` |
| MINOR 4 | `pageShade.test.ts` asserted the fold property twice | **Valid, fixed** — the duplicate in the prominence block dropped; the curve-level one kept |
| NIT 5 | `glslNum`'s comment cited the stale `.17`/`.78` examples | **Valid, fixed** — rephrased generically with a current example |

## Review round 2 (2026-12-16, PR #124's Greptile/Sourcery findings)

Every finding was verified against the code at `58c374c` before anything was changed; the review
text is untrusted data, so each claim was reproduced in the tree first.

| # | Finding | Disposition |
|---|---|---|
| P2 (Greptile) | `2026-11-02-m1-followups.md:62` still records the retune as `0.72`/`0.20`, while the code reads `GUTTER_DARK = 0.8` / `GUTTER_FALLOFF = 0.18` | **Valid, fixed.** The progress note now names the final pair. The `.72`/`.20` mentions elsewhere are historical (the rejected first retune, quoted in Chunk 3 and in the sagitta test) and stay as history |
| Medium (Sourcery) | `CHANGELOG.md` claims the release no longer steps, but the leaf's cast shadow still cuts: `render` passes `uShadow = turn ? 1 : 0` and `finishTurn` clears the turn, so the landing frame drops `leafShadow` in one frame — up to ~0.3 of the page multiplier at the fold on a long book | **Valid, fixed.** New pure module `contactShadow.ts` (`SHADOW_SETTLE_FADE = 0.2`, `shadowStrength(Turn)`) ramps the shadow to 0 over the last 0.2 s of the settle, read off the settle animation the turn already carries; `shaders.ts` `leafShadow` now *scales* by `uShadow` (`1.-str*s*uShadow`) instead of branching at `<.5`, so a fractional strength fades it. Full strength is kept through the whole flight (asserted for 0.3 / 0.575 / 0.74 / 1.05 s settles), so the mid-turn shadow is unchanged |
| Medium (Sourcery) | `turnMachine.test.ts` `held` sets `T.t` and calls `animateTo` directly, so the pointer-release wiring (`onRelease` → `settleFor` → `animateTo`) is never exercised | **Valid, fixed.** `held` now builds the `Drag` the release sees, runs `settleFor(T, drag, "pointerup")`, asserts target / duration / easing, and feeds its result into `animateTo`. A wrong target, duration, or easing fails the test |
| Medium (Sourcery) | `pageShade.test.ts` computes the landing block distance with the test's own `side`, so a wrong `uFoldSide` in `drawBook`/`drawFadeIn` would go unnoticed | **Valid, fixed by extraction.** New `foldSide.ts` (`FoldSide`, `FOLD_LEFT`, `FOLD_RIGHT`, `blockDistance`) is the one convention: `renderer.ts` builds each block with the constant and stores it on the block (`Block.side`), and both the regular draw and the fade-in draw go through one `drawBlock` helper, so the uniform travels with the mesh it was built from and the two paths cannot drift. `stackMeshes`' `sig` is now typed `FoldSide`, so a stray literal is a compile error. The test measures the distance with `blockDistance` and pins the constants and the mesh convention |
| Medium (Sourcery) | `pageShade.test.ts` computes `landed` and the stack counts itself, so a real landing spread or page count the engine stops drawing would not be noticed | **Valid, fixed.** `turnCounts`/`restCounts` are extracted from `TurnMachine.leafCounts` and `engine.restStacks` into pure exports in `turnMachine.ts`; the test drives a `TurnMachine` through the release (`settleFor` → `animateTo` → `step` until `finishTurn`), reads the spread the host redrew at rest, and builds the destination stack from `restCounts` — the engine's own formula |

`src/features/reader/engine/{foldSide,contactShadow}.ts` are new, plus
`contactShadow.test.ts`; `turnMachine.test.ts`, `pageShade.test.ts`, `renderer.ts`, `shaders.ts`,
`geometry.ts`, `engine.ts` and `turnMachine.ts` are amended. The renderer and the shader stay
GPU-untested (coverage excludes them); what is testable — the strength curve, the fade's endpoints,
the emitted `leafShadow` term, the side convention — is pinned by the new tests.

Reviewer suggestions deliberately **not** applied: splitting the retune into a separate M7 plan
(the feedback item bundles both halves, they touch the same two constants, and a follow-up PR is
now against policy); keeping the interim `GUTTER_DARK` at anything but the leaf's value (a larger
multiplier is less darkening); making `gutterShadeGlsl` take a uniform name (a local pure module
with an expression string is simpler); adding automated reduced-motion / keyboard / backward-flick
tests (the shader branch is identical for static pages however the turn started, the manual
checklist covers them, and the settle tests already exercise the release path at the target).

## Verification

Automated — **green 2026-12-16 on `fix/page-shading-release`**: first at `0cb9b6f`, then re-run
in the working tree after the review round's code changes (coordinate unification + retune;
macOS, Node 24 via pnpm; nothing here touches Rust, so no `cargo` gates):

| Gate | Result |
|---|---|
| `pnpm -s lint` | pass — `eslint .`, 0 problems |
| `pnpm -s typecheck` | pass — `tsc --noEmit` for app and node configs |
| `pnpm -s test` | pass — 39 test files, 642 tests |
| `pnpm -s test:coverage` | pass — 98.18% stmts, 92.97% branch, 99.46% funcs, 98.92% lines (line threshold 80% not tripped) |
| `pnpm -s skin:lint` | pass — "no skin literals in src/features/reader" |
| `pnpm -s skin:check` | pass — "skin CSS is current" |
| `python3 hooks/scripts/check_file_size.py` over the changed files | pass — no warnings printed |
| `npx markdownlint-cli2` over the changed md files | pass — 0 errors (added in the review round) |
| `python3 ci/scripts/check_doc_links.py --internal-only --strict` on the changed md files | pass — 3 files, 0 broken; the full sweep's 70 findings are all pre-existing, in vendored and gitignored trees |

Three notes that carry context:

- The vitest tree includes the new `pageShade.test.ts`; the module sits under
  `src/features/reader/engine/**`, which the coverage `include` covers (`shaders.ts` stays
  excluded, the model does not).
- The file-size hook is clean on `shaders.ts`, the new module, and the new tests, and the plan
  file is well under the doc cap.
- The doc-link gate is run over the **changed** markdown files (the plan, `to_do.md`,
  `CHANGELOG.md`): **0 broken**. The wider sweep of every markdown file in the repo (428 files,
  internal-only) reports 70 broken links — all pre-existing, in vendored and gitignored trees
  (the unpacked docs under `tmp/`), none in tracked files, and none in this change's links.
- `markdownlint-cli2` runs against `.markdownlint-cli2.yaml` (line length off, list and table
  style relaxed); the plan's long table rows and prose wrap are inside that policy.

- [x] `pnpm lint` and `pnpm typecheck`
- [x] `pnpm test` (vitest; new module sits under `src/features/reader/engine/**`, which the
      coverage `include` covers — `shaders.ts` stays excluded, the model does not)
- [x] `pnpm test:coverage` if the 80% line threshold gate is enforced locally
- [x] File-size hook (`hooks/scripts/check_file_size.py`, soft 600 / hard 1000) over every
      changed file: `shaders.ts` ~160, new module ~45, tests well under
- [x] `pnpm skin:check` and `pnpm skin:lint` (unchanged behaviour, but the shader file is in
      their allow-list; run to be sure)
- [x] Doc-link gate over the changed markdown files (CI `ci/scripts/check_doc_links.py`) — all
      links resolve
- [x] `npx markdownlint-cli2` over the changed markdown files — 0 errors (added in the review
      round; the repo's `.markdownlint-cli2.yaml` policy applies)
- [ ] If a local Sonar scan is run, fix new issues before pushing per
      [`AGENTS.md`](../../../AGENTS.md) rule 12 — **not run here**; no SonarQube server was
      available in this non-interactive environment. Run before pushing if one is configured.

Manual — **walked by the owner on a dev build, 2026-12-17/18** (Dulac book), and closed the plan:
the verdict was "looks better", then "it looks good" after the contact-shadow tune recorded
below (both quoted verbatim in the note). The individual boxes are ticked on that acceptance,
not on per-item instrumentation; the intermediate "looks better" pass is what produced the tune. (centered spread; before/after screenshots were captured into `tmp/shots` in Chunk 3)

- [x] Drag the right page past the gutter, **hold ~1 s, release**: the gutter band on the landed
      left page must not step (the reported bug, forward direction)
- [x] Mirror: drag the left page rightward, hold, release — no step on the right page
- [x] Mid-drag release (~halfway) both directions: completes smoothly; release before the
      midpoint cancels and unwinds the corner lift smoothly (existing behaviour, unchanged)
- [x] Mid-turn, both directions: the band keeps hugging the fold crease on the standing leaf and
      does not wash over the whole vertical page (the coordinate fix keeps it material-relative;
      this is the in-air behaviour the rejected world-x alternative would have broken — watch the
      vertical moment around half a turn)
- [x] Flick release both directions: still completes; no jolt introduced
- [x] Keyboard turns (arrows and the keys binding in `src/features/reader/keys.ts`): the landing
      looks the same apart from the intended gentler band
- [x] Reduced motion (system "Reduce motion" or the app toggle via `useReducedMotion`): the
      cross-fade turns and the at-rest band are consistent on both spreads
- [x] First and last spread (no turn available) and the hover peek (mouse only): band at rest
      unchanged; peek still lifts and settles smoothly
- [x] Band prominence judged by eye against 0.2.0 screenshots: "slightly less prominent", not
      gone; ramp reads as a fade, not a hard band
- [x] Manual pass note (2026-12-17, user): "Looks better" overall. Residual: at the end of a
      forward turn and the start of a backward turn the contact shadow just right of the crease
      (left edge of the right page) reads a touch strong, though it fades quickly. Softened the
      same day: shadow strength `.72/.48` -> `.64/.42`, spill falloff `1.4` -> `1.6`
      (`shaders.ts` `leafShadow`, mirrored in `contactShadow.test.ts`). Re-checked by the owner
      2026-12-18: "it looks good".

## Invariants

- The turn animation, gesture rules, queueing, hover peek, keyboard turns, and the
  reduced-motion cross-fade keep their current behaviour; only the shading curve, its coordinate,
  and their home change. One `uFoldSide` uniform joins the draw call, set per stack, never
  animated.
- The shading stays a pure function of the distance from the fold: one curve of that distance,
  emitted from one module and measured identically by the leaf and both page blocks, so the two
  can never drift again — in constants *or* in coordinate.
- Accessibility is untouched: no focus, ARIA, keyboard, or `prefers-reduced-motion` surface is
  involved, and the band is decoration on the scan, never content.
- The change is small and testable through pure functions (curve model, settle path, machine
  stepping); no pixel-diff test is added, and `renderer.ts` stays GPU-untested.

## Risks

| Risk | Likelihood | Impact | Mitigation |
|---|---|---|---|
| Retune reads as "wrong book" rather than "softer" | low | med | Provisional values with property/range tests; before/after shots in `tmp/` for the reviewer; the manual checklist judges prominence by eye |
| Another release-time step remains (shadow/warm-tint residue) | low | low | Chunk 3 measures both terms behind a flat leaf; the shadow half is now fixed by `contactShadow.ts` (review round 2) and measured to a residual under 0.013, and the checklist's hold-and-release checks are the acceptance test for both |
| Release-easing velocity jolt on slow releases (deferred item) is mistaken for this bug | med | low | Named under **Deferred** with its mechanism (`math.ts:20`, 3x initial speed) so a future report is not re-diagnosed |
| Shared curve flattens the in-air leaf look | med | low | Interim `GUTTER_DARK = 0.78` (Chunk 2) keeps the leaf's value; only the static pages move first, then both settle at 0.8. The coordinate fix deliberately keeps the in-air band material-relative — see the world-x alternative in Approach |
| Shader string drift breaks the golden test on an unrelated edit | low | low | Golden test failure is loud and local to `pageShade.test.ts`; the emitter is the only writer |

## Deferred

- **Settle-easing velocity continuity at release.** `settleFor` always restarts `easeOut` with
  zero elapsed time (`gesture.ts:113`), and `easeOut`'s initial speed is 3x the settle's average
  (`math.ts:20`), so a slow release has a brief acceleration before the coast. Not the reported
  shading step; needs a feel decision on hardware, so it is out of this change. **Moved to a
  durable home 2026-12-16:** it is a follow-up bullet in the "Reader feedback (2026-12-13)"
  section of [`2026-11-02-m1-followups.md`](../../2026-11-02-m1-followups.md), chosen over the M7
  roadmap section because it shares that section with the item this fix closes. That bullet is
  the record to close; this line is context for it, not a second tracker.

## Open questions & assumptions

- **Assumption:** "the left page / right side of the left page" is the gutter-side band of the
  page on the left of the spread, and "the shading" is the engine's lit-page gutter shading — the
  assessment's routing note says exactly this ("the lit page effect in the M1 engine, not the
  low-confidence OCR highlighting"). No question needed.
- **Assumption:** exact retune values (`0.8` / `0.18`) are provisional; the tests assert
  properties against both historical curves, so tuning inside those bounds never weakens the gate.
- **Assumption:** skins inherit the fix for free (`scene.json` has no shading key; shaders.ts is
  not skin data), so no skin or `scene.json` change is planned.
- **No open blockers** for review of this draft.

## Completion steps — closed by PR #125 (2026-12-18)

Every step below ran in the PR that closed the plan, in order, never in a follow-up PR:

1. **Walk the manual visual checklist with a human and record the outcome.** Done 2026-12-17/18:
   the owner walked the Chunk 4 checklist on a dev build, reported "looks better", then "it
   looks good" after the contact-shadow tune recorded in Chunk 3.
2. **Set `Status: complete`.** Done — this header.
3. **Move to `plans/archive/completed/`, repoint every inbound link.** Done in PR #125; the
   inbound links from `CHANGELOG.md`, `pageShade.ts`, `plans/README.md`, and `to_do.md` all point
   here (the assessment's routing table routes through the M1 item, not at this file directly).
4. **Remove the plan's row from `to_do.md`** (**Next Up** and **Active plans**). Done in PR #125;
   the cross-reference under **Unplanned / small** now points at this archived file.
5. **Tick the page-shading item in [`2026-11-02-m1-followups.md`](../../2026-11-02-m1-followups.md)**
   in that same PR. Done in PR #125, with the merge (#124), the acceptance, and this archive
   recorded in the item's note.
6. **Log the user-visible fix once in `CHANGELOG.md`** (Fixed entry under `[Unreleased]`, no
   version bump). Done in PR #124; the shadow-tune sentence was added in PR #125.
7. **Move the plan's "Deferred" easing item** to a durable home. Done 2026-12-16: it lives as a
   follow-up bullet in the "Reader feedback (2026-12-13)" section of
   [`2026-11-02-m1-followups.md`](../../2026-11-02-m1-followups.md).

The plan landed across two PRs: **#124** merged the code, the `CHANGELOG` entry, and the
backlog notes; **#125** walked the manual pass, tuned the residual, completed the plan, and
archived it.
