# Plan: M2b search and hidden text layer

Last reviewed: 2026-12-19
Date: 2026-12-19
Author: planning pass (branch `plan/m2b-search-text-layer`); revised after savant-free review
Status: draft
Linked issue/PR: n/a
Roadmap: [M2 — OCR-aware scans](2026-08-23-product-roadmap.md#m2--ocr-aware-scans-text-under-the-image)
Depends on: [M2a OCR engine and pipeline](2026-11-07-m2a-ocr-pipeline.md) (complete through Phase 4),
[M2c highlighting and correction](archive/completed/2026-12-13-m2c-highlighting-and-correction.md) (complete)

## Goal

Make the recognised text usable while the reader keeps showing scans. Two surfaces: a
full-text search that finds a word or phrase anywhere in the book, jumps to its page, and
marks the hit on the scan; and a hidden text layer over every page image so a reader can
select and copy the page's text. Both read the **published text** — the first layer present
in the order `curator`, `ocr`, `pdf` — so a curator's correction is what search finds and
what the layer offers, exactly as `published_text` in `src-tauri/src/ocr/store.rs` already
resolves it. The book is a WebGL canvas, so the text layer is a DOM overlay placed from the
engine's projected page geometry; boxes stay in the normalized page coordinates the `ocr/`
files already store.

## Out of scope

- Page export with embedded text. That is M2d.
- Rendered text mode, reflow, and a clean whole-book reading view. That is M3.
- Annotations, hotspots, and curator detail views. That is M6.
- Editing PDF text. M2c made the `pdf` layer view-only; the edit path is a new curator
  transcription or import, which is already shipped. M2b only searches and displays it.
- Word boxes for embedded PDF text from pdfium's character boxes. That stays an M2a
  follow-up, triggered only if page-level hits on PDF-only pages feel too coarse in the
  manual pass (see Open questions).
- Search inside notes, annotations, or the book's metadata (title, attribution).
- Semantic or vector search. That is M8.
- Fuzzy, phonetic, regular-expression, or Arabic alef/diacritic folding. v1 is
  case-insensitive substring matching on NFKC-normalised text; its known matching limits
  are listed under **Writing systems**.
- A persisted search index on disk. The index is in-memory, per app session.
- Languages beyond what M2a ships. The design must not assume English word spacing
  (see **Writing systems** below), but no new language data lands here.
- Changes to the `ocr/` schema or `formatVersion`. Search and the text layer are read-only
  consumers of files that already exist. `PageView` gains `pageLabel` (already in
  `meta.json`, just not exposed) — a view change, not a format change.

## Current state

- `ocr/<NNNN>.json` (schema v1) holds `layers.ocr` (engine, `text`, `lines[].words[]` with
  `text`, `bbox`, `conf`), `layers.pdf` (`text` only, no boxes), and `layers.curator`
  (`curator-v1`: `text`, `lines[]` with nullable `bbox`/word `bbox`, reviewed/skipped
  metadata, history). A page file exists only once some layer has content.
- `published_text(page)` in `store.rs` returns the first layer's `text` string in the order
  `curator`, `ocr`, `pdf`. There is **no** function yet that returns the winning layer's
  *lines with boxes*; `read_text` (`commands/text.rs`) returns a panel-shaped `TextView`
  that mixes curator, raw OCR JSON, and PDF text, and the precedence rule lives only in Rust.
- `PageView` (`commands/view.rs`) carries only `path`, `width`, `height` — `pageLabel`
  exists in `meta.json` (schema-validated, `book_format/mod.rs`) but never reaches the
  frontend, and `labels.ts` does not use it.
- Commands today: `run_ocr`, `cancel_ocr`, `ocr_status`, and the M2c text commands
  (`read_text`, `save_text`, `import_text`, `restore_text`, `set_text_reviewed`,
  `set_text_skipped`, `repair_text_page`). Page files are written atomically; `load_book`
  does not read `ocr/`.
- The flipbook engine publishes projected page geometry: `EngineOptions.onGeometry`
  receives a `Float32Array` with `GEOMETRY_SLOTS` (3) × `GEOMETRY_STRIDE` (9) floats —
  slot 0 the left resting page, slot 1 the right resting page, slot 2 the turning leaf's
  visible face — each `[page, x0,y0, x1,y1, x2,y2, x3,y3]` in **drawing-buffer** pixels,
  corners ordered top-left, top-right, bottom-right, bottom-left as the page reads.
  `corners.ts` says the buffer exists for "M2's text overlay and M6's hotspots". Nothing
  consumes it yet: `useEngine` does not pass `onGeometry`.
- Two geometry facts the overlay must respect:
  - **Letterboxing.** The book's page box takes the first page's aspect
    (`engine.ts` builds `Book` from `pages[0]`), and every other page's texture is fitted
    inside that box by `fitRect(w, h, boxAspect)` (`fit.ts`, ADR-0001 pad-to-uniform).
    OCR/curator boxes are normalized to the display *image*, not the page box, so image
    `(u,v)` must pass through the page's fit rect before the page-box homography.
  - **Render scale.** `renderer.layout` caps the drawing buffer at
    `min(2, devicePixelRatio)` (`renderer.ts:112-116`), so canvas pixels per CSS pixel are
    `canvas.width / canvas.clientWidth`, not raw `devicePixelRatio`.
- **Turn states.** `EngineChange.turning` is true during a curl *and* during a reduced-motion
  cross-fade (`engine.ts:304`), but false during a corner **peek** (`turnMachine.ts:96-98`).
  During any turn `beginTurn` re-points slots 0/1 to the next spread's pages
  (`turnMachine.ts:148-149`), and slot 2 carries the leaf's visible face whenever a leaf is
  lifted — turn, peek, or fade. So "a leaf is up" is observable as `slot2.page >= 0` in the
  geometry buffer, with `change.turning` covering the fade case.
- The reader chrome has `ReaderHeader` (title, page indicator, Text menu with OCR controls),
  `ReaderBar` (scrubber, notes toggle), `NotesPanel`, and `TextPanel` (M2c's review/edit
  surface, docked via `useReaderPanels`). Settings persist per book in `localStorage`
  (`src/lib/settings.ts`). `usePageText` shows the refresh pattern the overlay needs:
  same-instance `text-changed`, `ocr-progress`, `ocr-state` events, window focus/visibility,
  and a 2-second poll of the page revision while visible — because Tauri events do not
  cross app processes.
- Page turns are drag-driven on the canvas. Any DOM overlay that intercepts pointer events
  over the page area breaks turning there. `usePageKeys` ignores modifier keys
  (`keys.ts`), so `Ctrl/Cmd+F` needs its own handler, and `useEscape` only knows the panel
  `anyOpen` state.

## Approach

### Published layer resolution (Rust, one new function)

Add `published_layer(page: &Value) -> Option<PublishedLayer>` beside `published_text` in
`src-tauri/src/ocr/store.rs` (or a sibling module if `store.rs` grows past its size
marker). It applies the same precedence — `curator`, `ocr`, `pdf` — but returns the winning
layer's **lines**, normalised to one shape:

```rust
pub struct PublishedLayer {
    pub source: PublishedSource,        // Curator | Ocr | Pdf
    pub text: String,                   // same string published_text returns
    pub lines: Vec<PublishedLine>,      // may be empty (pdf, or text with no line data)
}
pub struct PublishedLine {
    pub index: usize,                   // position in the layer's lines, for stable keys
    pub bbox: Option<[f64; 4]>,
    pub words: Vec<PublishedWord>,      // { text, bbox: Option<[f64;4]> }
}
```

- `curator`: read `lines` as stored (`curator-v1` shape; a legacy string `text` synthesises
  null-box lines through the same synthesis M2c's editor uses — reuse it, do not
  duplicate). A metadata-only curator layer (no `text`) does not win, matching
  `published_text`.
- `ocr`: lines already carry `bbox` and `words[{text, bbox, conf}]`; line text is the words
  joined with one space (the `ocr` layer stores no per-line `text`). `conf` is dropped here —
  the overlay does not need it.
- `pdf`: `text` only, `lines` empty. The page is searchable but gets no positioned text.
- **`text` vs `lines` can disagree.** A curator `text` is not guaranteed to equal its words
  joined (legacy objects, imports, repairs, hand edits), and a line may carry `text` with no
  words. The rule: the search index and the overlay are built from **lines/words**, never
  from the `text` string; the `text` string remains what `published_text` returns for the
  panel and for copy fallback. Words are aligned to the stored `text` in order (each word's
  `str::find` from a moving cursor); a word that cannot be located still counts for search
  and marks but contributes no snippet span. Tests cover a disagreeing layer.
- **Keep `published_text` string-only.** It runs on the hot path (`count_text_pages` after
  every text mutation); do not route it through line parsing. Tests assert `published_text`
  and `published_layer(...).text` agree on every layer combination instead.

### Search index (Rust, in-memory, per book)

New module `src-tauri/src/ocr/search.rs` plus `search_text` and `text_layer` commands
(`src-tauri/src/commands/search.rs`, or `text.rs` if it stays small).

- **Per-page entry.** For each page `0..meta.pages.len()`: the published layer's words,
  a normalized search string, and a map from each normalized character back to its word
  (`word_id`, or none for separators). Each word also records its stored-text span when the
  alignment above finds one (for snippets), and its `(line, word)` indices plus `bbox` for
  marks. Pages with no published text contribute nothing. A page whose published source is
  `pdf`, or whose lines are all null-box, enters with words but no boxes — searchable,
  page-level hits only.
- **Normalization** (one function, applied to page text *and* the query):
  1. NFKC (folds ligatures like `ﬁ`, compatibility forms), then Unicode lowercase.
  2. Drop a hyphen or soft hyphen (U+00AD) immediately before a line break, so OCR's
     `exam-\nple` matches `example`.
  3. Collapse every whitespace run to one space; additionally remove spaces between two
     adjacent CJK characters (ideographs U+4E00–9FFF and U+3400–4DBF, kana U+3040–30FF,
     hangul U+AC00–D7AF, and CJK extension ranges), so spaced and unspaced CJK both match.
  4. The char→word map is built from the *normalized* string, so match offsets always land
     on real characters.
- **Matching.** `str::match_indices` on the normalized haystack — literal substring, no
  regex, so `a+b` is literal. The query is trimmed, normalized by the same function, and
  capped at 200 Unicode scalars (over-length is truncated, not an error). Empty after
  normalization returns an empty result.
- **Hits.** `{ page, source, before, match, after, marks, total }`-shaped response
  `{ query, total, truncated, unreadablePages, hits }`:
  - `total` counts **all** matches across the book (the scan already visits everything);
    `hits` caps at 500 with `truncated: true`; ordering is page, then position.
  - `before`/`match`/`after` are stored-text snippets (~48 chars of context each side), so
    the frontend renders `<mark>` without re-deriving offsets after normalization. `match`
    is the stored span covering the matched words; when the span cannot be aligned it falls
    back to the matched words joined by spaces.
  - `marks` is a list of `{ line, wordStart, wordEnd }` — inclusive word-index ranges into
    the published layer's lines for that page (empty for no-box pages). Word indices are the
    layer's own indices, so they stay valid even when some lines have null boxes.
- **Index lifetime.** A `Mutex<HashMap<canonical_root, SearchIndex>>` in managed state,
  keyed by canonical package root like the OCR job registry. The index stats every
  `ocr/<NNNN>.json` and `meta.json`'s page count on each query — the same size+mtime style
  of check the M5 shelf plan specifies — and re-reads only files whose stamp changed.
  Stamps are cached for missing and invalid files too, so an invalid page is noticed when
  it changes without being re-parsed every query; invalid files are skipped and counted in
  `unreadablePages`, never fatal. The book's entry is dropped on `close_book`, and the map
  is capped (evict oldest) so a long session cannot grow it without bound.
- **Concurrency.** `search_text` is read-only and takes no job lock: it never writes, and
  atomic page writes mean it can run while OCR or a curator edit is in flight. It may see a
  slightly stale page; the next query picks up the new stamp. It works while a job runs,
  during `busy` from a second instance, and on books that were never OCRed.
- **Cost.** First search on a 202-page book parses ~202 small JSON files once (tens of ms,
  off the UI path behind a debounced command). Memory is one normalized string plus the word
  map per page — low single-digit MB for a typical book.
- **`text_layer(root, page)`** returns `{ page, pageRevision, source, text, lines,
  invalidReason? }` — the `PublishedLayer` plus the page revision the refresh logic polls.
  Missing page file or no published text → `source: null`, `text: null`, `lines: []`
  (mirroring `read_text`'s shape); an invalid file → `source: null`, `invalidReason` set,
  never an error. The overlay renders nothing for `lines: []`.
- **PDF-layer decision.** Search covers **published text only**. M2a kept the `pdf` layer so
  it stays searchable *on pages where it is the published text* (no OCR/curator yet); once
  OCR publishes, its boxes-backed text wins and the PDF text is not separately indexed.
  Exact PDF phrases mangled by OCR are the accepted loss; the M2a sentence is read in that
  light, and this plan records the decision.

### Hidden text layer (frontend)

New `TextLayer` component rendered as a sibling overlay above the `<canvas>` inside
`.reader`, fed by the engine's `onGeometry` buffer.

- **Wiring.** `useEngine` gains an `onGeometry` option passed through to
  `FlipbookEngine.create`; `Reader` hands the buffer to `TextLayer`. Geometry updates fire
  every turn frame, so `TextLayer` writes positions **imperatively** (direct style writes
  from the callback, throttled to one update per animation frame) — React state carries only
  the per-page text data, never the buffer. The overlay renders only once the engine status
  is `ready`, at a z-index between the canvas and the header chrome.
- **Coordinate mapping, three steps:**
  1. Buffer → CSS pixels: divide by `canvas.width / canvas.clientWidth` (the renderer's
     actual scale, capped at 2 — *not* raw `devicePixelRatio`).
  2. Image `(u,v)` → page-box `(U,V)`: apply the page's `fitRect(page.width, page.height,
     boxAspect)` where `boxAspect = pages[0].height / pages[0].width` (the aspect the book
     box was built from). This is what keeps text aligned on mixed-aspect books; without it
     every non-first-aspect page is misplaced. `fitRect` is already exported and pure.
  3. Page-box `(U,V)` → screen: the homography defined by the slot's projected quad.
- **Per-line placement.** Each positioned line becomes one absolutely-positioned div inside
  a per-page container whose local coordinate system is the page box in CSS pixels (the
  quad's width/height). The div sits at `(bbox.x·PW, bbox.y·PH)` with size
  `(bbox.w·PW, bbox.h·PH)`, where `PW`/`PH` are the page box's CSS-pixel size, and gets an
  affine `transform: matrix(a,b,c,d,e,f)` fitted to three projected corners of the line's
  bbox (CSS column-major convention: `x' = a·x + c·y + e`, `y' = b·x + d·y + f`). The
  un-transformed box is therefore well-defined, and the affine approximates the homography
  over a line-sized element. Inside the div the words render inline in stored order with
  `white-space: nowrap`, `overflow: hidden`, `font-size` derived from the projected line
  height (start at 0.75×height, tune on the fixture), and `unicode-bidi: plaintext` on the
  container so the browser handles RTL and CJK shaping. Highlight rectangles bypass the
  affine entirely: each marked word's bbox corners are projected through the full
  homography and drawn as a `clip-path: polygon()` div — exact under perspective.
- **Mixed and missing boxes.** Lines with a `bbox` render positioned; lines (or words) with
  null boxes still need copy coverage. Rule: if **any** of a page's published lines lacks a
  box, the page additionally renders a plain block containing the unpositioned text (the
  concatenation of box-less lines, in order) inside the same selectable context, keyed by
  original line index so React keys never collide with positioned lines. If **no** line has
  a box but the page has published text (pdf source, curator import), the page renders one
  transparent full-page-area text block (covering the page quad's bounds, `color:
  transparent`, `user-select: text` when selection mode is on) holding the whole `text` —
  real DOM text a mouse drag can select, with no scan-aligned marks.
- **Page-turn behaviour.** Text and highlights render only for slots 0 and 1, and only when
  `!change.turning` **and** slot 2's `page` is `-1` — i.e. no leaf is lifted for a turn, a
  peek, or a fade. While any leaf is up the overlay hides entirely (a half-turned page's
  resting slots already show the *next* spread's pages, so per-slot gating alone is wrong).
  On settle the correct pages' layers reappear. Hit navigation goes through `goTo`, which
  settles, so a marked hit is always on a settled page.
- **Pointer events and select/copy.** The overlay is `pointer-events: none` by default, so
  drag-turning is unaffected. A **Select text** toggle in the reader's Text menu switches the
  visible pages' layers (positioned lines, plain blocks, and the full-page fallback) to
  `pointer-events: auto; user-select: text`. While it is on, presses that start on text do
  not turn the page; turns still work from margins, chrome, and keyboard. The choice
  persists in `localStorage` per book like the M2c panel settings. Default off — most
  reading is turning, not copying.
- **Text is transparent but real.** `color: transparent` keeps glyphs invisible over the
  scan; selection and copy use the DOM text. The container is `aria-hidden="true"`: the
  canvas keeps its `aria-label`, and the M2c TextPanel already exposes the same text to
  assistive tech — `aria-hidden` does not affect pointer selection, it only prevents
  duplicate announcements.
- **Data per page.** `useTextLayer` fetches `text_layer(root, page)` for each visible page
  and keeps it fresh with the `usePageText` pattern: `text-changed` and OCR events for this
  root, focus/visibility, and a 2-second poll of `pageRevision` while visible. An active
  search re-runs on `text-changed` for the same root, and the overlay clamps/drops marks
  whose `(line, wordStart, wordEnd)` fall outside the freshly loaded layer, so a
  concurrent curator edit cannot leave dangling highlights.

### Search UI (frontend)

- **Entry point.** A search field in `ReaderHeader` beside the page indicator (icon +
  input, expanding on focus). `Ctrl/Cmd+F` is handled by a document-level `keydown` in the
  reader (the existing `usePageKeys` ignores modifiers) that `preventDefault`s the webview
  find bar and focuses/selects the field. Esc clears the query and closes the results; the
  search-open state joins the `anyOpen` input to `useEscape` so panel-Esc ordering stays
  coherent.
- **Query flow.** Debounce 200 ms; `search_text(root, query)` through `src/lib/api.ts`.
  While a request is in flight newer queries supersede it (sequence guard, same pattern as
  `usePageText`'s epoch). Empty query clears results. Errors map through `src/lib/errors.ts`.
- **Results.** A dropdown under the field lists hits: page label, the `before`/`match`/`after`
  snippet with `match` in `<mark>`, and `n of total` with a "first 500" note when
  `truncated`. `pageLabel` requires adding it to `PageView` (`commands/view.rs`),
  `bookTypes.ts`, and a `labels.ts` helper that prefers `pageLabel` over the computed
  indicator — listed in Proposed file changes.
- **Hit navigation.** Enter on a result, or next/previous buttons, cycles hits in order —
  jumping spreads via `goTo` as needed. The active hit's `marks` go to `TextLayer`, which
  draws the highlight rectangles described above; other hits on the visible pages get a
  fainter style. Hits with empty `marks` (no-box pages) still jump to the page and show the
  snippet; nothing is marked on the scan.
- **States.** No text yet (book never OCRed, OCR running): search works over whatever
  published text exists; zero text-bearing pages shows one explanatory line, not an empty
  list. `unreadablePages > 0` shows a subtle note. A "text still being read" hint is
  deliberately omitted — the header's OCR status already covers it.
- **Writing systems and matching limits.** Matching is literal substring on NFKC +
  lowercase text: CJK matches with or without spaces (spaces between adjacent CJK chars are
  dropped in normalization), Arabic matches as a string, and `unicode-bidi: plaintext`
  keeps glyph order correct in the overlay. Known v1 limits, documented for users later:
  no Arabic alef/hamza folding or diacritic/tatweel stripping, and OCR hyphenation is only
  repaired for the `-\n` case above — `exam-\nple` matches `example`, but a real hyphenated
  compound does not gain a second unhyphenated form. Word-level highlight granularity is
  coarse for scripts where Tesseract's "words" are segments; only English ships today, and
  the 14-language follow-up re-verifies.
- **M2c carry-forward.** M2c left hit-testing on moved/split/merged curator words to M2b:
  word-box mapping already gives every curator word a deterministic box, so marks land on
  the corrected geometry — Phase 2 tests cover a moved, split, and merged word. PDF text
  stays read-only (see Out of scope).

### Alternatives considered

| Option | Why not chosen |
|---|---|
| Search in the webview (fetch all page texts, index in JS) | Ships the whole book's text over IPC and duplicates the published-text rule in TypeScript; the Rust index keeps one authority and stays fast. |
| Re-scan all page files on every query, no cache | ~202 JSON parses per keystroke; fine once, not while typing. Per-page stamps make the cache nearly free. |
| Persistent index (sqlite, fst, or a file in the package) | A new dependency or a new package file for data that rebuilds in tens of ms; revisit only if books grow to thousands of pages. |
| Per-word absolutely-positioned spans | More DOM nodes, worse text selection, and bidi order fights the stored order; line-level flow plus projected highlight rects is smaller and more correct. |
| Overlay `pointer-events: auto` always | Covers the page and breaks drag-turning wherever text sits. The Select-text toggle confines the cost to when it is wanted. |
| Render text on the turning leaf / mid-turn slots | The leaf is curved and slots 0/1 re-point to the next spread mid-turn; hide the whole overlay while any leaf is up. |
| Search every layer, not just published | Would surface OCR text a curator replaced, contradicting "curator text wins in search". Published-only is the recorded decision. |
| Regex or fuzzy matching | Literal substring is predictable and safe; regex opens ReDoS and UI complexity for no v1 need. |
| `published_text` delegates to `published_layer` | Would parse lines on the `count_text_pages` hot path; keep the string-only function and assert agreement in tests. |

## Proposed file changes

- `plans/2026-12-19-m2b-search-text-layer.md` (this plan), `to_do.md`, `plans/README.md`.
- `src-tauri/src/ocr/store.rs` (or new `src-tauri/src/ocr/published.rs`): `PublishedLayer`
  resolution; `published_text` stays string-only.
- `src-tauri/src/ocr/search.rs` (new): per-book index, normalization, hit mapping, caps.
- `src-tauri/src/commands/search.rs` (new): `search_text`, `text_layer`.
- `src-tauri/src/commands/view.rs`: add `pageLabel` to `PageView`.
- `src-tauri/src/commands/mod.rs`, `src-tauri/src/lib.rs`: managed search-index state,
  command registration, index eviction on `close_book`.
- `src/lib/api.ts`, `src/lib/bookTypes.ts` (`PageView.pageLabel`, search types),
  `src/lib/errors.ts`, `src/lib/labels.ts` (reader `labels.ts` page-label helper).
- `src/features/reader/TextLayer.tsx` (new), `useTextLayer.ts` (new), geometry wiring in
  `useEngine.ts`/`Reader.tsx`.
- `src/features/reader/SearchBar.tsx` (new), `useSearch.ts` (new), `ReaderHeader.tsx`,
  reader-level `Ctrl/Cmd+F` + Esc handling (`useReaderKeys.ts` or `Reader.tsx`),
  `reader.css`.
- `src/lib/settings.ts`: persist the Select-text toggle per book.
- `docs/user/getting-started.md`: search and select/copy section. `docs/ocr.md`: a short
  "search and text layer" note pointing at the plan's decisions. Both changelogs.

## Phases & checklist

### Phase 0: register the plan — done

- [x] Add this plan to `to_do.md` (Active plans) and `plans/README.md`; the M2a plan links it.
      It stays out of Next Up (already at 5 items) until approved and Phase 1 starts.

### Phase 1: published layer and search backend

- [ ] `PublishedLayer` resolution with tests over every layer combination: curator text,
      metadata-only curator, legacy string curator, ocr, pdf, missing file, invalid file,
      and precedence order; `text`-vs-`lines` disagreement covered.
- [ ] Search index: NFKC + lowercase + `-\n` join + whitespace/CJK-space collapse
      normalisation shared by page text and query; char→word map; per-page stamps
      (including missing/invalid); `unreadablePages`; `total` + 500-hit cap; eviction on
      `close_book` and map cap.
- [ ] `search_text` (`before`/`match`/`after` snippets) and `text_layer` commands;
      `pageLabel` on `PageView`; `src/lib` wrappers; error mapping.
- [ ] Tests: phrase across a line break and across a paragraph break, `exam-\nple`, CJK
      spaced and unspaced, Arabic RTL string, NFKC ligature and decomposed-accent input,
      literal special characters, query over-length truncation, invalidation after a
      simulated page-file change, hit→word marks on a known fixture, no-box pdf page hit
      without marks, `total` exceeding the cap.

### Phase 2: text layer overlay

- [ ] Pass `onGeometry` through `useEngine`; `TextLayer` writes transforms imperatively
      (rAF-throttled), React state holds only page text.
- [ ] Coordinate pipeline: buffer→CSS scale (`canvas.width/clientWidth`), image→page-box
      `fitRect`, page-box→screen homography; per-line affine `matrix()` with the specified
      local box, font sizing, `nowrap`, and `unicode-bidi: plaintext`.
- [ ] Mixed-box pages (plain block for unpositioned text, original line indices as keys),
      all-null-box pages (transparent full-page selectable block), no-text pages (nothing).
- [ ] Hide overlay while `change.turning` or slot2 `page >= 0`; restore on settle.
- [ ] Select-text toggle in the Text menu, persisted per book; pointer-events behaviour.
- [ ] Highlight rectangles for active/other hits via projected word boxes and
      `clip-path: polygon()`; clamp/drop out-of-range marks after text changes.
- [ ] Tests: fit-rect mapping on a mixed-aspect book, homography/affine math on a synthetic
      quad, scale derivation at DPR > 2, slot visibility during turn/peek/fade, null-box and
      mixed pages, plain-block and full-page fallback, toggle persistence, refresh on
      `text-changed` and poll, marks on moved/split/merged curator words.

### Phase 3: search UI

- [ ] `SearchBar` in `ReaderHeader`, document-level `Ctrl/Cmd+F` with `preventDefault`,
      debounce, supersede-on-newer-query, Esc clears and joins `anyOpen`.
- [ ] Results dropdown: page label (with `pageLabel`), `before`/`match`/`after` snippet,
      `n of total`, truncation and empty/unreadable states.
- [ ] Hit navigation: jump via `goTo`, next/previous, active-hit marks in `TextLayer`,
      no-mark hits still jump; active search re-runs on `text-changed`.
- [ ] Tests: debounce and supersede, result rendering, jump calls `goTo` with the right
      spread, next/prev cycles across spreads, Esc behaviour, error path.

### Phase 4: docs and close-out

- [ ] User docs section (search, select/copy, published-text rule, matching limits);
      `docs/ocr.md` note; both changelogs.
- [ ] Manual pass on the Dulac fixture book: find a known word, select and copy page text
      (including a PDF-imported book's fallback block), verify hit marks align on both pages
      of a spread and after a turn, verify a curator-corrected word is what search finds,
      verify a mixed-aspect book if one is available.
- [ ] Update the roadmap M2 checklist boxes that this plan covers, and `to_do.md`.

## Verification

- [ ] `cargo test` passes on Linux, macOS, and Windows in CI; Rust coverage stays ≥ 80%.
- [ ] Frontend Vitest suites pass; the 80% line gate on `src/lib` holds (new reader code is
      covered by component tests as the existing panels are).
- [ ] Local Sonar scan reports no new issues.
- [ ] Search on the 202-page Dulac book responds within the debounce without touching the
      reader's frame rate; the index builds once and re-parses only changed pages (a test
      asserts the parse count).
- [ ] Hit highlight alignment verified by eye on a spread, on a mixed-aspect book, and after
      a page turn; no text layer is visible mid-turn, mid-peek, or mid-fade.
- [ ] Select/copy verified on a scan page (positioned lines), a mixed-box page, and a
      PDF-imported page (full-page fallback) — with a real mouse drag, not just DOM APIs.

## Open questions

- [ ] Minimum query length: propose 1 character (CJK single characters are meaningful).
      Confirm at review.
- [ ] Result cap of 500, snippet context ±48 chars, hit marks as inclusive
      `wordStart`/`wordEnd`: confirm, or adjust after seeing real books.
- [ ] Should the Select-text toggle persist per book or globally? Propose per book, matching
      the M2c settings pattern.
- [ ] PDF word boxes: if page-level hits on PDF-only pages feel too coarse in the manual
      pass, promote the M2a follow-up (pdfium character boxes → normalized boxes) to its own
      plan. M2b does not block on it.
- [ ] During an active OCR run the index grows page by page; hits on not-yet-OCRed pages
      simply do not exist. The existing header OCR status is proposed as sufficient.

## Risks

| Risk | Likelihood | Impact | Mitigation |
|---|---|---|---|
| Affine line placement drifts under strong perspective | low | low | Lines are small; highlights bypass the affine with exact projected quads via `clip-path`. Measure on the fixture in Phase 2. |
| Text layer misleads on curved leaf or mid-turn slots | med | med | Overlay hides whenever `turning` or slot2 `page >= 0`; covers turn, peek, and fade. |
| Select-text toggle surprises users (turn dead zones) | med | low | Default off, per-book persistence; turns still work from margins, chrome, and keyboard. |
| Index memory on very large books | low | low | Per-page normalized text + word map is a few MB at 202 pages; entries evict on close and the map is capped. |
| Stale results while OCR/edits land mid-search | med | low | Per-page stamps re-parse changed files on the next query; atomic writes prevent torn reads; marks are clamped against fresh layers. |
| `published_text` and `published_layer` disagree | low | high | One precedence rule; `published_text` stays string-only and tests assert the texts agree on every layer combination. |
| RTL/CJK matching or highlight granularity disappoints once languages ship | med | low | English-only today; NFKC + CJK-space normalization and bidi are script-agnostic and tested with non-Latin strings; limits documented for the language follow-up. |
| `text`-vs-`lines` divergence produces odd snippets | low | low | Words align to stored text in order; unlocatable words still search and mark but contribute no snippet span; tests cover a disagreeing layer. |

## Completion steps (when status = complete)

When this plan is complete, follow this workflow:

1. **Update plan status** to `complete` or `abandoned`
2. **Move this file** to `plans/archive/completed/` (or `plans/archive/superseded/` if abandoned;
   `plans/deferred/` if postponed). See [`../plans/README.md`](../plans/README.md).
3. **Log every meaningful completion once** (skip only truly trivial edits; public impact
   first — see [`../policies/changelog-conventions.md`](../policies/changelog-conventions.md)):
   - User-visible changes (incl. caller-facing security) → `CHANGELOG.md`
   - Internal/harness/CI tooling → `CHANGELOG.dev.md`
   - Operational maintenance → `MAINTENANCE.md`
4. **Remove related items from `to_do.md`** (**Next Up** and **Active plans**); it is not a
   completion-history file.
5. **Clean up `.context/` scratch files** (archive or delete)
6. **Update `orchestration-state.md`** if present (set phase to `complete`/`blocked`)
7. **Reference the completion** with links to related commits/PRs

Use [`prompts/cleanup-completed-work.md`](../prompts/cleanup-completed-work.md) for systematic cleanup.
