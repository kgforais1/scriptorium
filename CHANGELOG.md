# Changelog

All notable **user-facing** changes are documented here.
Developer-only detail lives in [`CHANGELOG.dev.md`](CHANGELOG.dev.md).
See [`policies/changelog-conventions.md`](policies/changelog-conventions.md).

The format follows [Keep a Changelog](https://keepachangelog.com/), and this project
uses [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Changed
- Scriptorium is licensed under the GNU Affero General Public License v3.0 (`AGPL-3.0-only`). See `LICENSE`.

### Fixed
- The install notes point Windows and Linux x86-64 readers at the packages on the latest release. Version 0.3.0 publishes the Apple silicon DMG, the Windows installer, and the Linux `.deb` and AppImage.

## [0.3.0] - 2026-12-25

### Added
- The text and notes panels can dock to the left, right, or bottom of the reader, and both can stay open at once (Text above Notes when they share a side, side by side along the bottom). The book canvas resizes to the remaining space, a narrow window lets the panel float over the book instead of squeezing it, and each panel header has **Left**, **Bottom**, and **Right** dock buttons. Open state and dock positions are remembered per book. Open panels no longer cover the header controls, and the page no longer draws beneath the header and bottom bar ([plan](plans/archive/completed/2026-12-18-dockable-reader-panes.md)).
- You can resize the text and notes panels by dragging the divider at their edge, or with the arrow keys when the divider has focus. Panels that share an edge have a second divider between them. Double-click a divider to restore the default size. Sizes are remembered per book.
- Closing the text panel or the book, pressing Escape, or switching its page with unsaved edits now asks before discarding them.
- A text panel beside the book (**Text → Show text**) shows published text and an **Original OCR** view with per-word confidence. Optional, per-book **Highlight uncertain words** starts at confidence 0.9313, shows flagged counts and percentages, marks words with colour and underline, and re-renders stored confidence without running OCR.
- You can correct text in the panel (edit, split, merge, add, remove, duplicate, reorder words and line breaks), import a UTF-8 `.txt` up to 1 MiB, restore from bounded history, mark pages reviewed, skip or allow OCR, and repair malformed page files with a backup and receipt. Corrections never overwrite the OCR layer.
- The app bundle now includes the Tesseract OCR sidecar and its English language data.
- Books are recognised automatically after import. The reader header shows progress, "Stopping…", "Text ready" (with a failed-page count), "Text incomplete, N pages left", "Reading text in another window", or why recognition is unavailable, and a **Text** menu offers **Recognise text again**, **Stop**, and **Resume**. Opening an existing book does not start OCR; **Resume** runs its unfinished pages.
- You can now make a book from a PDF. Choose a folder that holds the PDF, alone or with images. Each page of the PDF becomes one page of the book, drawn at up to 300 DPI, and the PDF itself is kept with the book. Any text in the PDF is saved for search later. Password-protected PDFs are refused with a clear message, and a book may have at most 100000 pages.
- GitHub Releases carry the Apple silicon `.dmg`, the Windows NSIS installer, and the Linux x86-64 `.deb` and AppImage. The packages are unsigned. The README and the getting-started guide explain how to open them.
- You can now choose where new books are saved. On first run Scriptorium creates `<Documents>/Scriptorium` (falling back to its app-data `books/` folder when Documents cannot be used); the home screen shows the current folder and offers a **Change…** button. Changing the folder affects new imports only — existing books stay where they are and keep opening and saving normally. If the saved folder is missing, the home screen shows the remembered folder; if `state.json` is unreadable it shows the error instead. Either way it offers **Retry** and **Choose folder** ([plan](plans/2026-12-19-save-folder-picker.md)).
- Search and copy the recognised text in the reader. A search field in the header (Cmd+F on a Mac, Ctrl+F elsewhere) lists matches with their page label and a snippet, jumps to a match, and steps through them. **Select text** in the **Text** menu makes the page text selectable and copyable. Both use the published text (your correction, then OCR, then PDF), and matches are marked on the scan (a page with no positioned words, such as a PDF-only page, still jumps but shows no mark). Match highlights are brighter, the current match stays clearly stronger than the others, and the **Text** menu's **Select text** item shows a checkmark while it is on. Hit marks stay on the pages after you dismiss the results list, until you change or clear the query.

### Changed
- A page label (`pageLabel`) may be at most 256 characters; longer labels are rejected when a package is validated or opened.

### Fixed
- Turning a page no longer shows a sudden step in the shading along the fold when you let go of a held drag at the end of a turn, in both directions. The turning page's shadow on the page it lands on now fades out as the page settles instead of vanishing with it. The shading band along the fold is also softer than before — on the turning page and on the resting pages — and it fades in over a slightly wider strip ([plan](plans/archive/completed/2026-12-16-page-shading-release-fix.md)).
- The reader clears a page's "did not load" note once that page loads after all, for example after the graphics context comes back. A whole-scene error note also clears once a later resize or scene change works.

### Security
- The `serde_json` crate is now 1.0.157. Reading a JSON document into a `Value` from
  untrusted input could overflow the stack ([RUSTSEC-2026-0650](https://rustsec.org/advisories/RUSTSEC-2026-0650)),
  and a `RawValue` nested inside a map skipped JSON validation
  ([RUSTSEC-2026-0649](https://rustsec.org/advisories/RUSTSEC-2026-0649)). Both are fixed by
  refusing nested raw values rather than re-interpreting them, so a hand-edited book file
  can no longer do either ([#117](https://github.com/kgforais1/scriptorium/pull/117)).
- JSON Schema validation no longer links an HTTP client or AWS-LC. Book schemas are compiled from files embedded in the binary. Desktop builds do not link `reqwest`. Android and iOS still link Tauri's `reqwest` (no `rustls`, no AWS-LC).
- JPEG 2000 decoding now uses OpenJPEG 2.5.4, which fixes CVE-2025-54874.
- The `url` crate is now 2.5.9, which fixes a stack overflow on nested `blob:` URLs (RUSTSEC-2026-0592).
- The `cookie` crate is now 0.18.3, which fixes private cookie nonces that could repeat after a fork (RUSTSEC-2026-0594).
- The bundled OCR engine is now Tesseract 5.5.4, which fixes security issues in 5.5.3. OCR now ships, so when recognition next runs on a book OCRed by an older engine, the new engine id redoes it.

## [0.2.0] - 2026-11-02

### Added
- The app bundle now ships `THIRD_PARTY_LICENSES.generated.md`, which lists the licences of the Rust and npm packages Scriptorium uses, next to `THIRD_PARTY_NOTICES.md` and `LICENSE`.
- Scriptorium has its own app icon: an open book with a gold quill, in the Lamplit colours.
- Scriptorium is licensed under the PolyForm Shield License 1.0.0. Anyone may use it free, including companies, but nobody may use it to provide a product that competes with it or with any product the licensor provides using it. See `LICENSE`.
- Books open in a page-turning reader. A header shows the title, the page indicator, and **Close book**.
- A bottom bar offers **Previous**, a **Go to page** scrubber, **Next**, and **Notes**.
- Turn pages with the keyboard.
- The reader honours the reduced-motion setting and turns pages without animation.
- You can now open a folder of scanned pages, turn it into a book, and page through it with the buttons or the arrow keys. Scriptorium remembers your page and reopens the book where you left off. Errors such as an empty folder or a damaged book now show a clear message.
- Book package format version 2: a package can keep the untouched original of each converted page under `originals/`. Version 1 packages still open. See [`docs/book-format.md`](docs/book-format.md).
- Public repository posture: [`SECURITY.md`](SECURITY.md) for vulnerability reporting; README reflects public/early-dev status.
- Tauri 2 desktop shell (Vite + React + TypeScript) at repo root; book package format v1 spec and JSON Schema ([`docs/book-format.md`](docs/book-format.md), [`docs/book-format.v1.schema.json`](docs/book-format.v1.schema.json)); Rust types + schema-bind test; deterministic fixture generator.

### Changed
- GitHub repository ownership transferred to [`kgforais1/scriptorium`](https://github.com/kgforais1/scriptorium); security reporting links updated in [`SECURITY.md`](SECURITY.md).
- CI dependency audit is a merge gate (`Dependency audit` job); see [`docs/ci-and-hooks.md`](docs/ci-and-hooks.md).
- Book package schema tightened: page images must be at least 1×1; page `file` paths reject traversal/absolutes (including `.` / `..` segments and trailing periods); book `id` and page path components reject Windows-reserved device names; page paths must be unique case-insensitively; `title`/`rights`/`attribution` length bounds and `pages` capped at 100000; numeric fields bounded to Rust integer ranges; book `id` constrained to a portable library directory slug; unknown JSON keys rejected at deserialize; `createdAt`/`updatedAt` must be RFC 3339; loaders must clamp or reject out-of-range `lastReadPage` and enforce `pages[i].index == i` / non-zero `byteSize` ([`docs/book-format.md`](docs/book-format.md)).
- Book format v1 evolution: because loaders reject unknown keys, adding any new `meta.json` field requires a `formatVersion` bump (not silent additive extension) ([`docs/book-format.md`](docs/book-format.md#evolution-rule)).

### Fixed
- The macOS app is signed ad hoc. macOS no longer calls the downloaded app damaged, and lets you open it through **Privacy & Security → Open Anyway**.

## [0.1.2] - 2026-08-23

### Added
- CI fast lane (`.github/workflows/ci.yml`): policy, lint/complexity, basedpyright, pytest coverage, gitleaks.
- Security slow lane (`.github/workflows/security.yml`): Semgrep on PRs, TruffleHog weekly.
- Pre-push **basedpyright** typecheck; install with `--hook-type pre-push`.
- Roadmap **M0.5** harness follow-ups (TS/Rust CI, coverage gates, CodeQL/Dependabot).
- `docs/ci-and-hooks.md`, `pyproject.toml`, `pyrightconfig.json`, gitignored `tmp/`.

### Changed
- Ruff enforces complexity (`C901`, branches, statements) per file-size policy.
- `VERSION` → 0.1.2.

## [0.1.1] - 2026-08-23

### Added
- Product roadmap (M0–M8): scan viewer, OCR-aware scans, text/hybrid modes, library,
  authoring/hotspots, polish, platform/interop — [`plans/2026-08-23-product-roadmap.md`](plans/2026-08-23-product-roadmap.md).
- Active MVP scaffold plan and root backlog [`to_do.md`](to_do.md).
- Domain inventory for virtual books / flipbooks / OCR / annotations
  (`inventory/virtual-books-flipbook.md`).

### Changed
- Harness trimmed to standard secret hygiene only; unused domain-specific data-gate
  prompts, policies, hooks, and CI examples removed. Project profile captured for
  Scriptorium (Tauri-first virtual book app).

## [0.1.0] - 2026-08-23

### Added
- Initialized **Scriptorium** from `kgrizz-git/project-seed-template` (harness baseline:
  prompts, policies, hooks, CI examples, inventories). Private GitHub remote created;
  full project bootstrap still pending.
