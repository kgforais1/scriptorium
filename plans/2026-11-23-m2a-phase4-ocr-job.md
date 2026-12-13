# Plan: M2a Phase 4, the OCR job, commands, and UI

Last reviewed: 2026-12-12
Status: in-progress

This is the implementation plan for Phase 4 of
[`2026-11-07-m2a-ocr-pipeline.md`](2026-11-07-m2a-ocr-pipeline.md). The parent plan's "The OCR
job", "Engine interface" (engine input and memory budget), "Storage", "UI", "Word confidence",
and "Errors" sections hold the design. This plan fixes the order of work, the details those
sections leave open, and the checks for each chunk. Where the two disagree, this plan wins for
Phase 4, and the parent plan is corrected in the same PR.

## Goal

A book is OCRed in the background after ingest. The job runs every page through the bundled
Tesseract, writes the `ocr` layer of each page file, and keeps `ocr/index.json` current. The
reader shows progress and offers Stop, Resume, and "Recognise text again". A cancelled or crashed
run resumes without redoing finished pages. The word-confidence threshold M2c needs is measured
on a calibration set and recorded in `docs/ocr.md`. Showing the text is M2b, not this phase.

## Starting point

Chunk 1 replaced the `OcrUnavailable` struct and `lock_ingest_dir` (#100). Chunk 2 added the
engine-input step (#101). The list below is the state this plan started from. Chunk 3 consumes
`prepare`, `RunDir`, `sweep_stale`, and the store functions as they are on main, not the older
names in that list.

Phases 2 and 3 left these pieces, which this phase consumes:

- `src-tauri/src/ocr/engine.rs`: `OcrEngine`, `PageOcr`, `OcrError`, `normalise`.
- `src-tauri/src/ocr/fake.rs`: `FakeEngine`, test only. It returns one fixed result at once.
- `src-tauri/src/ocr/store.rs`: `read_page`, `OcrLayer::new` and `is_current`, `write_ocr_layer`,
  `read_index`, `write_index`, `read_forced`, and `rebuild_index`.
- `src-tauri/src/ocr/tesseract.rs`: `TesseractEngine::locate` and its `OcrEngine` impl. The
  empty-`langs` refusal is already tested (`no_language_is_refused_before_spawning`).
- `src-tauri/src/ocr/mod.rs`: a minimal `OcrUnavailable` struct, marked for replacement here.
- `src-tauri/src/library/load.rs`: `load_book`, which confines page paths (A12) and checks each
  display image's size and SHA-256 (A10).
- `src-tauri/src/library/sweep.rs`: `lock_ingest_dir` and `INGEST_LOCK`.
- `src-tauri/src/ingest/decode.rs`: `JP2_MAX_PIXELS`, inside the private `mod decode`. The
  colour type comes from `image::ImageReader`, so `header_info` is not needed.
- `src-tauri/src/commands/`: `create_and_open` (the ingest path), `throttle::EmitThrottle`,
  `session::canonical_key`, `view.rs` (which simplifies roots with `dunce`), and the `RunEvent`
  hook in `lib.rs`.
- Frontend: `src/lib/api.ts` (the `ingest-progress` listener pattern), `src/lib/errors.ts`, and
  `src/features/reader/ReaderHeader.tsx`, which holds the page indicator.

`src-tauri/src/lib.rs` declares `mod ocr;` privately, so a binary target cannot reach it.

## Decisions this plan adds

1. **OCR starts on its own after ingest, and only then.** This settles the parent's open
   question. OCR is offline and cancellable, so it starts as soon as `create_and_open` succeeds.
   Opening an existing book does not start a job. If it has unfinished pages, the reader shows
   Resume. A book OCRed by an older engine therefore waits for the curator, so an app update
   does not start work in every book a curator opens.
2. **JPEGs decode through `jpeg-decoder`.** The app decodes JPEG with `zune-jpeg`, through
   `image`, and `zune-jpeg` has no DCT scaling: its `set_max_width` is a limit, not a scale. It
   also holds two full-size buffers while it converts, so a 16 MP page peaked at 144 MB against
   the 112 MB small-page budget. So Chunk 2 adds `jpeg-decoder` 0.3 as a direct dependency and
   decodes every JPEG with it, at 1/1 within the PDF caps and at a reduced `Decoder::scale`
   above them. Display images are already 8-bit sRGB and orientation-applied, because ingest
   re-encodes CMYK, deep, non-sRGB, and rotated JPEGs. So the checks that matter are a large
   baseline JPEG and a large progressive JPEG, with both output dimensions within the caps, plus
   `cargo about` and `cargo audit`. If a check fails, the fallback treats a large JPEG like a
   PNG: a whole decode under the 200 MB rule, which refuses any 8-bit RGB JPEG above about 66 MP.
3. **Error kinds.** `BookError` gains `OcrUnavailable { reason }` and `OcrStorage { path, error }`,
   where `error` is the OS error's text as a `String`, because `BookError` derives `Clone` and
   `Eq` and `std::io::Error` is neither. Both get a `CommandError` mapping in
   `library/command_error.rs` (its variant-count test goes from 13 to 15) and their messages in `src/lib/errors.ts`. The `OcrUnavailable` struct in
   `ocr/mod.rs` is removed, and `TesseractEngine::locate` returns the new kind. A write failure in
   `store.rs` becomes `OcrStorage`. A schema violation stays `InvalidPackage`, because it is a
   bug, not a disk problem. There is no `OcrAlreadyRunning` kind: `run_ocr` returns the running
   job's state.
4. **The pool is plain threads.** The app has no async runtime in its core and no `rayon`. The
   job registry, `OcrJobs`, owns a fixed set of `std::thread` workers, sized to half of
   `std::thread::available_parallelism`, at least 1 and at most 4. Workers take pages from the
   running books in turn, one page per book per turn. `OcrJobs` is Tauri-managed state beside the
   existing `Session`. It is built with an engine factory and the resource paths as arguments,
   never from environment variables, so tests inject both without touching the shared process
   environment.
5. **Lock order.** There are two kinds of lock: the registry lock, which guards the in-memory
   job states and `seq` counters, and one mutex per book. That mutex is held for a page file's
   read-change-write, for an index or `forced.json` write, and for the no-job status rebuild.
   It is never held across recognition or a decode. Code may take a per-book mutex and then the
   registry lock, never the reverse. Events are built under the registry lock and emitted after
   it is released.
6. **One lock helper and safe temp names.** `sweep.rs`'s `lock_ingest_dir` becomes
   `lock_dir(dir, name)`, which opens the lock file or creates it, as today. The constants are
   `INGEST_LOCK` (`.ingest.lock`), `JOB_LOCK` (`.job.lock`, inside `ocr/`), and `RUN_LOCK`
   (`.ocr.lock`, in each temp run directory). The actual `ocr/.job.lock` file stays on disk
   between runs, so it must never be opened with `create_new`. The repo has no random-number crate, so temp names follow
   `library/create.rs`: the process id and the clock's nanoseconds. A run directory is made with
   `create_dir`, which fails if the name exists, and a clash retries with a new directory name.
   Only the fresh run directory's lock is opened with `create_new`, because nothing can exist
   there yet. The forced `runId` uses the same source.
7. **One deadline per page, and cancel reaches the input step.** A page's deadline is 120 seconds
   from when a worker takes it. It covers both the input step and recognition. The input step takes
   the stop flag and the deadline, and checks them before decoding, after decoding, and after
   resizing. A single decode call cannot be interrupted, so Stop can wait for the one decode in
   flight. The largest allowed decode is a 200 MB buffer, so Chunk 2 measures that wait and the
   test bounds it. The parent's "within about 100 ms" holds for recognition, and is corrected to
   say so.
8. **Temp files are deleted per page.** Each page's input PNG, TSV, and stderr file are deleted
   when the page ends, whether it succeeded, failed, or was cancelled. The run directory therefore
   holds at most one page's files per worker. A PNG at the 12 MP cap is under 48 MB, so a full pool
   of 4 needs under 200 MB of temp space at once.
9. **Events.** `ocr-progress` is `{ root, seq, done, failed, total }`, throttled with
   `EmitThrottle` at 250 ms, which gives the parent's 4 a second. The job passes `done + failed` as
   the throttle's count, so the last tick is always sent even when a page failed. `ocr-state` is
   `{ root, seq, state, reason }`, never throttled. `reason` is set only for `unavailable`, so a
   job started after ingest can still tell the reader why OCR is unavailable. The `ocr_status`
   snapshot carries the same `reason`. Events for one book are queued under the registry lock
   and sent in `seq` order after that lock is released, so a progress event cannot overtake
   `running`. The reader still applies only a higher `seq`; state and progress are not ordered
   separately. Both carry the root
   as `BookView.root` does, simplified with `dunce`, so the reader can compare them on Windows.
10. **Status lives in the reader header.** `ReaderStatus` is a full-page overlay for loading,
    empty, and error states, and returns nothing otherwise. OCR progress and "Text ready" are shown
    in `ReaderHeader`, beside its page indicator (`reader__indicator`) and the Text button, so they
    never cover the page.
11. **The pre-check image is bundled.** `tests/fixtures/ocr/smoke.png` (4 KB, one known line) is
    copied to `src-tauri/resources/ocr-check.png`. `bundle.resources` maps
    `"resources/ocr-check.png"` to `"ocr-check.png"`, beside `tessdata/`. `locate` already takes
    `resource_dir`. The check image is `resource_dir.join("ocr-check.png")` when that argument is
    set, and `CARGO_MANIFEST_DIR/resources/ocr-check.png` in debug builds when it is `None` or the
    bundled copy is missing. Passing the manifest directory itself does not find the file: that
    join would look for `src-tauri/ocr-check.png`. Real-engine tests pass `None` and use the
    fallback. They do not set `SCRIPTORIUM_TESSERACT`. `recognize` writes its TSV and stderr
    beside the image, so the pre-check copies the image into a per-page `RunDir` first and does
    not write into the bundle. The method returns `Result<(), BookError>`, because `OcrError` has
    no unavailable kind. The pre-check requires the known words in the output, so a truncated
    `eng.traineddata` fails it.
12. **Dead code between chunks.** Chunks 1 to 4 add code whose production caller lands in
    Chunk 5. CI runs clippy with `-D warnings` twice: on the library target (`ci.yml:241-242`)
    and with `--all-targets` (`ci.yml:457-458`). Both compile the library without `cfg(test)`, so
    test uses do not count in either. So each new module is declared with `#[allow(dead_code)]` and a comment naming the chunk
    that consumes it, as `ocr/mod.rs` does today. Chunk 5 removes every one of them, and both
    clippy runs prove nothing is left unused.
13. **`ocr_page` reaches the OCR code through a gated module.** `src-tauri/Cargo.toml` gains an
    empty `dev-tools` feature. `lib.rs` gains `#[cfg(feature = "dev-tools")] pub mod ocr_dev`,
    which exposes one function that runs an image through the input step and the Tesseract
    engine. `src-tauri/src/bin/ocr_page.rs` has `required-features = ["dev-tools"]`, so release
    builds never contain it. `ocr_spike.py` runs `cargo run --manifest-path src-tauri/Cargo.toml
    --features dev-tools --bin ocr_page`.
14. **The calibration image archive is a manual release.** The script packs the pages, and the
    archive is published as `ocr-calibration-v1` with `gh release create`, by hand. Creating a
    public release needs the user's approval, so Chunk 7 asks before publishing it.

## Chunks

Each chunk is one PR, reviewed and merged before the next starts.

### Chunk 1: errors, locks, and the temp run directory

Merged in #100.

- [x] Add `OcrUnavailable` and `OcrStorage` (decision 3).
- [x] Generalise the lock helper (decision 6).
- [x] Add `ocr/run_dir.rs`: a `RunDir` guard that creates `scriptorium-ocr-run-<pid>-<nanos>` under
  `std::env::temp_dir()`, holds its `.ocr.lock`, and removes the directory on drop.
- [x] Add the temp sweep: top level only, the `scriptorium-ocr-run-` prefix only, no symlinks, older
  than 1 hour, and only when the lock can be taken. `commands::setup` calls it at startup.
- [x] Tests: a stale and a live directory, a directory without the prefix, a symlink with the prefix,
  and a name clash on create.
- [x] Checks: `cargo test`, clippy on the library and all targets, and the existing ingest lock tests
  unchanged.

### Chunk 2: the engine-input step

Merged in #101.

- [x] Change `JP2_MAX_PIXELS` in `ingest/decode.rs` from `pub(super)` to `pub(crate)`, and
  re-export it from `ingest/mod.rs` as `pub(crate) use decode::JP2_MAX_PIXELS as
  MAX_PAGE_PIXELS`, so the input step reuses ingest's 150 MP limit while `decode` stays private.
  The re-export lands here, with its first consumer, because an unused `pub(crate) use` fails
  clippy's `unused_imports`.
- [x] Add `ocr/input.rs`. It reads the size and colour type with `image::ImageReader`, without
  decoding pixels. Bytes per pixel come from the colour type. It refuses a page over 150 MP, and a
  whole decode whose buffer would pass 200 MB. A progressive JPEG is included: its coefficient
  buffer is the full frame, two bytes a sample a component, and scaling does not shrink it. A
  buffer of exactly 200 MB is allowed. A JPEG whose buffers would pass the 264 MB large-page
  budget together is refused as well, and that budget is not raised. The sum is the coefficient
  buffer plus the scaled sample planes, and for colour the interleaved output too, because those
  are live at once. Greyscale reuses its plane. Exactly 264 MB is allowed. Every JPEG goes through `jpeg-decoder` (decision
  2): at 1/1 within the caps, and at the smallest DCT scale at or above the caps beyond them. It
  resizes to the caps in one pass, never upscales, and streams the RGBA rows as a PNG into the
  run directory, so it holds no second full RGBA copy. It takes the stop flag and the deadline
  (decision 7).
- [x] Add the large-page permit: one slot shared by all books. A page is small only when its
  decode buffer, from the header's size and bytes per pixel, is at most 48 MB. Every other page
  needs the permit. So a 12 MP RGBA16 page, which decodes to 96 MB, is a large page even though
  it is within the size caps. The permit guard is held by the page and dropped on every exit,
  including an error or cancel.
- [x] Add the counting allocator as a `#[cfg(test)] #[global_allocator]` in `lib.rs`, so it
  exists only in the unit-test binary, which can reach the private `ocr::input`. It counts
  allocations made by a thread that has armed it. It also counts allocations and frees on a
  `jpeg-decoder` worker thread when exactly one meter is armed: those threads are named
  `worker thread for component N` and they allocate each component's sample plane. The meter
  matches the operating-system name (Linux keeps only `worker thread f`) rather than
  `thread::current`, which panics once a worker's thread-locals are gone. Any other
  thread is ignored, so tests running in parallel do not count. Each budget test arms its own
  thread after building its fixture, and the budget tests share one mutex, so they run one at
  a time.
- [x] Tests on generated images: a 16 MP and a 100 MP JPEG, both baseline and progressive, a
  16 MP PNG, a WebP page, a 60 MP RGBA PNG (240 MB, refused), a 60 MP RGB8 PNG (180 MB, accepted
  under the large-page permit), a 50 MP 16-bit RGBA PNG (400 MB, refused), a 20 MP 16-bit RGBA
  PNG (160 MB, accepted), and a header claiming 200 MP. Each output is within the caps in both
  dimensions, and each peak is within its budget. Refused pages need only a valid header, so
  their fixtures are written header-first with a short body and never hold a full pixel buffer.
  The large accepted fixtures, the 100 MP greyscale JPEGs and the 60 MP RGB8 PNG, are generated
  once per test run into a temp folder, one at a time under the budget tests' mutex. The 100 MP
  JPEGs are greyscale, so building them needs 100 MB, not 300 MB. CI runners have 7 GB, so this
  fits. Each refusal happens before any decode. A baseline 16 MP JPEG fits the 112 MB small
  budget. A progressive RGB page also keeps two bytes of coefficients per sample per component,
  so a 16 MP progressive page (96 MB of coefficients, about 192 MB with its planes and output) takes the large-page
  permit and stays inside the 264 MB budget. A 13.44 MP progressive RGB page over the caps is
  decoded at 1/1, and its measured peak includes the coefficient buffer and stays inside 264 MB.
  A 25 MP progressive RGB header and a 44.7 MP baseline RGB header are refused on that sum
  before any pixels are decoded. A helper reads the chosen scale without decoding
  pixels and asserts 1/1 for 16 MP and 1/2
  (5000x5000) for 100 MP. Both 100 MP peaks fit the 264 MB large budget, and the baseline peak
  stays under a full-size 100 MB plane, so a decode that skipped the scale fails. The two-book
  permit test checks one holder at a time and a combined peak within 600 MB. A cancel during a
  100 MP decode returns within the measured bound.
- [x] Add `jpeg-decoder` 0.3 without default features (its rayon backend decodes buffers in
  parallel and would break the page budget) and the test-only `jpeg-encoder` 0.7 for progressive
  fixtures. Run `pnpm licenses:gen` and commit `THIRD_PARTY_LICENSES.generated.md`. Then `pnpm
  licenses:check` and `cargo audit` must pass.

### Chunk 3: the job core

This chunk does not add commands, the start after ingest, `RunEvent::Exit`, or `try_lock_dir`.
Those are chunks 5 and 4. `OcrJobs` is built in tests. `ocr/mod.rs` declares `job` and `status`
with `#[allow(dead_code)]` and a comment that chunk 5 is the caller (decision 12).

- Add `ocr/job.rs` and `ocr/status.rs`. The registry owns the pool and one mutex per book, keyed
  by `canonical_key` (decisions 4 and 5). The production pool is half of
  `available_parallelism`, at least 1 and at most 4. Tests pass an explicit size, so the two-book
  test does not depend on the machine. Workers take turns, one page per book per turn. Cancelling
  one book does not stop another. The job does not take `ocr/.job.lock`. Chunk 4 adds
  `try_lock_dir` before the rebuild. In this process the per-book mutex is the write lock.
- A run opens the book with `load_book`. That error is returned unchanged, so a checksum mismatch
  or a permission error keeps its own kind. Only a missing, non-file, symlink, oversized,
  non-UTF-8, or schema-invalid `meta.json` is `InvalidPackage`. A permission error on that file
  stays `PermissionDenied`. Each page's `imageSha256` comes from that checked meta. The run id is
  the process id and the clock's nanoseconds, the same source as decision 6. The job passes
  `[Lang("eng")]` only. Tests start a run with `OcrJobs::start(root)`; chunk 4 changes every call
  to `start(root, false)`.
- Before any page, the job calls `sweep_stale` on the temp directory with `RUN_ORPHAN_AGE`, then
  the pre-check, then creates `ocr/` with `create_dir` when it is missing. An existing directory
  is success. Any other failure, including a file already at that path, is `OcrStorage`. Ingest
  creates `ocr/` only inside a new package, so this is not the same call. Chunk 4 moves this
  creation and the job lock into `start`, so setup begins with the sweep and pre-check; the
  status's `Absent` path never creates anything. The pre-check is a
  method on `OcrEngine` and returns `Result<(), BookError>` (decision 11). `FakeEngine` succeeds.
  This chunk copies `tests/fixtures/ocr/smoke.png` to `src-tauri/resources/ocr-check.png` and maps
  `"resources/ocr-check.png"` to `"ocr-check.png"` in `bundle.resources`. `TesseractEngine`
  resolves that file from `locate`'s `resource_dir` (`resource_dir.join("ocr-check.png")`) and, in
  debug builds, from `CARGO_MANIFEST_DIR/resources/ocr-check.png` when the argument is `None` or
  the copy is missing. The real-engine tests pass `None` and use that fallback. It copies the
  image into a per-page `RunDir` and recognises the copy, because `recognize` writes its TSV and
  stderr beside the image and the bundle directory is not writable. A run-directory or image-copy
  I/O failure is `OcrStorage`; an engine or recognition failure is `OcrUnavailable`. No page is
  attempted, and none is marked `failed`.
- The job then calls `rebuild_index`. That function already applies the skip and the forced-run
  exception in `rebuild_entry`, so this chunk does not add a second `is_current` check. It writes
  the rebuilt index atomically before the first page, the first of the once-a-second writes, then
  runs `pending` pages in order, then retries the pages that were `failed` when the run started,
  once each. A page that fails during this run is not retried until the next run. A recorded
  failure whose `afterRunId` still matches the layer stays `failed` through the rebuild, so the
  retry pass runs it even though the older layer is current. A planted valid `forced.json` still
  makes a current page `pending` through `rebuild_index`, so the job re-runs it as an ordinary
  `pending` page and leaves it `pending` again, because this chunk does not adopt or delete the
  file. Writing, adopting, and deleting a valid `forced.json` is chunk 4. `rebuild_index` must
  also stop deleting an invalid `forced.json`: `read_forced` removes it today, and the no-job
  `book_status` calls `rebuild_index` without `ocr/.job.lock`. Make `read_forced` report an
  invalid file without removing it (for example, `None` plus an `invalid` flag); the status query
  ignores the flag. In chunk 3, rename or update
  `an_invalid_forced_file_is_deleted_and_the_run_is_not_forced` to assert the rebuild treats the
  run as unforced and leaves the file present, and update
  `forced_files_follow_the_schemas_run_id_rule` to assert the invalid index-shaped marker also
  remains. Add a no-job `book_status` test that the file survives the query. In chunk 4, after
  taking `ocr/.job.lock`, the job deletes and logs an invalid marker before rebuilding; add that
  deletion test there. The store tests cover the rebuild rule.
- Each page attempt creates its own `RunDir`, calls `prepare` in it with the stop flag and the
  page deadline (decision 7), then `recognize`, then `OcrLayer::new` and `write_ocr_layer` under
  the per-book mutex. The large-page permit stays inside `prepare`. The job does not add another.
  The attempt drops that `RunDir` when it returns, including cancel and failure, so the PNG is
  removed even when `prepare` returns an error after writing it and does not hand the path back.
  `TempFiles::drop` already removes the TSV and stderr. One directory is not shared across pages.
  `run_dir.rs` currently describes one directory for a whole run, and leaving every PNG until the
  run ends would hold more than decision 8's 200 MB. The module comment is updated to one
  directory per page attempt. Today `OcrWrite::Written` carries nothing. This chunk changes it to
  carry the merged page, and a refusal stays `OcrWrite::Refused`. Update the `OcrWrite::Written`
  assertion in `ocr_over_pdf_and_curator_layers_keeps_both` to compare the merged page. Under the
  per-book mutex, the
  job reads the page before the write and computes its old `published_text`. After
  `write_ocr_layer` returns the merged page, it computes the new one and adjusts
  `summary.withText` by the difference, using the same non-empty trim as `rebuild_index`. An
  empty `ocr` layer that shadows a `pdf` layer decrements `withText`. A page that keeps or lacks
  non-empty published text leaves the count unchanged. After a successful write the snapshot
  entry is what
  `rebuild_entry` would produce for the new layer: `Done` only when the layer is current and any
  forced id is absent or equal to the new run id.
- A cancel from `prepare` or `recognize` leaves the page `pending`, unless this attempt was the
  retry of a page that was `failed` at the start, which stays `failed` with its recorded
  `afterRunId`. A timeout, an engine failure, an input `Failed` (including "too large", and a
  PNG write that fails inside the run directory), or `OcrWrite::Refused` marks that page
  `failed` with a short error, and the job continues. Those are page failures, not
  `unavailable`. Before it records the failure, under the per-book mutex, the job reads the
  layer already on disk and stores that layer's `runId` as `afterRunId`. A `Pending` entry does
  not carry one. `None` is only for a page with no layer. An `Err` from a page or index write,
  including `OcrStorage`, stops the job. The state becomes `unavailable`, and the reason is the error text
  (`OcrStorage` for a disk error). A page that was not written is still `pending` on the next
  rebuild.
- The index is written at most once a second, including the rebuilt index before the first page.
  A page failure writes it at once, outside the throttle, and it is written once more on every
  exit (finished, cancelled, or error) before the registry drops the in-flight page list.
  A terminal record stays: the state, `seq`, `reason`, and the final counts. `seq` is not dropped.
  `unavailable` stays until the next `start` replaces it. So `book_status` never pairs the last
  `seq` with an older index, and a query after an `unavailable` job still returns that reason.
- `OcrJobs` takes an event sink as well as the engine factory and the resource paths. Chunk 5
  connects that sink to `app.emit`. This chunk's tests record it. There is no `AppHandle` here.
  `commands::session` and `commands::throttle` become `pub(crate)`, so the job can use
  `canonical_key` and `EmitThrottle`. Both are private today. Events follow decision 9. `seq` is
  one counter per book, starts at 0, and is not stored on disk. This chunk emits `running`,
  `cancelling`, `finished`, and `unavailable`. It does not emit `idle` or `busy`: those are
  query-derived states, and `busy` is the other instance's lock in chunk 4. Events are built
  under the registry lock and sent after it is released, in `seq` order, by one sender per book (decision
  9). The sender keeps `seq` order, and a `book_status` read reports the state its `seq` belongs
  to, so the reader cannot drop `running` and stay idle with no Stop while OCR runs. Code may
  hold the per-book mutex and then the registry lock, never the reverse.
- Cancel sets the stop flag and the state to `cancelling`. The "within a second" test uses the
  scripted fake, which waits until the stop flag is set. It does not use a real decode. A decode
  already inside `prepare` cannot be interrupted. That wait is the bound chunk 2 measured.
- `book_status(root, jobs)` is what `ocr_status` will call in chunk 5. While a job runs, or while
  `unavailable` is still held, it returns the registry snapshot, including `reason`, and does not
  parse page files. Otherwise it calls `load_book(root)` first and propagates its error unchanged;
  it uses `load_book`'s validated `meta` and canonical root for `rebuild_index`. It then holds the
  per-book mutex across `rebuild_index` and, while holding it, reads the state and `seq` under the
  registry lock, and returns that snapshot instead if a job now exists or `unavailable` is held,
  then releases both. The mutex does not cover `load_book`. A completion writes
  the page, and any index write it triggers, under that mutex before it bumps `seq`, so any
  completion included in the returned `seq` is in the returned counts. `rebuild_index` reads
  `index.json` for `skipped` and failures, re-reads the page files, and leaves an invalid
  `forced.json` in place. The engine id comes from the factory. If that locate fails, the state
  is `unavailable` with the locate error, and pages are not promoted for
  an engine mismatch. When locate succeeds, apply `rebuild_entry`'s first-match rules: an old
  `skipped` entry stays `skipped`; an invalid page file is `failed`; an old failure whose
  `afterRunId` matches the on-disk layer, including no layer and no recorded id, stays `failed`;
  otherwise a current `ocr` layer is `done` unless a valid forced id differs, and every other
  page, including a missing file with no carried failure, is `pending`. A missing or v0 index is
  rebuilt by the same rules from the page files. The query does not write the index or
  delete `forced.json`. This corrects the parent's `ocr_status` and "Books with no v1 index"
  paragraphs. When that re-check
  still sees no job and no held `unavailable`, the state is `finished` when `pending` is 0,
  including a book whose only unfinished pages are `failed`, and `idle` when any page is
  `pending`. `seq` is the last value this process issued for the book, or 0.
- `FakeEngine` is a public struct with no constructor. `ocr/tests.rs` and `fake.rs`'s own test
  build it with struct literals. Add `FakeEngine::new(id, result)` and convert both literals to
  it, then add the script fields with defaults: a result per page index, an optional wait until
  the stop flag is set, a log of calls, and a pre-check result that defaults to success. The
  one-result constructor keeps the store tests working.
- Tests on the scripted fake, except where named: resume after cancel; cancel within a second
  with a page in flight; a cancelled retry stays `failed`; a failure is not retried in the same
  run and is retried once in the next; a second request joins the running job; two books share
  the pool and never exceed its size; progress is throttled and the last tick is sent after a
  failure; a progress event sent before the index flush is what `book_status` returns, with that
  `seq`; a page that finishes inside the one-second window is on disk when the in-flight list
  drops; a failed page whose layer is still current is retried on the next run; a "too large"
  input is a page failure, not `unavailable`; on Unix, a read-only `ocr/` folder mid-run stops
  the job with `OcrStorage` and no later page is written. That test is `#[cfg(unix)]`: a
  read-only directory does not block creates on Windows. A reader that queries after an
  `unavailable` job ended gets that state and its reason. With no job, `book_status` reports
  `finished` when nothing is `pending`, `idle` when something is, and `unavailable` with the
  locate error when the factory cannot find the engine. The page list is `rebuild_index`'s. The
  store tests already cover a different engine, a changed checksum, a missing page file, a
  planted `forced.json`, and a missing or v0 index. One `book_status` test plants `forced.json`
  only to show that a current page comes back `pending` and the state is `idle`.
- A fake whose pre-check returns `OcrUnavailable` proves the job attempts no page. This chunk
  adds the missing-binary, non-executable-binary, and missing or truncated `eng.traineddata`
  tests in `tesseract/tests.rs`. They do not exist yet. It also adds the `#[cfg(test)]
  pub(crate)` constructor they use. The tests do not call `set_var`. `cargo test` runs in one
  process, and `SCRIPTORIUM_TESSERACT` would race every other `locate`. The check-image field
  changes `TesseractEngine`, so convert the struct literals in
  `id_matches_the_fetch_script_and_the_trait`, `stand_in_engine`, and `tesseract/integration.rs`.
- The kill path is already tested. `cancel_stops_the_child_within_two_seconds` and
  `a_passed_deadline_returns_timeout` drive the sleeping stand-in through `wait`. This chunk
  does not add another.
- Keep each function at or under the complexity limit of 15. If `job.rs` would pass 600 lines,
  split the pool or the page loop out. Do not raise the limit. Checks: `cargo test --locked
  --lib`, clippy on `--lib --tests` and `--all-targets` with `-D warnings`, and a local Sonar
  scan before every commit and push. The developer changelog notes the job. There is no version
  bump, because the job is not user-facing until chunk 5.

### Chunk 4: forced runs and the cross-instance lock

Chunk 3 created `ocr/` in setup. This chunk moves that creation and the job-lock acquisition into
`start`, because the lock result decides what `start` returns synchronously. Setup keeps the
stale sweep, engine pre-check, rebuild, and first index write. Commands, start-after-ingest, the
exit hook, and the reader UI stay in chunk 5.

- **Lock helper.** Change `JOB_LOCK` in `library/sweep.rs` to `.job.lock`, and add
  `try_lock_dir` beside `lock_dir`:

  ```rust
  pub(crate) enum TryLock {
      Acquired(File),
      Held,
      Absent,
  }
  pub(crate) fn try_lock_dir(dir: &Path, name: &str) -> Result<TryLock, BookError>;
  ```

  Open `dir.join(name)` with `OpenOptions::new().read(true).write(true).create(true)`, never
  with truncation, then call `try_lock`. Open errors `NotFound` and `NotADirectory` are `Absent`,
  which creates neither the directory nor the file. `TryLockError::WouldBlock` is `Held`;
  `TryLockError::Error` goes through the existing `io_error`. With an existing directory, a
  missing lock file is created. Update the `JOB_LOCK` comment.

  Unit tests cover a missing directory that is still missing afterwards, a directory with no
  lock file (acquired, file created), a second separately opened handle while the first holds the
  lock, and a non-directory path. Same-process `Held` is best effort; the normative cross-process
  case is the child test below, and correctness relies on the registry re-checks.

- **`start(root, force)`.** Every chunk 3 call site and test changes to `start(root, false)`. A
  non-forced start keeps chunk 3's behavior except that it adopts a valid marker (below). A fresh
  start:

  1. canonicalizes and joins a local running/cancelling job before loading anything;
  2. otherwise calls `load_book` and takes the book's per-book mutex;
  3. re-checks the registry for a running/cancelling job while holding that mutex, so a second
     same-process start joins instead of probing the lock;
  4. calls `ensure_ocr_dir` and `try_lock_dir(&root.join("ocr"), JOB_LOCK)` while holding it.

  - `Held`: return a `busy` snapshot with `jobs.seq(key)` captured before the probe. No
    `ActiveJob` is registered (the per-book mutex may have created an idle `Book` entry),
    nothing is written, and a forced request writes no marker.
  - `Absent`: `ocr/` disappeared or is not a directory after `ensure_ocr_dir`; return
    `OcrStorage` for `ocr/`.
  - `Acquired(file)`: read the marker, adopt/delete it as below, then insert the `ActiveJob`
    holding the file and release the per-book mutex before the worker's setup.

  All work before `ActiveJob` insertion (`load_book`, `ensure_ocr_dir`, lock, marker
  read/write/delete) returns its `BookError` directly, drops any acquired file, and emits no
  event. Setup failures after registration stay asynchronous `unavailable` as in chunk 3. Add to
  chunk 3's setup bullet: chunk 4 moves `ensure_ocr_dir` and the job lock into `start`.

- **Lock lifetime.** `ActiveJob` owns `lock: Option<File>`. `cancel` keeps it. The terminal
  transition in `finish` (finished or cancelled) and in `unavailable` queues any final progress
  tick while the job still exists, writes the final index, performs any permitted marker
  deletion, then clears `book.job` while recording the terminal state, and queues the terminal
  event in the same registry critical section; dropping the `ActiveJob` releases the file. A terminal `unavailable` record keeps its state, reason,
  counts, and `seq`, but holds no lock. `Drop for OcrJobs` does not clear jobs or explicitly
  release their files: it requests shutdown, joins only when no worker is live, and otherwise
  detaches the handles for process teardown.

- **Busy is query-derived.** `book_status` first returns a live running/cancelling/unavailable
  snapshot. Otherwise it captures the current `seq`, takes the per-book mutex, re-checks the
  registry (a local start may have registered), and calls `try_lock_dir`:
  - `Held`: re-check the registry once more; a local job wins. Only a still-empty registry is
    `busy`: `state: Busy`, `reason: None`, `root` canonical, `pages` empty,
    `summary: Summary::default()`, and the captured `seq`. No event, no `seq` bump, no state
    stored.
  - `Absent`: no holder. Release the mutex, `load_book`, re-take the mutex, re-check, and do the
    no-job rebuild; create and delete nothing.
  - `Acquired(file)`: drop the file at once, release the mutex, then `load_book`, re-take the
    mutex, re-check, and rebuild as today.
  - A permission error with no `ocr/.job.lock` entry (a read-only package that never had a
    lock) falls through to the read-only rebuild. An existing lock that cannot be probed, and
    every non-permission probe error, propagate; `start` still returns the error.

  `book_status` never calls `load_book` on the `Held` path.

- **Forced marker.** `write_forced(book, run_id)` builds `{ "runId": … }`, validates it through
  the v1 writer, and writes atomically. `delete_forced(book)` removes `ocr/forced.json`, maps
  `NotFound` to success, and maps other I/O failures to `OcrStorage`; it validates nothing. At a
  fresh start, while holding the job lock, read the marker: adopt a valid one for a non-forced
  resume, and delete and log an invalid one before rebuild. A read or deletion failure aborts
  the start before any page.

- **Starting with force.** A fresh forced start writes the new marker under the per-book mutex,
  uses that id as `job.run_id`, and registers only after the write succeeds; `rebuild_index` must
  see it before the first page. A forced request while a local job runs takes the per-book mutex,
  re-checks the state, and if the job is no longer active releases the mutex and retries as a
  fresh forced start. While running it writes the new marker, then under the registry lock sets
  the job's current/forced id, clears the attempted set, changes each non-skipped `Done` entry
  whose layer predates the new id to `Pending` (leaving `Failed`, `Pending`, `Skipped`, and
  `withText` unchanged), queues a forced progress tick when the published counts change, and
  returns that snapshot. A forced request while `cancelling` is rejected and changes nothing (no
  marker, no reopened pages); the Text menu disables Recognise text again until the cancel
  finishes. A forced run that is cancelled after acceptance keeps its marker for the next start. `finish` and `unavailable` hold the per-book mutex through the final marker
  re-check, final index write, permitted deletion, and terminal registry transition, so a forced
  request cannot slip in after completion's deletion without a new `ActiveJob`.

- **Setup publication.** Setup takes the per-book mutex before `rebuild_index` and holds it
  through the first index write and the registry publication of `book.pages`, `pending`, and
  `retries`. It re-reads/adopts the marker under that same guard before building the queues, so a
  forced upgrade happens wholly before or after setup publication and cannot be overwritten. A
  setup failure transitions to `unavailable` without releasing and reacquiring the mutex.

- **Attempts and passes.** `ActiveJob` carries its current `run_id`, `forced_id: Option<String>`,
  the set of pages attempted under it, and the lock file. `ActivePage` records the marker id
  captured when the attempt began. A resumed run seeds the attempted set from `done` entries
  whose layer already carries the marker id, so a crash or cancel never redoes finished pages.
  - Before a successful page write, under the same per-book guard, re-read the marker. If it
    names a different id, adopt it, rebuild the `OcrLayer` with that `run_id`, and clear the
    attempted set. Charge the attempt to the id used for the write.
  - Charge a failure only to the id captured when that attempt began; a failure from an older
    attempt must not satisfy a newer forced request. Record attempted pages in the same per-book
    critical section as the page or failure index update.
  - When the pending and retry queues are empty and the state is still `running`, the finish path
    re-reads the marker under the per-book mutex. This completion pass runs only while a valid
    marker is active. With no marker, it writes the final index and finishes; it never queues a
    current `Done` page. Deleting an invalid marker clears `forced_id`.
  - In forced mode, a different id adopts it, marks every non-skipped page not already on that id
    `Pending` (`Failed` entries stay `Failed` and go to `retries`), and returns to `Pages`. With
    the same id, it enqueues each non-skipped page not attempted exactly once: `Failed` entries
    go to `retries`, all others to the pending queue. Newly queued pages whose layers do not
    carry the current id are marked `Pending`, and a progress tick is queued if the published
    counts change. Once every non-skipped page is attempted, it writes the final index and only
    then deletes the marker. A deletion failure becomes `unavailable` and leaves the marker
    intact.
  - `skipped` pages are never queued or attempted and do not prevent deletion. A `cancelling`
    job keeps the marker for the next start, and `unavailable` also keeps it.
  - An invalid marker found after setup is deleted and logged under the per-book mutex and the
    page is treated as unforced; a deletion failure becomes `unavailable`.

- **Tests.** Mechanically converting call sites to `start(root, false)` does not leave every
  chunk 3 test unchanged. Replace `a_valid_forced_marker_leaves_the_new_layer_pending` with
  forced-resume semantics: the non-forced start adopts `f1`, writes the page with run id `f1`,
  reports `Done`, deletes the marker, and a later status query reports `Finished`. Add a
  non-forced, all-current book test for zero recognition calls, and keep `start(root, false)` for
  the unaffected tests. A forced run redoes a fresh page and keeps a `skipped` one; a forced
  request during a run adopts the new id and makes one more pass; a cancel resumes on exactly the
  pages without the marker id; a separate lost-index scenario resumes without a `skipped` page,
  since skip state lives only in the index; the marker is deleted only after every non-skipped
  page is attempted; a failure survives a clock skew because only `afterRunId` decides;
  `try_lock_dir` unit tests as above.

  The second-instance tests spawn `std::env::current_exe()` with `--exact
  <fully-qualified-helper-name> --ignored`, passing the book and ready-file paths through
  child-only environment variables; the parent never calls `set_var`. The `#[ignore]` helper
  returns at once when the variables are absent, acquires the lock, creates the ready file, and
  waits for stdin EOF. The parent waits for the ready file with a timeout, keeps stdin open, and
  uses an RAII guard that kills and waits for the child on every exit path. It tests normal EOF
  and `kill()` separately with unique temporary paths. While the helper holds the lock, `start`
  and `book_status` report `busy`, every index/page/marker byte is unchanged, and a forced request
  writes no marker. After release, the next status leaves `busy`. A query overlapping a local
  start returns `running`, and a no-job query leaves an invalid marker for the next job.

- **Docs.** Update the `to_do.md` lines that still name chunk 3 as next, and add a
  developer-changelog entry. Chunk 5 removes the Phase 4 `#[allow(dead_code)]` markers.

### Chunk 5: commands and the reader

This is the user-facing chunk. It exposes the job through commands, starts it after ingest, stops
it at exit, removes the Phase 4 dead-code allowances, and adds the reader status and actions.

- **Managed state.** In `commands::setup`, build `OcrJobs` with an engine factory
  (`TesseractEngine::locate(resource_dir)`) and a sink that emits `ocr-progress` and `ocr-state`
  through `app.handle()`, then `app.manage` it beside the session. `OcrJobs` is already
  `Send + Sync + 'static` because `JoinHandle` is; keep it that way if the worker storage
  changes. `resource_dir` comes from `app.path().resource_dir().ok()`, and no `AppHandle`
  enters `ocr/`. The sink's handle owns the state manager, so treat `OcrJobs` as
  process-lifetime: teardown is the explicit Exit stop below, and `Drop` is not the production
  shutdown path.

- **Commands.** Add `commands/ocr.rs` with `run_ocr(root, force)`, `cancel_ocr(root)`, and
  `ocr_status(root)`, registered in `lib.rs`. `run_ocr` and `ocr_status` run on the blocking pool;
  `cancel_ocr` is a short registry call. They return one view:

  ```rust
  #[derive(Serialize)]
  #[serde(rename_all = "camelCase")]
  struct OcrStatusView {
      root: String,          // dunce-simplified
      seq: u64,
      state: JobState,       // serializes lowercase
      reason: Option<String>,
      pages: BTreeMap<usize, Entry>,
      summary: Summary,
  }
  ```

  `TryFrom<BookStatus> for OcrStatusView` has `Error = BookError`, simplifies the root with
  `dunce`, and returns `InvalidPackage` when the root is not UTF-8, matching `book_view`. Every
  `BookError` goes through `CommandError`. A repeated non-forced `run_ocr` joins the running
  job; `force` upgrades it as chunk 4 defines. Numeric page keys serialize as strings.

- **Start after ingest.** Keep destination removal around `open_and_register` only. After it
  succeeds, call a small `start_after_open(root, start)` helper that invokes
  `start(root, false)`, logs an `Err`, and returns normally. `open_book` never calls it, so
  opening an old book waits for Resume. The automatic run is not forced. The test injects a
  failing start closure and proves the helper returns normally without removing the opened
  book.

- **Exit.** Call `flush_all` on `ExitRequested` if desired, but call `OcrJobs::stop_all(2s)`
  only from `RunEvent::Exit`; `ExitRequested` can be prevented and must not set permanent
  shutdown. `stop_all` starts its deadline, sets the atomic shutdown flag without the registry
  lock, sets each job's stop flag only if it acquires the registry before that deadline, then
  notifies the pool. The deadline includes the registry wait, so a held registry cannot extend it.
  It then waits on a worker-liveness condvar until all workers exit or the deadline passes; once
  the pool is idle it clears the remaining jobs and releases their locks if it can still acquire
  the registry before the deadline. A timeout leaves the jobs and locks in place. A RAII guard
  decrements liveness and notifies on unwind as well as normal return. `Drop` requests shutdown
  without waiting for the registry, joins only
  when no worker is live, and otherwise drops the handles to detach for process teardown;
  detaching is not claimed to release locks in-process, and `Drop` does not clear jobs. The
  held-fake test first proves `stop_all` times out while the lock remains held, then releases
  the fake, waits for worker exit, and proves the lock becomes acquirable. OS cleanup after a
  timeout is only tested in a child process that is terminated.

- **Dead code.** Remove the six module `#[allow(dead_code)]` markers in `ocr/mod.rs` (`engine`,
  `input`, `tesseract`, `run_dir`, `job`, `status`) and the 11
  `cfg_attr(not(test), allow(dead_code))` markers in `ocr/store.rs`. With the commands and tests
  as callers, both clippy runs prove nothing is left unused; any remaining marker needs a
  comment naming why. Refresh `ocr/job/mod.rs`'s header, which still says forced runs and the
  cross-instance lock land later.

- **API and types.** `bookTypes.ts` gains `OcrState` (`idle | running | cancelling | finished |
  unavailable | busy`), `OcrPageStatus` (the four `Entry` shapes), `OcrSummary`, `OcrStatus`,
  `OcrProgress`, and `OcrStateEvent`. `pages` is `Record<string, OcrPageStatus>`.
  `OcrStatus.reason` is `string | null`, while `OcrStateEvent.reason` is optional. `api.ts`
  gains `runOcr(root, force)`, `cancelOcr(root)`, `ocrStatus(root)`, and
  `onOcrProgress`/`onOcrState`, following the existing listener pattern (a promise for the
  unlisten function).

- **Pure status reducer.** `src/lib/ocrStatus.ts` holds `OcrView { root, seq, state, reason,
  done, failed, total, pending, skipped }` and the ordering logic, so Vitest's `src/lib/**`
  coverage gate covers it:
  - `viewFromStatus` maps all five summary counts.
  - `applyQuery` ignores another root and a lower `seq`; equal `seq` is accepted, and a `busy`
    result never replaces `running` or `cancelling`.
  - `applyProgress` updates `done`, `failed`, and `total`, then recomputes
    `pending = total.saturating_sub(done + failed + skipped)`. `applyState` ignores another
    root and a non-higher `seq`, sets `reason = event.reason ?? null` so `running` clears an old
    reason, and keeps `pending` (the final progress event already reports the true count; a stop
    that finishes with unfinished pages must keep Resume available until the next poll).
  - `statusText` returns `Reading text… {done + failed} of {total}` while `running`,
    `Stopping…` while `cancelling`, `Text incomplete, N pages left` when `finished` with
    pending pages, otherwise `Text ready` plus the failure count, `Reading text in another
    window` while `busy`, the reason when `unavailable`, and no text while `idle`.
    `canResume` and `menuAvailability` are pure.
  Tests replay a query and events in every order, equal and lower `seq`, busy-versus-local
  running, failures, skipped pages, and the action matrix.

- **Hook.** `useOcrStatus(root)` subscribes to both events first, then calls `ocr_status`; it
  buffers events until a view exists (including after an initial query failure), replays the
  newer ones in `seq` order when a query succeeds, polls every 5 seconds only while `idle`,
  `finished`, or `busy` (in every state if listener setup failed, since polling is then the
  only update path), and cleans up listeners and the interval. `rerun`/`stop`/`resume` call the commands and
  apply the returned snapshot. The hook returns `error: CommandError | null`; query, listener,
  poll, and action failures all use `toCommandError` for the header alert. A local
  `running`/`cancelling` is never replaced by a `busy` poll.

- **Header.** `ReaderHeader` takes the OCR view, the hook's `error: CommandError | null`, and the three actions. It shows
  "Reading text… 34 of 202", "Stopping…", "Text incomplete, N pages left", "Text ready"
  (plus "1 page failed"), "Reading text in
  another window", or the unavailable reason. The Text button opens an accessible menu
  (`aria-expanded`, Escape and click-outside close, focus returns to the button) with
  Recognise text again (disabled while `busy` or `cancelling`), Stop (running/cancelling), and Resume
  (idle/finished/unavailable with a pending or failed page). Styles go in `reader.css`.

- **Tests.** Rust: the view conversion (including a non-UTF-8 root), `start_after_open` with an
  injected failure, and `stop_all` timeout then lock release. TypeScript: the api
  calls/listeners and reducer matrix, plus DOM tests. Add `jsdom` as a dev dependency and use
  per-file `// @vitest-environment jsdom` with React `act` and `createRoot`; no testing-library
  dependency is needed. Adding `jsdom` updates `pnpm-lock.yaml`; it is a dev dependency, so the
  production licence notices do not change. The hook test mocks `api.ts` and proves both listener promises resolve
  before `ocr_status` runs, events arriving during the query are ordered by `seq`, fake timers
  poll exactly every five seconds only in `idle`/`finished`/`busy` (and continue after a
  listener failure), and listeners and the interval are cleaned up. Mount `ReaderHeader` and test `aria-expanded`, Escape, click-outside,
  focus return, the error alert, and the Recognise/Stop/Resume disabled matrix.
  Manual check: the built macOS app OCRs the 202-page Dulac book while the reader stays
  responsive; the PR records total time, peak app memory, and the Tesseract children's working
  set only.

- **Docs.** Update `to_do.md` in this PR (chunk 4 merged in #104; chunk 5 is this work), add a
  public `CHANGELOG.md` `Unreleased → Added` entry for automatic OCR after import and the
  reader status/actions, and remove "No screen uses them yet" from the existing bundled-Tesseract
  bullet. Use `CHANGELOG.dev.md` for internal detail only, do not bump `VERSION`, and correct
  the parent's UI and `ocr_status` paragraphs where this chunk settles them.

### Chunk 6: the `ocr_page` dev binary and the book scorer

- **Feature gate (decision 13).** `src-tauri/Cargo.toml` gains an empty
  `[features] dev-tools = []` and a `[[bin]]` for `src/bin/ocr_page.rs` with
  `required-features = ["dev-tools"]`. `src-tauri/src/lib.rs` gains
  `#[cfg(feature = "dev-tools")] pub mod ocr_dev;`. A release build therefore contains no
  `ocr_page`, and the library has no dev-only public items.
- **One page through the app path.** `ocr_dev` exposes
  `recognize_page(image: &Path) -> Result<DevPage, String>` and serializable
  `DevPage { width, height, words }` / `DevWord { text, conf, bbox: [x, y, w, h], line,
  paragraph }`. It creates a `RunDir`, calls the real `prepare` input step with a fresh
  `AtomicBool` stop flag, page index `0`, and the normal page deadline, locates the bundled
  Tesseract engine with `TesseractEngine::locate(None)`, recognises with `langs()`, and flattens
  the result's lines and words. `ocr_page <image>` prints that JSON to stdout, writes a one-line error to stderr and
  exits non-zero on failure. It reads no app state and calls no Tauri command.
- **Book scorer.** `scripts/ocr_spike.py` gains `--score-book <package>` and an optional
  `--book <name>` (default: the package directory name, without a `.book` suffix). It reads
  `meta.json` for the page count and treats `<book>-<NNNN>.txt` as the zero-based page index
  `NNNN`: the corpus is imported in file order, while `originals/` is renumbered from zero and
  does not preserve a source leaf. An index outside the book is an error.
  It scores exactly the `<book>-<NNNN>.txt` files present under `--truth` for the requested
  book, matching the book name as a literal prefix and an ASCII decimal suffix; pages without
  a truth file are ignored. `meta.json` is size- and shape-checked, and a malformed OCR or PDF
  layer is an error rather than an empty page.
  It reads that page's `ocr/<page>.json` using the app's numbering, with width
  `max(4, len(str(page_count - 1)))` and `str(index).zfill(width)`, and takes the published text
  in the app's precedence order `curator`, `ocr`, `pdf`. A v0 `{source, text}` page file is read
  as its text, like `store::read_page`. A mapped page whose file is missing, unreadable, or not
  valid UTF-8 is exit 2; an empty layer is an empty page and scores as such. Both sides are
  whitespace-normalised, then it sums character and word edit distances and prints one row with
  the book name, page count, CER, and WER. An all-empty reference with non-empty output scores
  100%, not 0%. `--json` writes the summary and per-page records through a temporary sibling, so
  an interruption cannot truncate an existing file. A truth file that maps outside the book, or
  two paddings of one index, is an error. The 12 pages span two books, so the command is run
  once per book; the engine-comparison mode is unchanged. The scorer is documented for a
  preserved run with no job writing the package, because it does not take the app's book lock.
- **Docs.** `docs/ocr.md` loses "No command or UI uses them yet", gains a "Scoring a book"
  section with the exact command and the page-index rule, and records the Chunk 5 CER/WER per
  book once the preserved 202-page run is available. If the run is not available, the section
  records that prerequisite rather than a number.
- **Tests and checks.** Python unit tests cover page-index selection, book-prefix override,
  `curator`/`ocr`/`pdf` and v0 text, literal truth selection, out-of-range and duplicate page
  indices, missing page files, bad metadata shapes, invalid UTF-8, malformed OCR/PDF layers,
  zero-reference scoring, atomic JSON output, and CER/WER totals. Ruff and basedpyright cover the
  script and tests.
  Rust: `cargo build --locked --features dev-tools --bin ocr_page` succeeds, and
  `cargo build --locked --release` succeeds and produces no `target/release/ocr_page`. The
  feature is not enabled in normal test or release builds.

### Chunk 7: the calibration set and the threshold

- **Fetcher.** Write `scripts/fetch_calibration_set.py` as the parent's "Calibration set"
  describes. The user has approved fetching public-domain Wikisource and Commons scans for the
  calibration set; it does **not** approve publishing the image archive, which decision 14 still
  gates. The default run fetches and verifies pages under `tmp/ocr-calibration/` and commits only
  `tests/fixtures/ocr-calibration/manifest.json`. A separate `--pack-images <archive>` writes the
  packed image archive under `tmp/` for a later approved release; it never publishes.
  Requirements:
  - At least 120 validated pages, at least 12 public-domain English books, at least 5 pages per
    book, spread across the late 18th to early 20th century, with the parent's content mix.
  - Query each `Page:<file>/<n>` with `action=query&prop=revisions|proofread` and keep a page only
    when proofread quality is `4` (validated; the response field is `proofread.quality`). Page `n` maps to scan page `n`, with no offset.
  - Fetch each page image from Commons with
    `action=query&format=json&formatversion=2&prop=imageinfo&iiprop=url|timestamp|sha1|mime&iiurlwidth=2000&iiurlparam=page<n>-2000px`.
    `iiprop` must include `url`, because otherwise the API returns no `thumburl`. Use 2000 px
    for every page and record the returned `thumburl`; skip a book whose scan is not a DjVu or
    PDF on Commons.
  - Send a descriptive `User-Agent`, `maxlag=5`, one request at a time with exponential backoff,
    and a retry limit. On initial manifest creation, exhausted retries stop the fetch and name the
    page; on a rebuild they stop only after the approved release fallback also fails.
  - Only scans explicitly curated as US public domain are kept. Each book record contains its
    title, publication year, language, Commons file title and description URL, US-public-domain
    licence template and licence URL. Each page record contains its page number, proofread
    quality, revision id, Wikisource URL, `thumburl`, requested width, Commons upload timestamp
    and SHA-1, rendered-image SHA-256, content tags, and any reviewer-supplied running-head marks.
  - On initial manifest creation, fetch the rendered bytes, compute and record each image's
    SHA-256, and only then admit the page. On every later fetch, rebuild, or scoring run, require
    the bytes to match the manifest's SHA-256 before use. Fetch reference content by its pinned
    revision with `revids=<revision_id>&rvprop=ids|content&rvslots=main`, and require the
    returned page title and revision id to match the manifest; never silently score the latest
    revision. If the pinned revision cannot be retrieved, refuse and name the page.
  - Rebuild path: from the pinned manifest, re-check the Commons upload timestamp and SHA-1 before
    fetching. If either differs from the manifest—regardless of whether the upload is newer or
    older—Commons or the thumbnail is unavailable after retries, the page is no longer served, or
    the rendered bytes differ, fetch the pinned image from the approved `ocr-calibration-v1`
    release asset when one exists (decision 14); otherwise refuse and report. Never render a page
    locally. Every image, from either source, must match its pinned SHA-256 before it is used, and
    the script stops and reports any page it cannot verify.
  - When the target manifest file already exists and `--check` is not set, rebuild gitignored
    images and texts under `--images` and `--texts` from that manifest (pinned revisions,
    Commons checks, release fallback), and ignore `--sources`. Read `--sources` only for initial
    manifest creation when the committed manifest is not present yet.
  - Images and texts stay in gitignored `tmp/`; the committed manifest is the durable record.
- **Reference text.** Normalise Wikisource body text into a reference the scorer can align. Use an
  explicit allowlist of supported templates and tags, unwrapping constructs such as `{{rh}}`,
  `{{c}}`, and `{{sc}}` while keeping wrapped text, and drop a page containing an unsupported
  template, tag, or transclusion rather than silently deleting or guessing its visible text.
  Append each `<ref>` body exactly once to the end of that page's reference words in printed
  order; drop a page whose footnotes were moved off the page. Normalise long s, ligatures, and
  hyphenation on both sides. After normalisation, reference words are whitespace-delimited tokens;
  preserve case and punctuation otherwise, and dehyphenate only a hyphen at a line ending. Header
  and footer sections are kept separately for running-head removal. List the exact allowlist,
  long-s/ligature mappings, and tokenisation rules in `docs/ocr.md`. Split each pinned `Page:`
  revision into noinclude header, body, and footer sections before body normalization; write the
  three normalized text files under gitignored `tmp/`, and store only their file names and
  SHA-256 hashes in the manifest.
- **Manifest check.** Add a check run in `Tests & coverage` for
  `tests/fixtures/ocr-calibration/manifest.json`: at least 120 pages, at least 12 books, at least
  5 pages per book, required licence/source/URL/revision fields, URL is the expected Wikimedia
  form, upload timestamp is RFC 3339, SHA-1 is 40 lowercase hex, SHA-256 per page is 64 lowercase
  hex, page numbers are unique per book, and no duplicate image SHA-256. Every book has
  `language: "en"` and a publication year from 1750 through 1920. The set contains at least one
  book in each of 1750–1799, 1800–1849, 1850–1899, and 1900–1920. Every page has
  `proofread_quality: 4`, `requested_width: 2000`, and the per-page body/header/footer text file
  names and SHA-256 hashes. Aggregated page content tags cover roman,
  italic, verse, small caps, footnotes, two-column pages, captions, and worn-or-show-through print.
  The check rejects missing book-level US-public-domain licence evidence and unknown or empty
  content tags.
- **CLI contract.** `scripts/ocr_spike.py --calibration <manifest> [--json out.json]` measures
  the threshold from a committed calibration manifest. It reads pinned page images and
  header/body/footer text by resolving each page's image_file, body_text_file, header_text_file,
  and footer_text_file under `tmp/ocr-calibration/` (the fetcher's default `--images` and
  `--texts` roots), verifying SHA-256 against the manifest before use. It runs each image through
  `ocr_page`, and also scores the 12 committed spike pages using the existing
  `tests/fixtures/ocr/` truth directory. `--corpus`, `--truth`, and `--engines` remain
  engine-comparison flags and must not change calibration behaviour. If the manifest, a pinned
  image, or a pinned text file is missing, print exactly
  `python3 scripts/fetch_calibration_set.py --manifest <same path as --calibration> --images tmp/ocr-calibration --texts tmp/ocr-calibration`
  (paths relative to the repo root) and exit `2`. That invocation must run the Fetcher rebuild
  path below, not `--check`. The written 0.05 table has columns `threshold`, `wrong flagged`,
  `errors missed`, `right flagged`, `F2`, `catch rate`, and `flagged rate`; the chosen
  threshold, per-book sections, and spike section follow, each rate with its 95% Wilson score
  interval. Curated rebuild input comes from the committed manifest; `--sources` is ignored once
  that manifest exists.
- **Threshold measurement.** Extend `scripts/ocr_spike.py` with `--calibration` measuring the
  threshold on the calibration pages through the app's own OCR path. It runs `ocr_page`, which
  already applies the engine-input step and Tesseract with `--psm 3 --oem 1` and `tessdata_fast`
  in TSV mode, and it drops TSV rows with empty text or confidence `-1` as `tesseract.rs` does:
  - After normalisation, reference words are whitespace-delimited tokens. Align with
    `SequenceMatcher(None, reference_words, ocr_words).get_opcodes()`, so `insert` spans
    OCR-only words and `delete` spans reference-only words. For `equal`, paired words are right.
    For `replace`, pair words positionally up to the shorter block length and count each pair as
    one wrong OCR word; count leftover OCR words as wrong and leftover reference words as
    omissions. For `insert`, every OCR word is wrong; for `delete`, every reference word is an
    omission. Each wrong OCR word retains its own confidence; every omitted reference word is an
    error no threshold can catch.
  - Before alignment, remove candidate running-head and page-number lines. Only the first and
    last OCR lines are candidates. Compare each candidate with the page header/footer using
    `SequenceMatcher.ratio`; a candidate reaching 0.8 is removed only when the match is
    unambiguous against the reference's own first and last body lines. Ambiguous candidates are
    kept and listed for review; a reviewer can mark them in the manifest for later removal. A
    candidate holding only a number or roman numeral is removed only when it equals the
    header/footer page number. List every removed line.
  - A word is flagged **if and only if** its confidence is strictly below the candidate threshold,
    never when it equals the threshold. Candidate thresholds are every distinct observed confidence
    plus one value above the highest, so every possible cut is tried. For each candidate count TP,
    FN, and FP.
  - Let TP be wrong words flagged, FN be errors missed including omissions, and FP be right words
    flagged. Compute `F2 = 5TP / (5TP + 4FN + FP)`; when its denominator is zero, record F2 as
    zero and trigger user reporting. Choose the candidate with the highest F2, breaking a tie in
    favour of the lowest candidate threshold.
  - At the chosen threshold, report TP, FN, FP, total errors, and total OCR words, overall and per
    book, for both the calibration set and the 12 spike pages. Report error catch rate as
    `TP / (TP + FN)` and flagged-word rate as `(TP + FP) / total OCR words`. Give both rates a
    95% Wilson score interval overall and per book on both sets. A zero denominator is `N/A`,
    never zero or 100%. Also report the 0.05 table for reading and the exact chosen value.
  - The threshold holds only when both overall catch rates are defined and the spike share falls
    inside the calibration interval. Report the result to the user before M2c adopts it if it
    catches no errors, either overall catch rate is `N/A`, the calibration interval includes zero,
    the spike set falls outside it, or a book with at least one error has a catch rate below the
    lower bound of the overall calibration catch-rate interval. The last condition defines "one
    book catches far fewer errors"; zero-error books do not trigger it.
- **Docs.** `docs/ocr.md` records the chosen threshold, per-book table, calibration method,
  confidence intervals, and the normalisation rules. If no calibration run exists yet, the page
  records that prerequisite and the fetch/measure commands rather than a value.
- **Tests and checks.** Python tests cover MediaWiki query URL construction and parameter
  encoding, proofread-quality filtering, content-mix inventory, manifest writing and hash/timestamp
  reconciliation, validation failures, reference normalisation (allowlist handling, footnote move,
  long-s/ligature/dehyphenation, tokenisation), `SequenceMatcher` error counting including unequal
  `replace` blocks, insertions, and omissions, running-head removal including ambiguous and
  page-number-only cases, candidate threshold generation, strict-below flagging, F2 selection and
  ties, and zero-denominator intervals.
  The curated sources file defaults to `tmp/calibration-sources.json`, is read only when no
  committed manifest exists yet, and must be a JSON object `{"books":[...]}` with the book fields
  validated by `fetch_calibration_set.py`. Missing calibration input exits `2` after printing exactly
  `python3 scripts/fetch_calibration_set.py --manifest tests/fixtures/ocr-calibration/manifest.json --images tmp/ocr-calibration --texts tmp/ocr-calibration`
  when no committed manifest exists yet, or the same `--manifest` path the caller used when a
  manifest path was supplied; a live fetch remains opt-in under the user's approved download scope.
  `fetch_calibration_set.py` runs with no network in tests by injecting a fake session/response.
  Implement the committed-manifest validation as `tests/test_ocr_calibration_manifest.py`,
  requiring neither images nor network. Add fake-session cases for pinned-revision retrieval,
  initial hash recording, older/newer timestamp or SHA-1 mismatches, Commons failure with and
  without the release fallback, and hash verification from both sources. Add scorer cases for
  unequal `replace` blocks, insertions and omissions, confidence exactly equal to the threshold,
  F2 ties, and zero-denominator intervals. Checks: ruff, basedpyright,
  `pytest tests/test_fetch_calibration_set.py tests/test_ocr_spike.py tests/test_ocr_calibration_manifest.py`,
  and an opt-in live fetch command that honours the user's approved download scope.

### Chunk 8: docs and close-out

The code, tests, and calibration landed in chunks 1–7 and #116. This chunk makes the parent's
Phase 4 checkboxes truthful, writes the docs that describe what shipped, and closes the plan. It is an audit first: a box is ticked only when a file and a test prove it.

#### 8.1 Audit the parent's Phase 4 checklist

For every item in the parent's
[Phase 4 section](2026-11-07-m2a-ocr-pipeline.md#phase-4-job-commands-and-ui), name the file and the test that proves it. Tick only the ones with evidence; list the rest instead.

- [x] `ocr/job.rs` has the pool, ordering, skip rule, progress, cancel, and per-page failure:
      `src-tauri/src/ocr/job/` (`api.rs`, `worker.rs`, `mod.rs`), exercised by
      `job/tests/` (`job.rs`, `events.rs`, `status.rs`, `second_instance.rs`).
- [x] The engine-input step already checked in the parent: `src-tauri/src/ocr/input.rs`; tests in `src-tauri/src/ocr/input_tests.rs` (`a_16mp_baseline_jpeg_is_a_small_page`, `a_100mp_baseline_jpeg_is_decoded_at_a_reduced_scale`, `a_60mp_rgba_png_is_refused_before_decoding`, `a_20mp_16bit_rgba_png_is_accepted_under_the_large_page_permit`, `only_one_large_page_holds_the_permit`), with the counting allocator in `src-tauri/src/lib.rs`.
- [x] `run_ocr`, `cancel_ocr`, and `ocr_status` exist and are registered, and a successful
      import starts a job: `src-tauri/src/commands/ocr.rs`, `src-tauri/src/lib.rs`; name the
      start-after-open path and its test.
- [x] The `FakeEngine` cases: resume after cancel, in-flight cancel, failing page, a second
      request joining, two books sharing the pool, progress throttling, exit cancel. Name each
      test function.
- [x] The engine-missing cases: missing binary, non-executable, missing or truncated
      `eng.traineddata`; each fails the job with `OcrUnavailable` before any page.
- [x] The `force` cases: fresh vs `skipped`, cancel/resume by `runId`, lost index through
      `forced.json`, clock skew decided by `afterRunId`, index written at once on failure,
      older-engine `done` reported `pending`, invalid `forced.json` left in place, and a local
      job starting during a query reported `running`.
- [x] The sweep, kill, and empty-`langs` cases: `src-tauri/src/ocr/run_dir.rs` (prefix, symlink,
      age), the sleeping-stub kill path for both Stop and the deadline, and
      `no_language_is_refused_before_spawning`.
- [x] The reader: `src/features/reader/ReaderHeader.tsx`, the status reducer, the error mapping,
      and their frontend tests.
- [x] The `ocr_page` dev binary: `src-tauri/src/bin/ocr_page.rs` and
      `required-features = ["dev-tools"]` in `src-tauri/Cargo.toml`; release builds exclude it.
- [x] The calibration work: `scripts/fetch_calibration_set.py`, the committed manifest
      (17 books, 135 pages), `scripts/ocr_spike.py`, and the recorded result in `docs/ocr.md`.
- [x] The parent's own doc boxes are satisfied by 8.2.

#### 8.2 Docs

- [x] `docs/book-format.md`: the OCR v1 page/index/forced shapes, the `curator` > `ocr` > `pdf`
      published-text order, and the curator reservation are current. Link `docs/ocr.md` for the
      method and refresh the review date. Do not describe M2c behavior as shipped.
- [x] `docs/development.md`: add the `dev-tools` feature and `ocr_page`, how to build and run it,
      the calibration fetch and measure commands, the tests to run, and the rebuild/`--repin`
      receipt rule. Link `docs/ocr.md` instead of copying its method.
- [x] `docs/user/getting-started.md`: a short OCR section — it starts after import; what the
      header statuses and the **Text** menu mean; where OCR is weak (small caps, decorative and
      display type, faint captions under plates, languages other than English); that OCR can
      omit a word entirely and no highlight can show it, so compare a page with its scan; and
      that corrections arrive later (M2c). Keep it reusable in a future help menu.
- [x] `CHANGELOG.md`: the Unreleased entry covers OCR as shipped (automatic run, status, Text
      menu, PDF text). Confirm it, and add nothing that promises M2c.
- [x] `CHANGELOG.dev.md`: add the close-out entry, including the calibration threshold decision
      (no global default; M2c opt-in per book) and the lexicon negative result, pointing to
      `docs/ocr.md` rather than repeating the numbers.

#### 8.3 Parent boxes and verification

- [x] Tick the parent's Phase 4 checklist items that 8.1 proves, and correct any item whose
      wording no longer matches what shipped.
- [x] Tick the parent's Verification list only with evidence: `cargo test` on Linux, macOS, and
      Windows including the real-engine test (the CI run for the merge); coverage at or above
      80%; frontend tests; Sonar no new issues; the cancel/resume tests; `pnpm licenses:check`
      and the new notices in the bundle. Cite the run or command for each.
- [x] Leave the **Dulac 202-page run** and the **packaged-app smoke test** unticked. Both need a
      human at the GUI; the procedure is 8.4 and the backlog records it in
      [`to_do.md`](../to_do.md).

#### 8.4 Manual verification (the only remaining gate)

- [ ] Packaged-app smoke test: import the largest realistic book, turn and save, reopen, run OCR; report the result.
- [ ] Dulac run, shared with the M1 follow-ups: import the 202-page Dulac book, record total OCR
      time, app peak memory, and the Tesseract children's working set while the reader stays
      responsive; cancel mid-run and resume, confirming no finished page is redone; preserve the package.
- [ ] Import, OCR, and preserve the Princess and Goblin fixture package (6 ground-truth pages), so both scoring inputs exist.
- [ ] Score the preserved packages with their ground-truth prefixes: `python3 scripts/ocr_spike.py --score-book <dulac-package> --book dulac-picture-book` and `python3 scripts/ocr_spike.py --score-book <princess-package> --book princess-and-goblin`; record CER/WER in `docs/ocr.md` and the PR.

#### 8.5 Close-out, gated on 8.4

- [ ] When 8.4 passes, tick the last boxes, set this plan to `complete`, move it to
      `plans/archive/completed/`, update [`plans/README.md`](../plans/README.md) and
      [`to_do.md`](../to_do.md).
- [ ] Until then, leave this plan active with only the 8.4 boxes open. Do not archive a plan whose verification is unproven, and do not mark the parent Phase 4 complete.

**Checks for this chunk:** markdownlint on the changed docs; `check_todo_limits.py`,
`check_todo_plan_sync.py`, `check_file_size.py`, and `check_doc_links.py`; Sonar no new issues. Two reviewers (SubQ Savant 1.4 Free and DeepSeek V4.1 Flash) read the diff before it is committed.

## Verification

- `cargo test` passes on Linux, macOS, and Windows in CI, including the real-engine test.
- Rust coverage stays at or above 80% lines. Frontend tests pass.
- The local Sonar scan reports no new issues before every commit and push.
- The built macOS app OCRs the 202-page Dulac book in the background while the reader stays
  responsive. The PR records total time, peak memory, and the Tesseract children's working set.
  Chunk 6 scores this preserved run and records CER/WER.
- Cancelling mid-run and starting again finishes the book without redoing finished pages.
- `pnpm licenses:check` passes, and the bundle carries the new notices.

## Open questions carried forward

The parent's language bundling, language manager, PaddleOCR, EasyOCR, help menu, and PDF word
box questions are follow-ups after M2a. None of them blocks Phase 4, which ships English only.

## Risks

| Risk | Likelihood | Impact | Mitigation |
|---|---|---|---|
| `jpeg-decoder` fails a check | low | med | Decision 2's fallback refuses large JPEGs instead. |
| The counting allocator misreads a peak | med | med | Per-thread arming and serial budget tests. The 100 MP test proves the scaled decode. |
| A deadlock between the registry and a book's mutex | low | high | Decision 5 fixes one order, and events are emitted outside the lock. |
| Stop waits on a large decode | med | low | Decision 7 bounds it by the largest allowed decode, and a test measures it. |
| Temp space runs out on a long book | low | med | Decision 8 deletes each page's files, so the run directory stays under 200 MB. |
| Exit waits too long on a slow page | low | low | The 2-second cap. Atomic writes make an early end safe. |
| Wikisource has too few validated pages that fit | med | med | The script reports the count per book before any page is scored. The set may take more books. |
