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
- Editing text from the `pdf` layer. M2a stores PDF text without boxes; M2c shows it read-only
  and M2b adds character boxes. An empty page can receive a new curator transcription with
  null boxes.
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
- The `pdf` layer has no boxes in M2a, so PDF-only text is view-only in M2c. An empty plate has
  no OCR boxes; a new transcription may carry null boxes, and M2b can search it without a
  precise scan hit.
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
| Setting storage | A UI preference in the webview's `localStorage`, keyed by the canonical package root plus the book id; off by default | Keeps the book package portable and avoids a `meta.json`/format bump. Keying by id alone collides when two roots hold a book with the same id; the canonical root keeps them separate. M5's public mode can ignore it. |
| Threshold | Slider from 0 to 1; when enabled it starts at 0.9313; show the flagged-word count and percentage | The measured value is a starting point, not a default. The count makes the cost visible (24.70% at 0.9313). |
| Curator geometry | Word-level boxes: `curator.lines[]` entries carry `text`, `bbox`, and `words[]` (`text`, `bbox`). The editor preserves OCR word boxes for unchanged words, divides a source box proportionally for a split or added word, unions boxes on merge, and removes a box with its word. A paragraph break is a line with empty `text` and `bbox: null`. An empty plate with no OCR boxes can receive a new transcription whose line/word boxes are null; M2b can search it but has no precise scan hit. PDF-only text stays view-only in M2c; editing it waits for M2b character boxes. | M2b needs a box for precise hits when the source has one; line-only boxes duplicate on a split and cannot position new words. An empty-plate transcription has no source box, so it is searchable only at page level. |
| Published text | The `curator` layer with `text` wins; a metadata-only layer (reviewed or skipped, with no `text`) does not win. `skipped` suppresses future OCR only and never hides existing `curator`/`ocr`/`pdf` text. A skipped page with no text publishes empty. | Matches M2a's precedence. Metadata-only layers leave the OCR/PDF text published, and "do not OCR" is a job instruction, not a request to erase readable text. |
| History | Each save appends the previous curator layer (text, lines, timestamp, optional note); keep at most 20 revisions or 256 KB per page, whichever is smaller, pruning oldest first before the write | The audit trail stays useful while a long session cannot grow the package without bound. |
| Editing | Read-only until **Edit**; **Save**, **Cancel**, **Restore** from history, **Mark reviewed**, **Do not OCR this page** | Keeps normal reading safe; destructive actions are explicit. |
| Save concurrency | The editor sends the `curator.updatedAt` it loaded plus a `changeId`; a stale `updatedAt` is rejected as a conflict, and a retry with the same `changeId` returns the saved layer without a second history entry | Prevents two editors from silently overwriting each other and makes timeout/duplicate retries idempotent. |
| Reviewed state | `curator.reviewed` and `reviewedAt`; the panel shows it per page; a book-level count is derived on demand | No new index field is needed for the first version. |

### Alternatives considered

| Option | Why not chosen |
|---|---|
| Scan-overlay highlighting only | Needs word boxes while turning, competes with the page-turn shading, and is harder to read on colour plates. The panel is the review surface; the overlay can come later. |
| Store the threshold in `meta.json` | Changes the package and the format for a UI preference; the setting is per machine/book, not part of the book's content. |
| Line-only curator boxes | M2b cannot position split fragments, new words, or search hits in corrected text; line boxes duplicate on a split. |
| Global cutoff applied automatically | The 2026-12-12 decision rejects a global default; the flag rate is high and varies by book. |
| A separate settings file in Rust | `localStorage` is enough for a single-window reader; move it if a second window or public mode needs shared settings. |

## Proposed file changes

```
docs/book-format.md              — define the curator layer fields, skipped marker, precedence, and history
docs/ocr.v1.schema.json          — validate the new curator shape (the layer was reserved; no format bump)
docs/ocr.md                      — link the M2c decision to the panel and settings behavior
docs/user/getting-started.md     — how to view, review, highlight, correct, and mark a page
src-tauri/src/ocr/store.rs       — read/write/validate curator; published text; history cap; reviewed; skipped; optimistic save
src-tauri/src/commands/text.rs   — read a page's text; save with base revision/change id; restore history; set reviewed/skip
src-tauri/src/commands/mod.rs    — declare the text commands
src-tauri/src/lib.rs             — register the text commands
src-tauri/src/ocr/job/*          — skip curator-skipped pages; retain a legacy skip; never overwrite curator; derive status
src/lib/settings.ts              — per-package threshold and panel state; canonical-root localStorage helpers
src/lib/ocrStatus.ts             — reviewed/skipped wording and panel status, kept pure
src/features/reader/TextPanel.tsx — panel, page tabs, OCR-original/curator views, editor, history
src/features/reader/ReaderHeader.tsx — add Show text to the Text menu; keep the job actions
src/features/reader/Reader.tsx   — panel state, current spread, text commands
src/features/reader/reader.css   — panel layout, highlight colour + underline, focus and contrast
src/features/reader/*.test.tsx   — panel, threshold, edit, history, skip, accessibility tests
```

## Phases & checklist

### Phase 1: schema, store, and published text

- [ ] Define the `curator` layer in `docs/book-format.md` and the v1 schema: `text`, `lines[]`
      with `text`, `bbox`, and `words[]` (`text`, `bbox`), `updatedAt`, `reviewed`, `reviewedAt`,
      `skipped`, `lastChangeId`, and a bounded `history[]` of previous layer snapshots. A
      paragraph break is a line with empty `text` and `bbox: null`; the page `text` joins lines
      with `\n`, and a break line yields `\n\n`. `text` and `lines` are optional; a metadata-only
      layer may carry only `skipped`/`reviewed` and does not change the published text. `bbox`
      may be null on a line or word when no source box exists. The layer stays optional; a page
      without it behaves exactly as today.
- [ ] Read, validate, and write the layer in `ocr/store.rs`; atomic writes under the book lock;
      leave the OCR and PDF layers untouched.
- [ ] Keep the published-text rule one function deep, with the `curator` layer first.
      A metadata-only reviewed/skipped layer does not win; the OCR/PDF text remains published.
      `skipped` suppresses OCR only and never hides existing `curator`/`ocr`/`pdf` text; a
      skipped page with no text publishes empty. Cover a curator layer with empty text, a
      metadata-only layer, an invalid layer, and a book with no `curator` files.
- [ ] Derive the `skipped` status from the page file before the cached index. Retain a legacy
      `ocr/index.json` `skipped` entry when the page file has no marker, and migrate it to
      `curator.skipped` on the next curator save (or a one-time migration); a later OCR run must
      not silently process the page.
- [ ] Tests: round-trip, the word/line schema including a paragraph break, a metadata-only
      reviewed/skipped layer leaving OCR/PDF published, a PDF-only view-only page, an empty-plate
      transcription with null boxes, precedence, OCR re-run leaves curator byte-for-byte,
      skip/unskip with existing text preserved, legacy skip retention/migration, stale-save
      conflict, idempotent retry, history cap/prune, invalid layer refusal, and the book lock.

### Phase 2: read-only text panel and confidence highlighting

- [ ] Add **Show text** to the existing Text menu; open a side panel beside the book with the
      current spread's two pages as tabs.
- [ ] Show the published text, with an **Original OCR** view that exposes the stored words and
      `conf` values; show empty plates and failed pages as such.
- [ ] Add the per-book **Highlight uncertain words** control, off by default. When enabled, the
      slider starts at 0.9313 and highlights words with `conf < threshold` in the Original OCR
      view; show the flagged count and percentage.
- [ ] Re-render the panel when the slider moves; never call an OCR command. Persist the setting
      per package in `localStorage`, keyed by the canonical package root plus the book id.
- [ ] Accessibility: highlight with a colour plus underline, a legend, keyboard reachability, and
      labels that do not rely on colour alone.
- [ ] Frontend tests for threshold filtering, the no-OCR guarantee, per-package persistence
      (including same-id roots staying separate), empty pages, and the panel's keyboard/focus
      behavior.

### Phase 3: editing, history, reviewed, and skip

- [ ] Add **Edit** mode for the curator text: edit line text and line breaks (split, merge, add,
      remove) with word-level boxes; preserve OCR word boxes for unchanged words, divide a
      source box proportionally for a split or added word, union on merge, and store a null
      `bbox` for a paragraph break; save the curator layer and rebuild its joined `text`.
      Editing is enabled for a page with OCR word boxes; a PDF-only page is view-only in M2c.
      An empty plate can receive a new transcription with null boxes.
- [ ] Add **History**: list the bounded revisions (20 revisions or 256 KB, pruning oldest first)
      with timestamps and optional notes; **Restore** a revision; keep the OCR original visible
      and never overwrite it.
- [ ] Add optimistic saves: send the loaded `curator.updatedAt` and a `changeId`; a stale save is
      a conflict with a reload/merge path, and a retry with the same `changeId` is idempotent and
      appends no duplicate history.
- [ ] Add **Mark reviewed** / clear, with `reviewedAt`, and **Do not OCR this page** / clear, with
      `curator.skipped`; skipping never clears existing text. Clearing invalidates the cached
      skip and makes the page pending so OCR can resume; the job honors both.
- [ ] Ensure an OCR re-run never touches the curator layer, and a page marked skipped is not
      OCRed even with a forced run.
- [ ] Rust and frontend tests for edit/save, word-box split/merge/add/remove and paragraph
      breaks, PDF-only view-only text, an empty-plate transcription with null boxes, a
      metadata-only reviewed/skipped layer, stale-save conflict, idempotent retry, history
      cap/restore, reviewed, skip/unskip with existing text, legacy skip migration, the job skip,
      and the post-re-run precedence.

### Phase 4: integration, docs, and close-out

- [ ] Add the user docs: view/review the text, enable highlighting, adjust sensitivity, edit,
      restore, mark reviewed, and skip a page; explain that highlighting only marks words the
      engine wrote, so a missing word cannot be highlighted.
- [ ] Add developer docs for the curator layer, the settings key, and the command surface; link
      the M2b text-layer plan.
- [ ] Run the manual check on a few preserved Dulac pages: view the text, change the slider,
      confirm no OCR runs, correct a page, re-run OCR, confirm the correction survives, restore a
      revision, mark reviewed, and skip a plate. Confirm a skipped page with existing text keeps
      it and unskip resumes OCR.
- [ ] Sonar, markdownlint, TODO/file-size/doc-link checks, two reviewers, changelog, and archive
      this plan.

## Verification

- [ ] Rust tests cover the curator layer round-trip, word/line boxes and paragraph breaks,
      published-text precedence, history cap, reviewed/skipped (including skipped pages keeping
      existing text), legacy skip retention/migration, stale-save conflicts, idempotent retries,
      OCR non-overwrite, the book lock, and invalid input.
- [ ] Frontend tests cover the panel, threshold filtering from stored `conf`, the absence of an
      OCR call when the slider moves, per-package persistence (same-id roots stay separate),
      edit/history, conflicts, and accessibility.
- [ ] Changing the slider re-renders the panel but leaves `ocr/` and the engine untouched.
- [ ] Two saves from the same loaded revision: the second is a conflict, not an overwrite; a
      retry with the same change id appends one revision.
- [ ] A skipped page with existing text keeps it; unskip resumes OCR; a legacy index skip is
      retained and not silently OCRed.
- [ ] Split/merge/add/remove edits and paragraph breaks validate and produce word boxes for
      precise selection/search hits when a source box exists; an empty-plate transcription has
      null boxes and is page-level. A metadata-only reviewed/skipped layer leaves the published
      OCR/PDF text unchanged; a PDF-only page is view-only.
- [ ] A forced or ordinary OCR re-run leaves a curator layer identical and does not clear
      `reviewed`; a skipped page is not OCRed.
- [ ] The manual Dulac check above passes, and the updated user guide explains the feature.
- [ ] Sonar reports no new issues; the changed-file checks are clean; two reviewers approve.

## Open questions

- [ ] Curator geometry: word-level boxes are the v1 choice; a split or added word uses a
      proportional slice of the source box when one exists. An empty-plate transcription has no
      box and stays page-level. Confirm the hit-testing with M2b and refine if a selection drifts.
- [ ] PDF text editing: the `pdf` layer has no boxes in M2a. Keep it view-only in M2c; M2b can
      add character boxes and make PDF text editable.
- [ ] Settings location: `localStorage` keyed by the canonical package root plus id. Does M5's
      public mode need a machine-wide setting or a package-level one? Revisit in M5.
- [ ] History retention: the 20-revision/256 KB cap is a starting point; measure a long editing
      session and adjust if it loses useful history.
- [ ] Reviewed/skipped counts: derive them on demand in v1. Add a book-level count to the status
      only if the UI needs it.
- [ ] Legacy skip migration: retain the index entry until the next curator save or migrate on
      open. Choose the path that keeps status reads from writing page files.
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
| History grows a package | low | med | The 20-revision/256 KB cap prunes oldest first; test the cap and a restore from the oldest kept revision. |
| Threshold highlighting is confused with page-turn shading | med | low | Label the control "Highlight uncertain OCR words"; keep it off by default; the assessment notes the distinction. |
| Panel renders a long page slowly | med | low | Render only the current page/spread; virtualize lines if needed. |
| Colour-only highlighting excludes some readers | med | med | Colour plus underline, a legend, and accessible labels. |
| Settings do not travel with a book | low | low | The threshold is a UI preference; document it. M5 can add a portable/public mode if needed. |
| Curator word boxes are approximate on split/add | med | med | Proportional slices from the source box; verify M2b hit-testing and refine if selection drifts. |
| Two editors overwrite corrections | med | high | Optimistic `updatedAt` check, a visible conflict/reload path, and an idempotent `changeId`; tests. |
| No source boxes on PDF-only or empty pages | med | low | Keep PDF text view-only; allow a null-box transcription on an empty page and let M2b report it without a precise hit. |
| A legacy skip is lost on rebuild | low | high | Retain the index-level skip until the page marker is migrated; test an old package. |

## Completion steps (when status = complete)

1. Set this plan to `complete`; move it to `plans/archive/completed/`.
2. Remove it from `to_do.md` **Next Up** and **Active plans**; update `plans/README.md`.
3. Log the user-visible change in `CHANGELOG.md` and the developer-facing details in
   `CHANGELOG.dev.md`.
4. Reference the implementation PR and the manual evidence.
5. Clean `.context/` scratch files and update `orchestration-state.md` if present.
