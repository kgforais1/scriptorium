# Plan: M2c highlighting controls and curator correction

Last reviewed: 2026-12-13
Date: 2026-12-13
Author: planning pass (OCR decision + 2026-12-13 reader feedback)
Status: draft
Linked issue/PR: n/a
Roadmap: [M2 — OCR-aware scans](2026-08-23-product-roadmap.md#m2--ocr-aware-scans-text-under-the-image)
Depends on: [M2a OCR engine and pipeline](2026-11-07-m2a-ocr-pipeline.md) (Phase 4 complete)

## Goal

Give the reader a text panel that shows the recognised text beside the scan, lets a curator
correct it, and optionally highlights low-confidence words. Highlighting is off by default and
per book; changing its sensitivity re-renders the stored `conf` values and never re-runs OCR.
Corrections live in the reserved `curator` layer, survive OCR re-runs, and keep a history and a
"reviewed" mark. The panel also answers the 2026-12-13 feedback request to view and review the
OCR'd text ([assessment](../assessments/2026-12-13-reader-feedback.md)).

## Out of scope

- Full-text search and the hidden selectable/copyable text layer. Those are M2b.
- Rendered text mode, reflow, and a clean whole-book reading view. That is M3.
- Page export with embedded text. That is M2d.
- Annotations and hotspots. That is M6.
- OCR engine/language work, alternate engines, and the second-signal evaluation. Those are
  M2a follow-ups.
- The page-turn shading, scrubber, wheel paging, page-number jump, zoom, and the library/public
  mode. The feedback assessment routes those to M1/M7 and M5; they are not part of M2c.
- A global confidence cutoff. The measured 0.9313 is the starting value of an opt-in control,
  not a constant the app applies.

## Current state

- M2a writes `ocr/<NNNN>.json` with `layers.ocr.lines[].words[]`; each word has `text`, `bbox`,
  and `conf` in 0–1. The published text is the first layer present in the order
  `curator`, `ocr`, `pdf`; OCR never writes or removes `curator` or `pdf`.
- `curator` is reserved in the v1 schema with an open shape. `ocr/index.json` already has a
  `skipped` status, reserved for "the curator says do not OCR this page"; M2c moves that marker
  into the page file.
- The measured threshold and the 2026-12-12 decision: highlighting ships off by default, per
  book, with a sensitivity control that re-renders stored `conf` values; changing it never re-runs
  OCR. At 0.9313 the cutoff catches 69.01% of errors and flags 24.70% of OCR words. The full
  measurement and the four escalation cases are in [docs/ocr.md](../docs/ocr.md#the-measured-cutoff).
- The reader has a **Text** menu with **Recognise text again**, **Stop**, and **Resume**, and a
  per-page OCR status. It has no text view yet. The notes panel is the existing side-panel
  pattern.
- The 2026-12-13 feedback asks to view/review the OCR text; the page-turn shading complaint is a
  separate M1/M7 visual effect.

## Approach

The text panel is a review surface, not a second reader. It opens beside the book on the current
spread, shows each page's published text, and puts the OCR text and its confidence in front of the
curator. The scan remains the reading surface; the panel makes the text inspectable and editable.

### Decisions

| Topic | Decision | Why |
|---|---|---|
| Where confidence is shown | In the text panel, on the **Original OCR** view; not as a scan overlay in v1 | Reviewing text is the curator task; a scan overlay would compete with the page-turn shading and needs word boxes on every render. The stored boxes make an overlay possible later. |
| Setting storage | A UI preference in the webview's `localStorage`, keyed by book id; off by default | Keeps the book package portable and avoids a `meta.json`/format bump. M5's public mode can ignore it. |
| Threshold | Slider from 0 to 1; when enabled it starts at 0.9313; show the flagged-word count and percentage | The measured value is a starting point, not a default. The count makes the cost visible (24.70% at 0.9313). |
| Curator geometry | Line-level `text` + `bbox`; lines can be split, merged, added, or removed. A split keeps the parent bbox on both fragments (approximate), a merge takes the union, and a paragraph break has no bbox. Word boxes and `conf` stay in the OCR layer. | Line boxes are enough for the M2b hidden layer and search hits, and avoid re-measuring every edited word. Word-level geometry for corrections is an open question. |
| Published text | A curator layer with `text` wins; a `skipped` page publishes empty text and is never OCRed | Matches the precedence already implemented in M2a and the "do not OCR" rule. |
| History | Each save appends the previous curator layer (text, lines, timestamp, optional note); no cap in v1 | A page's text is small; the history is the audit trail the curator asked for. Revisit if a long editing session grows a package. |
| Editing | Read-only until **Edit**; **Save**, **Cancel**, **Restore** from history, **Mark reviewed**, **Do not OCR this page** | Keeps normal reading safe; destructive actions are explicit. |
| Reviewed state | `curator.reviewed` and `reviewedAt`; the panel shows it per page; a book-level count is derived on demand | No new index field is needed for the first version. |

### Alternatives considered

| Option | Why not chosen |
|---|---|
| Scan-overlay highlighting only | Needs word boxes while turning, competes with the page-turn shading, and is harder to read on colour plates. The panel is the review surface; the overlay can come later. |
| Store the threshold in `meta.json` | Changes the package and the format for a UI preference; the setting is per machine/book, not part of the book's content. |
| Word-level curator boxes | Re-measuring or editing every word is more work and more storage; line boxes cover search and the hidden layer. Revisit with M2b. |
| Global cutoff applied automatically | The 2026-12-12 decision rejects a global default; the flag rate is high and varies by book. |
| A separate settings file in Rust | `localStorage` is enough for a single-window reader; move it if a second window or public mode needs shared settings. |

## Proposed file changes

```
docs/book-format.md              — define the curator layer fields, skipped marker, precedence, and history
docs/ocr.v1.schema.json          — validate the new curator shape (the layer was reserved; no format bump)
docs/ocr.md                      — link the M2c decision to the panel and settings behavior
docs/user/getting-started.md     — how to view, review, highlight, correct, and mark a page
src-tauri/src/ocr/store.rs       — read/write/validate curator; published text; history; reviewed; skipped
src-tauri/src/commands/text.rs   — read a page's text, save corrections, restore history, set reviewed/skip
src-tauri/src/commands/mod.rs    — declare the text commands
src-tauri/src/lib.rs             — register the text commands
src-tauri/src/ocr/job/*          — skip curator-skipped pages; never overwrite curator; derive status
src/lib/settings.ts              — per-book threshold and panel state; localStorage helpers
src/lib/ocrStatus.ts             — reviewed/skipped wording and panel status, kept pure
src/features/reader/TextPanel.tsx — panel, page tabs, OCR-original/curator views, editor, history
src/features/reader/ReaderHeader.tsx — add Show text to the Text menu; keep the job actions
src/features/reader/Reader.tsx   — panel state, current spread, text commands
src/features/reader/reader.css   — panel layout, highlight colour + underline, focus and contrast
src/features/reader/*.test.tsx   — panel, threshold, edit, history, skip, accessibility tests
```

## Phases & checklist

### Phase 1: schema, store, and published text

- [ ] Define the `curator` layer in `docs/book-format.md` and the v1 schema:
      `text`, `lines[]` with `bbox` and `text`, `updatedAt`, `reviewed`, `reviewedAt`, `skipped`,
      and `history[]` of previous layer snapshots. The layer stays optional; a page without it
      behaves exactly as today.
- [ ] Read, validate, and write the layer in `ocr/store.rs`; atomic writes under the book lock;
      leave the OCR and PDF layers untouched.
- [ ] Keep the published-text rule one function deep, with the `curator` layer first and a
      `skipped` page publishing empty text. Cover a curator layer with empty text, an invalid
      layer, and a book with no `curator` files.
- [ ] Derive the `skipped` status from the page file; keep the index cache rebuild compatible with
      older packages that have no curator layer.
- [ ] Tests: round-trip, precedence, OCR re-run leaves curator byte-for-byte, skip/unskip, history
      append, invalid layer refusal, and the book lock.

### Phase 2: read-only text panel and confidence highlighting

- [ ] Add **Show text** to the existing Text menu; open a side panel beside the book with the
      current spread's two pages as tabs.
- [ ] Show the published text, with an **Original OCR** view that exposes the stored words and
      `conf` values; show empty plates and failed pages as such.
- [ ] Add the per-book **Highlight uncertain words** control, off by default. When enabled, the
      slider starts at 0.9313 and highlights words with `conf < threshold` in the Original OCR
      view; show the flagged count and percentage.
- [ ] Re-render the panel when the slider moves; never call an OCR command. Persist the setting
      per book in `localStorage`.
- [ ] Accessibility: highlight with a colour plus underline, a legend, keyboard reachability, and
      labels that do not rely on colour alone.
- [ ] Frontend tests for threshold filtering, the no-OCR guarantee, per-book persistence, empty
      pages, and the panel's keyboard/focus behavior.

### Phase 3: editing, history, reviewed, and skip

- [ ] Add **Edit** mode for the curator text: edit line text and line breaks (split, merge, add,
      remove); keep the parent bbox on split fragments, take the union on merge, and store no
      bbox for a paragraph break; save the curator layer and rebuild its joined `text`.
- [ ] Add **History**: list saved revisions with timestamps and optional notes; **Restore** a
      revision; keep the OCR original visible and never overwrite it.
- [ ] Add **Mark reviewed** / clear, with `reviewedAt`, and **Do not OCR this page** / clear, with
      the `skipped` marker; the job honors both.
- [ ] Ensure an OCR re-run never touches the curator layer, and a page marked skipped is not
      OCRed even with a forced run.
- [ ] Rust and frontend tests for edit/save, line-break split/merge/add/remove, history/restore,
      reviewed, skip, the job skip, and the post-re-run precedence.

### Phase 4: integration, docs, and close-out

- [ ] Add the user docs: view/review the text, enable highlighting, adjust sensitivity, edit,
      restore, mark reviewed, and skip a page; explain that highlighting only marks words the
      engine wrote, so a missing word cannot be highlighted.
- [ ] Add developer docs for the curator layer, the settings key, and the command surface; link
      the M2b text-layer plan.
- [ ] Run the manual check on a few preserved Dulac pages: view the text, change the slider,
      confirm no OCR runs, correct a page, re-run OCR, confirm the correction survives, restore a
      revision, mark reviewed, and skip a plate.
- [ ] Sonar, markdownlint, TODO/file-size/doc-link checks, two reviewers, changelog, and archive
      this plan.

## Verification

- [ ] Rust tests cover the curator layer round-trip, published-text precedence, history,
      reviewed/skipped, OCR non-overwrite, the book lock, and invalid input.
- [ ] Frontend tests cover the panel, threshold filtering from stored `conf`, the absence of an
      OCR call when the slider moves, per-book persistence, edit/history, and accessibility.
- [ ] Changing the slider re-renders the panel but leaves `ocr/` and the engine untouched.
- [ ] A forced or ordinary OCR re-run leaves a curator layer identical and does not clear
      `reviewed`; a skipped page is not OCRed.
- [ ] The manual Dulac check above passes, and the updated user guide explains the feature.
- [ ] Sonar reports no new issues; the changed-file checks are clean; two reviewers approve.

## Open questions

- [ ] Curator geometry: line-level boxes are the v1 choice; split/merge boxes are approximate.
      Does M2b need word-level boxes for corrected text? Confirm while writing M2b; add them only
      if a real search/selection gap appears.
- [ ] Settings location: `localStorage` keyed by book id is enough for one window. Does M5's
      public mode need a machine-wide setting or a package-level one? Revisit in M5.
- [ ] History retention: no cap in v1. Measure a long editing session before adding a cap.
- [ ] Reviewed/skipped counts: derive them on demand in v1. Add a book-level count to the status
      only if the UI needs it.
- [ ] Panel layout on narrow windows: a side panel is the default; decide whether a small window
      falls back to a modal.
- [ ] Should the scan later show a confidence overlay? Not in v1; revisit after the text panel
      proves the control useful.
- [ ] The flag rate at 0.9313 is 24.70%; the UI copy must set that expectation and make the
      control easy to turn off.

## Risks

| Risk | Likelihood | Impact | Mitigation |
|---|---|---|---|
| A curator save corrupts the OCR or PDF layer | low | high | Write only `layers.curator`; validate the whole file; atomic rename; tests. |
| OCR re-run overwrites a correction | low | high | Keep the M2a "OCR never touches curator" rule; test byte-for-byte preservation. |
| History grows a package | low | med | Text is small; measure; add a cap or prune old revisions if needed. |
| Threshold highlighting is confused with page-turn shading | med | low | Label the control "Highlight uncertain OCR words"; keep it off by default; the assessment notes the distinction. |
| Panel renders a long page slowly | med | low | Render only the current page/spread; virtualize lines if needed. |
| Colour-only highlighting excludes some readers | med | med | Colour plus underline, a legend, and accessible labels. |
| Settings do not travel with a book | low | low | The threshold is a UI preference; document it. M5 can add a portable/public mode if needed. |
| Curator line boxes do not fit M2b's word hit-testing | med | med | Start line-level; add word-level boxes in M2b if a real gap appears. |

## Completion steps (when status = complete)

1. Set this plan to `complete`; move it to `plans/archive/completed/`.
2. Remove it from `to_do.md` **Next Up** and **Active plans**; update `plans/README.md`.
3. Log the user-visible change in `CHANGELOG.md` and the developer-facing details in
   `CHANGELOG.dev.md`.
4. Reference the implementation PR and the manual evidence.
5. Clean `.context/` scratch files and update `orchestration-state.md` if present.
