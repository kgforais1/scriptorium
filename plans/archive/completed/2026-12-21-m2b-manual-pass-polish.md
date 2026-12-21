# Plan: M2b manual-pass polish

Last reviewed: 2026-12-21
Date: 2026-12-21
Author: drafted from the owner's 2026-12-21 Dulac pass
Status: complete
Linked issue/PR: PR #129 (the manual pass is recorded in
[`assessments/2026-12-21-m2b-manual-pass.md`](../../../assessments/2026-12-21-m2b-manual-pass.md))
Roadmap: M2 polish under [M7 — Polish & extraction](../../2026-08-23-product-roadmap.md#m7--polish--extraction)
Depends on: the M2b plan ([`2026-12-19-m2b-search-text-layer.md`](2026-12-19-m2b-search-text-layer.md))

## Goal

Close the small, low-risk items the manual pass raised on the search/text surfaces,
without expanding into the larger ones (visible-pages-only search, a select-mode
cushion, a single-PDF picker, curator line-break options, PDF render fidelity):

- make search marks clearly visible, with the active hit still strongest;
- show the Select-text state at a glance in the Text menu;
- make a cancelled corner peek bring the marks back;
- settle what "Merge next line" does in the editor, and make a merge visible if it
  works.

## Out of scope

- Searching only the visible pages, the select-mode edge cushion, a clearer single-PDF
  import, the curator line-break option, and PDF page fidelity. They stay in
  [`to_do.md`](../../../to_do.md) and the assessment.
- Any change to matching, the index, the DTOs, or the text-layer coordinate mapping.

## Current state

- `reader.css` styles marks with `color-mix(in srgb, var(--sk-color-accent) 30%,
  transparent)` for the active hit and 14% for others. On the Dulac plates the owner read
  both as too faint; the "other" style is also what the typed word gets on the current page
  before a result is picked.
- The Text menu's Select-text item is a `role="menuitemcheckbox"` with `aria-checked`, but
  nothing visual changes when it is on, so turning it off again is not obvious.
- `TextLayer.applyVisibility` runs on geometry publishes and on committed
  `turning`/status changes. A corner peek that falls back can leave slot 2 written in the
  last publish and then publish nothing new at release, so the layer stays hidden and the
  marks with it (reported in the manual pass; the existing test covers a peek-end publish,
  not the absence of one).
- `mergeLineWithNext` (`src/lib/textEditor.ts`) concatenates the next line's words into the
  current one and removes the line, which is correct. The editor renders each line as its
  own block, so a merge can look unchanged when the text already wrapped continuously;
  the owner saw no visible change.

## Approach

### 1. Brighter marks (CSS only)

Raise the accent opacities in `reader.css`: the active hit from 30% to about 45%, the other
hits from 14% to about 24%, keeping the same skin token so the hue stays the skin's (no
new colour literal). Keep active clearly stronger than other. This also covers the typed
word on the current page, which is already rendered with the other-hit style.

### 2. Select-text affordance

Keep the label "Select text" and add a visible check when the item is checked, driven by
`aria-checked` (a `::after` glyph or a span in `ReaderHeader.tsx`). The accessible state is
already correct; this is purely visual. Style it with skin tokens.

### 3. Peek-end marks (reproduce first)

The reported symptom is that marks do not come back after a cancelled corner peek. The
mechanism is not yet proven, and the publish path looks complete (every turn/peek end
settles and publishes, clearing slot 2), so do not guess a fix:

1. Instrument locally (or reason from the code with a test) to tell which happened:
   the layer stayed hidden (`data-visible="false"`), the mark span lost its class, or the
   page's `TextPage` remounted and was waiting on its `text_layer` read.
2. Fix the confirmed cause with a test at that level:
   - a missed re-show → make the trigger reliable (and only then consider a
     pointer-release net, listening on the window or the overlay host so a gesture that
     ends over selectable text or a `lostpointercapture` is still seen);
   - a remount blink → keep the last layer per page so a remount renders the cached
     text until the fresh read lands.
3. If the behaviour cannot be reproduced in a test or from the code, record what was
   ruled out in the assessment and leave the item in the backlog rather than adding an
   unproven listener.

### 4. Merge next line (confirm, do not decorate)

`mergeLineWithNext` is already unit tested (`src/lib/textEditor.test.ts`) and every line
is already a bordered block in edit mode, so a successful merge is visible as one fewer
block. Reproduce the owner's "no visible change" first: check whether the panel was in
reading view, locked, or the action did not apply. Fix a real defect if one is found; do
not add boundary markers to solve a possibly non-existent problem.

## Proposed file changes

- `src/features/reader/reader.css` (mark opacities, check glyph styling).
- `src/features/reader/ReaderHeader.tsx` (visible check on the Select-text item).
- `src/features/reader/TextLayer.tsx` and `TextLayer.test.tsx` only if the peek repro
  confirms a missed re-show (then a pointer-release re-apply at the window/overlay level,
  with a test). The marks-after-peek test can be extended regardless, to pin what the
  current publish path already does.
- `src/features/reader/TextEditor.tsx` and/or `src/lib/textEditor.test.ts` only if the
  merge repro shows a defect.
- `CHANGELOG.md`, `CHANGELOG.dev.md`, this plan, `to_do.md` on close-out.

## Phases & checklist

### Phase 1: marks and toggle
- [x] Raise the mark visibility (tuned to 27% / 12% of the rose-magenta mark token,
      owner-confirmed on the Dulac spread 2026-12-21).
- [x] Show a visible check in the Text menu for Select text, driven by `aria-checked`
      (owner-confirmed 2026-12-21).

### Phase 2: the two suspected bugs
- [x] Peek-end marks: not reproduced. The settle publish clears slot 2, and an extended
      `TextLayer` test now pins that a peek-end publish restores the visible layer and its
      mark class. Ruled-out causes are recorded in the assessment.
- [x] Merge next line: no defect. The join is unit tested, the action shares the tested
      `onChange` path, and each edit line is a bordered block.

### Phase 3: verify and close
- [x] `pnpm lint`, `pnpm typecheck`, `pnpm test`, coverage, `pnpm build`.
- [x] Manual re-check on the Dulac book and the text panel (owner-confirmed 2026-12-21).
- [x] Changelog entry. Archival of this plan waits for the PR merge, like the M2b plan.

## Verification

- [x] Marks are clearly visible on both pages of a spread, and the active hit is still
      plainly stronger than the others (owner-confirmed on the Dulac book 2026-12-21).
- [x] Select text shows its state and can be turned off again without guessing
      (owner-confirmed 2026-12-21).
- [x] The cancelled-peek cause is recorded as not reproduced, with the publish path
      pinned by a test; the existing turn/peek/fade hiding tests still pass.
- [x] The merge-next-line report is ruled out by its unit test and code path; the
      editor's word order is unchanged by a merge.
- [x] Frontend suites and the coverage gate stay green.

## Open questions

- Check glyph versus a "Stop selecting text" label for select mode: the glyph is
  proposed because the label already names the action.
- Should the active hit default to the first hit on a visible page instead of the first
  hit overall? Not in this plan; noted for the search polish.

## Risks

| Risk | Likelihood | Impact | Mitigation |
|---|---|---|---|
| Higher mark opacity obscures the scan | low | low | Still translucent; tune on the Dulac plates and keep active > other. |
| Pointer-release re-show races an in-flight turn | low | low | Recompute from the latest frame and `turningRef`; a turn's next publish corrects it. |
| Line boundary markers add noise | low | low | Subtle, edit mode only; the merge action already changes the block count. |
