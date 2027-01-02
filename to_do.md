# Scriptorium backlog

Last reviewed: 2026-12-31

Agents: start at **Next Up** (3–5 pointer lines). Detail lives in linked plans, not here.
Policy: [`policies/plans-and-todos.md`](policies/plans-and-todos.md).

## Next Up (keep 3–5; pointers only — not full checklists)

- [M1 follow-ups](plans/2026-11-02-m1-followups.md) — manual/platform checks after 0.2.0
- [M2a OCR engine and pipeline](plans/2026-11-07-m2a-ocr-pipeline.md) — Phase 4 done; remaining follow-ups are the language manager and alternate engines; the measured threshold does not hold (see [docs/ocr.md](docs/ocr.md))
- [Save folder picker](plans/2026-12-19-save-folder-picker.md) — user-selectable library root implemented; manual acceptance matrix pending owner walk before archive
- [Release and distribution](plans/2026-12-21-release-and-distribution.md) — unsigned 0.3.0 is published; signing, notarization, and the Store remain
- [Decoded scan cap](plans/2026-12-26-decoded-scan-cap.md) — host-decode feasibility: PNG/baseline JPEG streaming passes, WebP pinned decoder is full-frame; next: EXIF fallback decision, host-decode design/WebP decision, WebKitGTK prefetch

## Active plans

| Plan | Status | Note |
|---|---|---|
| [Product roadmap](plans/2026-08-23-product-roadmap.md) | living | M0–M8 horizon; not a task queue |
| [M1 follow-ups](plans/2026-11-02-m1-followups.md) | in-progress | Manual/platform remainder after 0.2.0 |
| [M1.5 PDF import](plans/2026-11-07-m15-pdf-import.md) | in-progress | pdfium rasteriser, PDF originals, plain text under `ocr/` |
| [M2a OCR engine and pipeline](plans/2026-11-07-m2a-ocr-pipeline.md) | in-progress | engine spike, bundled OCR, background job, `ocr/` v1 with boxes; Phase 4 and the manual run done, follow-ups remain |
| [Save folder picker](plans/2026-12-19-save-folder-picker.md) | in-progress | user-selectable library root (Documents default, no file moves, remembered in `state.json`); manual acceptance matrix pending owner walk before archive |
| [Release and distribution](plans/2026-12-21-release-and-distribution.md) | approved | unsigned 0.3.0 is published; signing, notarization, and the Store remain |
| [Decoded scan cap](plans/2026-12-26-decoded-scan-cap.md) | in-progress | measurements and host-decode feasibility recorded (PNG/baseline JPEG pass, WebP limit); EXIF fallback, host-decode design, WebKitGTK prefetch remain |

## Unplanned / small

- **Drop the openjpeg-sys patch** — `src-tauri/Cargo.toml` patches `openjpeg-sys` 1.0.12 to a fork commit that bundles OpenJPEG 2.5.4 (fixes CVE-2025-54874). Upstream PR [Enet4/openjpeg-sys#5](https://github.com/Enet4/openjpeg-sys/pull/5) asks for a release with 2.5.4. When one ships, bump the crate, delete the `[patch.crates-io]` block, and update `THIRD_PARTY_NOTICES.md`.
- **Calibration reference: figure captions** — `{{fis|caption=...}}` prints a caption under a figure, but the reader treats `fis` as furniture and drops it, so a caption would be lost from the reference. No page in the committed 135-page corpus uses one. Fix by giving `fis` a caption-printing rule when a calibration page that carries one is added. See
  [`scripts/fetch_calibration_common.py`](scripts/fetch_calibration_common.py) `METADATA_TEMPLATES` and [`scripts/fetch_calibration_reference.py`](scripts/fetch_calibration_reference.py) `_printed_word`.
- **Calibration reference: parameter-name edge shapes** — `_template_fields` numbers bare
  fields independently and keeps empty positions, which matches MediaWiki for every shape the
  corpus uses. Three name shapes still differ: `-1=` and `0.5=` are passed through as text where
  MediaWiki reads a name, `0001=` is refused where MediaWiki reads position 1, and a template
  whose own source prints an unguarded `{{{n}}}` fallback (as `fs` does when its text parameter is
  unset) resolves to nothing here rather than to that fallback. No page in the committed 135-page
  corpus uses any of them. Fix by normalising a leading-zero name before the bound and treating a
  signed or fractional name as a name. See
  [`scripts/fetch_calibration_reference.py`](scripts/fetch_calibration_reference.py)
  `_template_fields`.
- **Reader interaction polish (M7)** — hide the scrubber when idle (spacebar or a faint button
  reveals it), mouse-wheel paging, clickable page numbers, and a magnifier/pinch zoom. See the
  [2026-12-13 feedback assessment](assessments/2026-12-13-reader-feedback.md).
- **Library home and public mode (M5)** — open on the bookshelf instead of the last book; a
  public mode that never remembers the last place; a spine-style bookshelf. The shelf should
  look like a real bookshelf: books in the library folder stand face-on with their titles
  shown, under the same woodgrain and lighting as the reading view. Startup scan, inventory,
  and remove are already in M5. See the assessment.
- **OCR second-signal evaluation** — the lexicon/OOV check was measured (2026-12-12) and does
  not earn a place: it is redundant with confidence and adds false positives (see
  [docs/ocr.md](docs/ocr.md#second-signals)). Next: line-level confidence and a second method —
  another Tesseract configuration (`tessdata_best`, PSM or preprocessing) or an engine such as
  PaddleOCR or EasyOCR. For the second method, score the hard pages (Dulac, small caps,
  decorative type) on CER/WER, its incremental catch and flags over confidence, runtime, binary
  size, licence, and language coverage; compare an offline cross-check with bundling it. The
  engine comparison also covers average confidence, words one misses that the other writes, and
  disagreements. Ship only what passes the same catch/flag reporting.
- **Release build on macOS SDK 27.2** — `pnpm tauri build` fails with `mis-aligned LINKEDIT
  string pool` because Cargo's default `-C strip=debuginfo` corrupts proc-macro dylibs. Build
  with `CARGO_PROFILE_RELEASE_STRIP=none`; revisit when Rust or Xcode changes. The 2026-12-13
  packaged app used that override.
- **Split `scripts/ocr_calibration.py`** — the scorer is 747 lines under a
  `# policy:file-size allow=750` marker. The next change to it should move the running-head
  rules and `apply_reviewer_marks` into their own module, which first needs `OcrWord` moved out
  of the scorer to break the import cycle. From the archived calibration plan.
- **Sonar backlog (22 local issues)** — all in template hook and CI scripts (complexity, regexes, duplicated literals). See
  `tmp/sonar-latest-issues.md` after a scan.

- **Grey+alpha JPEG 2000 fixture** — the transparency refusal test depends on macOS `sips`
  writing two components. Generate a two-component JP2 in-test (or check in a tiny fixture)
  so it runs on every OS. From CodeRabbit on PR #65.
- **Document where books (and their OCR text) are kept** — asked by the owner 2026-12-18: "do books get saved with
  their OCR text? where?", and the answer has no user-facing home. It is developer-documented
  ([`docs/book-format.md`](docs/book-format.md) for the package layout, including `ocr/`) but
  never stated for users. Add: (a) a short help block on the **Open book** page when no book is
  loaded — the app *copies* each new book into a folder under the user-selectable library root
  (by default `<Documents>/Scriptorium`; falling back to the app data directory's `books/`:
  `~/Library/Application Support/dev.scriptorium.app/books/`,
  `%APPDATA%\dev.scriptorium.app\books\`, `~/.local/share/dev.scriptorium.app/books/`), and the
  folder keeps everything, the recognised text under `ocr/` included, so it survives the app being
  reinstalled and needs no OCR re-run. Moving a book between machines as a single file is the
  planned `.scriptorium` package (a zip of that folder; see
  [`docs/book-format.md`](docs/book-format.md)) — **planned, not built**: today copying the folder
  is the way. Say which is which, so the help does not promise an export that does not exist yet;
  the roadmap item lives under M5. (b) A sentence or two in the repo README pointing at
  [`docs/book-format.md`](docs/book-format.md). Spell the identifier out — the owner could not
  find the folder because nothing there is named "Scriptorium", and "bundle identifier" means
  nothing to a user. Do not let the in-app text drift from the developer doc.
- **Better in-app menu** — replace the current menu with a clearer, fuller in-app menu.
- **Book home screen** — when a book is open, its home screen should look better, for example a
  closed book with an on-screen menu.
- **Less intrusive reader controls** — make UI elements such as the bottom slider bar less
  intrusive. Consider hiding them when the mouse is still or away from them, possibly as a user
  setting.
- **Jump to a page by number** — type a page number in the reader and go straight there
  (owner request 2026-12-21).
- **Warmth setting** — let the reader set the page warmth in a settings menu. The lamplit
  paper is quite warm, which also lowers text contrast; it may be part of why PDF text
  looks fainter than the source. Owner request 2026-12-21; relates to the PDF fidelity note
  in the [manual-pass assessment](assessments/2026-12-21-m2b-manual-pass.md).
- **Reader search/text polish (M2b manual pass)** — brighter hit marks, faint marks for the
  typed word on the current page, an option to search only the visible pages, a select-mode
  cushion and a clearer toggle, a curator line-break option, a clearer single-PDF import, and
  two suspected bugs (merge-next-line display, marks not restored after a cancelled peek).
  See the [manual-pass assessment](assessments/2026-12-21-m2b-manual-pass.md).
- **Search results placement** — the results dropdown covers the right-hand page once there
  are more than a few hits. It is capped short for now; a docked right panel (like notes),
  a top panel with the book resized, or a user-resizable dropdown are the candidates.
- **Bump the pinned Rust toolchain to current stable (1.101.0)** — `rust-toolchain.toml` pins 1.96.0. Bump it in its own PR, verify CI and release builds, then drop the temporary `cargo-platform` 0.3.3 lock pin and allow 0.3.5 (a plain `cargo update` re-resolves it and fails the 1.96 MSRV check).

## Icebox

Pointers only — promote via [`prompts/backlog-to-plans.md`](prompts/backlog-to-plans.md) or move to
[`plans/deferred/`](plans/deferred/) when a real plan exists.

- **Dockable panes manual + E2E walk** — owner dev-build walk (dock sides, both open, narrow/overlay fallback, keyboard/focus, reduced motion) and an `e2e`-labeled Linux E2E run from the [dockable panes plan](plans/archive/completed/2026-12-18-dockable-reader-panes.md)
- **Printed page-number extraction** — read the page numbers printed on the scans or PDFs and show them in brackets beside the app's page numbers (or under the scrubber), so navigation can use the book's own numbering. Needs OCR of the page margin plus a per-book mapping; later (owner request 2026-12-21).
- **E2E mutation checks** — one deliberately broken labeled run should prove the launch canary and a scenario fail on a real defect → [E2E plan](plans/archive/completed/2026-12-21-e2e-smoke-testing.md)
- **E2E stability gate and budget** — ten consecutive green Linux runs, and recorded warm and cold runtime → [E2E plan](plans/archive/completed/2026-12-21-e2e-smoke-testing.md)
- **Windows E2E** — blocked on hosted runners: WebView2 there refuses msedgedriver's remote-debugging port. Needs a self-hosted interactive Windows runner, or the tauri-service embedded provider (which needs Tauri plugins in the app) → [E2E plan](plans/archive/completed/2026-12-21-e2e-smoke-testing.md)
- **OCR language manager** — 14 bundled languages (37.8 MB), plus download or install more
  from Settings, per-book languages → [M2a plan](plans/2026-11-07-m2a-ocr-pipeline.md) follow-ups
- **PaddleOCR spike** — score PaddleOCR mobile (ONNX) against Tesseract on the hard pages and
  non-Latin scripts → [M2a plan](plans/2026-11-07-m2a-ocr-pipeline.md) follow-ups
- **In-app help menu** — show the user docs in the app, starting with where OCR is weak →
  [M2a plan](plans/2026-11-07-m2a-ocr-pipeline.md)
- **Second skin (Gallery Daylight, mockup B) + skin picker** — M7 →
  [`design/DESIGN.md`](design/DESIGN.md#skins)
- **Later product (M1.5–M8)** — PDF import, OCR and curator-supplied text (M2), bookshelf
  inventory and `.scriptorium` export/import (M5), expandable
  annotations and curator detail views (M6), fullscreen page view and deep zoom (M7), text/hybrid
  modes, library, polish, web/IIIF →
  [roadmap](plans/2026-08-23-product-roadmap.md)
- **cargo-audit unmaintained warnings** — 6 warnings, `cargo audit` still exits 0 in
  `src-tauri`: `proc-macro-error` 1.0.4 via glib-macros → glib → gtk → tauri
  (`RUSTSEC-2024-0370`, Linux-only target tree, no patched release; advisory alternatives are
  `manyhow` and `proc-macro2-diagnostics`), and `unic-char-property`, `unic-char-range`,
  `unic-common`, `unic-ucd-ident`, `unic-ucd-version` 0.9.0 via urlpattern → tauri-utils.
  Do **not** add them to `audit.toml` — that file is for vulnerabilities with a dated excuse,
  and ignoring a warning changes nothing. Re-check when those parents drop them.
- **`domutils` 4 upgrade** — three open Dependabot alerts (#43, #46, #47) are dev-only via WebdriverIO → Cheerio 1.2.0, which still requires `domutils ^3.2.2`; revisit when Cheerio supports domutils 4 / domhandler 6 (forcing 4.1.2 fails with `adapter.isTag is not a function`).
- **cargo Dependabot cooldown** — keep cargo `cooldown.default-days: 7` (version updates only;
  security updates ignore cooldown). Version updates moved to a monthly, grouped schedule
  for all ecosystems on 2026-10-27. Daily
  `schedule.interval` rejected 2026-10-24 as too noisy for version-update PRs. Revisit only if
  another RustSec advisory turns `Dependency audit` red before a Dependabot security PR exists.
  Manual path: [CI & hooks → when audit goes red](docs/ci-and-hooks.md#when-dependency-audit-goes-red)
