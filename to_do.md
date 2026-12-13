# Scriptorium backlog

Last reviewed: 2026-12-12

Agents: start at **Next Up** (3–5 pointer lines). Detail lives in linked plans, not here.
Policy: [`policies/plans-and-todos.md`](policies/plans-and-todos.md).

## Next Up (keep 3–5; pointers only — not full checklists)

- [M1 follow-ups](plans/2026-11-02-m1-followups.md) — manual script (macOS exhaustive, A9 Dulac), Windows WebView2 release build, ADR-0001 open platform items, layout default
- [Drop the openjpeg-sys patch](#unplanned--small) — when an `openjpeg-sys` release bundles OpenJPEG 2.5.4
- [M1.5 PDF import](plans/2026-11-07-m15-pdf-import.md) — merged in #82; manual checks in M1 follow-ups
- [M2a OCR engine and pipeline](plans/2026-11-07-m2a-ocr-pipeline.md) — Phases 1–3 merged (Phase 3 in #86, #93, #96, #98); Phase 4 chunk 1 merged in #100; chunk 2 in #101; chunk 3 in #103; chunk 4 in #104; chunk 5 in #106; chunk 6 in #114; chunk 7 merged in #116 with the calibration set and threshold; chunk 8 docs and parent audit done; the manual Dulac run and packaged-app smoke test remain; the measured threshold does not hold (see [docs/ocr.md](docs/ocr.md))

## Active plans

| Plan | Status | Note |
|---|---|---|
| [Product roadmap](plans/2026-08-23-product-roadmap.md) | living | M0–M8 horizon; not a task queue |
| [M1 follow-ups](plans/2026-11-02-m1-followups.md) | in-progress | Manual and platform remainder after 0.2.0 |
| [M1.5 PDF import](plans/2026-11-07-m15-pdf-import.md) | in-progress | pdfium rasteriser, PDF originals, plain text under `ocr/` |
| [M2a OCR engine and pipeline](plans/2026-11-07-m2a-ocr-pipeline.md) | in-progress | engine spike, bundled OCR, background job, `ocr/` v1 with boxes |
| [M2a Phase 4: OCR job](plans/2026-11-23-m2a-phase4-ocr-job.md) | in-progress | Chunk 1 merged in #100; chunk 2 in #101; chunk 3 in #103; chunk 4 in #104; chunk 5 in #106; chunk 6 in #114; chunk 7 corpus and threshold merged in #116; chunk 8 docs and parent audit done; the manual Dulac run and packaged-app smoke test remain before archival |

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
- **M2c: highlighting controls** — low-confidence highlighting ships off by default, per
  book, with a user-adjustable threshold that re-renders the stored `conf` values (no re-OCR).
  The measured cutoff is a starting point, not a default. Decision recorded 2026-12-12.
- **OCR second-signal evaluation** — the lexicon/OOV check was measured (2026-12-12) and does
  not earn a place: it is redundant with confidence and adds false positives (see
  [docs/ocr.md](docs/ocr.md#second-signals)). Next: line-level confidence and a second method —
  another Tesseract configuration (`tessdata_best`, PSM or preprocessing) or an engine such as
  PaddleOCR or EasyOCR. For the second method, score the hard pages (Dulac, small caps,
  decorative type) on CER/WER, its incremental catch and flags over confidence, runtime, binary
  size, licence, and language coverage; compare an offline cross-check with bundling it. The
  engine comparison also covers average confidence, words one misses that the other writes, and
  disagreements. Ship only what passes the same catch/flag reporting.
- **Dulac 202-page OCR verification** — import the Dulac book in the packaged app, record total
  OCR time, app peak memory, and the Tesseract children's working set while the reader stays
  responsive; cancel mid-run and resume; score the preserved package on its 6 ground-truth pages
  (and the Princess package on its 6) and record CER/WER in
  [docs/ocr.md](docs/ocr.md#scoring-a-book). Shares the manual session with the packaged-app
  smoke test and the M1 A9 measurements.
- **Packaged-app smoke test for #116** — open the largest realistic book in the packaged app,
  turn and save, reopen it, and run OCR; report the result. Phase H of the archived calibration
  plan; the caveat stays open until it runs.
- **Split `scripts/ocr_calibration.py`** — the scorer is 747 lines under a
  `# policy:file-size allow=750` marker. The next change to it should move the running-head
  rules and `apply_reviewer_marks` into their own module, which first needs `OcrWord` moved out
  of the scorer to break the import cycle. From the archived calibration plan.
- **Cap decoded scan size** — Cap decoded scan size (createImageBitmap resize) so huge scans don't spike memory — CodeRabbit #68.
- **Sonar backlog (22 local issues)** — all in template hook and CI scripts (complexity, regexes, duplicated literals). See
  `tmp/sonar-latest-issues.md` after a scan.

- **Grey+alpha JPEG 2000 fixture** — the transparency refusal test depends on macOS `sips`
  writing two components. Generate a two-component JP2 in-test (or check in a tiny fixture)
  so it runs on every OS. From CodeRabbit on PR #65.

- **Better in-app menu** — replace the current menu with a clearer, fuller in-app menu.
- **Book home screen** — when a book is open, its home screen should look better, for example a
  closed book with an on-screen menu.
- **Less intrusive reader controls** — make UI elements such as the bottom slider bar less
  intrusive. Consider hiding them when the mouse is still or away from them, possibly as a user
  setting.

## Icebox

Pointers only — promote via [`prompts/backlog-to-plans.md`](prompts/backlog-to-plans.md) or move to
[`plans/deferred/`](plans/deferred/) when a real plan exists.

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
- **cargo Dependabot cooldown** — keep cargo `cooldown.default-days: 7` (version updates only;
  security updates ignore cooldown). Version updates moved to a monthly, grouped schedule
  for all ecosystems on 2026-10-27. Daily
  `schedule.interval` rejected 2026-10-24 as too noisy for version-update PRs. Revisit only if
  another RustSec advisory turns `Dependency audit` red before a Dependabot security PR exists.
  Manual path: [CI & hooks → when audit goes red](docs/ci-and-hooks.md#when-dependency-audit-goes-red)
