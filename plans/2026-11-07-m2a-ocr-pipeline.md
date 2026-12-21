# Plan: M2a OCR engine and pipeline

Last reviewed: 2026-12-13
Date: 2026-11-07
Author: planning pass (branch `plan/m2-ocr`)
Status: in-progress
Linked issue/PR: n/a
Roadmap: [M2 — OCR-aware scans](2026-08-23-product-roadmap.md#m2--ocr-aware-scans-text-under-the-image)

## Goal

Give every page of a book machine-readable text with word and line boxes, produced offline by
an engine that ships with the app. OCR runs in the background after ingest and on request. It
never overwrites text a curator has supplied. This is the foundation the rest of M2 reads from:
search, the hidden text layer, the correction editor, and text export all consume the files
this plan writes.

## How M2 is split

M2 is too large for one plan. It ships as four plans, in this order:

| Plan | Scope | Depends on |
|---|---|---|
| **M2a (this plan)** | Engine choice, bundling, OCR job, `ocr/` schema v1 with boxes, precedence rules, status | M1.5 |
| M2b | Full-text search UI, jump and highlight, hidden text layer for select and copy | M2a |
| [M2c](archive/completed/2026-12-13-m2c-highlighting-and-correction.md) | Curator correction editor, low-confidence word highlighting, curator-supplied text, correction history, "reviewed" mark | M2a |
| M2d | Page export, with the page text embedded in exported JPEG, PNG, and PDF files | M2a |

M2b and M2c can run in parallel once M2a merges. The roadmap's M2 checklist maps onto them as
listed. The [M2b plan](archive/completed/2026-12-19-m2b-search-text-layer.md) is complete; the
[M2c plan](archive/completed/2026-12-13-m2c-highlighting-and-correction.md) is complete.

## Out of scope

- Search and the hidden text layer. Those are M2b. The reader review/correction text panel is
  M2c.
- Editing text, and curator-supplied text. M2c adds the `curator` layer. M2a only reserves its
  place in the schema and proves OCR never touches it.
- Export with embedded text. That is M2d.
- Word boxes for the text a PDF carries. M2a OCRs PDF pages like any other page. Mapping
  pdfium's character boxes through the render transform is a follow-up, recorded below.
- Languages other than English. Both test corpora are English. The engine interface takes a
  language list, so adding a language later is a data file, not a code change.
- A cloud OCR engine, or PaddleOCR. The interface allows one later.
- Handwriting recognition.
- A `formatVersion` bump. `ocr/` is outside `meta.json` (decided 2026-10-29).

## Approach

### Engine choice: a spike, then a gate

The roadmap names Tesseract as a sidecar as the lead candidate and asks for a quality check
first. Phase 1 compares two engines on the test corpora and on packaging cost:

- **Tesseract 5** as a sidecar binary (`bundle.externalBin`), with `eng.traineddata`. Its TSV
  output already gives block, paragraph, line, and word boxes with a confidence each. Running it
  as a separate process means a crash on a bad page cannot take down the app.
- **ocrs**, a pure-Rust engine (MIT/Apache-2.0) that compiles into the app. Its models are two
  files of about 10 MB each, fetched and pinned like pdfium. It has no native dependencies, so
  packaging is trivial, but it is younger and its layout analysis is weaker.

The spike measures, for each engine:

1. **Accuracy.** Character error rate (CER) and word error rate against a hand-checked ground
   truth of 12 pages: 6 from Dulac and 6 from Princess and Goblin. They include plain prose, a
   small-caps contents page, display titles, a title page, drop caps, captions under plates,
   aged paper with show-through, and pages with no text. The fixtures README lists each one.
   A foxed page was wanted, but neither book has one. Ground truth goes in `tests/fixtures/ocr/` as text files. The page
   images stay in gitignored `tmp/`, because they are large. The fixture README records how to
   rebuild them.
2. **Speed.** Seconds per page on an 11 MP display image, on the dev Mac, single-threaded.
3. **Packaging.** Whether a self-contained binary or crate runs on a clean macOS arm64 machine
   with no Homebrew, and the recorded route for Windows x64 and Linux x64. For Tesseract this
   means a build with static Leptonica and image libraries, produced by a pinned script in CI.
4. **Size** added to the installer.

CER and WER are computed over the whole set: total edits divided by total ground-truth
characters or words. The blank plate is scored separately, by how many characters the engine
invents on it.

The gate: pick Tesseract unless its packaging route fails on any of macOS arm64, Windows x64, or
Linux x64, or ocrs is within 1
percentage point of Tesseract's CER at less than half its added size. The spike result and the
choice are recorded in this plan and in `docs/ocr.md` before Phase 2 starts. If neither engine
reaches 3% CER on the plain text pages, stop and revisit the plan with the user.

**Result (2026-11-09):** Tesseract with `tessdata_fast` is chosen. On the 12 pages it scores 5.06%
CER overall and 1.13% on plain prose, against ocrs's 12.24% and 11.54%. A self-contained build
runs on macOS arm64, Linux x64, and Windows x64. [`docs/ocr.md`](../docs/ocr.md) has the full
results and the build notes. Neither book has a clearly foxed page, so foxing is not covered.

The rest of this plan is written for Tesseract. Where ocrs would differ, the difference is noted
in brackets.

### Engine interface

```rust
pub trait OcrEngine: Send + Sync {
    /// Stable id and version, recorded with every result, e.g. `tesseract 5.5.1 eng-fast`.
    fn id(&self) -> EngineId;
    /// Returns `OcrError::Cancelled` soon after `stop` is set, and `OcrError::Timeout`
    /// once `deadline` passes.
    fn recognize(
        &self,
        image: &Path,
        langs: &[Lang],
        stop: &AtomicBool,
        deadline: Instant,
    ) -> Result<PageOcr, OcrError>;
}
```

`PageOcr` holds the pixel width and height of the image the engine read, and lines, each with
a box and its words, each word with a box, text, and a confidence from 0 to 1. Tesseract's TSV
gives confidence as 0–100, so the engine divides by 100. M2c uses it to highlight words for
review (see "Word confidence" below). Boxes are in
pixels of that image. The job, not the engine,
normalises them to 0–1 by the display image's size. A `FakeEngine` in tests returns fixed
results, so most tests need no engine binary.

The Tesseract engine runs the sidecar as `tesseract <input> <tmpbase> -l <langs> --psm 3 --oem 1
-c tessedit_create_tsv=1 -c tessedit_create_txt=0`, which writes only `<tmpbase>.tsv`. It sets
the options directly, not through the `tsv` config name, because that name is a file in
`<tessdata>/configs/`, which the app does not bundle. Without it Tesseract only warns and writes
plain text, so every page would fail. `<langs>` is `langs` joined with `+`, as Tesseract expects,
for example `eng+fra`. An empty `langs` is a caller bug. `recognize` returns
`OcrError::NoLanguage` before it spawns anything, and never guesses a default. M2a's job always
passes `[eng]`. Output goes to a file, not a pipe, and stderr goes to a capped temp
file, so a full pipe buffer can never stall the child. The engine reads the TSV after the child
exits and parses it. The page row gives the image size. It drops rows with an empty text or a confidence of -1, and
groups words into lines by `block_num`, `par_num`, and `line_num`. It spawns the child, then
polls `try_wait` every 100 ms. It kills the child when `stop` is set or the 120-second deadline
passes, then reaps it. Tesseract starts no child processes of its own, so killing the one process
is enough on every platform. The child runs with `OMP_THREAD_LIMIT=1`, so the job's pool, not
Tesseract, decides how many cores are busy. [ocrs: an in-process call. It checks `stop` and the
deadline between its detection and recognition stages, which is the finest grain the crate
allows. A page that overruns is therefore bounded by one stage, not abandoned to run on.]

**Engine input.** OCR reads the display image, not the original. Boxes therefore match what the reader shows, with
no transform. Only PDF pages are capped at ingest. An image page keeps its full size, and may be
WebP, which a static Tesseract may not read. So the job prepares the engine's input. It reads the
size from the header first, with `image::ImageReader::into_dimensions`, before decoding
anything. (`decode::header_info` does not return a size, and `JP2_MAX_PIXELS` sits in the private
`decode` module, so Phase 4 re-exports it from `ingest` for reuse.) A
page within the PDF caps (4000 px long edge, 12 MP) is decoded as it is. A larger JPEG is decoded
through `jpeg-decoder`'s `Decoder::scale` (a new direct dependency, because the app's `zune-jpeg`
has no DCT scaling; see decision 2 of the Phase 4 plan), which picks the smallest DCT scale (1/8, 1/4, 1/2, or
1/1) whose output is still at or above the requested size. The job requests the capped size, so
the decoded image is never smaller than the caps, and is then resized down to them. The step never
upscales. A 16 MP JPEG therefore decodes at 1/1, because 1/2 would fall below the cap. A 100 MP
JPEG decodes at 1/2. A larger PNG or WebP must be decoded whole. A whole decode is refused when
its buffer would exceed 200 MB. The buffer size comes from the header: pixels times bytes per
pixel, which the PNG header's colour type and bit depth give. So an 8-bit RGBA PNG is refused
above 50 MP, and a 16-bit RGBA PNG, at 8 bytes a pixel, above 25 MP. Any page over 150 MP, the limit ingest applies to JPEG 2000, is refused. A refused page
is marked `failed` with "too large" and never decoded.

**Memory budget.** Every allocation counts: the decode buffer, any conversion to RGB, the resized
buffer, and the PNG encoder's buffers. A page whose decode buffer is at most 48 MB is a small page,
so a 12 MP page qualifies only at 4 bytes a pixel or fewer. A 12 MP 16-bit RGBA page, at 96 MB,
is a large page. A small page's decode is at most 48 MB, the resized copy at most 48 MB, and the encoder
at most 16 MB, so 112 MB. Any other page, a scaled JPEG above the cap or a whole PNG or WebP with a
buffer up to 200 MB, is a large page and needs the single large-page permit. Its budget is 200 MB to decode,
48 MB resized, and 16 MB to encode, so 264 MB. There is no separate RGB copy. The resize reads
the decoded buffer in whatever layout it has and writes the capped RGBA output in one pass, so
the only buffers are the three counted. A small page follows the same rule. The step budget is therefore (pool size - 1) x 112 MB +
264 MB, which is 600 MB at the maximum pool of 4. The refusal limits above already fit it. Tests
enforce the budget with a counting allocator. The result is written as a PNG to a temp
file. Engine inputs and outputs live in a per-run directory under
`std::env::temp_dir()`, held by a guard that removes it on drop, so nothing temporary lands in the
book. A crash skips the guard, so each run directory is named `scriptorium-ocr-run-<random>` and holds
an exclusively locked `.ocr.lock`. `library/sweep.rs` hard-codes `.ingest.lock` today, so Phase
4 generalises its helper to `lock_dir(dir, name)` and uses it for both. The existing sweep only
reads the library folder, and these directories live in the OS temp folder. So Phase 4 adds a
second, separate sweep rooted at `std::env::temp_dir()`. It looks only at the top level, and
only at directories whose name starts with `scriptorium-ocr-run-`. It never follows a symlink. At
startup, and before each job, it removes those directories that are older than 1 hour and whose
lock it can take. A live job holds its lock, so
its directory is never removed. A test leaves a stale directory and a live one, and checks only
the stale one goes. The `-run-` part keeps the sweep away from other `scriptorium-ocr-` names,
such as the one a test in `library/ocr.rs` creates. Boxes are normalised by the size of the image the engine saw,
so scaling does not move them. The input is always the display image path from `meta.json`.
Ingest has already turned TIFF and JPEG 2000 into JPEG or PNG, so the step sees only JPEG, PNG,
and WebP. Tests run a 16 MP display JPEG, a 100 MP JPEG, a 16 MP PNG, a WebP display page, a
60 MP RGB8 PNG (accepted under the large-page permit), a 60 MP RGBA PNG (refused), and a header
claiming 200 MP. They check each output is within the PDF caps. A counting
allocator checks each page's peak against its budget. A baseline 16 MP JPEG decodes at 1/1.
Its finished buffer is 48 MB, so it runs as a small page within the 112 MB budget. A progressive
RGB page also keeps two bytes of coefficients per sample per component (96 MB at 16 MP). With
the sample planes and the interleaved output the peak is about 192 MB, so that page takes the
large-page permit and stays inside the 264 MB budget. A progressive
RGB page above about 33.3 MP is refused: its full-frame coefficient buffer passes 200 MB, and
scaling does not shrink that buffer. A buffer of exactly 200 MB is allowed. A JPEG is also
refused when the buffers held at once would pass the 264 MB large-page budget, which is not
raised. Those buffers are the full-frame coefficients plus the sample planes at the selected
scale, and for colour a second copy that is the interleaved output. Greyscale reuses its one
plane as the output. The scale stays 1/1 when a half-size image would fall below the caps, so
a progressive RGB page over the caps can reach that sum while each buffer is still under 200 MB.
Exactly 264 MB is allowed, and the pool total stays 600 MB.
The 100 MP JPEG must peak below the 264 MB large-page budget. The test reads the
chosen DCT scale directly (1/2, 5000×5000). The baseline greyscale peak must also stay under a
full-size plane (100 MB), which fails if that page is decoded whole. The 60 MP RGBA PNG
(240 MB), a 50 MP 16-bit RGBA PNG (400 MB),
and the 200 MP header are refused without decoding. A 60 MP RGB8 PNG (180 MB) is accepted under
the one large-page permit, and a 20 MP 16-bit RGBA PNG (160 MB) is accepted within budget.
A test runs large pages from two books at once, so both wait on the one large-page permit. It
checks only one holds it at a time, and the combined peak stays within 600 MB.

### Storage: `ocr/` schema v1

`ocr/<NNNN>.json` holds one page. It keeps each source's text in its own layer:

```json
{
  "schema": 1,
  "layers": {
    "ocr": {
      "engine": "tesseract 5.5.1 eng-fast",
      "generatedAt": "2026-11-07T12:00:00Z",
      "runId": "…",
      "imageSha256": "…",
      "text": "…",
      "lines": [
        { "bbox": [0.1, 0.2, 0.6, 0.03],
          "words": [ { "text": "Once", "bbox": [0.1, 0.2, 0.05, 0.03], "conf": 0.96 } ] }
      ]
    },
    "pdf": { "text": "…" }
  }
}
```

- `bbox` is `[x, y, w, h]` in normalised page coordinates, origin top-left of the display image,
  as `docs/book-format.md` already reserves. Values are rounded to 5 decimal places, which is
  under a tenth of a pixel at 4000 px.
- `text` in the `ocr` layer is the lines joined with `\n`, and paragraphs with `\n\n`. It is
  stored rather than derived so search in M2b can read one field.
- `imageSha256` is the page's `sha256` from `meta.json` at the time of the run. A page whose
  checksum has changed is stale and is re-run.
- `pdf` holds the text M1.5 extracted. It has no boxes in M2a.
- `curator` is reserved for M2c. The v1 schema lists it with its M2c shape left open
  (`additionalProperties` allowed inside it). M2a never writes it and never removes it.
- The published text of a page is the first layer present in the order `curator`, `ocr`,
  `pdf`. That rule lives in one Rust function and is documented in `book-format.md`. `ocr` beats
  `pdf` because the text layer in M2b needs the published text and its boxes to come from the
  same transcript, and the `pdf` layer has no boxes. A PDF page's text is therefore published
  only until OCR has run on it. The `pdf` layer is kept, so M2b can still search it, and the
  follow-up below can give it boxes and move it ahead of `ocr` (decided 2026-11-07).

`ocr/index.json` v1:

```json
{
  "schema": 1,
  "engine": "tesseract 5.5.1 eng-fast",
  "updatedAt": "…",
  "pages": {
    "0": { "status": "done", "imageSha256": "…", "runId": "…" },
    "1": { "status": "failed", "error": "timeout", "failedAt": "…", "afterRunId": "…" }
  },
  "summary": { "pages": 202, "done": 201, "failed": 1, "pending": 0, "skipped": 0, "withText": 180 }
}
```

`status` is one of `pending`, `done`, `failed`, or `skipped`. A plate with no text is `done`
with an empty `text` and no lines. `skipped` is reserved for M2c ("curator says do not OCR").
`pages` lists every page in the book, not only PDF pages. A `done` entry repeats its page's
`imageSha256` for index consumers and diagnostics. `ocr_status` still opens page files when it
rebuilds status.

`summary.pages` is `meta.json`'s page count. `done`, `failed`, `pending`, and `skipped` count the
statuses, and add up to `pages`. `withText` counts pages whose published text is not empty.

**Which pages have a file.** A page file exists only once some layer has content. Ingest writes
one for each PDF page that has text, with a `pdf` layer, as M1.5 does now. The job writes one for
every page it finishes, including a plate with an empty `ocr` layer. So "no file" always means
"nothing recorded yet", and is valid.

**Reading v0.** M1.5 writes v0, which has no `schema` field. A file is read as v0 only if it
validates against `ocr.v0.schema.json`. A file that is neither valid v0 nor valid v1 is invalid,
and the rule under Errors applies. A valid v0 page file reads as a v1 file with only a `pdf`
layer. That layer needs no checksum, because only the `ocr` layer is checked for staleness. The
file is written as v1 the next time the job finishes that page. v0 has never shipped in a
release, so this is a small, tested shim, not a migration. M1.5's ingest switches to writing v1
in Phase 2, and `ocr.v0.schema.json` is kept for the shim's tests.

**Writing.** Today `library/ocr.rs` writes with plain `std::fs::write`, which is not crash-safe.
Phase 2 switches it to the existing `write_atomic` in `library/mod.rs`, so a crash leaves the old
file or the new one. Every `ocr/` write goes through it.

**The index is a cache.** The page files are the truth for `done`. The job writes the index at
most once per second, so after a crash it can lag. A page failure is the exception: it writes
the index at once, outside the throttle. The job also writes it once more when it ends, on
success, cancel, or error, so the index on disk is never behind the last event. Failures are rare, so this costs little, and a crash can
lose only `done` entries, which step 2 recovers from the page files. Before it starts, the job rebuilds the index
in two steps:

1. It reads the old index if it is valid v1. A missing, v0, or invalid old index counts as empty.
2. It walks `0..meta.pages.len()` from `meta.json`, and applies the first rule that fits.
   - A `skipped` entry in the old index stays `skipped`, even over a matching `ocr` layer. A
     curator's "do not OCR" beats everything, so no run, forced or not, touches that page.
   - A page whose file is invalid is `failed`, with the validation error.
   - A `failed` entry in the old index stays `failed` with its error if the page's `ocr` layer
     still carries the `afterRunId` the failure recorded, or the page still has no `ocr` layer
     and the failure recorded none. `afterRunId` is the `runId` of the layer that was on disk
     when the page failed. So a forced run that fails on a page that had good text stays failed.
     A later success writes a layer with a new `runId`, which no longer matches, and clears it.
     This compares ids, not times, so a clock that moves backward cannot revive a failure.
   - An `ocr` layer with the current engine id and the page's current `sha256` is `done`, unless
     `ocr/forced.json` names a forced run and the layer's `runId` is not that run's id (below). Then
     the page is `pending`. This holds after a crash too, when no job is running.
   - Any other page is `pending`.

Every move to `failed` records `afterRunId`, and stamps `failedAt` for display only: a live page
failure, a timeout, and an invalid file found by the rebuild. No rule compares timestamps.

Every run gets a unique `runId`, made from the process id and the clock's nanoseconds, and
every `ocr` layer it writes records it. A forced run is recorded
in its own small file, `ocr/forced.json` (`{ "runId": "…" }`), written atomically. The file exists
only while a forced run is unfinished. A forced run's progress
is therefore an exact match, not a clock comparison, so clock changes cannot mark a page done.

**Why a separate file.** The index is a cache and can be lost. Forced intent cannot be rebuilt from
page files, so it lives apart from the index, and losing the index never loses it. A missing
`forced.json` simply means no forced run, so a first run on an M1 book, which has no index and
no `forced.json`, needs no special case and shows no warning. An invalid `forced.json` is the
one case where intent is unknown. A status read treats it as no forced run and leaves it in
place; the job, under `ocr/.job.lock`, deletes it before its first page and logs it. It shows no
message, because no re-run is known to have happened. Tests cover a lost index during a forced
run, which still resumes the forced pages, a first run with no files, an invalid `forced.json`
that a status read leaves alone, and the job deleting it under the lock.

Then it writes the rebuilt index atomically. The job runs `pending` pages, then retries each page that was
`failed` when the run started, once per run. A recorded failure wins over a current layer, so a
page whose forced re-run failed is retried even though its older layer is still current. M2c moves `skipped` into the page file, where it belongs. Reading 202
small JSON files takes milliseconds. Tests cover a crash after a few pages, a missing and an
invalid old index (no page comes back `skipped`), and a carried-over failure.

**Cancel and timeout.** A page in flight when `cancel_ocr` lands goes back to `pending`, because
it never failed. The one exception is a retry of a page that was `failed` when the run started.
It stays `failed` with its recorded `afterRunId`, so a later rebuild cannot class its old layer as
`done`. A page that hits the deadline or crashes the engine is `failed`, and that status
is written to the index at once, outside the throttle, under the per-book mutex. Every index
write takes that mutex, so two workers' writes never race.

**`ocr_status`.** While a job runs, or while `unavailable` is still held, it returns the
registry's live snapshot, including `reason`, and does not parse page files. The summary comes
from that snapshot, because the index on disk lags. Otherwise it calls `rebuild_index`, which
reads `index.json` for `skipped` and failures, reads every page file, and treats an invalid
`forced.json` as no forced run without removing it. It applies `rebuild_entry`'s first-match
rules: an old `skipped` entry stays `skipped`; an invalid page file is `failed`; an old failure
whose `afterRunId` matches the on-disk layer, including no layer and no recorded id, stays
`failed`; otherwise a current `ocr` layer is `done` unless a valid forced id differs, and every
other page, including a missing file with no carried failure, is `pending`. The query does not
write the index and does not delete `forced.json`; the next job's
pre-run write records the index. So the
reader never says "Text ready" over stale text or text from an older engine, and a crashed run's
finished pages come back `done` from their layers. `unavailable` stays, with its reason, until
the next start.

**Books with no v1 index.** A missing `index.json`, which every M1 image book has, is rebuilt
from the page files. A valid page whose `ocr` layer is current is `done`. An invalid page file
is `failed`. Every other valid page is `pending`. A valid v0 index is treated the same way. The
query never fails on either. The next job writes a v1 index.

**Guarantee.** The job writes only the `ocr` layer of a page file. It reads the file, replaces
`layers.ocr`, and writes it back. It never rewrites a file it cannot parse and validate, so a
damaged file that still holds curator text is left byte-for-byte as it is. Two tests check this.
OCR over a page with `pdf` and `curator` layers leaves both layers identical. OCR over an invalid
file leaves the file unchanged and marks the page `failed`.

### The OCR job

- One job runs per book at a time, across app instances too. The app does not stop a second
  instance from opening, so a job takes an exclusive lock on `ocr/.job.lock`, with
  `try_lock_dir`, which never blocks, before it rebuilds the index. Only the lock holder writes the index, the
  `ocr` layers, or `ocr/forced.json`, so two instances cannot overwrite each other's index or
  erase a failure. The no-job `ocr_status` rebuild is read-only for all three, including
  `forced.json`. The lock is released when the job finishes, fails, or is cancelled, and the OS
  releases it if the app crashes. An instance that cannot take the lock reports the state `busy`,
  writes nothing, and its reader shows "Reading text in another window". A forced request there is refused
  with `busy` and writes no `forced.json`. "Recognise text again" is disabled while `busy`, and
  the curator asks again once the other window is done. Every `ocr_status` checks this process
  first: a local job or a held `unavailable` returns the registry snapshot and does not touch
  the lock. Otherwise it takes that read's `seq` and calls `try_lock_dir` on `ocr/`, which
  returns `Acquired`, `Held`, or `Absent`. `Absent` means `ocr/` is missing or not a directory:
  the status creates neither the directory nor the lock file and treats it as no holder, so it
  continues with the no-job rebuild. `Held` means another instance has the lock: it re-reads the
  registry under the registry lock, and a local job or a held `unavailable` that appeared during
  the try returns that snapshot instead. Only a registry still empty after that second read is
  `busy`; the `busy` snapshot carries the pre-try `seq` and no page statuses, and no page file is
  read. `Acquired` releases the lock at once and continues with the no-job rebuild. The reader
  queries on open, then calls `ocr_status` every 5 seconds while its state is `idle`, `finished`,
  or `busy`. That interval is what notices a job another instance starts after the reader is
  already open. A focus check
  is not the mechanism: both windows can be on screen, and the one without focus would stay
  `idle`. `running` and `cancelling` are not polled, because this instance emits those events.
  `unavailable` is not polled; it stays until the next local start. Getting the lock on a later
  poll means the other instance has finished, failed, or crashed, since the OS
  frees the lock of a dead process. The state then leaves `busy` for `idle`, `finished`, or
  `unavailable`, from `rebuild_index`, and Resume reappears if pages are unfinished. Tests cover
  the other instance finishing and being killed, and check the reader leaves `busy` within one
  poll. They also start from `idle`, advance 5 seconds, and check a `busy` result replaces it,
  check `running` does not poll, and check a poll that overlaps a local start returns `running`,
  not `busy`. M2c's editor takes the same lock for its writes. Within one instance, a second
  non-forced request returns the running job, and a forced one upgrades it, as described below.
  A test holds the lock from a second process and checks the first writes nothing.
- All jobs share one global pool, sized to half the logical cores, at least 1 and at most 4. So
  two books OCR at once never use more than that. Each worker runs one page at a time. Books take
  turns page by page. [ocrs: same pool.]
- It starts automatically after a successful ingest, and from a new `run_ocr` command. A new
  `cancel_ocr` command sets the stop flag. Pages in recognition end within about 100 ms and
  are left `pending`. A page still in the engine-input step ends after its one decode call, which
  the Phase 4 plan bounds (its decision 7). On exit, `RunEvent::Exit` sets every stop flag and waits up to 2 seconds for
  the workers, then lets the process end. Atomic writes make an end mid-page safe. The next
  start resumes, because finished pages are on disk.
- It visits pages in order and skips a page whose `ocr` layer has the same engine id and the same
  `imageSha256` as now. So a re-run after an engine upgrade redoes everything, and a re-run after
  nothing changed is instant.
- `run_ocr` takes `force: bool`. A forced run re-runs every page that is not `skipped`, including
  fresh `done` pages with the same engine and checksum. It still writes only the `ocr` layer. The
  automatic run after ingest is not forced.
- While a forced run is active, the skip rule above does not apply to a page whose layer
  carries a different `runId`, so the forced run redoes fresh pages.
- A forced run is made durable by `ocr/forced.json`, written atomically before its
  first page. While it exists, a page counts as unfinished until its `ocr` layer carries
  that `runId`. So a forced run that is cancelled, or ends in a crash, resumes on its unfinished
  pages only, and existing text stays readable meanwhile. The file is deleted when the forced
  run has been through every page.
- A forced request while a run is going does not just return that run. It writes `ocr/forced.json` with a new
  `runId` atomically at once, under the per-book mutex. The running job adopts that
  id for every page it writes from then on, and then makes one more pass over the pages whose
  layers carry a different id. Because the file is on disk
  before the request returns, a cancel or crash before that pass does not lose it. So
  "Recognise text again" during the automatic run is never lost. A test covers this overlap.
- Before the first page, the job checks the engine once. For Tesseract that means the binary
  starts, and that it recognises a small bundled test image, one line of known text, with every
  requested language and the bundled `--tessdata-dir`. `--list-langs` alone only lists file
  names, so a corrupt or truncated `eng.traineddata` would pass it. Recognition must load the
  data, so it would not.
  If either fails, the whole job fails with `OcrUnavailable` and no page is attempted. A missing
  language therefore never shows up as 202 page failures. A page that fails later for a language
  reason is still a page failure, since the check already passed.
- It reports with two global events, as ingest emits `ingest-progress`. An event, not a
  channel, because a job started after ingest has no command in flight to carry one.
  - `ocr-progress` is `{ root, seq, done, failed, total }`, throttled to 4 a second with the
    existing throttle.
  - `ocr-state` is `{ root, seq, state, reason }`, sent on every change, never throttled.
    `reason` is set only for `unavailable`. `state` is
    `idle`, `running`, `cancelling`, `finished`, `unavailable`, or `busy`, but the job emits only
    `running`, `cancelling`, `finished`, and `unavailable`; `idle` and `busy` come only from
    `ocr_status`.
  - `seq` is one counter per book that rises with every event. Events for one book are queued
    under the registry lock and sent in `seq` order after that lock is released. The sender
    keeps `seq` order, and an `ocr_status` read that returns a local state reports the state its
    `seq` belongs to, so the reader cannot drop `running` and stay idle with no Stop. A `busy`
    read is not a local state: it carries the `seq` from before the lock attempt and never
    advances it.
- `ocr_status(root)` returns the book's job `state`, the current `seq`, and the page statuses, as
  one snapshot. While a job runs, the registry holds the live statuses and counts in memory, and
  every event is built from that state. `ocr_status` reads the state and `seq` together under the
  registry's lock, so its counts are never older than its `seq`, even when the index on disk lags.
  With no job running and no held `unavailable`, it holds the per-book mutex across
  `rebuild_index` and, while holding it, reads the state and `seq` under the registry lock,
  and returns that snapshot instead if a job now exists or `unavailable` is held, then
  releases both. A completion writes the page, and any index write it triggers, under that
  mutex before it bumps `seq`, so a `seq` that includes a completion is never returned with
  older counts. `seq` is the last value this process issued for that book in this app session.
  `seq` is not stored on disk. It starts at 0 each launch, and a reader only ever compares it
  with events from the same session. The reader subscribes to both events first, then calls
  `ocr_status`. It applies a query result only when its `seq` is not lower than the last applied
  `seq`, then applies only events with a higher `seq`. An event that arrives during the call is
  buffered, and dropped if its `seq` is not higher. So a job that starts, finishes, or is
  cancelled while the reader loads is never missed and never applied twice. Events do not cross
  instances, so that open-time query cannot see a job the other instance starts later. The
  5-second poll in the job section is that later check. A frontend test
  replays events in each order around the query. A Rust test emits progress before the index
  flush, and checks `ocr_status` returns the new counts with that event's `seq`. A frontend test
  advances 5 seconds from `idle` and checks `busy` replaces it.
- A page failure (timeout, a crash, unreadable output) marks that page `failed` with a short
  error and moves on. If that failure, or any page file or index write, cannot be written, the
  job stops at once, because it can no longer record what it did. It reports `OcrStorage` with
  the path and the OS error's text, and the state becomes `unavailable`. Nothing is lost: an unwritten
  page has no fresh layer, so the next rebuild finds it `pending` and the next run retries it. A
  test makes the `ocr/` folder read-only mid-run and checks this. A failed pre-check stops the
  job before any page, with `OcrUnavailable`, like `PdfiumUnavailable`: the binary will not start,
  or a requested language is missing. A page or index storage error can also stop the job, with
  `OcrStorage`.
- There is no per-book write lock today. M2a adds one: a mutex per book in the job
  registry, keyed by the canonical package root like `commands/session.rs`, never by the
  book's self-declared id. It is held for a page file's read-change-write, for an index or
  `forced.json` write, and for the no-job `ocr_status` rebuild. It is never held across
  recognition or a decode. The job registry uses the same key. M2c's editor takes
  the same mutex. Reading the book while OCR runs is unaffected. `load_book` still does not read `ocr/`. The UI gets a
  separate `ocr_status` command. While a job runs, or while `unavailable` is held, that command
  returns the registry snapshot. Otherwise it calls `rebuild_index` under that mutex and, while
  still holding it, returns the registry snapshot instead if a job or `unavailable` is now held.
  It does not write the index or delete `forced.json`.

### UI

M2a adds only status. Search and the hidden text layer are M2b; the reader review/correction text panel is M2c:

- The home screen has no book list until M5, so status shows in the reader. `ReaderHeader`, beside the page indicator,
  shows "Reading text… 34 of 202" while the job runs, and "Text ready" or "Text ready, 1 page
  failed" after.
- `ReaderHeader` gets a **Text** menu with three items. **Recognise text again** calls
  `run_ocr` with `force: true`, so it redoes every page that is not skipped, even unchanged
  ones. **Stop** calls `cancel_ocr`. **Resume** is enabled only in `idle`, `finished`, or
  `unavailable` when some page is `pending` or `failed`, and is disabled while `running`,
  `cancelling`, or `busy`. That covers a stopped run, a finished run with failures, a crashed
  run, a book that was never OCRed, and an engine or disk problem that has since been fixed.
  Resume calls `run_ocr` with `force: false`, so it does only unfinished pages. Frontend tests
  cover each action, that Resume is disabled while `cancelling` or `busy`, that Resume after
  `unavailable` calls `run_ocr` with `force: false`, and that the 5-second poll replaces
  `idle` with `busy`.
- Errors map through `src/lib/errors.ts` like the existing kinds.

### Bundling Tesseract

- `scripts/build_tesseract.sh` builds Tesseract and Leptonica from pinned source tarballs with
  pinned SHA-256 values, with static zlib, libpng, libjpeg-turbo, and libtiff, and no network
  features. It also links static libwebp, so WebP pages work even without the job's PNG step.
  It outputs one binary named for Tauri's sidecar convention, `tesseract-<target-triple>`, with
  `.exe` on Windows, into `src-tauri/binaries/`, which is gitignored. That suffixed name is also
  what debug builds and tests look for. Today the workflow keeps each build only as a
  short-lived workflow artifact. Phase 3 adds a step that uploads the three binaries as a pinned
  release asset on this repo, because a full build takes too long to run in every CI job.
- `scripts/fetch_tesseract.sh` downloads that asset and `eng.traineddata`, checks both
  hashes, and installs them the way `fetch_pdfium.sh` does, with the same `--proto =https`
  curl flags and `.version` early exit.
- `tauri.conf.json` gets `bundle.externalBin: ["binaries/tesseract"]` and a resource entry for
  `tessdata/eng.traineddata`, found through `app.path().resource_dir()` as pdfium's library is.
  That is `Contents/Resources/` on macOS. Tauri strips the triple and places the sidecar beside the main
  executable, which is `Contents/MacOS/` in a macOS bundle. Rust finds it from
  `std::env::current_exe()`'s directory, and spawns it with `std::process::Command` with fixed
  arguments plus the image path. In debug builds and tests it falls back to
  `src-tauri/binaries/` and `src-tauri/tessdata/`, as `bind_pdfium` falls back to
  `src-tauri/pdfium/`. A `SCRIPTORIUM_TESSERACT` variable overrides the binary path for tests. No
  shell plugin and no frontend capability are added, so the WebView cannot start it.
- The resource maps to `<resource_dir>/tessdata/eng.traineddata`, and the dev copy sits at
  `src-tauri/tessdata/eng.traineddata`. The child gets `TESSDATA_PREFIX` set to that `tessdata`
  directory and passes `--tessdata-dir` with the same path, so the lookup does not depend on
  Tesseract's search order. The child's environment is cleared first, keeping only what the
  platform needs to start a process, so a system Tesseract or a user's `TESSDATA_PREFIX` can
  never be picked up.
- macOS: Tauri signs external binaries with the app. Phase 3 checks the built app runs the
  sidecar under the hardened runtime.
- Licences: Tesseract (Apache-2.0), Leptonica (BSD-2-Clause), libpng, libjpeg-turbo, libtiff,
  zlib, and the traineddata (Apache-2.0) go in `THIRD_PARTY_NOTICES.md`.
- The bump policy in `docs/ci-and-hooks.md` gains a Tesseract entry like pdfium's.
  Tesseract, Leptonica, and the image libraries have NVD CPEs, unlike pdfium. Phase 3 checks
  whether `check_bundled_c_cves.py` can track entries that are not crates. If it can, they go in
  `ci/bundled-c.toml`. If not, the bump policy lists them for a manual check at each bump.

[ocrs: no sidecar and no build script. `scripts/fetch_ocr_models.sh` fetches the two model files,
which are bundled as resources. The crate's licence goes through the existing cargo licence
check.]

### Word confidence

Every OCR word keeps its confidence, from 0 to 1, in the page file. M2a only stores it. M2c uses
it: the correction editor highlights words below a threshold, so a curator reviews the doubtful
words first instead of reading every page. A second OCR engine voting on disagreements was
considered and rejected (decided 2026-11-09): ocrs is about ten times less accurate, so most
disagreements would be its own errors, and the confidence score gives the same signal from one
engine.

The threshold is not guessed, and it is not set from the 12 spike pages alone. Twelve pages from
two books hold a few thousand words, all in two typefaces, which is too narrow to set a threshold
every curator will rely on.

**Calibration set.** Phase 4 builds a separate, larger set: at least 120 pages from at least 12
public-domain English books, with at least 5 pages from each, spread across the late 18th to the early 20th century. It mixes
roman and italic text, verse, small caps, footnotes, two-column pages, captions, and worn or
show-through print. The source is Wikisource's proofread scans. Wikisource transcribes many
public-domain books page by page against a specific scan, and marks a page "validated" once two
people have proofread it. So each page comes with a human-checked transcription of exactly that
scan, and no one has to transcribe by hand. Only validated pages are used.

- `scripts/fetch_calibration_set.py` reads each `Page:<file>/<n>` page with
  `action=query&prop=revisions|proofread`, and keeps it only if its proofread quality is 4
  (validated). Page `n` is page `n` of the scan file, so no offset is needed. It gets the image
  from the scan on Commons with `prop=imageinfo&iiurlwidth=<width>&iiurlparam=page<n>-<width>px`, which renders one
  page of a DjVu or PDF. Books whose scans are not a DjVu or PDF on Commons are skipped.
- Every page, from the calibration set and the spike set alike, goes through the app's own OCR
  input path: the Phase 4 engine-input step, then `tesseract.rs` with the same arguments
  (`--psm 3 --oem 1`, `tessdata_fast`). So the measured confidences are the ones M2c will see.
  The script calls `ocr_page`, a small dev-only binary target in `src-tauri` that wraps that
  path, rather than its own Tesseract command.
- It keeps the page body as the reference. The header and footer sections, which hold running
  heads and page numbers, are kept apart for step 2 below. It removes templates and tags such as
  `{{rh}}`, `{{c}}`, and `{{sc}}`, keeping the text they wrap.
- Footnotes are kept on both sides. Each `<ref>` body is moved to the end of the reference, in
  order, as the printed page sets it. So a footnote Tesseract reads correctly aligns with its
  reference and counts as right. A page whose footnotes Wikisource has moved off the page, for
  example to a chapter's end, is dropped from the set.
- It sends a descriptive `User-Agent`, uses `maxlag=5`, keeps to one request at a time with
  backoff, and records each page's book, page, revision id, source URL, and licence in the
  manifest. Only scans marked public domain in the US are used.
- The manifest also pins each scan. It records the Commons file's upload timestamp and SHA-1,
  from `iiprop=timestamp|sha1`, and the SHA-256 of each rendered page image.
- The manifest is committed as `tests/fixtures/ocr-calibration/manifest.json`. The images and
  texts stay in gitignored `tmp/`, and the script rebuilds them from the pinned revisions. On a
  rebuild it checks the file's timestamp and SHA-1 first, then each page image's SHA-256.
- The rendered page images are also kept durably. When the manifest is first built, the script
  packs the images into one archive, and the maintainer publishes it by hand, with the user's
  approval, as a pinned release asset on this repo, as
  the Tesseract binaries are. The images are public domain, so they may be redistributed. A
  rebuild fetches from Commons first. If Commons has a newer upload, no longer serves the page,
  or renders it to different bytes, the script fetches the pinned image from the release asset
  instead. It never renders a page locally, because a local render would not match the pinned
  bytes. Every image, from either source, must match its SHA-256 before it is used, and the
  script stops and reports any page it cannot verify.
- Wikisource texts follow the scan but may modernise long s, ligatures, and hyphenation. The
  script normalises those on both sides before comparing, and lists the rules in `docs/ocr.md`.
- The 12 spike pages are kept as a second check. The threshold must hold on both sets.

Phase 4 extends `scripts/ocr_spike.py` to measure the threshold on that set:

1. It runs Tesseract in TSV mode, the mode the app uses, and drops rows with empty text or a
   confidence of -1, as `tesseract.rs` does.
2. For each page it aligns the OCR words with the ground-truth words, both normalised as the
   spike already does, using `difflib.SequenceMatcher` on the two word lists. An aligned pair is
   right if the words are equal and wrong otherwise. An OCR word with no partner is wrong. A
   ground-truth word the OCR left out has no confidence, so no threshold can flag it. It still
   counts as an error, and as one no threshold catches.
   Before aligning a calibration page, it removes whole OCR lines that are a running head or a
   page number. Only the first and last lines of the page are candidates. Each is compared with
   the page's Wikisource header or footer text after normalising, with a
   `difflib.SequenceMatcher` ratio, so a misread running head such as "THE PRlNCESS" still
   matches. A line with a ratio of 0.8 or more is removed automatically only when the match is
   unambiguous, that is when the line does not also reach 0.8 against the reference's own first
   or last body line. Some books repeat the chapter title as the running head, so such a line
   may be body text. An ambiguous line is kept and scored, and the script lists it for review. A
   reviewer can then mark it as a running head in the manifest, and later runs remove it. A
   line that holds only a number or
   roman numeral is removed only when it equals the page number in the header or footer. A
   chapter numeral or a year at the edge of the page therefore stays in. Every other line stays
   in, so a misread body word at the edge, such as "Beginnlng", still counts as wrong. The
   script lists every removed line, so a sample can be checked by eye.
3. A word is flagged when its confidence is strictly below the threshold, the same rule M2c
   uses. The candidate thresholds are every distinct confidence observed in the data, plus one
   value above the highest, which flags every word. Each candidate flags exactly the words below
   one observed score, so every possible cut between two scores is tried, including cuts above
   0.95, not only a fixed grid. For each candidate it counts the wrong words flagged, the
   errors not caught, including omitted words, and the right words flagged. It reports counts
   as well as rates, overall and per book, so one book's typeface cannot hide behind the
   average. The printed table shows the 0.05 steps for reading, and the chosen value is exact.

The result is one global threshold. 120 pages hold tens of thousands of words, enough for one
threshold, but not for a separate threshold per typeface or layout. If the per-book results
differ widely, `docs/ocr.md` says so, and M2c lets the curator change the threshold.

**Choosing the threshold.** A missed error costs more than an extra flag, because a curator who
trusts the highlighting never sees the error. An extra flag costs a few seconds of reading. So
the threshold is chosen on the calibration set as the one with the highest F2 score, which
weights catching errors twice as much as avoiding flags. F2 is a standard measure for this
trade-off, so no new target value is invented. The steps are:

1. Pick the candidate with the highest F2 on the calibration set. The share of errors caught
   counts omitted words as errors that were not caught, so the threshold is not credited for
   errors it could never show.
2. At that threshold, report the share of errors caught and the share of words flagged, on
   the calibration set, on the 12 spike pages, and per book, each with a 95% confidence interval.
3. The threshold holds if the spike set's share caught falls inside the calibration set's
   interval. No minimum catch rate has an established basis yet, so none is set here. Instead,
   the result goes to the user before M2c adopts it in any of these cases: the threshold
   catches no errors, the calibration interval for errors caught includes zero, the spike set
   falls outside that interval, or some book catches far fewer errors than the rest.

Highlighting can only flag words the OCR wrote. A word it left out has nothing to highlight. The
user-docs section on OCR weak spots says so, and tells the curator to compare a page with its
scan rather than rely on the highlights alone.

`docs/ocr.md` records the result. The measured cutoff is not adopted as a global default: M2c
ships highlighting off by default, per book, with a user-adjustable threshold that re-renders
the stored `conf` values and never re-runs OCR. The measured value is the starting point for
that control. The four escalation cases were reported to the user on 2026-12-12, and the
outcome was no global adoption.

A second signal is evaluated separately — a lexicon/OOV check, line-level confidence, or a
second OCR run or engine (average confidence, words one misses that the other writes, and
disagreements). It ships only after passing the same catch/flag reporting on the same corpus.
The lexicon candidate was measured on 2026-12-12 and did not improve the signal: it is redundant
with confidence and adds false positives (see `docs/ocr.md`). The candidate list is in
[`to_do.md`](../to_do.md).

### Errors

| Kind | When |
|---|---|
| `OcrUnavailable` | The engine binary or language data is missing or will not start. The job's pre-check finds this before any page. |
| `OcrStorage` | A page file or the index cannot be written. The job stops. The next run, once the disk is writable, redoes the unrecorded pages. |
| `OcrError::NoLanguage` | Internal only. An empty `langs` is a caller bug, caught by a unit test, and never reaches the UI. |
| `OcrAlreadyRunning` | Not added. `run_ocr` returns the running job's state instead. |
| `InvalidPackage` | `meta.json` is missing, not a regular file, a symlink, oversized, non-UTF-8, malformed, or schema-invalid, so the job cannot list the pages. Permission errors stay `PermissionDenied`. |
| (page status) | An `ocr/<NNNN>.json` fails validation. This is not an error. The job leaves the file untouched and marks the page `failed` with the reason. M2c adds the repair action. |

Per-page failures are statuses, not errors.

### Alternatives considered

- **Tesseract linked in-process** (`leptess` or `tesseract-sys`). It avoids process start-up,
  which is about 0.2 s against several seconds of recognition. It loses crash isolation and
  still needs the same native build. Rejected.
- **tesseract.js in the WebView.** It packages easily, but runs in the UI process, is several
  times slower than native, and would split the pipeline between Rust and TypeScript. Rejected.
- **Platform OCR** (macOS Vision, Windows.Media.Ocr). Good quality and zero size, but three
  engines with different boxes and no Linux engine. Rejected for the default. A future engine
  behind the same trait could use it.
- **OCR the original, not the display image.** Slightly more pixels for small text, but every box
  would need the original-to-display transform, and originals can be TIFF or JPEG 2000. Rejected.

## Proposed file changes

- `plans/2026-11-07-m2a-ocr-pipeline.md` (this plan), `to_do.md`, `plans/README.md`.
- `docs/ocr.md` (new): engine choice, spike results, how to bump the engine.
- `docs/ocr.v1.schema.json` (new). `docs/book-format.md`: the v1 layout and precedence rule.
- `tests/fixtures/ocr/*.txt` (ground truth) and `tests/fixtures/README.md`.
- `scripts/ocr_spike.py` (Phase 1 only, kept for re-running the comparison on a bump). It
  exits with a notice when the page images are missing. The fixture README lists the exact
  corpus files and the commands that rebuild them.
- `scripts/build_tesseract.sh`, `scripts/fetch_tesseract.sh`, `.github/workflows/tesseract.yml`.
- `src-tauri/src/ocr/{mod.rs, engine.rs, tesseract.rs, fake.rs, job.rs, store.rs}` (new).
- `src-tauri/src/library/ocr.rs`: write v1, keep v0 reading for the shim.
- `src-tauri/src/commands/`: `run_ocr`, `cancel_ocr`, `ocr_status`.
- `src-tauri/src/bin/ocr_page.rs` (new, dev only, behind a `dev-tools` feature): one page through
  the app's OCR path, for the calibration script.
- `src-tauri/src/lib.rs`: register the commands, cancel jobs on exit.
- `src-tauri/tauri.conf.json`: the sidecar and its language data.
- `src/features/reader/` (`ReaderHeader`): status and the Text button. `src/lib/errors.ts`.
- `THIRD_PARTY_NOTICES.md`, `docs/ci-and-hooks.md`, `docs/development.md`, both changelogs.

## Phases & checklist

### Phase 0: register the plan

- [x] Add this plan to `to_do.md` (Active plans) and `plans/README.md`. It joins Next Up when it
      is approved and Phase 1 starts.
- [x] Record the M2 split in the roadmap under M2.

### Phase 1: engine spike and decision

- [x] Pick the 12 ground-truth pages and transcribe them. Check each by eye against the scan.
- [x] Write `scripts/ocr_spike.py`. It runs each engine on the 12 pages and prints CER, WER, and
      seconds per page. It must pass ruff and basedpyright.
- [x] Run Tesseract with `tessdata_fast` and with `tessdata_best`, and ocrs.
- [x] Prove the packaging route for the leading engine on macOS arm64: a binary that runs with
      Homebrew moved aside, signed ad hoc under the hardened runtime, inside a built app. The
      standalone binary passed on 2026-11-09, and the built-app check passed in Phase 3. Build
      the Linux x64 and Windows x64 binaries in CI, and run each on a runner with no Tesseract
      installed. A failure on any platform fails the gate for Tesseract.
- [x] Apply the gate, write `docs/ocr.md`, and update this plan. Get the choice reviewed before
      Phase 2.

### Phase 2: schema, store, and engine interface

- [x] Write `docs/ocr.v1.schema.json` with schema tests: valid page, valid index, each refusal.
- [x] Write `ocr/store.rs`: read v0 and v1, write v1, replace only the `ocr` layer, the
      published-text rule, and the index recovery rules.
- [x] Switch M1.5 ingest to write v1 page files with a `pdf` layer, and a v1 index.
- [x] Add the `OcrEngine` trait, `PageOcr`, normalisation, and `FakeEngine`.
- [x] Switch `library/ocr.rs` to `write_atomic`.
- [x] Tests: both layer guarantees, v0 reading, a file that is neither v0 nor v1, stale
      detection by checksum and by engine id, box normalisation at both edges, and the index
      rebuild after a simulated crash.

### Phase 3: Tesseract engine and bundling

- [x] Extend `build_tesseract.sh` and `tesseract.yml` (both from Phase 1) to publish the pinned
      binaries as a release asset. The Windows build's triple is `x86_64-pc-windows-gnu`, but the app targets
      `x86_64-pc-windows-msvc`, so set `TESSERACT_TARGET_TRIPLE` to name it for the app's target.
      Publish the Linux binary from Ubuntu 22.04 (glibc 2.35), as the workflow now builds it.
- [x] Write `fetch_tesseract.sh`, and run it in the Rust CI jobs as pdfium is fetched.
- [x] Write `ocr/tesseract.rs`: spawn, timeout, TSV parsing. Unit-test the parser on recorded TSV,
      including empty rows, `-1` confidences, and a multi-block page.
- [x] Add one integration test that runs the fetched binary on a small committed fixture image,
      through the same path resolution and cleared environment the app uses. It runs in CI on
      macOS, Windows, and Linux. It first asserts that no `tesseract` is on the runner's `PATH`,
      so a pass cannot come from a system install.
- [x] Add the sidecar and resource config. Run `pnpm tauri build` on macOS and check the built
      app recognises a page.
- [x] Add a CI job on Windows and Linux that runs `pnpm tauri build`, and then runs the bundled
      sidecar from the bundle's own layout on one fixture page. CI does not build bundles today,
      so this is the first such job. It runs on PRs that touch the OCR scripts or config, and
      weekly. Installing and launching the built app on Windows and Linux stays on the M1
      follow-ups manual list.
- [x] Add the notices and the bump policy entry.

### Phase 4: job, commands, and UI

The order of work and the details are in the
[Phase 4 plan](archive/completed/2026-11-23-m2a-phase4-ocr-job.md).

- [x] Write `ocr/job.rs`: pool, ordering, skip rule, progress, cancel, and per-page failure.
      **Evidence:** `src-tauri/src/ocr/job/` (`api.rs`, `worker.rs`, `mod.rs`); tests under
      `job/tests/` (`job.rs`, `events.rs`, `status.rs`, `second_instance.rs`).
- [x] Add `run_ocr`, `cancel_ocr`, and `ocr_status`, and start a job after ingest.
      Note: write failures already map to `OcrStorage` (#100). Schema errors stay
      `InvalidPackage`. **Landed in #106:** `src-tauri/src/commands/ocr.rs`, registered in
      `src-tauri/src/lib.rs`; `start_after_open` in `src-tauri/src/commands/mod.rs`, called at
      the end of `create_and_open`. `start_after_open_invokes_the_starter_on_success` proves the starter runs on
      success; `an_ocr_start_failure_does_not_escape_the_open` proves a failure does not fail
      the open. The import path's one-line call site is code-verified, not covered by an
      end-to-end Tauri test.
- [x] Write the engine-input step: header size, scaled JPEG decode, the large-page permit, the
      refusals, and a temp PNG. Test it on a 16 MP and a 100 MP JPEG, a 16 MP PNG, a WebP page,
      a 60 MP RGBA PNG and a 50 MP 16-bit RGBA PNG (both refused), a 60 MP RGB8 PNG and a
      20 MP 16-bit RGBA PNG (both accepted), and a header claiming 200 MP, with the
      counting-allocator check. Add the two-book large-permit test.
- [x] Tests with `FakeEngine`: resume after cancel, cancel returning within a second while a page
      is in flight, a failing page, a second request joining the running job, two books sharing
      the pool, progress throttling, and cancel on exit. **Evidence:**
      `cancel_leaves_the_page_pending_and_a_later_run_resumes`,
      `cancel_returns_within_a_second_with_a_page_in_flight`,
      `a_failure_is_not_retried_in_the_same_run_and_is_retried_once_next_time`,
      `a_second_request_joins_the_running_job`,
      `two_books_share_the_pool_without_exceeding_it`,
      `progress_is_throttled_and_the_last_tick_is_sent`; exit:
      `stop_all_deadline_covers_a_held_registry`, `stop_all_times_out_then_releases_the_lock`.
- [x] Test a missing Tesseract binary, a binary that is not executable, and a missing or
      truncated `eng.traineddata`. The tests construct the engine. They do not set
      `SCRIPTORIUM_TESSERACT`, because `cargo test` is one process. Each fails the whole job
      with `OcrUnavailable`, no page attempted and no page marked `failed`. The truncated file
      is one `--list-langs` would still list, caught by the test-image recognition. **Evidence:**
      `a_missing_binary_fails_the_precheck_before_any_page`,
      `a_non_executable_binary_fails_the_precheck`, `missing_language_data_fails_the_precheck`.
- [x] Test `force`: a forced run redoes a fresh page and keeps a `skipped` one. Test that a
      forced run cancelled halfway resumes on exactly the pages without its `runId`, that a
      lost index keeps the forced run through `forced.json`, and that a failure survives a
      stale `failed_at` because only `afterRunId` decides (no timestamp is read). Test that a page
      failure is in the index on disk at once. Test that `ocr_status` reports a `done` page from
      an older engine as `pending`. Test that a no-job `ocr_status` leaves an invalid
      `forced.json` in place, and that a running job is returned instead of a rebuilt status. **Evidence:** `a_forced_run_redoes_fresh_pages_and_keeps_skipped`,
      `a_cancelled_forced_run_resumes_and_deletes_the_marker`, `a_lost_index_keeps_the_forced_run`,
      `a_failed_page_with_a_current_layer_is_retried_on_the_next_run` (the after-run rule; no
      timestamp is consulted, so there is no skew to simulate),
      `a_failure_is_not_retried_in_the_same_run_and_is_retried_once_next_time`,
      `a_page_failure_is_in_the_index_before_the_run_ends` (the failure is on disk while the next
      page is still in flight), `stale_layers_are_pending_by_checksum_and_by_engine` (the layer rule
      `book_status` rebuilds from), `book_status_leaves_an_invalid_forced_marker_in_place`,
      `book_status_returns_a_running_job_instead_of_rebuilding`.
- [x] Test the stale run-directory sweep in the temp folder, including that it leaves alone a
      directory without the `scriptorium-ocr-run-` prefix and a symlink to one with it. Test `recognize` with an empty `langs`.
      **Evidence:** `sweep_removes_only_old_unlocked_run_dirs`,
      `sweep_removes_a_stale_run_dir_whose_lock_was_released`,
      `sweep_does_not_follow_a_symlink_with_the_prefix`,
      `sweep_does_not_hang_on_a_fifo_lock_and_leaves_its_directory`;
      `no_language_is_refused_before_spawning`.
- [x] Test the Tesseract engine's kill path with a stub binary that sleeps: both `stop` and the
      deadline end the call within the bound, and the engine kills and waits for the child.
      **Evidence:** `cancel_stops_the_child_within_two_seconds` (Stop returns in under two
      seconds), `a_passed_deadline_returns_timeout` (deadline); `tesseract.rs` calls
      `child.kill()` and `child.wait()`, so the child is reaped.
- [x] Add the reader status, the Text menu, and the error mapping, with frontend tests.
      **Evidence:** `src/features/reader/ReaderHeader.tsx`, `ReaderStatus.tsx`;
      `useOcrStatus.test.tsx`, `src/lib/ocrStatus.test.ts`.
- [x] Add the `ocr_page` dev binary target, which runs one image through the engine-input step
      and `tesseract.rs` and prints the words as JSON with their confidences. **Evidence:**
      `src-tauri/src/bin/ocr_page.rs`; `required-features = ["dev-tools"]` in
      `src-tauri/Cargo.toml`; `src-tauri/src/ocr_dev.rs`.
- [x] Write `scripts/fetch_calibration_set.py` and commit the manifest of at least 120 validated
      Wikisource pages from at least 12 books, as described under "Word confidence".
      **Evidence:** the committed manifest has 17 books and 135 pages; the fetcher, normaliser,
      and receipt/`--repin` machinery landed in #116.
- [x] Extend `scripts/ocr_spike.py` to measure word confidence on the calibration set and on the
      12 spike pages, overall and per book, and record the result in `docs/ocr.md`.
      **Evidence:** `docs/ocr.md` records cutoff 0.9313, calibration catch 69.01%
      (67.83-70.16), spike catch 30.47%, and the verdict that it does not hold.
- [x] Update `book-format.md`, `development.md`, user docs, and both changelogs.
      **Evidence:** chunk 8; `docs/book-format.md`, `docs/development.md`,
      `docs/user/getting-started.md`, `CHANGELOG.md`, `CHANGELOG.dev.md`.
- [x] In the user docs, add a section on where OCR is weak, from the Phase 1 spike: small caps,
      decorative and display type, faint captions under plates, and languages other than
      English. It says plain printed text comes out well, and that the curator can correct the
      rest once M2c ships. It warns that highlighting cannot show a word the OCR left out, so
      the curator should still compare each page with its scan. Keep it short enough to reuse in a help menu later.
      **Evidence:** `docs/user/getting-started.md`, section "Text recognition (OCR)".

## Verification

- [x] `cargo test` passes on Linux, macOS, and Windows in CI, including the real-engine test.
      **Evidence:** CI run `49035462323` (merge of #116): `Rust (macos-latest)`,
      `Rust (windows-latest)`, and `Rust (src-tauri)` succeeded.
- [x] Rust coverage stays at or above 80% lines. Frontend tests pass.
      **Evidence:** the `Rust coverage` job runs `cargo llvm-cov --fail-under-lines 80` and
      succeeded; `Lint & test (TypeScript)` succeeded.
- [x] The local Sonar scan reports no new issues.
      **Evidence:** the scan at `c46133a` reports 22 issues, no new.
- [x] The built macOS app OCRed the 202-page Dulac book in the background while the reader
      stayed responsive. **Evidence:** 202 pages, 0 failed; about 20 minutes from import to
      finish (about 16 minutes active after the smoke test); 253 MB app peak, 289 MB Tesseract
      peak; Stop at page 32 and Resume continued at page 31 with no finished page redone.
      Scores: Dulac 7.92% CER / 20.63% WER (`--page-offset -1`; the corpus starts at `0001`),
      Princess 0.69% / 2.69%; [docs/ocr.md](../docs/ocr.md).
- [x] Cancelling mid-run and starting again finishes the book without redoing finished pages.
      **Evidence:** `a_resume_after_a_completed_page_does_not_redo_it` (a finished page is not
      recognised again), `cancel_leaves_the_page_pending_and_a_later_run_resumes`.
- [x] `pnpm licenses:check` passes, and the new notices are in the bundle.
      **Evidence:** local `pnpm licenses:check` reports up to date; CI `Third-party licences`
      succeeded.

## Open questions

- [x] Should embedded PDF text beat OCR text? Decided 2026-11-07: no, `ocr` beats `pdf` until
      PDF text has boxes, so the text layer matches its own boxes.
- [x] `tessdata_fast` or `tessdata_best`? Decided 2026-11-09: `fast`. The spike found them equally
      accurate, and `fast` is quicker and a quarter of the size.
- [x] Should OCR start automatically after ingest, or wait for the curator? Decided 2026-11-23:
      automatically after ingest only, because it is offline and cancellable. Opening a book
      does not start a job. See decision 1 of the
      [Phase 4 plan](archive/completed/2026-11-23-m2a-phase4-ocr-job.md).
- [ ] Follow-up, in the same plan as the language manager: bundle 14 languages in the
      installer, so a curator with no internet can OCR them from the start. They are English,
      French, German, Spanish, Italian, Portuguese, Dutch, Latin, Russian, Ancient Greek, Chinese
      (simplified and traditional), Japanese, and Arabic, with the codes `eng`, `fra`, `deu`,
      `spa`, `ita`, `por`, `nld`, `lat`, `rus`, `grc` (Ancient, not modern `ell`), `chi_sim`,
      `chi_tra`, `jpn`, and `ara`. Their `tessdata_fast` files total 37.8 MB, measured
      2026-11-09 (Dutch is the largest at 6.1 MB). The 40 MB line was set on 2026-11-09 as the
      most the languages may add to one installer, and 37.8 MB is under it, so there is one
      installer with all 14, not a light and a full one.
      - The vertical models `jpn_vert`, `chi_sim_vert`, and `chi_tra_vert` add 6.8 MB, which
        would pass the line, so they are not bundled. Vertical Japanese and Chinese pages are a
        known gap until the language manager installs those models.
      - Bundled languages stay read-only in the resource folder, and the manager installs into
        the app's data folder. Tesseract takes one `--tessdata-dir`, so at startup the app links
        or copies the bundled files into the data folder, and every run uses that folder. The
        follow-up plan picks between a link and a copy per platform.
      - A book's language list should stay short, usually one or two, because every extra
        language slows recognition and lets scripts mix in the output. The engine pre-check runs
        its test image once per requested language, with one small image per script, instead of
        one image for all of them.
      - M2b must handle Arabic's right-to-left text in the text layer, search, and highlight,
        and Chinese and Japanese text without spaces, where Tesseract's word boxes are less
        reliable. M2a itself still ships English only. Recheck the total at each tessdata bump; if it
      passes 40 MB, offer a light installer with English only beside the full one.
- [ ] Follow-up: an in-app language manager, as its own small plan after M2a. The app ships a
      pinned list of `tessdata_fast` languages with their URLs and SHA-256 values. Settings
      downloads a chosen language into the app's data folder over HTTPS, or installs a file the
      curator already has, and keeps it only if the hash matches. Each book stores its language
      list. A book whose language is not installed says which language to install instead of
      failing. This is the app's first network feature, limited to that pinned list.
- [ ] Follow-up: test PaddleOCR's mobile models through ONNX (for example RapidOCR) in
      `scripts/ocr_spike.py`, on the 12 spike pages and the calibration set. The question is
      whether it beats Tesseract on the hard pages (display type, small caps, faint captions)
      and on non-Latin scripts, and at what size with ONNX Runtime. Both existing sets are
      English, so they cannot answer the non-Latin question. The follow-up adds validated
      Wikisource pages with their transcriptions for each script it evaluates: Cyrillic, Greek,
      Arabic, Chinese, and Japanese. Results are reported separately for each script. On each
      script, Tesseract runs with that script's own `tessdata_fast` model, never the English
      one: `rus`, `grc`, `ara`, `chi_sim` or `chi_tra`, and `jpn`, with `jpn_vert` and the
      `_vert` Chinese models on vertical pages. Only that comparison decides whether PaddleOCR
      becomes an optional second engine behind `OcrEngine`.
- [ ] Deferred (2026-11-09): EasyOCR. It needs Python and PyTorch, several hundred MB at least,
      which is too large to bundle or to ask curators to install.
- [ ] Follow-up: a help menu in the app that shows the OCR weak-spots section, and later other
      user docs. Recorded in `to_do.md` Icebox.
- [ ] Follow-up: word boxes for embedded PDF text, from pdfium's character boxes. Only needed if
      OCR boxes prove a poor fit for PDF text in M2b.

## Risks

| Risk | Likelihood | Impact | Mitigation |
|---|---|---|---|
| A static, relocatable Tesseract build is hard on one platform | med | high | Phase 1 proves macOS first. ocrs is the fallback behind the same trait. |
| OCR quality on old type is poor | med | med | The spike measures it before any building. M2c's corrections cover the rest. |
| OCR of a long book takes too long | med | low | It runs in the background, resumes, and never blocks reading. |
| A bad page hangs or crashes the engine | low | med | The sidecar has a timeout and is killed. The page is marked `failed` and retried once on the next run. |
| A damaged page file holds curator text | low | high | The job never rewrites a file it cannot validate. |
| The job and a later curator edit race on one page file | low | high | M2a never writes `curator`. Both take the per-book mutex for each read-change-write. |
| Wikisource transcriptions differ from the scan in spelling or layout | med | med | Use validated pages only, normalise long s, ligatures, and hyphenation, and spot-check a sample by eye. |
| Installer size grows | high | low | M2a adds about 11 MB: the 6.8 MB Tesseract binary and 4.1 MB of English data. The 14-language follow-up adds another 33.7 MB, about 45 MB in all. |
| Tesseract writes a large TSV or stderr and stalls on a full pipe | med | med | Output goes to files, never undrained pipes. |
| Sidecar spawning widens the app's attack surface | low | med | Only Rust spawns it, with fixed arguments. The WebView gets no shell access. |
