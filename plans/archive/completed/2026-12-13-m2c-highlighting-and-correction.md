# Plan: M2c highlighting controls and curator correction

Last reviewed: 2026-12-16
Date: 2026-12-13
Author: planning pass (OCR decision + 2026-12-13 reader feedback)
Status: complete
Linked issue/PR: [#122](https://github.com/kgforais1/scriptorium/pull/122) (merged 2026-12-16)
Roadmap: [M2 — OCR-aware scans](../../2026-08-23-product-roadmap.md#m2--ocr-aware-scans-text-under-the-image)
Depends on: [M2a OCR engine and pipeline](../../2026-11-07-m2a-ocr-pipeline.md) (Phase 4 complete)

## Goal

Give the reader a text panel that shows the recognised text beside the scan, lets a curator
correct it, and optionally highlights low-confidence words. Highlighting is off by default and
per book; changing its sensitivity re-renders the stored `conf` values and never re-runs OCR.
Corrections live in the reserved `curator` layer, survive OCR re-runs, and keep a history and a
"reviewed" mark. The panel also answers the 2026-12-13 feedback request to view and review the
OCR'd text ([assessment](../../../assessments/2026-12-13-reader-feedback.md)).

## Out of scope

- Full-text search and the hidden selectable/copyable text layer. Those are M2b.
- Rendered text mode, reflow, and a clean whole-book reading view. That is M3.
- Page export with embedded text. That is M2d.
- Editing text from the `pdf` layer. M2a stores PDF text without boxes; M2c shows that text
  read-only and M2b adds character boxes. A new curator transcription or import is a separate
  curator layer and is allowed; it does not edit the PDF layer.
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
- The `pdf` layer has no boxes in M2a, so its text is view-only in M2c; a new curator
  transcription or import is a separate layer with null boxes. An empty plate has no OCR boxes;
  M2b can search a null-box transcription without a precise scan hit.
- M2a's v1 schema defines `curator` as an open object; an existing valid v1 page may carry
  arbitrary curator JSON, and `published_text` already accepts a curator string `text`. M2a's
  error table promises M2c a repair action for a page file that fails validation.
- The OCR job holds `ocr/.job.lock` across a run and a process-local per-book write mutex;
  `write_page` currently writes the OCR layer and records `Done` after recognition without a
  curator skip check.
- The measured threshold and the 2026-12-12 decision: highlighting ships off by default, per
  book, with a sensitivity control that re-renders stored `conf` values; changing it never re-runs
  OCR. At 0.9313 the cutoff catches 69.01% of errors and flags 24.70% of OCR words. The full
  measurement and the four escalation cases are in [docs/ocr.md](../../../docs/ocr.md#the-measured-cutoff).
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
| Curator geometry | Word-level boxes with the deterministic mapping in **Word-box mapping**: source-referenced editor words; null boxes when no source exists; PDF text is view-only, while a new curator transcription or import is allowed | M2b needs precise per-word boxes; line-only or free-form diff mapping cannot uniquely place duplicate, corrected, reordered, inserted, split, or merged words. |
| Published text | The `curator` layer with `text` wins; a metadata-only layer (reviewed or skipped, with no `text`) does not win. `skipped` suppresses future OCR only and never hides existing `curator`/`ocr`/`pdf` text. A skipped page with no text publishes empty. | Matches M2a's precedence. Metadata-only layers leave the OCR/PDF text published, and "do not OCR" is a job instruction, not a request to erase readable text. |
| History | Each mutation that changes text appends the previous curator layer (text, lines, timestamp, optional note) to `history[]`; keep at most 20 revisions or 256 KB per page, whichever is smaller, pruning oldest first before the write. The original legacy object, if any, lives in a separate non-pruned `legacy` field, not in `history[]`. | The audit trail stays useful while a long session cannot grow the package; the legacy original can never be pruned away. Metadata-only mutations do not append history. |
| Editing | Read-only until **Edit**; **Save**, **Import text…**, **Cancel**, **Restore** from history, **Mark reviewed**, **Do not OCR this page**, **Repair page file** | Keeps normal reading safe; destructive actions are explicit. |
| Mutation concurrency | Every mutation (save, import, restore, reviewed, skip, repair) sends `baseRevision` and a `changeId`. A revision token is `updatedAt` for a new-shape layer, `legacy:<sha256 of the canonical legacy object>` for any object without the `format` marker (regardless of its `updatedAt`), `invalid:<sha256>` for an invalid page file, or `""` when no layer exists. The store checks `lastChangeId == changeId` first for idempotency, then the base; a stale base returns `Conflict { current }` without writing. Text save/import/restore clear `reviewed`/`reviewedAt`; metadata mutations do not change text. | Prevents stale text or metadata from overwriting newer edits; legacy/invalid/missing bases and retry idempotency are defined. |
| Reviewed state | `curator.reviewed` and `reviewedAt`; text changes clear them; the panel shows it per page; a book-level count is derived on demand. The mark is read as the effective state of the published transcript: it stands while the layer's `text` supplies the published text, and on a metadata-only layer until a later OCR run replaces the transcript it was set on. OCR never rewrites the layer. The mark is bound to transcript identity, not wall-clock order: a mark set on an OCR-backed page records that layer's `runId` in `curator.reviewedRunId`, and a replacement run (a new `runId`) clears the mark, so a package whose OCR `generatedAt` is ahead of the local clock still reads as reviewed. A mark set on a page with no OCR layer records the `pdf` text's sha256 in `curator.reviewedPdfSha256`, so a first OCR run or replaced PDF text clears the mark regardless of stamp order. Marks stored before those fields keep the stamp-order rule. | No new index field is needed for the first version; no false review survives a text change, including a re-OCR of a page the curator only marked reviewed. |
| Cross-instance locking | All writers take `ocr/.job.lock` non-blocking first, then the per-book write mutex; `OcrJobs::start` is refactored to this order (today it takes the per-book mutex before the job lock). An active OCR run returns `Busy` and leaves the panel read-only. The job rechecks `curator.skipped == true` under its write lock before recording `Done`. | The process mutex is not cross-process; the existing job lock prevents a second process's OCR read-modify-write from restoring stale curator data, and one lock order avoids deadlocks. |
| Legacy curator data | New curator layers carry `format: "curator-v1"` and are validated strictly. Objects without that marker are the legacy fallback: any object with any field types is accepted; a string `text` reads as a text-only layer with synthesized null-box lines, and any other object is metadata-only/unknown. The first save writes the new shape and preserves the original legacy object in a non-pruned `legacy` field; `history[]` holds only new-shape snapshots; unknown fields are preserved in `legacy`. | M2a's open `curator` shape allowed arbitrary values for `text`, `lines`, or `updatedAt`; a schema-only `additionalProperties` rule would still reject those types. An explicit fallback keeps every existing page valid. |
| Invalid page repair | **Repair page file** for a failed invalid page backs up the raw file to `ocr/repair-backups/`, salvages valid layers and legacy curator text, and writes a valid page file: the salvaged layers plus a repair receipt, or a metadata-only curator layer with the receipt and `lastChangeId` when nothing is salvageable. A legacy index skip is carried as `curator.skipped: true` and stays skipped. It never deletes the only record. The repair clears or replaces the page's cached index entry so the old invalid-page `Failed { afterRunId: None }` is not preserved: a salvaged current OCR layer is `Done` (a fresh OCR is the forced Recognise text again run); a missing/stale OCR layer is `Pending`. The backup path is shown. | M2a promises M2c a repair action; refusal alone strands curator text, and deletion would lose the idempotency receipt. |
| Curator text import | Import a UTF-8 `.txt` (up to 1 MiB) as a new curator transcription with null boxes; allowed on engine-failed, OCR-empty, and PDF-only pages with a valid or missing page file. A page failed by an invalid page file returns `RepairRequired` until repaired. A history note, reviewed cleared, and the same mutation rules apply. | The roadmap requires curator text "typed or imported"; an import does not edit the PDF or OCR layers and must not bypass the invalid-page repair protocol. |
| Panel refresh | The panel listens to OCR events and a same-instance `text-changed` event; it refetches on progress/completion, window focus/visibility, and a 2-second visible poll of the current page's full page revision (a hash of the page file, covering curator, OCR, PDF, and invalid states) for other processes. It is read-only while OCR runs. | Tauri events do not cross app processes; a panel opened during OCR or beside another instance must not show stale text. |
| Status after text edits | A text mutation recomputes published text and updates or invalidates the OCR index `withText`/summary under the lock; `text-changed` refreshes status. | Live status and disk index must agree after curator edits. |

### Alternatives considered

| Option | Why not chosen |
|---|---|
| Scan-overlay highlighting only | Needs word boxes while turning, competes with the page-turn shading, and is harder to read on colour plates. The panel is the review surface; the overlay can come later. |
| Store the threshold in `meta.json` | Changes the package and the format for a UI preference; the setting is per machine/book, not part of the book's content. |
| Line-only curator boxes | M2b cannot position split fragments, new words, or search hits in corrected text; line boxes duplicate on a split. |
| A free-form text diff for boxes | Duplicate, reordered, split, and merged words do not have one unambiguous alignment; source-referenced editor words are deterministic. |
| Per-page OS locking only | The job already holds the whole-run `.job.lock`; a per-page lock adds a second protocol and does not stop a job from running. |
| Close the `curator` schema or drop legacy objects | M2a allowed arbitrary curator objects; closing or dropping them would invalidate pages and strand text. |
| Global cutoff applied automatically | The 2026-12-12 decision rejects a global default; the flag rate is high and varies by book. |
| A separate settings file in Rust | `localStorage` is enough for a single-window reader; move it if a second window or public mode needs shared settings. |

### Word-box mapping

The editor works on words and lines, not a free-form string. The base layer is the current
curator layer when it has `lines`, or when it has a legacy string `text` (synthesize lines by
splitting on `\n`, whitespace-splitting each line into words, blank lines as paragraph breaks,
and every word/line box `null`); otherwise the `ocr` layer. A save request sends `sourceBase`
(`"curator"`, `"ocr"`, or `"none"`), `baseRevision`, `changeId`, and `lines[].words[]` with
`text` and `source` (a list of `[line, word]` keys in the declared base layer, or `null`). The
store computes every box; the stored layer holds only `text` and `bbox`, and the next edit uses
that stored layer as its base. A legacy text is never discarded in favor of OCR boxes; its
synthesized lines are the base and its first save upgrades the layer.

- Tokenization: words are whitespace-separated and punctuation stays with its word; empty words
  are rejected. A line with no words is a paragraph break (`bbox: null`). The page `text` joins
  words with one space, lines with `\n`, and a blank line yields `\n\n`.
- One source key on one word: the source word's box. This covers unchanged and corrected words.
  A moved word keeps its source box; the editor emits a move as a new word (`source: null`) when
  it wants a new box. A duplicate is always a new word (`source: null`).
- Split: several new words with the same source key divide the source box horizontally in
  proportion to each word's Unicode scalar count (`chars().count()`), with cumulative `x`, the
  same `y`/`h`, and the last word's right edge equal to the source right edge. If the source box
  is null, every piece is null.
- Merge: one new word with several source keys takes the union of the non-null source boxes; if
  all are null, the box is null. Several new words sharing the same source-key set divide that
  union the same way as a split.
- Source groups partition the referenced keys: words produced from one group share the identical
  source-key list. A duplicate key inside one list, or two groups whose sets overlap without
  being identical, is rejected. A group may span lines after a line merge; its box is the union
  of its source boxes, and a split divides that union.
- New words (`source: null`): within a line, each maximal run of source-less words takes a slice
  of the horizontal gap between its nearest boxed neighbours. With both neighbours, the container
  runs from the preceding word's right edge to the following word's left edge; at the start/end it
  runs from the line's boxed extent to the first/last boxed word. The container uses the line's
  boxed `y`/`h`. Widths are proportional to character counts; if the gap is non-positive or the
  line has no boxed words, every new word has `bbox: null`.
- Line boxes: a line's `bbox` is the union of its word boxes (null when none); a paragraph break
  has empty `text`, no words, and `bbox: null`. Splitting or merging lines keeps each word's
  source box and recomputes the union.
- Rounding: normalized coordinates are clamped to 0–1 and rounded to 5 decimals; the last split
  piece uses the source right edge so the pieces sum to the source width; unions use the rounded
  minima and maxima.
- Import: every word has `source: null` and `sourceBase: "none"`; imported text has null boxes
  and is page-level in M2b. It never guesses an alignment.
- The store validates `sourceBase` against the current layer: `"ocr"` requires the curator layer
  to have no text/lines; `"curator"` requires it to have `lines` or a legacy string `text` (whose
  synthesized lines are the base); `"none"` ignores sources. Source keys outside the declared
  base are rejected.

Tests cover unchanged, corrected, duplicate, reordered, inserted, split, and merged words; line
splits/merges; paragraph breaks; null source boxes; rounding; overlapping/rejected source groups;
cross-line groups; legacy synthetic lines; and every `sourceBase` combination.

### Concurrency and locking

- The OCR job holds `ocr/.job.lock` for the whole run and takes a per-book process mutex while it
  writes. All writers take `.job.lock` non-blocking first and then the per-book mutex. The
  existing `OcrJobs::start` takes the per-book mutex before the job lock (`job/api.rs:65`); M2c
  refactors it to the same order while preserving the same-process join/recheck. If the job lock
  is held, a curator mutation returns `Busy` with the current status and writes nothing; the
  panel stays readable and says editing resumes when OCR finishes. The mutation holds the lock
  only for the read-modify-write, never while the user types. A job start that finds a mutation
  holding the lock returns `Busy`; the UI can retry. Tests cover start-vs-mutation and
  mutation-vs-running-job races, including a second process.
- Active-run skip/unskip requests return `Busy` and are refused; the panel is read-only while
  OCR runs. The job's `write_page` re-reads the page under its write lock before writing or
  recording `Done`; if `curator.skipped == true` (a preexisting or external/manual marker; `false`
  means unskip), it discards the OCR result and records the page as skipped. The queue and a
  forced pass never schedule a skipped page; unskip after a run makes the page pending for the
  next run. Tests cover a skip marker present at `write_page`, plus `skipped: false`, a forced
  pass, unskip, and an active-run request returning `Busy`.
- Every mutation sends `baseRevision` and `changeId`. The revision token is `updatedAt` for a
  new-shape layer, `legacy:<sha256 of the canonical legacy object>` for **any** object without the
  `format` marker (regardless of any legacy `updatedAt`), `invalid:<sha256 of the raw page file>`
  for an invalid page file, or `""` when no layer exists. The store checks `lastChangeId == changeId` first (so a retry after a
  successful upgrade or repair is idempotent), then compares the base; a stale base returns
  `Conflict { current }` and writes nothing. The UI shows the current text and offers
  reload/discard; there is no automatic merge. Clearing the last text/flag keeps a metadata-only
  curator layer with `updatedAt`/`lastChangeId`, so retries stay idempotent and the published text
  falls back.
- A text save, import, or restore clears `reviewed`, `reviewedAt`, `reviewedRunId`, and
  `reviewedPdfSha256`; the history entry records the previous text and its effective reviewed
  state, so a snapshot of a page whose mark a later OCR run had invalidated is not labelled
  reviewed. A reviewed or skip mutation does
  not change text, but it still sends the base and `changeId`, so stale metadata cannot overwrite
  a newer edit. Marking reviewed records the identity of the transcript the mark covers: the
  current OCR `runId` on an OCR-backed page, or the `pdf` text's sha256 when there is no OCR
  layer.
- After a text mutation, the store recomputes the page's published text and updates the OCR
  index's `withText` and summary under the lock, or invalidates the index for the next
  `book_status` rebuild; the live status and disk index agree after adding, changing, or removing
  curator text. The text commands emit `text-changed` to the same app instance.

### Legacy curator data and repair

- M2a's v1 `curator` layer is an open object; legacy objects may hold any types for `text`,
  `lines`, `updatedAt`, and other fields. New curator layers carry `format: "curator-v1"` and are
  validated strictly (known fields types/requiredness, `additionalProperties: false`). Objects
  without that marker take an explicit legacy fallback branch: any object is accepted. A legacy
  object with a string `text` is read as a text-only layer with synthesized null-box lines (see
  **Word-box mapping**), no history/reviewed/skip, and the text is published as M2a already does.
  The new strict shape also has an optional open `legacy` field that holds the original legacy
  object once upgraded; `history[]` holds only new-shape snapshots and its size cap never prunes
  `legacy`. Unknown fields, including malformed legacy values, are preserved in `legacy` when
  the first new shape is written. A legacy object without a string `text` is metadata-only/
  unknown: it does not win published text and is preserved until an explicit M2c write. The
  editor can edit legacy text; the first save upgrades it. Any object without the format marker
  uses `legacy:<sha256 of the canonical legacy object>` as its revision token, regardless of any
  `updatedAt` it carries.
- A page file that is malformed JSON or fails the schema is marked `failed` by the job and left
  untouched (M2a's rule). M2c adds **Repair page file** for that state, under the same lock and
  with confirmation:
  - Always copy the raw file to `ocr/repair-backups/<NNNN>-<timestamp>.json` first and show the
    backup path; never delete or overwrite the only copy.
  - If the JSON parses: keep valid `ocr` and `pdf` layers and a legacy curator object with a
    string `text` (text-only, null boxes), plus any legacy `skipped: true` or legacy index skip
    state; write a valid page file, a `repair` receipt, and the history/legacy record. If nothing
    is salvageable, write a valid metadata-only curator layer with `format`, `updatedAt`,
    `lastChangeId`, and the `repair` receipt; never delete the only record.
  - If the JSON does not parse: keep the backup and write the same valid metadata-only curator
    layer with the `repair` receipt and `lastChangeId`.
  - The repair runs under the job lock and invalidates or replaces the page's cached index
    entry: the old invalid-page `Failed { afterRunId: None }` is not carried into the rebuild.
    Repair does not by itself force a new OCR. The next rebuild marks a salvaged current OCR layer
    `Done` (no re-OCR); a missing or stale OCR layer is `Pending` and the job runs it. A curator
    who wants a fresh OCR of a salvaged current layer uses **Recognise text again** (the existing
    forced-run marker). If the page was skipped (legacy index or page marker), the repaired layer
    carries `curator.skipped: true` and the page stays skipped even with a current OCR layer;
    unskip is explicit.
  - Repair is the only path that rewrites an invalid page file; the OCR job's refusal is
    unchanged. A repair request sends `invalid:<sha256 of the raw file>`; a changed file is a
    conflict. The `repair` receipt is part of the new strict curator shape. The
    `ocr/repair-backups/` directory is documented in `book-format.md` and ignored by index rebuild
    and `load_book`.
- Tests cover legacy objects with non-string/extra field types, a legacy text object with a valid
  `updatedAt` (token still `legacy:<hash>`), synthetic lines, edit, upgrade with `legacy` preserved
  after history pruning, a legacy metadata-only object, malformed JSON without salvage
  (metadata-only repair receipt and `lastChangeId`) starting from a cached invalid-page
  `Failed { afterRunId: None }` with no OCR layer, proving the rebuild returns `Pending` (not
  `Failed`) and the job runs; schema-invalid JSON with salvageable curator text, a salvaged
  current OCR layer `Done` plus a forced re-run when requested, a salvaged stale/missing OCR layer
  `Pending`, a legacy-skipped page still skipped after repair, a stale `invalid:<hash>` base, a
  repeated repair `changeId` (idempotent), the backup path, and re-OCR after repair for the
  pending/forced cases.

### Text import and panel refresh

- **Import text…** in Edit chooses a UTF-8 `.txt` file (up to 1 MiB; invalid UTF-8 or binary is
  refused), normalizes CRLF/CR to LF, splits lines and whitespace-separated words, treats blank
  lines as paragraph breaks, and saves the text as a curator layer with `sourceBase: "none"` and
  null boxes for every word. It is allowed on engine-failed, OCR-empty, and PDF-only pages with a
  valid or missing page file: the import is a new curator transcription and does not edit the
  PDF/OCR layers; the PDF text stays view-only. A page failed by an invalid page file is
  `RepairRequired`; repair first, then import. The history note names the imported file; text
  mutations clear reviewed; the base/changeId/lock/conflict rules and the history cap apply. Tests
  cover engine-failed vs invalid-failed, OCR-empty, PDF-only, invalid UTF-8, the size cap,
  history, reviewed clearing, conflict, and a retry.
- The text panel subscribes to the existing same-instance `ocr-progress` and `ocr-state` events
  and the same-instance `text-changed` event. It refetches the current page on `text-changed`, on
  OCR state changes and throttled progress while the current page is being processed, on job
  completion, and on window focus/visibility. Tauri events do not cross app processes; for another
  instance the panel polls the current page's **full page revision** every 2 seconds while
  visible — a hash of the page file, so a new OCR layer's `runId`/image, a curator change, a
  PDF/invalid change, or a repair all change it — and refetches when it changes. The mutation
  `baseRevision` is the curator-layer token; the panel poll uses this full page revision. The
  existing 5-second status poll still notices another instance's job. While an OCR job runs the panel is read-only and shows that editing resumes
  when it finishes; a panel opened during OCR updates when the page finishes, a same-instance
  window refreshes through `text-changed`, and another instance refreshes through focus or the
  poll. Tests cover the event, focus, poll, and OCR-completion paths and prove no stale text
  remains.

## Proposed file changes

```
docs/book-format.md              — curator new shape/legacy fallback, word boxes, repair receipt and backups directory (done)
docs/ocr.v1.schema.json          — strict new curator shape (format marker) plus the open legacy fallback (done)
docs/ocr.md                      — link the M2c decision to the panel and settings behavior
docs/user/getting-started.md     — view/review/highlight/correct/import/repair/skip a page
src-tauri/src/ocr/store.rs       — schema validation hooks and the skip/rebuild rules (done)
src-tauri/src/ocr/curator.rs     — new-shape types, legacy fallback, legacy tokens, mutations, history, restore (done)
src-tauri/src/ocr/curator/boxes.rs — deterministic word-box mapping and source-group validation (done)
src-tauri/src/ocr/curator_tests.rs — legacy, schema, boxes, mutations, history, skip tests (done)
src-tauri/src/ocr/job/worker.rs  — recheck curator.skipped == true under the write lock; preserve curator; withText
src-tauri/src/ocr/job/api.rs     — refactor start to .job.lock then the per-book mutex; expose locks for text commands
src-tauri/src/commands/text.rs   — read; save/import/restore/reviewed/skip/repair; base/changeId; busy/conflict; text-changed
src-tauri/src/commands/mod.rs    — declare the text commands
src-tauri/src/lib.rs             — register the text commands
src/lib/settings.ts              — per-package threshold and panel state; canonical-root localStorage helpers
src/lib/ocrStatus.ts             — reviewed/skipped wording and panel status, kept pure
src/features/reader/TextPanel.tsx — panel, tabs, OCR-original/curator views, word editor, import, history, repair, busy
src/features/reader/ReaderHeader.tsx — add Show text to the Text menu; keep the job actions
src/features/reader/Reader.tsx   — panel state, current spread, text commands, events
src/features/reader/reader.css   — panel layout, highlight colour + underline, focus and contrast
src/features/reader/*.test.tsx   — panel, threshold, edit, import, history, skip, repair, refresh, accessibility
```

## Phases & checklist

### Phase 1: schema, store, legacy data, locks, and repair

- [x] Define the `curator` layer in `docs/book-format.md` and the v1 schema: the new shape carries
      `format: "curator-v1"` and strictly validates `text`, `lines[]` with
      `text`/`bbox`/`words[]` (`text`/`bbox`), `updatedAt`, `reviewed`, `reviewedAt`, `skipped`,
      `lastChangeId`, bounded `history[]`, the `repair` receipt, and the optional open `legacy`
      field; `bbox: null` for paragraph breaks and no-source words; `additionalProperties: false`
      for the new shape. Objects without the marker take an open legacy fallback that accepts any
      field types. `history[]` snapshots are new-shape only; `legacy` is not part of the cap.
      Document `ocr/repair-backups/`; no `formatVersion` bump.
- [x] Read, validate, and write the layer in `ocr/curator.rs` and the `store.rs` hooks: strict new-shape validation; legacy
      objects with any field types (a string `text` becomes text-only with synthesized null-box
      lines; other legacy objects are metadata-only/unknown) and upgrade on first save preserving
      the legacy object in `legacy`; metadata-only layers; published-text precedence; skip
      semantics; history cap; atomic writes; leave `ocr`/`pdf` untouched.
- [x] Implement the word-box mapping and save-request validation in `ocr/curator/boxes.rs` (`sourceBase`, source groups,
      tokenization, split/merge/insert/duplicate/reorder, overlapping/rejected groups, cross-line
      groups, line boxes, rounding, nulls, legacy synthetic lines); tests for every case.
- [x] Implement all mutations (save, import, restore, reviewed, skip, repair) in `ocr/curator.rs` with revision
      tokens (`updatedAt`, `legacy:<hash>`, `invalid:<hash>`, `""`), `lastChangeId` checked before
      the base, conflict/idempotency, text-clears-reviewed, and metadata-only retention.
- [x] Add the text command surface in `commands/text.rs` (read/save/import/restore/reviewed/skip/
      repair), typed `Busy`/`Conflict`/`RepairRequired` results, registration, and tests.
- [x] Refactor `OcrJobs::start` to take `ocr/.job.lock` non-blocking before the per-book mutex,
      matching all curator mutations; preserve same-process join/recheck; tests for a fresh start
      versus a mutation and a second-process race.
- [x] Job integration: `write_page` rechecks `curator.skipped == true` under its write lock before
      writing/recording Done; active-run skip/unskip returns `Busy`; ordinary and forced runs skip
      skipped pages; `skipped: false` means unskip; text mutations update/invalidate `withText`
      and the index summary under the lock.
- [x] Legacy skip: retain an `ocr/index.json` skipped entry when the page has no marker; migrate
      it on the next curator save/repair; clearing a skip invalidates the cache and makes the page
      pending.
- [x] Invalid page repair: back up the raw file; salvage valid layers, legacy curator text, and
      legacy-skip state; when nothing is salvageable, write a valid metadata-only curator layer
      with `repair` receipt and `lastChangeId` instead of deleting; clear/replace the cached
      invalid-page failure so a missing/stale OCR layer rebuilds as Pending (not the preserved
      `Failed { afterRunId: None }`); malformed base `invalid:<hash>`; repeated `changeId`
      idempotent; a salvaged current OCR layer is Done, a legacy-skipped page stays skipped, and
      Recognise text again forces a fresh OCR; tests including the exact cached-failure state.
- [x] Tests: round-trip, legacy type variants (including a valid legacy `updatedAt` token),
      synthetic legacy lines, `legacy` preserved after history pruning, base tokens, paragraph
      break, metadata-only, skip/unskip with existing text, `skipped: false`, legacy skip, stale
      conflict, idempotent retry, history cap, repair with/without salvage, current vs stale OCR,
      legacy-skipped repair, and retry, lock order, OCR non-overwrite, invalid input.

### Phase 2: read-only text panel, confidence highlighting, and refresh

- [x] Add **Show text** to the existing Text menu; open a side panel beside the book with the
      current spread's two pages as tabs; read-only/busy while OCR runs.
- [x] Show the published text, with an **Original OCR** view that exposes stored words and `conf`;
      empty plates, failed pages, invalid page files, and legacy text have explicit states.
- [x] Add the per-package **Highlight uncertain words** control, off by default. When enabled, the
      slider starts at 0.9313 and highlights words with `conf < threshold` in the Original OCR
      view; show the flagged count and percentage.
- [x] Re-render the panel when the slider moves; never call an OCR command. Persist the setting
      per package in `localStorage`, keyed by the canonical package root plus the book id.
- [x] Subscribe to the same-instance `ocr-progress`, `ocr-state`, and `text-changed` events;
      refetch on progress/completion, same-instance saves, and window focus/visibility; poll the
      current page's full page revision (all layers) every 2 seconds while visible for another app
      instance. A panel opened during OCR updates when the page finishes, and another instance's
      OCR replacement changes the OCR part of the page revision and triggers a refetch. Tests
      cover event, focus, poll (including OCR replacement), and completion paths; Tauri events are
      not claimed to cross processes.
- [x] Accessibility: highlight with a colour plus underline, a legend, keyboard reachability, and
      labels that do not rely on colour alone.
- [x] Frontend tests for threshold filtering, the no-OCR guarantee, per-package persistence,
      empty/invalid states, same-instance events, focus refresh, the 2-second full-page revision
      poll (including another process's OCR replacement), busy, and keyboard/focus behavior.

### Phase 3: editing, import, history, reviewed, skip, and repair UI

- [x] Add **Edit** mode for the curator text with a word/line editor that tracks source groups
      and references: edit words and line breaks (split, merge, add, remove, duplicate, reorder),
      reject overlapping non-identical groups, allow cross-line groups via the union, send
      `sourceBase`/`source`/`baseRevision`/`changeId`, and show the computed boxes; paragraph
      breaks are explicit empty lines. Legacy text loads as synthesized null-box lines. PDF text
      stays view-only; a new transcription/import is allowed with null boxes.
- [x] Add **Import text…** (UTF-8 `.txt` up to 1 MiB, CRLF/CR normalized, blank lines as
      paragraph breaks) with `sourceBase: "none"` and null boxes; allowed on engine-failed,
      OCR-empty, and PDF-only pages with a valid or missing file; an invalid page file returns
      `RepairRequired` until repaired; history note with the filename; reviewed cleared;
      conflict/idempotent/lock rules.
- [x] Add **History**: list the bounded revisions (20 revisions or 256 KB, pruning oldest first)
      with timestamps and optional notes; **Restore** a revision; restore is a text mutation and
      clears reviewed; keep the OCR original visible and never overwrite it.
- [x] Add optimistic mutations for save/import/restore/reviewed/skip: stale `baseRevision` is a
      `Conflict { current }` with reload/discard; duplicate `changeId` is idempotent; text clears
      reviewed; metadata ops do not change text.
- [x] Add **Mark reviewed** / clear, with `reviewedAt`, and **Do not OCR this page** / clear, with
      `curator.skipped`; skipping never clears existing text. Clearing invalidates the cached
      skip and makes the page pending so OCR can resume; the job honors both.
- [x] Add **Repair page file** for a failed invalid page: confirmation, backup path, salvage or
      a metadata-only repair receipt with `lastChangeId` (never delete the only record), a
      salvaged current OCR layer Done, missing/stale OCR Pending, legacy-skipped stays skipped,
      Recognise text again for a forced fresh OCR, retry idempotency, and refresh. Tests cover the
      UI and command.
- [x] Ensure an OCR re-run never touches the curator layer, and a page marked skipped is not
      OCRed even with a forced run; `withText`/status refresh after edits.
- [x] Rust and frontend tests for edit/save, word-box mapping (unchanged, corrected, duplicate,
      reordered, inserted, split, merged, overlapping rejection, cross-line, line split/merge,
      paragraph break, rounding), legacy synthetic lines, import (engine-failed, OCR-empty,
      PDF-only, invalid-failed RepairRequired), history/restore, reviewed, skip/unskip,
      `skipped: false`, legacy skip migration, lock order, conflicts, idempotence, repair with and
      without salvage and retry, withText, and post-re-run precedence.

### Phase 4: integration, docs, and close-out

- [x] Add user docs: view/review, enable highlighting, adjust sensitivity, edit/import, restore,
      mark reviewed, skip/unskip, repair a page, PDF text is view-only and a new transcription is
      allowed; explain that highlighting only marks words the engine wrote.
- [x] Add developer docs for the curator schema/legacy compatibility, word-box mapping, lock
      order, repair backups, commands/events, and M2b integration.
- [ ] Run the manual check on a few preserved Dulac pages (and a PDF fixture): view, change the
      slider, confirm no OCR runs, edit/split/merge, import to an engine-failed/empty/PDF-only
      page, re-run OCR and confirm the correction survives, restore, mark reviewed, skip/unskip,
      and repair a copied package with an invalid page (backup, receipt, retry).
      Partial (2026-12-15): the debug app opened a copied Dulac package and showed the reader,
      "Text ready", and the **Text** menu; the interactive panel flows were not completed on
      the desktop session. Residual (2026-12-16): merged in #122 without the full interactive
      pass; the remaining flows are tracked in
      [M1 follow-ups](../../2026-11-02-m1-followups.md#manual-verification) and stay open there.
- [x] Sonar, markdownlint, TODO/file-size/doc-link checks, changelog; SubQ Savant 1.4 Free and
      Step 5 High review each chunk; Kimi reviews the branch before the PR; archive this plan.
      Done 2026-12-16: no new Sonar issues at push, all gates green, SubQ/Step 5/Kimi approvals
      on file, Kilo Muse Ember approved the final hardening commit; archived in
      `docs/m2c-closeout`.

## Verification

- [x] Rust tests cover the curator round-trip, word/line boxes and paragraph breaks,
      published-text precedence, history cap, legacy objects with any field types (a valid legacy
      `updatedAt` still uses `legacy:<hash>`), synthetic legacy lines, the `legacy` object
      surviving history pruning, legacy/new/invalid/missing base tokens, metadata-only layers,
      skip/unskip with existing text, `skipped: false`, legacy skip retention/migration, every
      mutation's stale-base conflict and `changeId` idempotence, OCR non-overwrite, the refactored
      start lock order, cross-instance lock/busy, the job's `skipped == true` recheck,
      `withText`/index agreement, invalid page repair (backup, no-delete receipt, clearing a
      cached `Failed { afterRunId: None }` so missing OCR becomes Pending, current OCR Done,
      legacy-skipped stays skipped, forced re-run, retry), and invalid input.
- [x] Frontend tests cover the panel, threshold from stored `conf`, no OCR call on slider moves,
      per-package persistence, same-instance event refresh, focus refresh, the 2-second
      full-page revision poll (including another process's OCR replacement), busy/read-only while
      OCR runs, word/line editing and source-group mapping, legacy lines, import
      (engine-failed/OCR-empty/PDF-only/RepairRequired), history/restore, reviewed/skip, repair,
      conflict/discard, and accessibility.
- [x] Changing the slider re-renders the panel but leaves `ocr/` and the engine untouched.
- [x] Two mutations from the same base (text or metadata): the second is a conflict, not an
      overwrite; a retry with the same change id appends one revision or no duplicate.
- [x] A skipped page with existing text keeps it; active-run skip/unskip returns `Busy`; a
      preexisting/external `skipped == true` marker is honored at the job write; `skipped: false`
      means unskip; unskip resumes OCR; a legacy index skip is retained and not silently OCRed.
- [x] Split/merge/insert/duplicate/reorder edits, overlapping-group rejection, cross-line
      groups, and paragraph breaks produce the specified deterministic boxes; null-box
      transcriptions are page-level in M2b.
- [x] A forced or ordinary OCR re-run leaves a curator layer identical and does not clear the
      `reviewed` mark on the text it still publishes; `withText` and the status agree after text
      edits, and `withText` is recounted so a repaired or retried page contributes once.
- [x] Repair backs up first, salvages what it can, never deletes the only record, writes a
      metadata-only receipt with `lastChangeId` when nothing is salvageable, retries idempotently,
      leaves a salvaged current OCR layer Done, re-OCRs a missing/stale layer (or a forced run),
      and keeps a legacy-skipped page skipped.
- [x] Import works on engine-failed/OCR-empty/PDF-only pages, returns `RepairRequired` for an
      invalid page file, refuses invalid UTF-8/oversized input, and clears reviewed with a
      history note.
- [ ] The manual check passes (residual: merged in #122 after a partial desktop pass; the
      remaining interactive flows are tracked in M1 follow-ups); the updated user guide explains
      the feature; Sonar has no new issues; SubQ and Step 5 approve each chunk; Kimi clears the
      branch before the PR.

## Open questions

- [ ] Import source type: the import refuses a non-regular file before reading it, which closes
      the blocking read for a FIFO. A path swapped to a FIFO between that check and the read still
      needs a non-blocking open plus a check on the opened handle. Deferred from the 2026-12-15
      PR review; add it only if a report shows it matters.
- [ ] Curator geometry: the source-referenced mapping is v1. Confirm M2b hit-testing on moved,
      split, and merged words and refine only the rendering; a new-curator next edit uses the
      stored boxes as its base.
- [ ] PDF text editing remains M2b; a new curator transcription/import is allowed on a PDF-only
      page and does not edit the PDF layer.
- [ ] Settings location: `localStorage` keyed by the canonical package root plus id. Does M5's
      public mode need a machine-wide setting or a package-level one? Revisit in M5.
- [ ] History retention: the 20-revision/256 KB cap is a starting point; measure a long editing
      session and adjust if it loses useful history.
- [ ] Reviewed/skipped counts: derive them on demand in v1. Add a book-level count to the status
      only if the UI needs it.
- [ ] Legacy skip migration: retain the index entry until the next curator save/repair; choose
      an on-open migration if status reads should perform it.
- [ ] Legacy upgrade is one-way on the first save; the legacy object stays in the non-pruned
      `legacy` field, not history. Does any workflow need to write the legacy shape back? Keep the
      new strict shape unless one appears.
- [ ] Editing during an OCR run is blocked (`Busy`) to avoid cross-process races; if curators need
      it, a per-page lock can be added later.
- [ ] Repair backups are kept in `ocr/repair-backups/` (rare; keep all in v1). Add a retention
      policy if repairs accumulate. A no-salvage repair leaves a metadata-only receipt layer, not
      a deleted file.
- [ ] Import size cap 1 MiB; revisit if larger transcriptions are needed.
- [ ] Panel layout on narrow windows: a side panel is the default; decide whether a small window
      falls back to a modal.
- [ ] Should the scan later show a confidence overlay? Not in v1; revisit after the text panel
      proves the control useful.
- [ ] The flag rate at 0.9313 is 24.70%; the UI copy must set that expectation and make the
      control easy to turn off.

## Risks

| Risk | Likelihood | Impact | Mitigation |
|---|---|---|---|
| A curator save corrupts the OCR or PDF layer | low | high | Write only `layers.curator`; validate the whole file; atomic rename; backup on repair; tests. |
| OCR re-run overwrites a correction | low | high | Keep the M2a "OCR never touches curator" rule; job skip recheck; test byte-for-byte preservation. |
| Legacy curator pages become invalid | med | high | Strict new shape with a marker plus an explicit open legacy fallback for any field types; synthetic lines; unconditional `legacy:<hash>` base; non-pruned `legacy` field; upgrade on first save; tests. |
| Repair loses curator text or idempotency | med | high | Back up first; salvage layers/text/skip state; metadata-only receipt/lastChangeId instead of deleting; clear the cached invalid-page failure so missing OCR is Pending; current OCR Done; forced re-run; `invalid:<hash>` base; tests. |
| Cross-process editor/OCR race | med | high | Refactor `OcrJobs::start` to `.job.lock` then per-book mutex; all mutations same order; busy; start-vs-mutation and second-process tests. |
| In-flight skip before Done | med | high | Active-run mutations return `Busy`; `write_page` rechecks `skipped == true` under the write lock; preexisting/external markers and forced tests. |
| Stale metadata overwrites newer text | med | high | Base revision + `changeId` on every mutation; conflict returns current; no auto-merge. |
| History grows a package | low | med | The 20-revision/256 KB cap prunes oldest first; test restore from the oldest kept revision. |
| Word-box mapping is ambiguous | med | med | Source groups partition keys; overlapping non-identical groups rejected; cross-line union; explicit rules/rounding tests. |
| Threshold highlighting is confused with page-turn shading | med | low | Label the control "Highlight uncertain OCR words"; keep it off by default; the assessment notes the distinction. |
| Panel shows stale text | med | low | Same-instance OCR/`text-changed` events, focus/visibility refresh, 2-second full-page revision poll (OCR/curator/PDF/repair) for other processes; tests; read-only while OCR runs. |
| Import encoding/size/invalid-page problems | low | med | UTF-8 only, 1 MiB cap, null boxes, `RepairRequired` for invalid page files, explicit history note; tests. |
| Settings do not travel with a book | low | low | The threshold is a UI preference; document it. M5 can add a portable/public mode if needed. |
| Panel renders a long page slowly | med | low | Render only the current page/spread; virtualize lines if needed. |
| Colour-only highlighting excludes some readers | med | med | Colour plus underline, a legend, and accessible labels. |

## Completion steps (when status = complete)

1. Set this plan to `complete`; move it to `plans/archive/completed/`.
2. Remove it from `to_do.md` **Next Up** and **Active plans**; update `plans/README.md`.
3. Log the user-visible change in `CHANGELOG.md` and the developer-facing details in
   `CHANGELOG.dev.md`.
4. Reference the implementation PR and the manual evidence.
5. Clean `.context/` scratch files and update `orchestration-state.md` if present.
