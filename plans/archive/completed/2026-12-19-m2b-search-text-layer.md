# Plan: M2b search and hidden text layer

Last reviewed: 2026-12-21
Date: 2026-12-19
Author: planning pass (branch `plan/m2b-search-text-layer`); revised through repeated
model and bot review rounds (savant, deepseek-flash-free, deepseek-v4.1-flash
opencode-go, Sourcery, CodeRabbit)
Status: complete
Linked issue/PR: n/a
Roadmap: [M2 — OCR-aware scans](../../2026-08-23-product-roadmap.md#m2--ocr-aware-scans-text-under-the-image)
Depends on: [M2a OCR engine and pipeline](../../2026-11-07-m2a-ocr-pipeline.md) (complete through Phase 4),
[M2c highlighting and correction](2026-12-13-m2c-highlighting-and-correction.md) (complete)

## Goal

Make the recognised text usable while the reader keeps showing scans. Two surfaces: a
full-text search that finds a word or phrase anywhere in the book, jumps to its page, and
marks the hit on the scan; and a hidden text layer over every page image so a reader can
select and copy the page's text. Both read the **published text** — the first layer with a string `text`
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
  case-folded literal substring matching; its known matching limits are listed under
  **Writing systems**.
- A persisted search index on disk. The index is in-memory, per app session.
- Languages beyond what M2a ships. The design must not assume English word spacing
  (see **Writing systems** below), but no new language data lands here.
- Changes to the `ocr/` schema or `formatVersion`. Search and the text layer are read-only
  consumers of files that already exist. `PageView` gains `pageLabel` (already in
  `meta.json`, just not exposed) — a view change, not a format change.

## Current state

- `ocr/<NNNN>.json` (schema v1) holds `layers.ocr` (engine, `text`, `lines[].words[]` with
  `text`, `bbox`, `conf`), `layers.pdf` (`text` only, no boxes and no lines), and
  `layers.curator` (`curator-v1`: `text`, `lines[]` with nullable `bbox`/word `bbox`,
  reviewed/skipped metadata, history; a legacy open-shape object is also valid). A page
  file is written once the OCR worker has produced a layer — including a blank plate,
  whose `text` is empty and which therefore contributes no search entries.
- `published_text(page)` in `store.rs` returns the first layer's `text` string in the order
  `curator`, `ocr`, `pdf` (predicate: the layer has a string `text`; an empty string still
  counts). There is **no** function yet that returns the winning layer's *lines with
  boxes*; `read_text` (`commands/text.rs`) returns a panel-shaped `TextView` that mixes
  curator, raw OCR JSON, and PDF text. The precedence rule lives in `store.rs` — with
  two mirrors that must be kept in step if it ever changes: `publishedSource` in
  `src/features/reader/TextReading.tsx` and the scorer in `scripts/ocr_spike.py`.
- `PageView` (`commands/view.rs`) carries only `path`, `width`, `height` — `pageLabel`
  exists in `meta.json` (schema-validated, `book_format/mod.rs`) but never reaches the
  frontend, and `labels.ts` does not use it. `PageView` has no `rename_all`, so new fields
  need explicit serde attributes.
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
- Three geometry facts the overlay must respect:
  - **The resting page is curved, not planar.** `writeStackSlot` publishes only the four
    corners of `restProfile`'s endpoints (`corners.ts:45-55`), but `stackTop` renders a
    NU=48-column gutter curve (`geometry.ts:83-112`) whose deviation is concentrated near
    the spine — a planar homology through the four corners misses the real surface by
    ~10 px near the gutter. The overlay needs the profile samples, not just corners.
  - **Letterboxing.** The book's page box takes the first page's aspect
    (`engine.ts` builds `Book` from `pages[0]`), and every other page's texture is fitted
    inside that box by `fitRect(w, h, boxAspect)` (`fit.ts`, ADR-0001 pad-to-uniform).
    OCR/curator boxes are normalized to the display *image*, not the page box, so image
    `(u,v)` must pass through the page's fit rect before page-box mapping.
  - **Render scale.** `renderer.layout` caps the drawing buffer at
    `min(2, devicePixelRatio)` (`renderer.ts:112-116`), so canvas pixels per CSS pixel are
    `canvas.width / canvas.clientWidth`, not raw `devicePixelRatio`.
- **Turn states and the geometry lifecycle.** `EngineChange.turning` is true during a curl
  *and* during a reduced-motion cross-fade (`engine.ts:304`), but false during a corner
  **peek** (`turnMachine.ts:96-98`). Slot 2 carries the leaf's visible face during a turn
  or a peek; during a fade `machine.turn` is null so slot 2 is `-1` — the fade is covered
  by `turning` alone. During any turn `beginTurn` re-points the uncovered resting slot to
  the next spread's page (`turnMachine.ts:148-149`). Geometry publishes on the first frame
  and on change;
  an idle book does not republish, and `createGeometryBuffer` is zero-filled, so an
  unread buffer is *not* a valid "nothing here" sentinel (slot pages read 0, not -1).
  `onChange` dedupes, so a peek ending may produce no new `EngineChange`.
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
  `anyOpen` state. `.reader` sets both `user-select` and `-webkit-user-select` to `none`,
  so selectable layers must set both properties.

## Approach

### Published layer resolution (Rust, one new function + one shared helper)

Factor the winning-layer selection into one tiny helper — first layer in `curator`, `ocr`,
`pdf` order whose `text` is a string — used by both `published_text` (which keeps returning
that string, empty included, on the `count_text_pages` hot path) and the new
`published_layer`. Tests assert the two agree on every layer combination.

`published_layer(page: &Value) -> Option<PublishedLayer>` returns the winning layer's
**lines**, normalised to one shape:

```rust
pub struct PublishedLayer {
    pub source: PublishedSource,        // Curator | Ocr | Pdf
    pub text: String,                   // same string published_text returns
    pub lines: Vec<PublishedLine>,      // synthesised when the layer has text but no lines
}
pub struct PublishedLine {
    pub index: usize,                   // original line index, serialized as index
    pub bbox: Option<[f64; 4]>,
    pub words: Vec<PublishedWord>,      // { text, bbox: Option<[f64;4]> }
}
```

- `curator`: preserve every line and word array position; accept only finite normalized boxes, otherwise use null (`curator-v1` shape; a legacy string `text` synthesises
  null-box lines through the same synthesis M2c's editor uses — reuse `synthesised_lines`,
  do not duplicate; copy tests pin its blank-line output against the schema's
  paragraph-break shape). A `curator-v1` **line** may carry `text` with an empty `words` array
  (the schema allows it): synthesise that line's words by whitespace-splitting
  `line.text` with null boxes, so wordless-line text stays searchable and copyable rather
  than silently dropped. A metadata-only curator layer (no `text`) does not win, matching
  `published_text`.
- `ocr`: lines already carry `bbox` and `words[{text, bbox, conf}]`; line text is the words
  joined with one space (the `ocr` layer stores no per-line `text`). `conf` is dropped here —
  the overlay does not need it. An `ocr` layer with empty `lines` but non-empty `text`
  takes the synthesis path below.
- `pdf`: `text` only. When its `text` is non-empty, synthesise null-box lines and words with
  the same whitespace rules (one line per `\n`, words whitespace-split, blank lines as
  paragraph breaks) so the page is searchable *and* selectable through the fallback block.
  The same synthesis covers a `curator-v1` layer with `text` but no `lines`, and any other
  winning layer whose line data is missing or unusable.
- **`text` vs `lines` can disagree.** For nonempty published text, compare
  the ordered words against the stored text, ignoring only whitespace runs. If they
  differ, synthesize null-box lines from the stored text for both search and selection.
  This preserves every published word and avoids marks on unreliable geometry. Test
  a line with words for `cat` but published text `cat dog`: both terms are searchable
  and selectable, and neither gets a positioned mark.
- **What copy returns.** Positioned pages copy words and lines in DOM order with
  spaces between words and breaks between lines. Text-only pages copy the published
  string verbatim, or join the usable lines when the stored string is empty.
  Positioned copy can differ in whitespace from the panel.
- **Empty text.** The lines-first rule wins: a winning layer contributes its
  lines/words to the index and overlay **even when `text` is empty** — `curator-v1`
  legally allows `text: ""` with non-empty `lines`, and dropping them would diverge
  from the TextPanel. The empty-text shortcut applies only when the layer has no
  usable lines either: then it contributes no words, no search entries, and no
  overlay, and `text_layer` returns the winning `source` with empty `text`/`lines`.
  `source` always mirrors the `published_text` winner whenever a layer wins —
  **including an empty one** (a blank OCR plate reports `source: "ocr"`). `source:
  null` means no layer won (no published text) or the file could not be read;
  `invalidReason` on the `text_layer` response distinguishes unreadable from absent.

### Search index (Rust, in-memory, per book)

New module `src-tauri/src/ocr/search.rs` plus `search_text` and `text_layer` commands
(`src-tauri/src/commands/search.rs`).

- **Per-page entry.** For each page `0..meta.pages.len()`: the winning `source`, the
  published layer's words, a normalized search string (the haystack), and **per-word
  records** — each word stores its normalized char range in the haystack, its
  stored-text char range (when the alignment above finds one, for snippets), and its
  `(line, word)` indices, laid out compactly (~28 B of index data per
  word: `u32` normalized start/end, `Option<(u32,u32)>` stored start/end, `u32` line,
  `u32` word — **no bbox**: hit marks resolve through `text_layer`'s spans, never
  the index, and no raw `f64` layer shape is kept). The page's `page_revision` (the
  `page:<sha256>` content hash `curator.rs` already computes) is stored **once per
  page entry**, not per word — the snippet reread verifies against it.
  There are **no retained per-char maps**: a match's char range is mapped to words by
  binary
  search over the per-word ranges (words are contiguous in the haystack, joined by
  single spaces; byte→char conversion is one interleaved linear scan, not per-match
  quadratic). Snippet context is computed over the **stored-text span from the first
  overlapped word's stored start to the last overlapped word's stored end** —
  original separators (`-\n`, `\n`) included, so `exam-\nple` still normalizes to
  `example` — re-normalized with a temporary per-char stored-offset map for that span
  only (bounded, discarded after). At the projected offset (relative to the first
  overlapped word), require the query to match and each matched word character's
  mapped source range to lie inside its corresponding indexed word's stored range.
  Reject ambiguous alignments and send the whole hit through the line-token reread
  path if any check fails. For indexed words `a`, `ab` aligned to stored text
  `a a zz ab`, query `a a` must use the reread path.
  Length-changing folds
  like `ß`→`ss` and NFKC
  ligature expansion still yield the exact `matched` substring, in the *original*
  casing and glyphs, and `before`/`after` are the stored text sliced ±~48 chars
  around the located match in original offsets. **If any overlapped word lacks a
  stored range** (unalignable, or
  a page whose `text` is empty under the lines-first rule), or the in-span location
  fails, the whole hit uses the
  reread path instead: the page's layer is re-read, the hit words' line text is
  re-joined into the token stream **with the same kind of temporary
  normalized→original offset map over that joined text**, and the match is sliced
  from the original — `matched`/`before`/`after` are then slices of the re-joined
  line text (original casing and glyphs, words space-joined, lines `\n`-
  separated). `before`/`after` are the ~48-char
  context around the match in whichever source the hit used — on a *successful*
  reread they are original-case slices; the one degraded case (reread skipped,
  failed, or succeeded but does not contain the match — e.g. over the read cap)
  returns `matched` sliced from the normalized
  haystack — casing/glyphs may differ from the scan — with empty `before`/`after`.
  Pages with no published text
  contribute nothing. Synthesised null-box words (pdf, text-only layers) enter with
  words but no boxes — searchable, and selectable through the overlay's fallback.
- **Normalization** (one function, applied to page text *and* the query):
  1. NFKC (the `unicode-normalization` crate — not currently a dependency), then
     **case folding** (`unicode-casefold` — also new) — not plain lowercase — so
     `ß`→`ss` and final sigma `ς`→`σ` fold correctly. Record the choice in Phase 1;
     both crates go through the licence-regen step. U+00AD is *not* stripped yet — a
     soft hyphen before a newline is a line-break hyphen, handled in rule 3.
  2. Assembly into a token stream: each word is normalized independently and carries its
     word id; words are joined by single spaces and lines by `\n` at assembly time (a
     blank line yields an
     empty line, i.e. two consecutive `\n` between paragraph neighbours — rules 3–6 may
     then remove a separator, but each word's normalized range stays contiguous in the
     haystack, which is all the binary search needs).
  3. Delete a `-`, U+00AD, U+2010, or U+2011 **together with optional spaces/tabs and the following `\n`**, joining the word parts — OCR's `exam-\nple` becomes `example`, and
     `co\u{00AD}\nop` likewise.
  4. Strip every remaining U+00AD (mid-line soft hyphens are invisible).
  5. Collapse every whitespace run (including `\n`) to one space.
  6. Remove a space between two adjacent CJK characters — ideographs U+4E00–9FFF,
     U+3400–4DBF, kana U+3040–30FF, hangul U+AC00–D7AF, CJK punctuation U+3000–303F,
     and extension ranges — applied *after* the collapse so a CJK phrase split across
     a line break still matches its unspaced form.
  7. Omit empty normalized word ranges while preserving original word indices. The haystack is the resulting string; `str::match_indices` returns byte offsets,
     converted to char indices in one linear pass. Matches map to words through the
     per-word ranges (per-page entry above); the snippet itself is sliced from the
     stored-text span or the reread line text by the temporary-map method described
     there, so a match inside a word still
     yields the exact matched substring, not the whole word. `matched` is the
     source slice verbatim: for a hit spanning a repaired `-\n` or collapsed
     whitespace it contains the hyphen/newline, which is what the `<mark>` displays —
     a recorded decision, since the mark covers whole words anyway.
- **Matching.** Literal substring, no regex, so `a+b` is literal. The query is normalized by the **same function** — rules 1–7 with no line structure (rule 3 is a
  no-op without `\n`), so CJK-space removal (rule 6) applies to the query exactly as it
  does to page text and a spaced CJK
  query still matches unspaced indexed text — then the ends are trimmed (collapsing
  rules can leave edge spaces): a whitespace- or
  soft-hyphen-only query normalizes to nothing and returns an empty result, never a
  match on every inter-word separator (which would also have no containing word for
  the mark mapping). A query longer than 200 Unicode scalars
  **after** normalization *and* trimming is rejected with a typed error
  (`QueryTooLong` — a search-command error defined in `commands/search.rs`, not a
  `BookError` variant; it serializes as `{ kind: "queryTooLong", message }` for
  `errors.ts`, message "query too long — 200 characters after normalization" (the
  count is Unicode scalars, checked after normalization *and* trimming), since `ß`→`ss` can
  expand input), not
  silently
  truncated — prefix results would mislead. `SearchResponse.query` echoes the raw
  submitted query. Empty after normalization returns an empty
  result.
- **DTOs** (all `#[serde(rename_all = "camelCase")]`; `PublishedSource` additionally gets
  `#[serde(rename_all = "lowercase")]` — camelCase does not reach enum variants, and the
  wire values are `"curator" | "ocr" | "pdf"`):
  ```rust
  pub struct SearchHit {
      pub page: usize,
      pub source: PublishedSource,       // "curator" | "ocr" | "pdf"
      pub page_revision: String,         // indexed page revision for marks
      pub before: String,                // context (~48 chars) from the hit's source text
      pub matched: String,               // the matched span (`match` is a Rust keyword)
      pub after: String,
      pub marks: Vec<SearchMark>,        // one per line the hit touches
  }
  pub struct SearchMark {
      pub line: usize,                   // serialized PublishedLine.index; word indices are array positions
      pub word_start: usize,             // inclusive word index within that line
      pub word_end: usize,               // inclusive word index within that line
  }
  pub struct SearchResponse {
      pub query: String,                  // echoes the raw submitted query
      pub total: usize,                   // stable matches, including those beyond the 500-hit cap
      pub truncated: bool,                // hits capped at 500
      pub index_truncated: bool,          // read cap or budget exceeded; later pages unindexed
      pub indexed_pages: usize,           // pages fully processed in order before the boundary
      pub text_pages: usize,              // pages that contributed words — drives the "no text" state
      pub unreadable_pages: usize,
      pub book_text_revision: String,   // snapshot used for these results
      pub hits: Vec<SearchHit>,
  }
  // text_layer response (same camelCase rule):
  // { page, pageRevision: string /* "page:<sha256>", "", or "error:<reason>" */, source:
  //   "curator"|"ocr"|"pdf"|null, text: string|null, lines: [...],
  //   invalidReason?: "tooLarge"|"io"|"invalid" }
  ```
  `match` is a Rust keyword, so the field is `matched` (serialised `matched`); the snippet
  triple is `before`/`matched`/`after`. `n of total` in the UI comes from the hit's index
  in `hits` plus `total`.
- **Index lifetime.** A `Mutex<HashMap<canonical_root, SearchIndex>>` in managed state,
  keyed by canonical package root like the OCR job registry. `meta.json` is re-read
  only when its **stat** stamp changes, and only its **text-relevant fingerprint** —
  the page count plus the ordered `meta.pages[].file` names (the page-image
  identities; a reorder changes the sequence even when count and per-file stamps do
  not) — is compared and hashed. This matters
  because `save_last_read_page` rewrites `meta.json` on every debounced progress save
  (`lastReadPage`, `updatedAt`, and the whole stat stamp move on each page turn): a
  progress-only write changes the stat but not the fingerprint, so it triggers no
  reparse and does not move `book_text_revision` — the 2 s poll cannot fire a
  spurious query re-run while the user is just reading. A fingerprint change (page
  count or order) forces a full index rebuild on the next query. Page files are
  re-read only when their stamp changed within the indexed prefix plus the recorded
  boundary page — the cold build scans in page order
  until the budget stops it, and later queries stat only that bounded range (see Cost
  and budget). Page, meta.json, and OCR-directory stamps use
  `(type, len, mtime, file-identity, change-time)`. For page files, use no-follow
  metadata (`symlink_metadata` or a Windows reparse-point handle) and match the
  capped reader's file-type policy. A regular file replaced by a symlink invalidates
  its cached entry. Windows stamp failures do not reuse cached bytes: attempt a
  capped read and revalidate on subsequent polls when the stable stamp is unavailable.
  POSIX: `(ino` = file identity, `ctime` = change time); Windows: use `GetFileInformationByHandleEx` on the same handle with
  `FileIdInfo` for volume/file identity and `FileBasicInfo` for `ChangeTime`, via
  a direct `windows-sys` target dependency (the
  stable `std::os::windows::fs::MetadataExt` has no file-index/change-time fields —
  those are nightly-only) — the identity pair
  catches an atomic replacement even when size and mtime are preserved (in-place edits
  move `len`/`mtime`), so a swapped-in file is
  never served from cache. Stamps are cached for missing and invalid
  files too. `unreadablePages` counts pages
  whose file is invalid **or** whose read/stat fails — `read_page` surfaces those as a
  `BookError` (`PermissionDenied`, `InsufficientDiskSpace`, `UnreadableFile`, …), not
  `PageRead::Invalid`; any `BookError` from `read_page` counts the page unreadable —
  per-page
  failures are never fatal; only book-level failures (canonicalization, an unreadable
  `meta.json`) return a
  command error. `unreadablePages` includes attempted failures, including an
  oversized boundary file, and excludes unattempted pages. A page whose **read** failed is retried on the next query even
  when its stamp is unchanged — the failure is not cached like parsed content, so a
  transient I/O error cannot exclude the page forever — and the retry is treated like
  a changed page. On I/O failure discard stale content, count the page unreadable,
  and continue. Only a cap or budget failure moves the boundary earlier. Missing and *invalid* (parsed
  but malformed) files are cached by stamp as before. A missing `ocr/` directory is
  **not** an error — it means an empty
  index, which is the normal state for a book that was never OCRed; the directory's
  own stamp is part of `book_text_revision` so the first cross-process OCR write
  still moves the revision — and a **missing `ocr/` clears the book's index entry**
  outright (cached pages must not outlive their files), so the re-run builds empty.
  While `ocr/` is absent the per-query page-stat pass
  is skipped entirely. The book's entry is dropped on `close_book`, and the map is capped
  at 8 books (evict least recently used). Hold the map lock through the blocking
  index operation so concurrent builds serialize and close cannot leave a reinserted entry.
- **Concurrency.** `search_text` is read-only and takes no job lock: it never writes, and
  atomic page writes mean it can run while OCR or a curator edit is in flight. It may see a
  slightly stale page; the next query picks up the new stamp. It works while a job runs,
  during `busy` from a second instance, and on books that were never OCRed.
- **Cost and budget.** First search on a 202-page book parses ~202 small JSON files once
  (tens of ms, on the blocking pool behind a debounced command). Memory is the haystack
  plus per-word records — no per-char maps, **no retained stored text beyond the
  bounded snippet LRU below**, and no
  per-word bbox: snippet
  slices are produced by re-reading the page file for hit pages only (≤500 small reads
  per query, cached within it **and** through a per-book LRU keyed by
  `(page, page_revision)` holding both stored text and joined line text when used; charge both to the cap — **byte-capped
  at 16 MB total** (a true LRU — recency-ordered, evict least-recently-used; entries
  larger than the cap are not cached; each entry is the page's
  stored/joined text, typically ≤ ~256 KB), evicted with the book's index entry on
  `close_book`; it removes repeat rereads for clustered hits but does not cap a
  worst-case 500-page query, which still pays one reread per distinct hit page per
  keystroke — accepted) — **after
  using one verified read path for both sources, checking that `page_revision`
  matches the revision recorded at index time**; on mismatch the page's index entry is
  rebuilt once and the hit re-evaluated, so a response can never pair a stale hit with
  fresh snippet text. If it changes again, exclude that page's hits from totals and the hit cap. A per-book budget bounds pathological books on **two** axes —
  8M normalized chars *and* 1.5M word records (~28 B each compact → ~42 MB; single-char
  CJK tokens can produce ~1 record per char, so chars alone do not bound record
  memory): a page is indexed **only if its normalized chars and word records fit the
  remaining budget in full** — otherwise it becomes the boundary page, later pages are
  excluded, and `indexTruncated` is set. Two separate guards, because file bytes are
  neither an upper nor a lower bound on normalized text (NFKC can expand one char into
  many — U+FDFA is 3 bytes → 18 chars — while JSON envelope overhead dwarfs a tiny
  `text`):
  - **Bounded read.** All page-file reads — index scan, snippet rereads, and
    `text_layer` — go through one `read_page_capped` helper in `store.rs`:
    `read_page_capped(path) -> Result<CappedPage, CappedReadError>` where
    `CappedPage { revision, page }` carries only the `page:<sha256>` content
    revision (same hash `curator.rs` computes — the raw bytes are hashed and
    parsed internally, never returned, so callers cannot retain a 64 MB buffer)
    and the parsed `PageRead`. `CappedReadError` distinguishes `TooLarge` (>64 MB),
    `Io` (any `BookError` from the read), and `Invalid` (parse/schema failure or a
    non-regular file);
    `NotFound` is **not** an error — it returns `CappedPage` with
    `PageRead::Missing` like `read_page` does, since a never-OCRed page is normal.
    The regular-file guard must run **before** `File::open` — opening a FIFO blocks
    in the read, and a FIFO reports len 0 so it would pass the size check (the same
    bug class `import_text` guards). Follow the repo's existing
    pattern (`commands/state_file/io.rs`): `symlink_metadata` on the path → open
    non-blocking and without following links (`O_NONBLOCK | O_NOFOLLOW` on Unix;
    Windows mirrors `io.rs`'s `FILE_FLAG_OPEN_REPARSE_POINT |
    FILE_FLAG_BACKUP_SEMANTICS` plus its explicit symlink-handle rejection; an
    `ELOOP`/reparse open failure maps to `Invalid`, not `Io`) → re-check
    `handle.metadata().file_type().is_file()` →
    then size-check and read capped at cap+1 bytes on the same handle. A non-regular
    file maps to `CappedReadError::Invalid`. The size check is race-free for the same
    reason: the open handle's metadata bounds the read — a
    stat-then-read pair could be swapped
    for a larger file between the calls. The index maps `TooLarge`/`Invalid` to
    boundary/cached-invalid, `Io` to the retry path, and `Missing` to a processed
    no-text page; `text_layer` maps `TooLarge`/`Io`/`Invalid` to `source: null` +
    `invalidReason` (`"tooLarge"` / `"io"` / `"invalid"`; `Missing` → `source: null`
    with **no** `invalidReason`); a skipped, failed, or matchless snippet
    reread returns the hit with `matched` sliced from the normalized haystack and
    empty `before`/`after` (degraded, documented). `read_page` itself stays uncapped —
    the editor, OCR, and import paths keep their existing behaviour; only the
    search-layer consumers use the capped helper. 64 MB may bind before the record
    budget on a pathological word-dense page (the earlier 256 MB reasoning: a page
    that fits 1.5M records can be ~150 MB of JSON) — accepted: such a page becomes
    the boundary, which is the correct outcome for a file no real scan produces.
  - **Incremental fit check.** The page's haystack and records are assembled
    **incrementally**, and running totals are compared against the *remaining* budget
    as each word/line is added; the build aborts the moment either axis would exceed,
    so an over-budget page never materialises its full structures before being
    discarded. The discarded page becomes the boundary, later pages are excluded,
    and `indexTruncated` is set.
  The **boundary page** is the first excluded page (the
    page after the **scan cutoff**, which is the last fully processed page); when the
    book is not truncated there is no boundary and the cutoff is simply the last
    page.
  `indexedPages` reports how many pages were fully processed in order — pages with no
  text, invalid files, and unreadable pages all count as processed (they were
  attempted); only the boundary and beyond are uncounted. The UI
  shows "search covers the first N of M pages". If the budget lands exactly on the
  last page there is no excluded page and `indexTruncated` stays false. The budgets
  cap retained memory at roughly **~90 MB worst
  case per book** (haystack up to 8M chars × 4-byte UTF-8 ≈ 32 MB + ~42 MB records +
  ≤16 MB byte-capped snippet LRU); transient peak
  during a scan adds one bounded read — the ≤64 MB file **plus** its parsed `Value`
  (~5× expansion incl. schema validation) ≈ ~384 MB worst —
  plus whatever partial page structures were built before the
  incremental
  check aborted — bounded, and only during the scan; across the 8-book map cap the
  retained total
  stays ~720 MB worst case. 8M chars covers any realistic book, and
  the 100k-page claim is about not crashing, not about indexing everything. The
  per-query stamp pass reads `ocr/` once and stats only files up to the scan cutoff
  plus the boundary page, so a truncated book never stats pages past it; a full
  100k-page pass is
  ~100k stats — cheap on POSIX, measure on Windows before claiming more.
  `book_text_revision` hashes the **text-relevant `meta.json` fingerprint** (page
  count + ordered `pages[].file` names — progress-only `meta.json` rewrites do not move
  it) plus the `ocr/` directory stamp plus the stamps of pages **up to
  the scan cutoff plus the first excluded page** — pages further beyond cannot
  affect results, but any page in the hashed range can: a prefix page shrinking
  frees budget just as the boundary page fitting does, so **any** stamp change in
  prefix+boundary makes the next query's scan resume at the earliest changed page
  and continue in order — open results cannot go stale. The 2 s poll cost stays
  bounded at indexed-prefix + boundary + the `meta.json`/`ocr/` stats.
- **Book text revision.** `book_text_revision(root)` returns a cheap fingerprint —
  sha256 (the `sha2` dep `curator.rs` already uses) over the text-relevant
  `meta.json` fingerprint (page count + ordered `pages[].file` names), the `ocr/`
  directory stamp, and every indexed-prefix page file's stamp plus the boundary
  page's — stat-only plus one small `meta.json` read cached under the meta stat
  stamp, no page bodies. With no index entry (cold
  call, or the entry was evicted) it hashes the meta fingerprint and `ocr/` stamp
  alone; the first
  `search_text` builds the index anyway. A transient read error that clears without a
  stamp change is picked up on the next user query, not the poll — accepted: the poll
  is stamp-driven by design. The search UI
  polls it on the same 2-second cadence as `pageRevision` while results are open —
  take the baseline from the search response's `bookTextRevision`. Hash the meta
  fingerprint, directory stamp, and prefix/boundary observations used by the search.
  If an observation changes across a page read, retry once or omit the unstable page
  as unreadable and keep its pre-read stamp in the response fingerprint. A write after
  observation must therefore differ from the response baseline on the next poll.
  Per-page `pageRevision` stays the overlay's freshness signal for visible pages.
- **`text_layer(root, page)`** returns `{ page, pageRevision, source, text: Option<String>, lines,
  invalidReason? }` (`camelCase`) — `text` is `null` whenever `source` is (`PublishedLayer.text`
  itself is always a `String`; the DTO widens it); `pageRevision` is the `page:<sha256>`
  string on a successful read, `""` for `Missing`, and `error:<invalidReason>`
  for a `CappedReadError`. The overlay polls these as opaque freshness tokens; `invalidReason` is one of `"tooLarge" | "io" | "invalid"` —
  omitted with `skip_serializing_if` for `Missing`. Validate the page against the book metadata
  using the reader's existing page-range error. Read the page file **once** through `read_page_capped`, which
  returns the content `revision` (sha256 of the same bytes) and the parsed `PageRead`
  together (a >64 MB file → `CappedReadError::TooLarge` → `source: null` +
  `invalidReason: "tooLarge"`), so a write landing mid-command cannot pair old
  content with a fresh revision. `source` mirrors the `published_text` winner whenever a
  layer wins — including an empty-text winner (a blank OCR plate reports `source:
  "ocr"` with empty `text`/`lines`). No winning layer → `source: null`, `text: null`,
  `lines: []`; invalid file or a per-page I/O error (any `CappedReadError`)
  maps to the same `source: null` + `invalidReason`
  shape rather than a command error — only book-level failures error. The overlay
  renders nothing only when there is neither text nor lines.
- **Commands run on the blocking pool.** `search_text`, `text_layer`, and
  `book_text_revision` are `async` commands that dispatch through
  `tauri::async_runtime::spawn_blocking`, matching `blocking_text` in `text.rs` — a
  synchronous command would run the first index build on the UI thread.
- **PDF-layer decision.** Search covers **published text only**. M2a kept the `pdf` layer
  so it stays searchable *on pages where it is the published text*; once OCR publishes, its
  boxes-backed text wins and the PDF text is not separately indexed. Exact PDF phrases
  mangled by OCR are the accepted loss.

### Engine geometry: sampled profile (engine change)

The four-corner quad cannot describe the curved resting surface. Extend the geometry
publication in `corners.ts`/`engine.ts`:

- For each resting slot (0 and 1), in addition to the four corners, publish the projected
  **top-edge and bottom-edge points for every profile column, in page-read order** —
  projected from **that slot's live profile** (`ST.L.prof`/`ST.R.prof`, the same
  `restProfile(b, n)` results `stackMeshes` built and `writeStackSlot` already receives).
  The two stacks' leaf counts are computed independently (`restCounts` gives each side
  its own `n` — equal only when `nLeaf` is even, so they differ on every spread of an
  odd-leaf book like the 202-page fixture), so left and
  right gutter curves can differ and change every spread — there is no single
  `restProfile` to sample. `restProfile`'s `X` runs gutter→outer for both sides, but page
  `U` runs outer→gutter on the left block (`stackTop` maps `u = sig > 0 ? s01 : 1 - s01`),
  so the left slot's samples are emitted in **reverse** column order — otherwise
  left-page text mirrors. With samples pre-ordered by `U`, the frontend maps
  `U`→sample index uniformly for both slots. That is `2 slots × NU(48) × 2 edges × 2
  floats` plus the page ids — a second preallocated buffer delivered through the same
  `onGeometry` call (or a sibling `onProfile` option; pick one at implementation and keep
  the callback allocation-free).
- For a normalized page-box point `(U,V)`, map `U` to the profile arc fraction
  (`u·(NU-1)`), interpolate the screen position of the top edge and bottom edge at that
  `u` between the two nearest column samples, then lerp by `V`. This is piecewise-linear in
  `u` and exact at sample columns — error is the inter-column curvature, an order of
  magnitude below the quad's gutter deviation. Word bboxes are small, so projecting their
  corners through this map and fitting an affine per word from three of them is
  visually exact.
- Slot 2 (the turning leaf) gets no profile — its text is hidden whenever a leaf is up
  anyway.

### Hidden text layer (frontend)

New `TextLayer` component rendered as a sibling overlay above the `<canvas>` inside
`.reader`.

- **Wiring and freshness.** `useEngine` gains `onGeometry` (and the profile buffer)
  passed through to `FlipbookEngine.create`. `TextLayer` keeps the **latest buffer in a
  ref from engine creation**, so the first-frame publish — which can fire before React
  subscribes — is not missed; it renders/transforms imperatively (direct style writes,
  rAF-throttled), never through React state. `createGeometryBuffer` (and the profile
  buffer) initialise every slot's page to `-1` so an unpublished buffer cannot alias page
  0. Overlay renders only once engine status is `ready`, at a z-index between canvas and
  header.
- **Coordinate mapping, three steps:**
  1. Buffer → CSS pixels: divide x by `canvas.width / canvas.clientWidth` and y by
     `canvas.height / canvas.clientHeight` (the renderer rounds both dimensions, so
     the ratios can differ slightly — *not* raw `devicePixelRatio`).
  2. Image `(u,v)` → page-box `(U,V)`: apply the page's `fitRect(page.width, page.height,
     boxAspect)` (`boxAspect = pages[0].height / pages[0].width`) to **every** bbox —
     `U = f.x + u·f.w`, `V = f.y + v·f.h` are page-box **fractions**, so CSS-pixel sizes
     are `W_px = bbox.w·f.w·pageBoxCssW`, `H_px = bbox.h·f.h·pageBoxCssH` where
     `pageBoxCssW/H` are mean lengths of opposite page edges in CSS pixels after drawing-buffer conversion. The per-page
     container's origin sits at canvas `(0,0)` in CSS pixels, so the profile map emits
     `e,f` directly in that space. Lines and marks on letterboxed pages depend on this.
  3. Page-box `(U,V)` → screen: the sampled profile map above (not a homography).
- **Per-word spans.** Each word with a `bbox` becomes one absolutely-positioned span inside
  a per-page container whose local space is the page box in CSS pixels, origin at
  canvas `(0,0)`. To avoid any double-offset ambiguity the span is **laid out at the
  container origin** — `left: 0`, `top: 0`, `width: W_px`, `height: H_px` (real CSS-px
  sizes from step 2, never sub-1px fractions) — with `transform-origin: 0 0` (the CSS
  default is `50% 50%`, which would swing every word around its centre) and
  `overflow: hidden` so the glyph run cannot paint outside the word quad. Its
  `transform: matrix(a,b,c,d,e,f)` maps the span's local box onto the word's projected
  quad, so `e,f` **are** the projected top-left corner in container coordinates (CSS
  column-major: `x' = a·x + c·y + e`, `y' = b·x + d·y + f`) — fitted to three projected
  corners (top-left, top-right, bottom-left) of the word's mapped quad. `font-size` derives from `H_px` (~0.8×, tuned on
  the fixture); `white-space: pre` preserves each trailing separator inside its span.
  Emit line wrappers in DOM order with block separation and an explicit blank line
  for a paragraph break. Per-word positioning — rather than per-line inline flow —
  is what makes the invisible glyphs land on their boxes: selection and the native
  selection highlight approximate word boxes instead of drifting with font metrics, and a
  search mark is simply a class on the word span (translucent background behind the
  transparent glyphs), needing no separate highlight rectangles. `unicode-bidi: plaintext`
  on each line wrapper keeps RTL/CJK shaping; visual order comes from the boxes, copy order
  from the DOM — both correct for RTL once languages ship.
- **Null-box and missing text.** Words with null `bbox`, lines with null `bbox`, and pages
  with no positioned words still need copy coverage — and their DOM must sit *on the
  page*, not loose at the canvas origin. One layout rule covers everything: **every
  text element — word spans, unboxed runs, plain blocks, and the fallback — is
  absolutely positioned with its own `matrix(e,f)` fitted to real geometry** (a word
  quad, a line quad, or the page quad), while per-line wrappers stay untransformed
  (`position: static`) so they never become a containing block that would
  re-interpret the spans' container coordinates; they exist only for DOM/copy order
  and line breaks. Nothing text-bearing uses CSS flow layout, so nothing can land at
  the canvas origin. "Unpositioned line"
  means a line with **no positioned words** (not `line.bbox.is_none()`); "positioned
  line" means it has at least one word with a `bbox`.
  Rule: on a **mixed** page (some
  lines positioned, some not) each unpositioned line renders as its own plain block —
  an absolutely-positioned element holding that line's words joined with
  single spaces (`PublishedLine` carries no `text`; synthesis already turned any
  text-only line into null-box words), fitted to the line's `bbox` through the same
  profile-map affine when the line has one, or fitted to a distinct line-order
  band within the page quad when it does not — so a mixed page copies each line exactly once in
  line order, keyed by original line index. Within a
  **positioned** line, emit one element per consecutive run of unboxed words between
  the boxed spans, preserving spaces and word order. Partition the line box or its page band into
  disjoint subregions in run order when it has multiple runs.
  Keep positioned word spans above fallback runs and blocks in the stacking order.
  The verbatim page `text` is reserved for the whole-page fallback. A page with
  published text but **no** positioned words at all (pdf source, curator import) renders
  **only** one transparent full-page-area text block covering the page quad's bounds —
  real DOM text with `white-space: pre-wrap` a mouse drag can select; the per-line plain blocks do not also render
  there, so nothing is duplicated. Both the plain block and the fallback set
  `user-select: text` **and** `-webkit-user-select: text` (the reader resets both), and
  are `pointer-events: auto` only in select mode (below). The fallback covers the whole
  page quad, so on a no-positioned-words page select mode leaves no page area that
  drag-turns — turning there falls back to the canvas margins outside the page bounds,
  chrome controls, keyboard, and the scrubber. Accepted trade-off: select mode is
  opt-in. On mixed pages unboxed runs intercept within their assigned regions in select
  mode. Test that uncovered margins still turn and the fallback leaves external navigation usable.
- **Visibility.** The overlay hides whenever `turningRef.current` is true **or** slot 2's
  page is `>= 0` — covering curl, peek (turning stays false but the leaf slot is written),
  and fade (turning true, slot 2 already -1). Visibility is recomputed on **every
  geometry publish** — a peek start *and* end each republish slot 2 even though
  `changed()` dedupes `onChange` — plus from a `useLayoutEffect` keyed on
  `turning`/engine status so the fade edges are applied after React commits.
  Geometry callbacks read a ref updated on render. The effect depends on the
  rendered `turning` boolean and engine status, covering committed transitions. On settle the correct pages' layers
  reappear; hit navigation goes through `goTo`, which settles.
- **Pointer events and select/copy.** The overlay is `pointer-events: none` by default, so
  drag-turning is unaffected — and `pointer-events` is inherited, so the scoping must
  be explicit: the page container and line wrappers stay `pointer-events: none`
  **always** (even in select mode), and only word spans, unboxed inline runs, plain
  blocks, and the fallback block get `pointer-events: auto` while the toggle is on.
  The `user-select`/`webkit-user-select: text` pair goes on the page container only in select mode so it
  inherits to the children that need it (the reader's `.reader` rule sets `none` on
  everything). A **Select text** toggle in the reader's Text menu enables this on the
  visible pages' layers. While it is on, presses that start on text do not turn the
  page. Turns still work from uncovered canvas margins, chrome, and keyboard. The choice persists in
  `localStorage` per book like the
  M2c panel settings. Default off — most reading is turning, not copying.
- **Text is transparent but real.** `color: transparent` keeps glyphs invisible over the
  scan; selection and copy use the DOM text. The container is `aria-hidden="true"`: the
  canvas keeps its `aria-label`, and the M2c TextPanel already exposes the same text to
  assistive tech — `aria-hidden` does not affect pointer selection, it only prevents
  duplicate announcements. Accepted limitation, stated explicitly: page text reaches
  assistive tech only through the TextPanel, not the overlay.
- **Data per page.** `useTextLayer` fetches `text_layer(root, page)` for each visible page (skip empty slots with page `-1`)
  and keeps it fresh with the `usePageText` pattern: `text-changed` and OCR events for this
  root, focus/visibility, and a 2-second poll of `pageRevision` while visible (the
  revision is a content sha256, so writes from other app processes are caught too). An
  active search re-runs on `text-changed`/OCR events **and** on the `book_text_revision`
  poll — results stay fresh while open (the one accepted exception: a transient read
  error that clears without a stamp change is picked up on the next user query, not
  the poll) — and the overlay accepts marks only when the hit's `pageRevision` matches
  the layer's revision. It drops marks whose
  `(line, wordStart, wordEnd)` fall outside the freshly loaded layer; a mark on a
  null-box word simply has no span to style.

### Search UI (frontend)

- **Entry point.** A search field in `ReaderHeader` beside the page indicator (icon +
  input, expanding on focus). `Ctrl/Cmd+F` is handled by a document-level `keydown` in the
  reader (the existing `usePageKeys` ignores modifiers) that `preventDefault`s the webview
  find bar and focuses/selects the field — but skips `isTypingTarget` targets except the
  search input itself, so find inside the TextPanel editor, notes, and non-text inputs
  like the scrubber are not hijacked.
  Esc precedence is defined per focus context: inside the results list Esc moves focus
  back to the input and stops propagation. The input consumes Esc only when it clears
  the query or closes results. Otherwise Esc reaches the single reader bubble-phase
  handler, where
  `useEscape`/`closePanels` handles it, closing one
  surface per press in the order search results → notes → text panels (search joins
  the `anyOpen` input to `useEscape`, and `ReaderHeader`'s own document-level Escape
  handler must defer to this ordering rather than double-closing).
- **Query flow.** Debounce 200 ms; `search_text(root, query)` through `src/lib/api.ts`.
  While a request is in flight newer queries supersede it (sequence guard, same pattern as
  `usePageText`'s epoch). Empty query clears results. A `QueryTooLong` error renders its
  message inline ("query too long — 200 characters after normalization"); other errors map through
  `src/lib/errors.ts` (the error DTO shape is `{ kind, message }`, matching what
  `errorHeading` consumes). While results are open the `book_text_revision` poll re-runs the
  active query on any change.
- **Results.** A dropdown under the field lists hits: page label, the `before`/`matched`/
  `after` snippet with `matched` in `<mark>`, and `n of total` with a "first 500" note when
  `truncated`. The list uses listbox semantics modelled on the Text menu — arrow keys
  move an active descendant, Enter activates, Escape returns focus to the input, and a
  live region announces "n of total". When `pageLabel` is absent the label falls back
  to the one-based page number. `indexTruncated` shows "search covers the first N of M
  pages"; `unreadablePages > 0` shows a subtle note. `pageLabel` requires adding it to
  `PageView` from `meta.pages[].pageLabel` (`commands/view.rs`, with `#[serde(rename_all = "camelCase")]` or an
  explicit rename; the field is `Option<String>` → `pageLabel: string | null` on the
  wire), `bookTypes.ts`, and a `labels.ts` helper
  (`src/features/reader/labels.ts`): the header keeps its computed spread range
  ("pages 4–5 of 202") since `pageLabel` is per-page, while search results label hits
  with `pageLabel` — listed in Proposed file changes.
- **Hit navigation.** Enter on a result, or next/previous buttons, cycles hits in order —
  jumping spreads via `goTo` as needed. The active hit's `marks` — one per touched line —
  go to `TextLayer`, which
  adds the mark class to the matching word spans; other hits on the visible pages get a
  fainter style. Hits on pages with no positioned words still jump and show the snippet.
- **States.** With zero hits and `indexTruncated`, show incomplete search coverage
  and the indexed page count. With complete coverage, `textPages === 0` shows a
  no-text message and `total === 0` with text pages shows no matches.
  `unreadablePages > 0` shows a subtle note. OCR progress is shown in the header.
- **Writing systems and matching limits.** Matching is literal substring on NFKC +
  case-folded text: CJK matches with or without spaces, `unicode-bidi: plaintext` keeps
  glyph order correct, and per-word boxes mean visual order never depends on DOM order.
  Known v1 limits, documented for users later: no Arabic alef/hamza folding or
  diacritic/tatweel stripping; OCR hyphenation is repaired only for the `-\n`-family
  case, and the reverse does not hold — a hyphenated query ("well-known") cannot match
  page text the join already dehyphenated ("wellknown"); ligatures are covered by NFKC.
  Word-level granularity is coarse for scripts where
  Tesseract's "words" are segments; only English ships today, and the 14-language
  follow-up re-verifies.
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
| Planar homography from the four corners | The resting surface is a 48-column gutter curve; the quad misses ~10 px near the spine. Sampled profile points are required. |
| Per-line inline text flow | Glyph positions follow font metrics, not word boxes — selection drifts inside a line. Per-word spans at their boxes align both. |
| Per-word spans *and* separate highlight rectangles | Redundant once words are spans: the mark is a class on the span. |
| Overlay `pointer-events: auto` always | Covers the page and breaks drag-turning wherever text sits. The Select-text toggle confines the cost to when it is wanted. |
| Render text on the turning leaf / mid-turn slots | The leaf is curved and slots 0/1 re-point to the next spread mid-turn; hide the whole overlay while any leaf is up. |
| Search every layer, not just published | Would surface OCR text a curator replaced, contradicting "curator text wins in search". Published-only is the recorded decision. |
| Regex or fuzzy matching | Literal substring is predictable and safe; regex opens ReDoS and UI complexity for no v1 need. |
| `published_text` delegates to `published_layer` | Would parse lines on the `count_text_pages` hot path; keep the string-only function and assert agreement in tests. |

## Proposed file changes

- `plans/2026-12-19-m2b-search-text-layer.md` (this plan), `to_do.md`, `plans/README.md`.
- `src-tauri/src/ocr/mod.rs` (module registration for `search.rs`),
  `src-tauri/src/ocr/store.rs` (or new `src-tauri/src/ocr/published.rs`): winning-layer
  helper + `PublishedLayer` resolution incl. null-box synthesis; `published_text` stays
  string-only. `store.rs` also gains `read_page_capped` — the shared size-capped read
  used by the index scan, snippet rereads, and `text_layer`.
- `src-tauri/Cargo.toml` (+ `Cargo.lock`): `unicode-normalization`,
  `unicode-casefold`, and a `cfg(windows)` `windows-sys` target dependency pinned to
  the lockfile's existing 0.61.2 for
  `GetFileInformationByHandleEx` (file identity + change time — the stable `MetadataExt`
  fields do not expose them).
- `src-tauri/src/ocr/search.rs` (new): per-book index, normalization, hit mapping, caps.
- `src-tauri/src/commands/search.rs` (new): `search_text`, `text_layer`,
  `book_text_revision`.
- `src-tauri/src/commands/view.rs`: `pageLabel` on `PageView` (camelCase serde).
- `src-tauri/src/commands/mod.rs`, `src-tauri/src/lib.rs`: managed search-index state,
  command registration, index eviction on `close_book`.
- `src/features/reader/engine/corners.ts`, `engine.ts`: profile-sample buffer alongside
  the corner buffer; `-1` slot sentinels.
- `src/lib/api.ts`, `src/lib/bookTypes.ts` (`PageView.pageLabel`, search types),
  `src/lib/errors.ts` (add the `QueryTooLong` heading — `errorHeading` falls back to
  "Something went wrong" without one), `src/features/reader/labels.ts` (page-label
  helper) + its test.
- `src/features/reader/TextLayer.tsx` (new), `useTextLayer.ts` (new), geometry wiring in
  `useEngine.ts`/`Reader.tsx`.
- `src/features/reader/SearchBar.tsx` (new), `useSearch.ts` (new), `ReaderHeader.tsx`,
  `useReaderPanels.ts` (`anyOpen`/`closePanels` ordering lives here), reader-level
  `Ctrl/Cmd+F` + Esc handling (`useReaderKeys.ts` or `Reader.tsx`), `reader.css`.
- `vitest.config.ts`: **no change** — the test glob includes reader `*.test.tsx`; coverage includes `src/lib`, `engine`,
  `keys.ts`, `labels.ts` only; the new reader UI files stay outside the gate like the
  existing panels and are covered by component tests (see Verification).
- `src/lib/settings.ts`: persist the Select-text toggle per book.
- `docs/user/getting-started.md`: search and select/copy section. `docs/ocr.md`: a short
  "search and text layer" note pointing at the plan's decisions. `plans/2026-08-23-product-roadmap.md`:
  tick the M2 boxes this plan covers at close-out. `CHANGELOG.md` and `CHANGELOG.dev.md`
  at close-out; `CHANGELOG.dev.md` already carries the plan-registration entry from
  Phase 0. If `unicode-normalization`/`unicode-casefold` are added, regenerate
  `THIRD_PARTY_LICENSES.generated.md` (`pnpm licenses:gen`, per `docs/ci-and-hooks.md`)
  — `windows-sys` is already in the lockfile transitively and is MIT/Apache-2.0.

## Phases & checklist

### Phase 0: register the plan — done

- [x] Add this plan to `to_do.md` (Active plans) and `plans/README.md`; the M2a plan links
      it. Phase 1 starts on the implementation branch.
- [x] `CHANGELOG.dev.md` entry for the plan registration (repo policy: log meaningful
      internal planning work once).

### Phase 1: published layer and search backend

- [x] Winning-layer helper shared by `published_text`/`published_layer`; `PublishedLayer`
      with null-box synthesis for pdf, text-only curator-v1, and lineless ocr; tests over
      every layer combination incl. `text`-vs-`lines` disagreement and empty/whitespace
      text.
- [x] Search index: the specified normalization pipeline (NFKC + case fold + `-`/U+00AD
      +`\n` join + remaining-soft-hyphen strip + whitespace collapse + CJK-space removal)
      shared by page text and query; per-word records (normalized range, stored range,
      indices — no bbox) with binary-search match mapping — no retained per-char maps;
      snippet rereads through the per-book `(page, page_revision)`-keyed LRU
      (16 MB byte cap), verifying
      `page_revision` before slicing; per-page stamps `(len, mtime, file
      identity, change time)` (POSIX ino+ctime, Windows `GetFileInformationByHandleEx`
      file identity + change time via `windows-sys`) (including missing/invalid; a read error is retried, not cached — the retry rescans in order and may move the boundary); `unreadablePages` (attempted pages including cap failures); `total` + 500-hit cap +
      `textPages`; dual 8M-char / 1.5M-word-record per-book budget enforced
      incrementally during page assembly, a shared 64 MB `read_page_capped` for all
      page reads, `indexTruncated`/`indexedPages`;
      `book_text_revision` (meta text-fingerprint + `ocr/` stamp + prefix + boundary
      stamps; progress-only `meta.json` writes do not move it); `QueryTooLong` rejection;
      all three commands `async` on the
      blocking pool; eviction on `close_book` and map cap.
- [x] `search_text` (`before`/`matched`/`after` snippets sliced from stored text or
      reread line text, camelCase
      DTOs), `text_layer`, and `book_text_revision` commands; `pageLabel` on `PageView`;
      Rust error mapping.
- [x] `src/lib` wrappers and frontend error mapping.
- [x] Tests: phrase across a line break and a paragraph break, `exam-\nple`, `co\u{00AD}op`,
      CJK spaced and unspaced **in both page text and query, including a CJK phrase split
      across a line break**, Arabic RTL string, NFKC ligature, decomposed accent,
      `ß`/`ς` folding, literal special characters,
      intra-word match yields the exact `matched` substring, over-length query rejection,
      `exam-\nple` and `co\u{00AD}\nop` join across the line break while mid-line soft
      hyphens strip, single-char CJK word records hit the word budget,
      invalidation after a page-file change **including a same-size/same-mtime
      file-identity swap**, hit→word marks on a fixture, pdf/text-only page hit without positioned
      marks, `total` exceeding the cap, index budget truncation **including a page
      whose normalized text exceeds the remaining budget mid-assembly (aborted before
      its full structures exist) and a >64 MB file that is never read**,
      `book_text_revision`
      changing on a cross-process-style write **and not moving on a progress-only
      `meta.json` rewrite (count/order change does)**, a write after a search observation
      differs from the returned baseline, snippet reread with a changed
      `page_revision` rebuilds the entry and re-evaluates the hit, index eviction on
      `close_book` and the 8-book map cap, per-page I/O error counted not fatal,
      wordless curator line text stays searchable, a read-error page is indexed on the
      next query with an unchanged stamp while an invalid file is not re-read
      **and a read-error retry that overflows the budget moves the boundary earlier**,
      a never-OCRed book (no `ocr/`)
      returns an empty index rather than an error **and the first `ocr/` creation
      moves `book_text_revision`**, a boundary page that shrinks gets
      indexed on the next query, an unaligned word still yields a `matched` snippet
      from reread line text **(and a hit mixing aligned + unaligned words uses the
      reread path)**, a stored-text span hit preserves original `-\n`/`\n`
      separators in `matched`, the empty-`text` copy fallback joins lines, a
      whitespace-only or soft-hyphen-only query returns empty, a 200-scalar
      post-normalization query is accepted, `text_layer` I/O error → `source: null`
      + `invalidReason` and `pageRevision: "error:<reason>"`; missing → `source: null`,
      no `invalidReason`, and `pageRevision: ""`; a non-regular page file → `invalid`,
      the snippet LRU evicts at 16 MB and promotes re-accessed entries, ambiguous or
      misaligned in-span matches fall back to the reread path, a cross-line
      hit emits one mark per touched line. Verified 2026-12-21: `cargo test --lib
      ocr::search` passes 51 tests.

### Phase 2: geometry samples and text layer overlay

- [x] Profile-sample buffer in `corners.ts`/`engine.ts` (top+bottom edge points per column
      per resting slot, **left slot in reverse column order** so samples follow page `U`),
      `-1` sentinels in both buffers, published through `onGeometry`.
- [x] `TextLayer`: latest-buffer ref from engine creation, imperative rAF-throttled style
      writes, render only at `ready`, z-index between canvas and header.
- [x] Coordinate pipeline: buffer→CSS scale (`canvas.width/clientWidth`), image→page-box
      `fitRect` on every bbox, page-box→screen sampled-profile map; per-word affine spans
      with `transform-origin: 0 0`, derived font size, `nowrap`, per-line `display:block`
      wrappers, preserved word separators, `unicode-bidi: plaintext`.
- [x] Null-box words/lines → plain block (original indices as keys); no positioned words →
      transparent full-page selectable block; select-mode `user-select` +
      `-webkit-user-select` pair.
- [x] Visibility: `turningRef` + slot2 `page >= 0`, `useLayoutEffect` re-application on
      `turning`/status edges; correct on settle.
- [x] Select-text toggle in the Text menu, persisted per book; pointer-events behaviour.
- [x] Mark class on word spans for active/other hits; drop/clamp out-of-range marks after
      text changes.
- [x] Tests: profile mapping vs **each slot's live `ST.L.prof`/`ST.R.prof`** on **both**
      slots (left-page order and differing leaf counts included), fit-rect mapping with
      non-zero `f.x`/`f.y`, scale derivation at
      DPR > 2, idle-open shows overlay from the stored first publish, slot visibility
      during turn/peek/fade **including peek-end re-show with no `onChange`**, null-box and mixed pages
      (including one positioned line mixing boxed and unboxed words, plain
      blocks anchored to line boxes or distinct page bands for boxless lines, and unboxed runs likewise),
      plain-block and full-page fallback (incl. the select-mode turn trade-off **and a
      positioned-word page still margin-turning in select mode**), toggle
      persistence, refresh on `text-changed`, poll, and `book_text_revision`, marks on
      moved/split/merged curator words. Verified 2026-12-21: the overlay suites pass in
      `pnpm test` (47 files).

### Phase 3: search UI

- [x] `SearchBar` in `ReaderHeader`, document-level `Ctrl/Cmd+F` with `preventDefault`,
      debounce, supersede-on-newer-query, `QueryTooLong` inline error, `indexTruncated`
      coverage note, Esc clears and joins `anyOpen`.
- [x] Results dropdown: page label (with `pageLabel`), `before`/`matched`/`after` snippet,
      `n of total`, truncation and empty/unreadable states; active query re-runs on
      `text-changed`/OCR events and the `book_text_revision` poll.
- [x] Hit navigation: jump via `goTo`, next/previous, active-hit marks in `TextLayer`,
      no-positioned-word hits still jump.
- [x] Tests: debounce and supersede, result rendering, jump calls `goTo` with the right
      spread, next/prev cycles across spreads, stale-result refresh on revision change,
      Esc behaviour (list → input focus, input → clear+close with propagation stopped,
      global → one surface per press), no text vs no hits vs incomplete coverage,
      error path.

### Phase 4: docs and close-out

- [x] User docs section (search, select/copy, published-text rule, matching limits);
      `docs/ocr.md` note; both changelogs.
- [x] Manual pass on the Dulac fixture book (2026-12-21: every check passed; no
      mixed-aspect book was available). Notes and follow-ups are in
      [`assessments/2026-12-21-m2b-manual-pass.md`](../../../assessments/2026-12-21-m2b-manual-pass.md):
      marks could be more visible, select mode wants a cushion and a clearer off switch,
      and two suspected bugs (marks after a cancelled peek, merge-next-line display) need
      a repro.
- [x] Update the roadmap M2 checklist boxes that this plan covers, and `to_do.md`
      (roadmap ticked; the backlog rows are cleared with this archive).

## Verification

- [x] `cargo test` passes on Linux, macOS, and Windows in CI; Rust coverage stays ≥ 80%
      (green on PR #129, 2026-12-21).
- [x] Frontend Vitest suites pass; the 80% line gate on `src/lib` holds. New reader UI
      files (`TextLayer`, `SearchBar`, hooks) stay **outside** the coverage include,
      matching the existing panels — `vitest.config.ts` covers `src/lib`, `engine`,
      `keys.ts`, and `labels.ts` only — and are covered by component tests instead.
- [x] Local Sonar scan reports no new issues.
- [x] Search on the 202-page Dulac book responds within the debounce without touching the
      reader's frame rate; the index builds once and re-parses only changed pages (a test
      asserts the parse count).
- [x] Hit highlight alignment verified by eye on a spread, near the gutter (where the old
      quad would have drifted ~10 px), and after a page turn; no text layer is visible
      mid-turn, mid-peek, or mid-fade. (No mixed-aspect book was available.)
- [x] Select/copy verified on a scan page (positioned words) and a PDF-imported page
      (full-page fallback) with a real mouse drag, not just DOM APIs.

## Open questions

- [x] Minimum query length: **decided 2026-12-20 — 1 character** (CJK single characters
      are meaningful). No minimum is enforced in the UI.
- [x] Result cap of 500, snippet context ±48 chars, hit marks as inclusive
      `wordStart`/`wordEnd`: **decided 2026-12-20 — keep the defaults**; revisit only if
      real books show a problem.
- [x] Select-text toggle persistence: **decided — per book**, matching the M2c settings
      pattern (body spec reflects this).
- [x] PDF word boxes: **accepted after the manual pass** (2026-12-21) — a PDF-only page
      jumps to its page without a mark, which reads fine next to the snippet. The M2a
      follow-up (pdfium character boxes → normalized boxes) is not promoted.
- [x] During an active OCR run the index grows page by page; hits on not-yet-OCRed pages
      simply do not exist. **Decided 2026-12-20:** search stays available during a run and
      the results say they may be incomplete ("Text recognition is still running…"),
      alongside the header's OCR progress. Not-yet-OCRed pages are not searched until the
      run writes them; the open results re-run on OCR events, so they fill in as it goes.
- [x] Case folding: **decided — the `unicode-casefold` crate** (MIT/Apache-2.0, tiny,
      purpose-built); a hand-rolled fold table would re-implement Unicode case folding
      badly. Goes through the licence-regen step with `unicode-normalization`.

## Risks

| Risk | Likelihood | Impact | Mitigation |
|---|---|---|---|
| Sampled-profile mapping still deviates between columns | low | low | NU=48 samples; inter-column curvature is small. Phase 2 tests compare overlay mapping against each slot's live `ST.L.prof`/`ST.R.prof`, including near the gutter. |
| Per-word font metrics mis-size glyphs | low | low | Text is invisible; only selection anchoring is affected, and it now approximates word boxes. Tune the ~0.8× factor on the fixture. |
| Text layer misleads on curved leaf or mid-turn slots | med | med | Overlay hides whenever `turning` or slot2 `page >= 0`; covers turn, peek, and fade; `useLayoutEffect` handles the fade edges. |
| Select-text toggle surprises users (turn dead zones) | med | low | Default off, per-book persistence; turns still work from margins, chrome, and keyboard. |
| Index memory on very large books | low | low | Dual 8M-char / 1.5M-word-record budget (~28 B/record → ~42 MB; no retained per-char maps or bboxes; stored text only inside the ≤16 MB snippet LRU; single-char CJK tokens bounded by the record cap) limits retained memory to ~90 MB per book (~720 MB across the 8-book cap; transient scan peak bounded by the shared 64 MB `read_page_capped` read + parsed `Value`, ~384 MB); `indexTruncated`/`indexedPages` report coverage; entries evict on close and the map is capped. |
| Snippet reread races an in-flight write | low | med | `page_revision` is verified before slicing; mismatch rebuilds the page entry once and re-evaluates the hit. |
| Stale results while OCR/edits land mid-search | med | low | Per-page stamps re-parse changed files on the next query; the `book_text_revision` poll re-runs an open search on any revision move, including other processes (progress-only `meta.json` writes do not move it); atomic writes prevent torn reads; marks require matching page revisions. |
| Left-page profile order mirrors text | med | high | Samples are emitted in page-`U` order (reversed columns on the left slot) from each slot's own live profile; Phase 2 tests compare overlay mapping on both slots. |
| `transform-origin`/layout offsets every word span | med | high | Spans lay out at the container origin with `transform-origin: 0 0` and `e,f` = projected top-left — one unambiguous convention; covered by the mapping tests. |
| `published_text` and `published_layer` disagree | low | high | One winning-layer helper; `published_text` stays string-only and tests assert the texts agree on every layer combination. |
| RTL/CJK matching or highlight granularity disappoints once languages ship | med | low | English-only today; NFKC + case folding + CJK-space normalization and bidi are script-agnostic and tested with non-Latin strings; limits documented for the language follow-up. |
| Published text and positioned words diverge | low | low | Fall back to null-box lines synthesized from published text so search and copy share the same content. |
| First-frame geometry publish races the overlay's subscription | med | med | Latest-buffer ref captured from engine creation; `-1` sentinels make an unpublished buffer safe; idle-open test covers it. |

## Completion steps (when status = complete)

When this plan is complete, follow this workflow:

1. **Update plan status** to `complete` or `abandoned`
2. **Move this file** to `plans/archive/completed/` (or `plans/archive/superseded/` if abandoned;
   `plans/deferred/` if postponed). See [`../plans/README.md`](../../README.md).
3. **Log every meaningful completion once** (skip only truly trivial edits; public impact
   first — see [`../policies/changelog-conventions.md`](../../../policies/changelog-conventions.md)):
   - User-visible changes (incl. caller-facing security) → `CHANGELOG.md`
   - Internal/harness/CI tooling → `CHANGELOG.dev.md`
   - Operational maintenance → `MAINTENANCE.md`
4. **Remove related items from `to_do.md`** (**Next Up** and **Active plans**); it is not a
   completion-history file.
5. **Clean up `.context/` scratch files** (archive or delete)
6. **Update `orchestration-state.md`** if present (set phase to `complete`/`blocked`)
7. **Reference the completion** with links to related commits/PRs

Use [`prompts/cleanup-completed-work.md`](../../../prompts/cleanup-completed-work.md) for systematic cleanup.
