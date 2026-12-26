# Developing Scriptorium

Last reviewed: 2026-12-25

How to build Scriptorium from source, run its tools, and find your way around the repository.
Agents start at [`AGENTS.md`](../AGENTS.md).

## Prerequisites

- **Rust** — install via [rustup](https://rustup.rs); `cargo` and `rustc` must be on `PATH`.
- **Node + pnpm** — Node 24.15.0 or later (`engines` in `package.json`; `.nvmrc` selects Node 24);
  enable pnpm with `corepack enable` (preferred) or `npm i -g pnpm`.
- **Webview** — the OS-native webview Tauri renders into:
  - macOS: built-in WKWebView (no extra install)
  - Linux: `webkit2gtk` (distro package, e.g. `libwebkit2gtk-4.1-dev`)
  - Windows: WebView2 (ships with modern Windows; Evergreen bootstrapper otherwise)
- **cargo-about** — `pnpm tauri build` first checks that `THIRD_PARTY_LICENSES.generated.md` is
  current, and fails with a clear message without cargo-about. After a dependency change, run
  `pnpm licenses:gen` and commit the file. Install the version pinned in `package.json` (`config.cargoAboutVersion`); the build prints the exact
  `cargo install` command if yours is missing or different.
  `pnpm tauri dev` does not need it.
- **pdfium** — PDF import loads a pinned pdfium library. `pnpm tauri dev` and `pnpm tauri build`
  fetch it first with `pnpm pdfium:fetch` (`scripts/fetch_pdfium.sh`, which needs `bash` and
  `curl`; on Windows use Git Bash). Run that once yourself before a bare `cargo build`, `cargo
  test`, or `cargo clippy`: the platform Tauri config lists the library as a resource, so a Rust
  build fails without it. The script returns at once when the library is already there.
- **Tesseract**: OCR runs a pinned Tesseract sidecar. `pnpm tauri dev` and `pnpm tauri build`
  fetch it with `pnpm tesseract:fetch` from `scripts/fetch_tesseract.sh`. The script needs
  `bash` and `curl`. On Windows, use Git Bash. Run the script once before a bare `cargo build`,
  `cargo test`, or `cargo clippy`. The Rust build fails without it because `tauri.conf.json`
  lists the binary as an `externalBin`. On Windows, Tauri runs the before-commands through
  `cmd`, so `bash` must be on `PATH`. Git Bash provides it. The script returns at once when the
  binary and language data are already there. The binaries are built from pinned sources by
  `scripts/build_tesseract.sh`, and the bump policy is in
  [`ci-and-hooks.md`](ci-and-hooks.md#tesseract-bump-policy).
- **direnv (optional)** — `cp .envrc.example .envrc && direnv allow` to auto-load
  project env vars. `.envrc.example` documents the available variables.

## Run from source

```sh
pnpm install
pnpm tauri dev
```

Scaffold generated with `create-tauri-app@4.6.2` (template `react-ts`, pnpm).
Tauri 2 + Vite 7 + React 19 + TypeScript 5.8.

### Release build on macOS

Cargo's release profile strips debug info by default. With the Xcode 27.2 SDK, that stripping
produces proc-macro dylibs with a mis-aligned LINKEDIT string pool, and the build fails with
`can't find crate`. Build with:

```sh
CARGO_PROFILE_RELEASE_STRIP=none pnpm tauri build --bundles app
```

The bundle is ad-hoc signed; the build prints its path. To publish a GitHub Release, see
[`docs/release.md`](release.md).

## Book fixtures

Regenerate the deterministic schema-valid fixture book (stdlib Python, no pip deps):

```sh
python3 scripts/generate-fixture-book.py
python3 scripts/generate-fixture-book.py --pages 8 --seed 42
```

Output lands under gitignored `tmp/fixtures/` (see [`tests/fixtures/README.md`](../tests/fixtures/README.md)).
Spec: [`docs/book-format.md`](book-format.md).

## OCR development

The `ocr_page` binary and its `ocr_dev` module are behind the `dev-tools` feature, which release
builds exclude. The calibration scripts are standalone Python tools. Fetch the sidecar first
(`pnpm tesseract:fetch`).

The calibration fetch rebuilds the 135 pages; the measurement also reads the 12 spike pages
under `tmp/fixtures/corpus/`, which are not committed. Rebuild them with the recipes in
[`tests/fixtures/README.md`](../tests/fixtures/README.md).

```sh
# One image through the app's input step and Tesseract, as JSON words with confidence.
cargo run --manifest-path src-tauri/Cargo.toml --features dev-tools --bin ocr_page -- page.jpg

# Rebuild the pinned calibration corpus into gitignored tmp/ocr-calibration/.
python3 scripts/fetch_calibration_set.py --manifest tests/fixtures/ocr-calibration/manifest.json

# Measure the cutoff on the calibration set and the 12 spike pages.
python3 scripts/ocr_spike.py --calibration tests/fixtures/ocr-calibration/manifest.json
```

The scorer builds and runs `ocr_page` through Cargo by default. To reuse an already built
binary, pass `--ocr-page src-tauri/target/debug/ocr_page` (`ocr_page.exe` on Windows).

The manifest is the durable record; images and texts stay in `tmp/` and are rebuilt from the
pinned revisions and hashes. Moving a text hash is a reviewed act: `--repin` accepts a rebuild
receipt and changes only the text-hash fields. The method, the measured result, the confidence
decision, and how to score a preserved book are in [`ocr.md`](ocr.md).

The OCR checks are `cargo test --manifest-path src-tauri/Cargo.toml` (the job, the engine input
limits, and the fake engine) and
`python3 -m pytest tests/test_ocr_*.py tests/test_fetch_calibration_*.py` (the scorer and the
fetcher).

## Reader screenshots

`pnpm shots` runs the reader in headless Chrome and writes screenshots to gitignored
`tmp/shots/`. It uses the Dulac corpus in `tmp/fixtures/corpus/dulac-picture-book/jpg/` when present.
Otherwise it uses the fixture book, so run `python3 scripts/generate-fixture-book.py` first. `pnpm shots --save` also refreshes [`docs/screenshots/`](screenshots/).
The first run needs `pnpm exec playwright install chromium`.

## End-to-end tests

`pnpm e2e` drives the built app through WebdriverIO and `tauri-driver`. The E2E tooling needs
Node 24.22.1 or newer (the WebdriverIO CLI's engine requirement), above the app's own
minimum. On Linux it needs the
WebKitGTK driver, Xvfb, and Mesa software GL; the suite seeds an isolated per-run data root
under `tmp/e2e-data-<pid>-<timestamp>/` and never touches your real library. Set
`SCRIPTORIUM_E2E_APP` to the app
binary to test a specific build, and `SCRIPTORIUM_E2E_DATA` (Linux) to change the data root.
A failed test writes a screenshot and the error text under `tmp/` (CI uses
`tmp/e2e-failure/`).
On Windows the app-data folder cannot be redirected, so the suite uses the real
`%APPDATA%\dev.scriptorium.app`: it backs up an existing `state.json`, restores it after the
run, and deletes the seeded library, but it should still only run where that state does not
matter (CI runners, VMs). The gated CI job is described in
[`ci-and-hooks.md`](ci-and-hooks.md#e2e-e2eyml).

## Checks and CI

Pre-commit hooks and the CI jobs are described in [`ci-and-hooks.md`](ci-and-hooks.md). To check a
build by hand, follow [`manual-test-m1.md`](manual-test-m1.md).

## Repository layout

| Directory | What it is |
|---|---|
| [`src-tauri/`](../src-tauri/) | Tauri 2 Rust host + `book_format` types |
| [`src/`](../src/) | Vite + React + TypeScript app: the home screen and the book reader |
| [`docs/book-format.md`](book-format.md) | Book package format (formatVersion 2; reads 1) |
| [`docs/user/`](user/) | User guides: getting started and a Dulac tutorial |
| [`scripts/generate-fixture-book.py`](../scripts/generate-fixture-book.py) | Deterministic fixture generator |
| [`prompts/`](../prompts/) | Reusable agent prompts: bootstrap, session-start, maintenance, reviews, audits |
| [`templates/`](../templates/) | Fill-in artifacts: briefs, plans, designs, ADRs, runbooks, release checklists, reviews, assessments |
| [`policies/`](../policies/) | Durable repo rules: file size, plans/todos, changelogs, doc freshness, commits, security, GC |
| [`hooks/`](../hooks/) | Pre-commit config + policy scripts (file size, TODO limits, secrets, lint) |
| [`ci/`](../ci/) | CI selection guidance and example GitHub Actions workflows |
| [`inventory/`](../inventory/) | Curated menus of tools, skills, platforms, libraries, and references — load what you need |
| [`plans/`](../plans/) | Product roadmap, active MVP plan, archived completed plans |
| [`tests/`](../tests/) | Python tests; fixture docs under `tests/fixtures/` |

Full contents: see [`inventory/README.md`](../inventory/README.md) and [`AGENTS.md`](../AGENTS.md).

Changelogs: [`CHANGELOG.md`](../CHANGELOG.md) / [`CHANGELOG.dev.md`](../CHANGELOG.dev.md).
GitHub hygiene: [`policies/github-repository-hygiene.md`](../policies/github-repository-hygiene.md).
