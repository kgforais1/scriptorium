# Assessment: M2b manual pass (Dulac)

Last reviewed: 2026-12-21
Date: 2026-12-21
Owner: kevingrizzard
Scope: manual pass of PR #129 (`feat/m2b-search-text-layer`) on the 202-page Dulac book,
built from the branch and installed in `/Applications`.

## Result

Every required check passed. Mixed-aspect was not tested (no such book was available).
The notes below are polish requests and two suspected bugs; none blocks the plan.

| Check | Result |
|---|---|
| Search and jump, snippet `<mark>`, Enter, next/previous wrap | Pass (p166, word "hundred") |
| Mark alignment on both pages, near the gutter, after a turn | Pass (p177 "structure", p76 "seven") |
| Curator correction wins in search | Pass (p76 "chink" → "kerplunk") |
| Revision gating after a second edit | Pass (refreshed after a moment) |
| Select/copy with a real drag, margin still turns | Pass (p76) |
| PDF fallback select/copy and search jump | Pass (p5 "macroscopic") |
| OCR-in-progress warning | Pass |
| Text layer hidden mid-turn/peek/fade | Pass |
| Cmd+F suppresses the webview find bar | Pass |
| Search responsiveness on 202 pages | Pass |

## Polish requests

- **More visible hit marks**: the active and other-hit backgrounds are too faint.
  Prefer a brighter, still translucent yellow, with the active hit clearly stronger.
- **Faint marks for the typed word on the current page** even before a result is
  selected or Enter is pressed (the other-hit style covers this if it is visible enough).
- **Search only the visible pages** as an option.
- **Select mode**: a few pixels of cushion around text edges would help grab the first
  letter of a line; the toggle is hard to turn off (a checkmark or "Stop selecting text"
  label would help).
- **Curator text**: the panel's scrollbar is too faint; an option to ignore line breaks
  and keep only paragraph breaks (per book or page) would help; "Merge next line" did not
  visibly change the text.
- **PDF import**: the flow should be clearer and should allow picking a single PDF
  instead of only its containing folder.
- **PDF page fidelity**: the text looks slightly fainter in the app than in the native PDF
  viewer (owner screenshots, 2026-12-21: the app's page is the warm paper one, the native
  viewer's is white). Two likely contributors: PDF pages are rasterized at 300 DPI and then
  downscaled to the display, which averages thin strokes toward the paper, while the native
  viewer draws vectors at screen resolution; and the reader's warm paper shading and
  lighting lift dark glyphs further. Not investigated yet.

## Suspected bugs (need a repro)

- **Marks after a cancelled peek**: with a hit marked, start a corner turn and let it
  fall back: the mark should reappear but reportedly does not. The overlay may stay
  hidden if the peek end does not publish geometry.
- **Merge next line**: the action may work without changing the rendered text, or may
  not apply; needs a before/after check in the text panel.

## Routed follow-ups

- [`to_do.md`](../to_do.md): jump to a page by number; printed page-number extraction;
  a pointer to this assessment for the rest.
