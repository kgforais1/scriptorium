# OCR engine

Last reviewed: 2026-12-20

Scriptorium bundles **Tesseract 5.5.4** with the `tessdata_fast` English model as its OCR
engine. M2a Phase 3 adds it as a sidecar binary, so a crash on a bad page cannot take down the
app. The app uses it through the OCR job and reader commands. This page records why Tesseract
was chosen, how the binary is built, how to score a book, and how to bump it. The plan is
[M2a OCR engine and pipeline](../plans/2026-11-07-m2a-ocr-pipeline.md).

## Decision (2026-11-09)

The M2a Phase 1 spike compared Tesseract with two English models and ocrs, a pure-Rust engine,
on 12 hand-checked pages from the two test books
([`tests/fixtures/ocr/`](../tests/fixtures/ocr/), listed in the
[fixtures README](../tests/fixtures/README.md#ocr-ground-truth-pages)).

| Engine | CER | WER | Plain-prose CER | Invented chars on blank pages | s/page |
|---|---|---|---|---|---|
| Tesseract, `tessdata_fast` | 5.06% | 13.68% | 1.13% | 4 | 0.90 |
| Tesseract, `tessdata_best` | 5.37% | 14.26% | 1.10% | 5 | 1.34 |
| ocrs 0.14.0 | 12.24% | 28.23% | 11.54% | 25 | 1.58 |

CER and WER are computed over the whole set: total edits over total ground-truth characters or
words, with whitespace runs collapsed. Timings are single-threaded on an Apple-silicon Mac. Most
of Tesseract's error comes from two hard pages: a small-caps contents page and a faint caption
under a plate, which every engine misses. The fast row was re-measured with Tesseract 5.5.4 on
2026-11-23. Its accuracy and invented count are unchanged.

The plan's gate picks Tesseract unless its packaging fails on any platform, or ocrs comes within
1 point of its CER at under half its size. Tesseract packages on all three platforms (below), and
ocrs is 10.4 points worse on plain prose. Both Tesseract models clear the 3% plain-prose bar.
`tessdata_fast` is chosen over `tessdata_best`, because it is as accurate here, faster, and a
quarter of the size.

Neither book has a clearly foxed page, so foxing is not covered by the ground truth.

## The binary

[`scripts/build_tesseract.sh`](../scripts/build_tesseract.sh) builds Tesseract and Leptonica
with static zlib, libpng, libjpeg-turbo, libtiff, and libwebp, from pinned source archives
checked against pinned SHA-256 values. It builds no network features, no OpenMP, no OpenCL, and
no training tools. It writes `src-tauri/binaries/tesseract-<target-triple>[.exe]`, which is
gitignored.

| Platform | Runtime dependencies | Size (stripped) |
|---|---|---|
| macOS arm64 | `libSystem`, `libc++` | 6.5 MB |
| Linux x64 | glibc 2.35 or later, `libstdc++`, `libgcc_s`, `libm` | built in CI on Ubuntu 22.04 |
| Windows x64 (MSYS2 MinGW) | `KERNEL32.dll`, `msvcrt.dll` | built in CI |

[`.github/workflows/tesseract.yml`](../.github/workflows/tesseract.yml) builds it on all three
platforms, checks that no system Tesseract is on `PATH`, and OCRs
[`tests/fixtures/ocr/smoke.png`](../tests/fixtures/ocr/smoke.png). It runs on pull requests that
touch the build script, the workflow, or the smoke image, and on demand. The smoke run uses TSV
output, as the app will. On macOS the binary was also checked by hand on 2026-11-09: it ran
ad-hoc signed under the hardened runtime with a cleared environment, and matched Homebrew's
output byte for byte. CI does not repeat that check. Phase 3 adds it for the built app.

The English model is `eng.traineddata` from
[tessdata_fast](https://github.com/tesseract-ocr/tessdata_fast), 4.1 MB, SHA-256
`7d4322bd2a7749724879683fc3912cb542f19906c83bcc1a52132556427170b2`.

Build notes, kept in the script's comments:

- GNU `ld` reads static archives once. Leptonica's link line puts `libjpeg.a` before
  `libtiff.a`, so the script repeats libjpeg and zlib at the end of Tesseract's link line.
- On MinGW, zlib 1.3.2's static library is `libzs.a`, which CMake's FindZLIB does not search,
  so the script copies it to `libz.a`. The native linker needs Windows paths, so the script
  converts them with `cygpath -m`.
- The Windows build's triple is `x86_64-pc-windows-gnu`. The app builds for
  `x86_64-pc-windows-msvc`, so Phase 3 sets `TESSERACT_TARGET_TRIPLE=x86_64-pc-windows-msvc`
  to name the binary the way Tauri's sidecar convention expects.

## In the bundle

`tauri.conf.json` lists `binaries/scriptorium-tesseract` as an `externalBin` and
`tessdata/eng.traineddata` as a resource. Both before-commands run `pnpm tesseract:fetch`.
On macOS, `pnpm tauri build` puts the sidecar at `Contents/MacOS/scriptorium-tesseract` and the
language data at `Contents/Resources/tessdata/eng.traineddata`. The bundles are checked by
[`bundle.yml`](../.github/workflows/bundle.yml) on Linux (the `.deb` and the AppImage) and
Windows (the release tree and the NSIS install). The macOS check is run by hand.

The app is signed ad hoc with `signingIdentity: "-"`. `codesign -dv` reports `Signature=adhoc`
for both the main binary and the sidecar. The plan expected the hardened runtime flag to be
absent under an ad-hoc identity. On macOS 27 with the current toolchain it is present
(`flags=0x10002(adhoc,runtime)`). A real signing identity is still needed for the full Gatekeeper
and notarization check.

## Scoring a book

`scripts/ocr_spike.py --score-book <package>` scores an existing book package's published text
against the ground-truth pages:

```sh
mkdir -p tmp/ocr-spike
python3 scripts/ocr_spike.py --score-book "tmp/fixtures/dulac-picture-book.book" \
  --book dulac-picture-book --page-offset -1 --json tmp/ocr-spike/dulac-score.json
python3 scripts/ocr_spike.py --score-book "tmp/fixtures/princess-and-goblin.book" \
  --book princess-and-goblin --json tmp/ocr-spike/princess-score.json
```

The package directory name is the book prefix; `--book <name>` overrides it when the package
name differs from the fixture prefix. The command reads only files literally named
`<book>-<digits>.txt` under `--truth`, so a 202-page book with six checked pages scores those
six and unrelated files are ignored. Score a preserved run while no OCR job is changing it:
this scorer does not take the app's per-book book lock, so a concurrent job could mix text from
two states.

`NNNN` is the truth page number, which is the corpus image number. The app numbers pages from
zero, so the two agree only when the corpus images start at `0000`. The Dulac corpus starts at
`0001`; pass `--page-offset -1` so truth `0013` reads app page 12. The Princess corpus starts at
`0000`, so its default offset is 0. Without the offset the scorer compares each Dulac truth page
with the next page and reports a false 122% CER. Published text follows the app's order: a v0
`{source, text}` page is read as its text, then `curator`, `ocr`, `pdf`. Page files use the app's
numbering (`max(4, pages - 1 digits)`), and both sides are whitespace-normalised before CER and
WER are summed. An all-empty reference with non-empty output scores 100%, not 0%.

### Manual run (2026-12-13)

The packaged app imported and recognised the 202-page Dulac book and the 238-page Princess
book; neither run failed a page. The Dulac run took about 20 minutes from import to finish
(about 16 minutes of active OCR after the smoke test), with a peak app RSS of 253 MB and a peak
Tesseract child RSS of 289 MB. The reader stayed responsive; Stop at page 32 left the in-flight
page pending, and Resume continued at page 31 without redoing a finished page. The saved spread
survived quit and reopen.

| Book | Pages scored | CER | WER |
|---|---|---|---|
| Dulac | 6 | 7.92% | 20.63% |
| Princess | 6 | 0.69% | 2.69% |

The manual run's 12 pages combine to 4.99% CER / 13.62% WER. The engine-spike table above
measured 5.06% CER / 13.68% WER on the same 12 pages; the per-book figures here are the app's
split. The Dulac score uses `--page-offset -1`.

## Text panel, confidence highlighting, and curator corrections

M2c adds a text panel beside the reader; the design and decisions are in
[M2c highlighting controls and curator correction](../plans/archive/completed/2026-12-13-m2c-highlighting-and-correction.md).
The page file structure, strict curator shape, legacy fallback, word-box mapping, published-text
precedence, and repair backups are documented in
[`docs/book-format.md`](book-format.md#page-text-ocr-schema-v1-and-reserved-annotations).

- **Commands** (`src-tauri/src/commands/text.rs`): `read_text`, `save_text`, `import_text`,
  `restore_text`, `set_text_reviewed`, `set_text_skipped`, and `repair_text_page`. Every mutation
  sends `baseRevision` and `changeId`; results carry a typed `kind` (`Busy`, `Conflict`,
  `RepairRequired`, `Invalid`, or a `BookError` kind). A stale base returns `Conflict` with the
  current revision and layer without writing. A `sourceBase: "ocr"` save must also send the
  `ocrRevision` it loaded (from `read_text`): if the OCR layer changed since — for example a re-OCR
  finished while editing — the save returns `Conflict` instead of remapping keys against new
  boxes; an omitted `ocrRevision` against an existing OCR layer is also a `Conflict`. A busy
  result includes the current OCR status.
- **Locking**: every writer takes `ocr/.job.lock` non-blocking first, then the per-book write
  mutex. `OcrJobs::start` uses the same order. The text command holds the lock only for the
  read-modify-write. While a job runs the panel is read-only, and the OCR worker re-reads
  `curator.skipped` under its write lock before recording `Done`; a preexisting or external
  `skipped: true` discards the OCR result and records the page skipped, while `skipped: false`
  keeps unskip semantics. Forced passes never schedule skipped pages.
- **Events and refresh**: same-instance `text-changed` fires after each text mutation; the panel
  also listens to `ocr-progress` and `ocr-state`, refetches on focus/visibility, and polls the
  current page's full page revision hash every 2 seconds while visible for changes made by
  another app process. Tauri events do not cross processes. Text mutations update the OCR index's
  `withText` and page status under the lock so live status and disk agree; `withText` is recounted
  from the page files, so a repaired page whose text was salvaged, or a retry after a page save
  whose index write failed, still contributes one text-bearing page. The `reviewed` mark is read
  as the effective state of the published transcript: a later OCR run that replaces the
  transcript clears it without rewriting the curator layer. The mark is bound to the transcript's
  identity, not wall-clock order — a mark set on an OCR-backed page records that layer's `runId`
  in `curator.reviewedRunId`, and a replacement run (a new `runId`) clears the mark, so a
  package whose OCR `generatedAt` is ahead of the local clock still reads as reviewed. A mark set
  on a page with no OCR layer records the `pdf` text's sha256 in `curator.reviewedPdfSha256`, so a
  first OCR run or replaced PDF text clears the mark regardless of stamp order. Marks written
  before those fields existed keep the stamp-order rule.
- **Settings**: the highlight toggle, threshold (default 0.9313 when enabled), and panel view are
  stored per package in `localStorage`, keyed by canonical package root plus book id
  (`src/lib/settings.ts`). Highlighting is off by default and never calls an OCR command; the
  slider re-renders stored `conf` values in the Original OCR view only. The measured 0.9313 is a
  starting point, not a global cutoff.
- **Repair**: backups go under `ocr/repair-backups/` with an exclusive unique filename so an
  earlier backup is never overwritten. Valid `ocr`, `pdf`, legacy curator text, and valid
  new-shape curator layers are kept; legacy index skips become `curator.skipped: true`. The
  cached invalid-page `Failed { afterRunId: None }` is cleared, a current salvaged OCR layer
  rebuilds as `Done`, and a missing or stale layer as `Pending`.

## Search and the hidden text layer

M2b adds full-text search and a selectable text overlay; the design and decisions are in
[M2b search and text layer](../plans/archive/completed/2026-12-19-m2b-search-text-layer.md).

- Both read the **published** layer: the first layer in `curator`, `ocr`, `pdf` order with a
  string `text` (`published_text` in `src-tauri/src/ocr/store.rs`). A curator correction is
  what search finds and what the overlay offers.
- The search index is in memory, per app session, keyed by canonical package root. Matching
  is literal substring on NFKC + case-folded text (not regex, not fuzzy), with line-break
  hyphen rejoin, soft-hyphen removal, and CJK space removal. Known limits: no Arabic
  alef/hamza folding or diacritic/tatweel stripping; the reverse hyphenation case does not
  match; Tesseract word segments are the mark granularity.
- Page reads go through one size-capped helper (64 MB), so a pathological page can never
  hold a whole oversized file. Per-book budgets (8M normalized chars and 1.5M word records)
  bound retained memory; `indexTruncated`/`indexedPages` report the coverage when they bind.
- The overlay is `aria-hidden` and pointer-transparent unless **Select text** is on; the
  text panel remains the accessible view. Marks are applied only when the hit's page
  revision matches the freshly loaded layer, so stale marks cannot show after a text change.

## Single-page dev tool

`ocr_page` runs one image through the real input step and Tesseract engine and prints its words
as JSON, including confidence, pixel box, line, and paragraph:

```sh
cargo build --manifest-path src-tauri/Cargo.toml --features dev-tools --bin ocr_page
src-tauri/target/debug/ocr_page tests/fixtures/ocr/smoke.png
```

It is behind the `dev-tools` feature and a required-feature binary target, so release builds do
not contain it.

## Confidence calibration

OCR confidence is only useful once a cutoff is chosen: below it, a word is presumed wrong. The
cutoff is measured, not guessed, on a public-domain calibration set held in a committed
manifest, and then applied to the 12 committed spike pages.

**A calibration run has happened, and its threshold does not hold.** See
[The measured cutoff](#the-measured-cutoff) below for what it measures and why it is not
adopted: the spike set falls well outside the calibration interval, and six books catch far
fewer errors than the set as a whole.

### Fetcher

`scripts/fetch_calibration_set.py` builds the set and commits only the manifest. Images and
texts stay in gitignored `tmp/ocr-calibration/` and are rebuilt from the pinned revisions and
hashes, so the manifest is the durable record:

```sh
# Curate first. The file is a JSON object {"books":[...]} naming public-domain scans and
# which validated pages of each to keep. Page selection and content tags are curation work,
# not something the API can infer, so this file is written by hand.
python3 scripts/fetch_calibration_set.py --sources tmp/calibration-sources.json
python3 scripts/fetch_calibration_set.py --manifest tests/fixtures/ocr-calibration/manifest.json
```

The second command is the rebuild path the scorer demands when a pinned file is missing: the
manifest exists, so `--sources` is ignored and the pages are refetched from the pinned Commons
checks. A page whose bytes, upload timestamp, or SHA-1 no longer matches is reported and
stopped, never silently rescored.

`--pack-images <archive>` copies the restored corpus into one deterministic archive and verifies
every image against its pin first, so what is packed is the verified corpus and not whatever
happens to be on disk. Names are sorted, entry timestamps and owners are fixed, and the gzip
header carries no time, so packing the same corpus twice produces the same bytes. The archive is
written beside its target and moved into place only once every image has checked out, so a refused
pack leaves no partial file and never replaces an existing archive. Nothing is uploaded: publishing the `ocr-calibration-v1` asset is
deferred by decision 14, so packing is a hand-run step, not a release pipeline.

### Measuring

```sh
python3 scripts/ocr_spike.py --calibration tests/fixtures/ocr-calibration/manifest.json
python3 scripts/ocr_spike.py --calibration <manifest> --ocr-page src-tauri/target/debug/ocr_page
```

The default reader is decision 13's `cargo run --manifest-path src-tauri/Cargo.toml
--features dev-tools --bin ocr_page`; `--ocr-page` names an already built binary instead. Each
page is read through the app's own OCR path, so the measurement uses the engine the app ships
with, `--psm 3 --oem 1` on `tessdata_fast`.

Every page's image, body, header, and footer text is checked against its SHA-256 before use.
Running heads are removed before alignment, and each page is aligned with
`SequenceMatcher(None, reference_words, ocr_words).get_opcodes()`: an `insert` block is OCR-only
wrong words, a `delete` block is reference-only omissions, and a `replace` block pairs words up
to the shorter side and counts the leftovers on both sides. An omission is an error no
confidence can catch.

Every distinct observed confidence is tried as a cutoff. A word is flagged **only** when its
confidence is strictly below the cutoff, so the lowest observed confidence is the "flag nothing"
cut and one value above the highest is added to make "flag everything" a candidate too. The
winner maximises `F2 = 5TP / (5TP + 4FN + FP)`, where TP are wrong words flagged, FN are errors
missed (omissions included), and FP are right words flagged; a tie goes to the lower cutoff. Catch rate is `TP / (TP + FN)`, flagged-word rate is
`(TP + FP) / total OCR words`, both with a 95% Wilson score interval, overall and per book, on
the calibration set and on the spike pages. A zero denominator is reported as `N/A`, never as
0% or 100%.

The normalisation rules the two sets are scored under are in
[`scripts/fetch_calibration_reference.py`](../scripts/fetch_calibration_reference.py) and
[`scripts/fetch_calibration_common.py`](../scripts/fetch_calibration_common.py) (the template
sets). They are:

**Templates.** Every template is classified by what it prints.

- *visible* keeps its text: `{{c}}`, `{{sc}}`, `{{right}}`, `{{block center}}`, `{{border}}`,
  and the `larger`/`smaller` family.
- *sized* keeps the text and drops the size: `{{fs|180%|AN INDEX}}` gives `AN INDEX` and
  `{{right|5|2em}}` gives `5`.
- *printing* prints the parameter the page shows: `{{SIC|tho|though}}` gives `tho`, `{{ls}}`
  gives a long s, and `{{hws|sleep|sleeping}}` gives `sleep-`.
- *spacing* prints blank space, so it is a word break: `{{gap}}`, `{{gap|3em}}`.
- *metadata* prints nothing whatever it carries: `{{pagequality}}`, `{{anchor}}`, `{{ts}}`,
  and `{{rh}}` in the body.
- *delimiter* opens or closes a block and prints nothing: `{{c/s}}`, `{{block center/s}}`,
  `{{border/s}}`.

A template outside the allowlist is refused with its page, and so is a visible template whose
parameters this reader cannot place, because guessing would put words in the reference that the
page never printed. A numbered field is positional, so `1=` and `2=` carry text rather than a
style, and only an identifier-shaped field is a named parameter, which keeps
`<poem style="...">` inside a parameter as text.

**Tables, links, and switches.** A wikitext table is refused with its page: its grammar spans
lines and sometimes sections, so converting it would mean guessing where one cell ends.
An external link (`[https://… label]`) is refused for the same reason, an unknown magic word
such as `__TOC__` is refused because the table it prints cannot be rebuilt, and a horizontal
rule prints no words, so it separates the text around it.

**Emphasis.** A run of two, three, or five apostrophes opens or closes italic or bold and prints
nothing; four print one apostrophe, and a longer run prints the excess over five. A single
apostrophe inside a word, as in `don't`, is printed text and survives. A `<nowiki>` span is set
aside before these rules and restored after the entities, because it prints its contents
literally.

**Entities.** Every named, decimal, or hexadecimal HTML entity MediaWiki recognises is decoded
with the standard library's HTML5 table, so `&eacute;` becomes `é`: an entity stands for a
printed character, and decoding it reproduces the page. A reference the table cannot resolve is
refused rather than left as literal text.

**The rest.** Long s and the ligatures fold to plain letters; a hyphen at a line ending — and a
`<br>`, which is a line break — rejoins the word it splits; `<ref>` bodies are appended once at
the end of that page in printed order; and reference words are whitespace-delimited tokens that
keep their case and punctuation.

Report here when a run exists: the chosen threshold, the per-book table for both sets, the
method above, and the intervals. The threshold holds only when both overall catch rates are
defined and the spike share falls inside the calibration interval; if it does not, the plan
requires reporting that to the user before M2c adopts anything.

### The measured cutoff

Measured 2026-12-12 on the 135-page committed manifest, through
`src-tauri/target/debug/ocr_page`, with the 12 committed spike pages scored at the same
cutoff. The full run is committed at
[`tests/fixtures/ocr-calibration/report.json`](../tests/fixtures/ocr-calibration/report.json).

| Set | TP | FN | FP | Errors | OCR words | Catch rate (95% CI) | Flagged rate (95% CI) |
|---|---|---|---|---|---|---|---|
| Calibration | 4195 | 1884 | 5169 | 6079 | 37906 | 69.01% (67.83-70.16) | 24.70% (24.27-25.14) |
| Spike | 71 | 162 | 149 | 233 | 1604 | 30.47% (24.92-36.66) | 13.72% (12.12-15.49) |

**The chosen cutoff is 0.9313.** It maximises F2 over every distinct confidence in the set.

It does **not** hold. The rule in [the pipeline plan](../plans/2026-11-07-m2a-ocr-pipeline.md) is
that the spike set's share of errors caught falls inside the calibration set's interval, and here
it does not: 30.47%, against 67.83-70.16%. The two sets do not agree on how often a wrong word
carries low confidence.

That plan also names four cases that go to the user before M2c adopts a value. Two of them
apply here:

- The spike set falls outside the calibration interval, as above.
- Some books catch far fewer errors than the rest. Six of the seventeen sit below the
  calibration set's lower bound: An Index of Prohibited Books 15.34%, The Clipper Ship Era
  59.03%, Some Aspects of the Victorian Age 61.70%, Washington's State of the Union 61.61%,
  The Doctrine of State Rights 63.64%, and Sturla the Historian 67.61%. The set's own pages
  therefore do not behave alike.

The other two cases do not apply: the cutoff catches 4195 errors, and the calibration interval
does not include zero. The flagged-word rate is reported because the method asks for it, not
because it blocks adoption: at this cutoff 24.70% of all OCR words would be flagged for review.

**Decision (2026-12-12): the cutoff is not adopted as a global default.** M2c ships
low-confidence highlighting **off by default**, **per book**, with a sensitivity control that
re-renders the stored per-word `conf` values; changing it never re-runs OCR. The measured value
is the starting point for that control, not a constant the app applies. The four escalation
cases above were reported to the user, and this is the outcome. The implementation plan is
[M2c highlighting controls and curator correction](../plans/archive/completed/2026-12-13-m2c-highlighting-and-correction.md).

### Second signals

A lexicon (out-of-vocabulary) check was measured on 2026-12-12 over the same 135 pages, using
the macOS Webster's Second word list with British spellings and regular inflections folded in.
It does not earn a place:

| Signal | Catch | Flagged | Precision | TP | FP |
|---|---|---|---|---|---|
| Confidence < 0.9313 | 69.01% | 24.70% | 44.80% | 4195 | 5169 |
| Lexicon alone | 27.41% | 6.67% | 65.93% | 1666 | 861 |
| Confidence OR lexicon | 69.86% | 25.95% | 43.18% | 4247 | 5588 |

The reason is redundancy: 1614 of the 1666 wrong out-of-vocabulary words are already below the
cutoff, so ORing the two adds 52 true positives and 419 false positives. Alone, the lexicon flags
2.61% of correct words and catches 33.68% of the catchable errors, but its per-book precision
ranges from 12.5% (*Marriage as a Trade*) to 100% (*Washington*), and it does not rescue the
low-catch books: it finds 6.2% of *An Index*'s catchable errors and 13.8% of *The Clipper Ship
Era*'s. No combination beats the cutoff's F2 of 0.6228; the best OR is 0.6218.

The next candidates are line-level confidence and a second OCR method; both are recorded in
[`to_do.md`](../to_do.md).

Two earlier runs were recorded here and both were wrong, for different reasons. The first, at
0.9454, counted printed words the reference normaliser was discarding as OCR errors: it reported
8157 errors and a 31.21% flagged rate. The second, at 0.9324, fixed that but still aligned with
`SequenceMatcher`'s autojunk heuristic, which stops matching any word that appears in more than
one percent of a page, so `the` and `and` were dropped from the alignment on every long page and
the pairing was not the best one. Disabling the heuristic moved the counts again, and added
Sturla the Historian to the books below the bound. The numbers above are the ones this branch
stands behind; no production cutoff is set by them.

Per-book detail is in the committed report, and the scorer prints it as its own per-book
table. The 96 running-head and page-number lines it removed, and the pages they came from,
are in the same report's `audit` list, so the alignment is auditable page by page.

## Bumping

1. Change the version and SHA-256 in `build_tesseract.sh`. Check the hash against the
   project's published checksum or signature where one exists. zlib's current hash matches
   zlib.net. Leptonica, libjpeg-turbo, libtiff, and libwebp publish checksums or signatures for
   their release archives, but the current hashes were taken on download over HTTPS and not yet
   checked against them. Do that at the next bump. Tesseract and libpng come from GitHub tag
   archives, which have no published checksum.
2. Run the script locally, and let the `Tesseract build` workflow pass on all three platforms.
   Merge the PR, because the publish job runs only from `main`. Then publish a new release tag.
   In a follow-up PR, point `scripts/fetch_tesseract.sh` and the constants in
   `src-tauri/src/ocr/tesseract.rs` at that tag, and update the expected `id()` in its tests.
   The full sequence is the
   [Tesseract bump policy](ci-and-hooks.md#tesseract-bump-policy).
3. Rerun the spike, `python3 scripts/ocr_spike.py` with the flags in its `--help`, and record any
   change in the table above. The page images must be rebuilt first; the fixtures README has the
   recipe.
4. A new engine id redoes OCR for every book, as the plan's skip rule requires, so note the bump
   in the changelog.
5. `ci/bundled-c.toml` reads these pins, so the `bundled-c-cves` job checks the new versions
   against the NVD on the PR.
