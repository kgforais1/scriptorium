# Plan: Fix the page-shading jump on page-turn release

Last reviewed: 2026-12-16
Date: 2026-12-16
Author: agent (plan author on `fix/page-shading-release`, branched from `main` 936e5d1)
Status: in-progress
Linked issue/PR: n/a (no GitHub work in this change; the tracker is the
[2026-12-13 reader feedback assessment](../assessments/2026-12-13-reader-feedback.md) and the
[M1 follow-ups checklist](2026-11-02-m1-followups.md) item that owns it)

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

- The leaf's cast shadow (`leafShadow`, `shaders.ts:47-51`) and the leaf's warm back-face add
  (`shaders.ts:73`). Both vanish at the same instant as the shading step, but a flat landed leaf
  makes each of them ~0 behind the page, so they are measured and left alone (Chunk 3 records the
  measurement).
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

Extract the gutter-shading curve into one pure, covered module and have both draw paths emit the
*same* curve from it, then soften it. Only the mix constants unify: `sdist` stays per branch
(`vUV.x` for the leaf, `abs(vL.x)` for a page block) because both are page-width distances from
the fold, so each branch scales its surface by one shared curve of that distance. Because the two
branches scale by one curve, the frame in which `finishTurn` swaps the leaf for the static stacks
becomes visually continuous (delta 0) by construction, and the module's tests make the old
two-constant drift impossible to reintroduce. Chosen over a timed cross-fade because the mismatch
is a constant, not a timing problem: continuity by identical values needs no new uniform, no
per-frame plumbing into the renderer, and no GPU cost.

### Alternatives considered

| Option | Why not chosen |
|---|---|
| Ramp a new `uShade` uniform across the last part of the animation | The term is constant by design; a uniform adds renderer state and per-frame coupling to fix what identical constants fix for free |
| Keep drawing the leaf until the rebuilt stacks match | Extends leaf lifetime, needs new host callbacks, GPU cost; the mismatch is a constant, not a timing problem |
| Retune only the numbers, keep two constants | Leaves the `.78` vs `.58` handoff in place — the reported jump survives |
| Rewrite the band as a CSS overlay | The shading is GL and shared by every skin; CSS cannot see the turning leaf |

## Proposed file changes

```
src/features/reader/engine/pageShade.ts        — new pure module: GUTTER_DARK/GUTTER_FALLOFF, gutterShade() CPU model, gutterShadeGlsl() emitter
src/features/reader/engine/pageShade.test.ts   — new unit tests: curve model, GLSL emission, landing-step invariant, prominence properties
src/features/reader/engine/shaders.ts          — line 74 emits the shared term from the module; the two constants leave the file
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
Checklist honesty rule: [`policies/plans-and-todos.md`](../policies/plans-and-todos.md).

### Chunk 1 — Diagnose and pin it with tests (no visual change)

- [ ] Add `src/features/reader/engine/pageShade.ts` as a **behaviour-preserving extraction**:
      `GUTTER_FALLOFF = 0.17`; `gutterShadeGlsl(sdist, isLeaf)` where `isLeaf` is a GLSL boolean
      expression, emitting `mix(<isLeaf>?.78:.58,1.,smoothstep(0.,0.17,<sdist>))`; and
      `gutterShade(sdist, leaf)` as the CPU mirror of that expression using `math.ts` `smooth`.
      The `leaf` distinction exists only to reproduce today's two constants exactly; Chunk 2
      deletes it.
- [ ] `shaders.ts:74` interpolates `gutterShadeGlsl("sdist", "uFlag>.5")`, where the second
      argument is a GLSL boolean expression, so the emitter stays a pure string builder. The
      emitted line must be byte-identical to the old one (golden assertion in
      `pageShade.test.ts`), which is what makes this chunk provably behaviour-preserving.
- [ ] `pageShade.test.ts`: golden test that the emitted GLSL equals the old term for both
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
- [ ] `gesture.test.ts`: a moved drag released at the far end settles to the target with `dur`
      0.3 and no further travel (`settleFor(turn(1, 1), moved(0), "pointerup")` and the
      `turn(-1, 0)` mirror).
- [ ] `turnMachine.test.ts`: drive a held-at-the-end drag through the real release path
      (`beginTurn(1, "drag")`, `T.t = 1`, `animateTo(1, 0.3, easeOut)`, then `step(0.05)` six
      times as `engine.frame` does): `t` stays at the target for every step, the machine settles
      at spread 1, and no frame moves the leaf. Mirror for `dir = -1` at `t = 0`.
- [ ] Confirm `pnpm test` is green with zero visual change (the shader string is unchanged).

### Chunk 2 — Fix the release jump (one shared curve)

- [ ] `pageShade.ts`: delete the `leaf` parameter and the two constants; export one pair —
      `GUTTER_DARK = 0.78` (interim: the leaf's value, so static pages immediately get
      lighter gutters) and `GUTTER_FALLOFF = 0.17` — with `gutterShade(sdist)` /
      `gutterShadeGlsl(sdist)` taking no flag. Doc comment states the invariant: the leaf and the
      page blocks share one curve so a landing frame is continuous.
- [ ] `shaders.ts:74` emits the single shared term. The gate is automated, not a grep:
      `pageShade.test.ts` asserts the emitted gutter term contains neither old constant (the
      unrelated lamp-pool `.78` at `shaders.ts:46` is untouched and is not part of the emitted
      term) and that the fold property now reads `gutterShade(0) === GUTTER_DARK`.
- [ ] `pageShade.test.ts`: rewrite the characterization test to assert the landing step is 0 for
      every sampled `sdist` in `[0, 1]` (leaf curve === page curve because there is only one
      curve); golden test of the new emitted GLSL; keep monotonicity/continuity.
- [ ] `turnMachine.test.ts` (Chunk 1 tests) stay green unchanged — they pin the settle path, not
      the constants.
- [ ] Manual smoke during review: drag past the end, hold, release — no step at release.

### Chunk 3 — Less prominent, smoother fade (retune the shared curve)

- [ ] Retune the pair to `GUTTER_DARK = 0.72`, `GUTTER_FALLOFF = 0.20` (from the historical
      `.58`/`.17` static and `.78`/`.17` leaf): fold darkening drops from 42% to 28%, per-unit
      band intensity drops ~43%, and the ramp is wider so it fades in more gently. The exact
      values are provisional and get tuned in the manual pass; the tests assert properties and
      bounds, so tuning inside them never weakens the gate — except the falloff range below, which
      is a **design constraint**, not a provisional value.
- [ ] `pageShade.test.ts` property tests: peak darkening (`1 - GUTTER_DARK`) strictly below the
      old page-block curve's (0.42); total darkening energy `∫₀¹ (1 - gutterShade(x)) dx` strictly
      below the old page-block energy (`0.0357`) and at least half of it, so the band is softer
      but not erased; the fold property `gutterShade(0) === GUTTER_DARK` still holds after the
      retune; `GUTTER_FALLOFF` inside `[0.15, 0.30]` — a **design constraint**: the band
      must stay a band, so the fade may widen but the shading may never dissolve into the page;
      `gutterShade(GUTTER_FALLOFF) ≈ 1`, monotone non-decreasing, continuous, and `≤ 1`
      everywhere.
- [ ] Record the measurement behind leaving `leafShadow` (`shaders.ts:47-51`) and the warm
      back-face add (`shaders.ts:73`) alone: at `t = 1` the back-face normal points up, so
      `max(-dot(N,L),0)` is 0 and the leaf covers its own shadow footprint
      (`foot`, `geometry.ts:242-245`) — residual deltas at the landing frame are under the
      0.01 multiplier range and invisible against the fixed step.
- [ ] Keep a `tmp/` before/after screenshot pair (`pnpm shots` into `tmp/shots`) for the
      reviewer; do not commit or link it from tracked docs (plan reviews live in `tmp/`).

### Chunk 4 — Verify and close out

- [ ] Automated gates (below) green on the implementation branch; file-size hook run over the
      changed files.
- [ ] Manual visual checklist (below) walked on the packaged-app-equivalent build (dev build is
      fine; CSP and asset scope are unaffected).
- [ ] `CHANGELOG.md` **Fixed** entry under `[Unreleased]` (user-visible), one or two lines,
      referencing this plan; no version bump in this PR (0.2.x release decides).
- [ ] Tick the page-shading item in [`2026-11-02-m1-followups.md`](2026-11-02-m1-followups.md)
      ("Reader feedback (2026-12-13)") in the **same PR** as the final chunk — never a
      follow-up PR.
- [ ] Move the **Deferred** note below into a real home (an M7 follow-up line or the roadmap)
      before this plan is archived; a deferred item without a durable record is dropped.

## Verification

Automated (run on the implementation branch; nothing here touches Rust, so no `cargo` gates):

- [ ] `pnpm lint` and `pnpm typecheck`
- [ ] `pnpm test` (vitest; new module sits under `src/features/reader/engine/**`, which the
      coverage `include` covers — `shaders.ts` stays excluded, the model does not)
- [ ] `pnpm test:coverage` if the 80% line threshold gate is enforced locally
- [ ] File-size hook (`hooks/scripts/check_file_size.py`, soft 600 / hard 1000) over every
      changed file: `shaders.ts` ~160, new module ~45, tests well under
- [ ] `pnpm skin:check` and `pnpm skin:lint` (unchanged behaviour, but the shader file is in
      their allow-list; run to be sure)
- [ ] Doc-link gate over the new plan's links (CI `ci/scripts/check_doc_links.py`) — all links
      resolve from `plans/`
- [ ] If a local Sonar scan is run, fix new issues before pushing per
      [`AGENTS.md`](../AGENTS.md) rule 12

Manual (dev build, fixture or Dulac book; capture before/after into `tmp/shots`):

- [ ] Drag the right page past the gutter, **hold ~1 s, release**: the gutter band on the landed
      left page must not step (the reported bug, forward direction)
- [ ] Mirror: drag the left page rightward, hold, release — no step on the right page
- [ ] Mid-drag release (~halfway) both directions: completes smoothly; release before the
      midpoint cancels and unwinds the corner lift smoothly (existing behaviour, unchanged)
- [ ] Flick release both directions: still completes; no jolt introduced
- [ ] Keyboard turns (arrows and the keys binding in `src/features/reader/keys.ts`): the landing
      looks the same apart from the intended gentler band
- [ ] Reduced motion (system "Reduce motion" or the app toggle via `useReducedMotion`): the
      cross-fade turns and the at-rest band are consistent on both spreads
- [ ] First and last spread (no turn available) and the hover peek (mouse only): band at rest
      unchanged; peek still lifts and settles smoothly
- [ ] Band prominence judged by eye against 0.2.0 screenshots: "slightly less prominent", not
      gone; ramp reads as a fade, not a hard band

## Invariants

- The turn animation, gesture rules, queueing, hover peek, keyboard turns, and the
  reduced-motion cross-fade keep their current behaviour; only the shading constants and their
  home change.
- The shading stays a pure function of distance from the fold: one curve of that distance,
  emitted from one module and shared by the leaf and the page blocks, so the two can never drift
  again (only the mix constants unify; `sdist` stays per branch).
- Accessibility is untouched: no focus, ARIA, keyboard, or `prefers-reduced-motion` surface is
  involved, and the band is decoration on the scan, never content.
- The change is small and testable through pure functions (curve model, settle path, machine
  stepping); no pixel-diff test is added, and `renderer.ts` stays GPU-untested.

## Risks

| Risk | Likelihood | Impact | Mitigation |
|---|---|---|---|
| Retune reads as "wrong book" rather than "softer" | low | med | Provisional values with property/range tests; before/after shots in `tmp/` for the reviewer; the manual checklist judges prominence by eye |
| Another release-time step remains (shadow/warm-tint residue) | low | low | Chunk 3 measures both terms behind a flat leaf; the checklist's hold-and-release checks are the acceptance test |
| Release-easing velocity jolt on slow releases (deferred item) is mistaken for this bug | med | low | Named under **Deferred** with its mechanism (`math.ts:20`, 3x initial speed) so a future report is not re-diagnosed |
| Shared curve flattens the in-air leaf look | med | low | Interim `GUTTER_DARK = 0.78` (Chunk 2) keeps the leaf's value; only the static pages move first, then both settle at 0.72 |
| Shader string drift breaks the golden test on an unrelated edit | low | low | Golden test failure is loud and local to `pageShade.test.ts`; the emitter is the only writer |

## Deferred

- **Settle-easing velocity continuity at release.** `settleFor` always restarts `easeOut` with
  zero elapsed time (`gesture.ts:113`), and `easeOut`'s initial speed is 3x the settle's average
  (`math.ts:20`), so a slow release has a brief acceleration before the coast. Not the reported
  shading step; needs a feel decision on hardware, so it is out of this change. Recorded here
  and must move to an M7 follow-up line or the roadmap before this plan is archived.

## Open questions & assumptions

- **Assumption:** "the left page / right side of the left page" is the gutter-side band of the
  page on the left of the spread, and "the shading" is the engine's lit-page gutter shading — the
  assessment's routing note says exactly this ("the lit page effect in the M1 engine, not the
  low-confidence OCR highlighting"). No question needed.
- **Assumption:** exact retune values (`0.72` / `0.20`) are provisional; the tests assert
  properties and ranges so tuning inside them never weakens the gate.
- **Assumption:** skins inherit the fix for free (`scene.json` has no shading key; shaders.ts is
  not skin data), so no skin or `scene.json` change is planned.
- **No open blockers** for review of this draft.

## Completion steps (when status = complete)

1. Set `Status: complete`.
2. Move to `plans/archive/completed/`, repointing every inbound link (this plan is linked from
   `to_do.md` and from the assessment's routing table).
3. Log the user-visible fix once in `CHANGELOG.md`.
4. Remove the plan's row from `to_do.md` (**Next Up** and **Active plans**) in the same PR.
5. Move the **Deferred** easing item to a durable home (M7 line or roadmap).
6. Reference the completing PR in the archived plan's header.
