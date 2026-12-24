# Plan: End-to-end and built-app smoke testing

Last reviewed: 2026-12-23
Date: 2026-12-21
Author: drafted with the owner after the M2b manual pass
Status: complete (implementation archived; remaining Verification items are deferred to `to_do.md`)
Linked issue/PR: PR #130
Completed: 2026-12-23
Roadmap: cross-cutting test harness (see [`docs/ci-and-hooks.md`](../../../docs/ci-and-hooks.md))
Depends on: the existing CI and Bundle workflows

## Goal

Put the one untested seam under automation: a **built Tauri app**, a real webview,
real IPC, and the real Rust commands behind it. Concretely:

- a cheap **launch smoke** of the packaged binary on the platforms CI already bundles;
- a **gated end-to-end** run that opens a fixture book, turns a page, searches, and
  opens the text panel through WebDriver on Linux and Windows;
- an explicit, documented statement that macOS stays manual, and why.

Nothing here runs on every push.

## Out of scope

- macOS webview automation. There is no supported WebDriver for WKWebView, so that
  remains the manual pass ([`docs/manual-test-m1.md`](../../../docs/manual-test-m1.md),
  [`assessments/2026-12-21-m2b-manual-pass.md`](../../../assessments/2026-12-21-m2b-manual-pass.md)).
- Visual regression or screenshot diffing. `pnpm shots` stays the quick look.
- Performance, accessibility-audit, or packaging tests. Packaging has its own Bundle
  workflow and the [release plan](../../2026-12-21-release-and-distribution.md).
- Store install testing. That arrives with the release plan's MSIX work.

## Current state

| Layer | Covers | Gap |
|---|---|---|
| Vitest (jsdom) | Reader UI, hooks, pure modules with mocked IPC | No real webview or IPC |
| Rust lib tests | Commands and cores against real temp book packages | No Tauri runtime or webview |
| Python pytest | Scripts and calibration tooling | - |
| Bundle CI (Linux/Windows) | Release bundles contain the Tesseract sidecar and language data | Never launches the app |
| `pnpm shots` | Real Reader in headless Chromium via Vite | Stubbed Tauri bridge; no Rust |
| Manual | Tauri runtime, CSP, asset scope, real drag, Cmd+F | Human, slow, not repeatable |

The seam - built app, real IPC, real engine - is covered only by manual passes today.
No CI job launches the app.

## Approach

### 1. Built-bundle launch smoke (always in Bundle)

After the existing Bundle job builds the package, launch it and assert it stays up for
five seconds, then terminate it (SIGTERM / `taskkill`).

- **Linux**: install the built `.deb` with `apt-get install ./<deb>` so its `Depends`
  resolve (`dpkg-deb -x` bypasses them), and launch the installed binary under `xvfb-run`.
  `xvfb` and Mesa software GL join the Bundle job's packages.
- **Windows**: run the NSIS `*-setup.exe` silently (the job already installs it for its
  tree check), then start the installed `scriptorium.exe`.

The AppImage would need `APPIMAGE_EXTRACT_AND_RUN=1` and is not the launch artifact. This
is a canary, not a clean close: it
asserts the app binary and webview runtime start and stay alive (missing shared libraries,
startup crashes), not that the sidecar or resources are exercised - the Tesseract engine is
located lazily when an OCR job starts, and `bundle.yml`'s file-layout checks already cover
their presence. It does not assert the close flush. It stays in `bundle.yml`, which is already path filtered and weekly, and
the Windows run uses the runner's disposable profile.

### 2. Gated end-to-end with `tauri-driver`

A new `e2e/` suite using WebdriverIO with `@wdio/tauri-service` against `tauri-driver`:

- **Linux**: install the app's `.deb` through apt so its runtime deps resolve, plus
  `webkit2gtk-driver` (the WebKitWebDriver binary, matched to the installed
  `libwebkit2gtk-4.1`), `xvfb`, and Mesa's software GL, and run under `xvfb-run` with
  `LIBGL_ALWAYS_SOFTWARE=1`. The current CI deps install only `-dev` packages, so these
  are new.
- **Windows**: WebdriverIO resolves `msedgedriver` against the installed WebView2
  version at runtime; a pinned driver is wrong because the Evergreen runtime drifts with
  the runner image. On GitHub-hosted Windows runners WebView2 refuses msedgedriver's
  remote-debugging port, so no session can be created there (see Phase 3).
- **tauri-driver**: a separate Rust binary (`cargo install tauri-driver --locked`, pinned
  to the Tauri 2.x line), installed by the workflow. It ships in neither the Tauri CLI nor
  the WebdriverIO service, and its version pairing with the bundled Tauri is the drift
  risk the risk table names.

**Isolation and seeding.** Books are opened by path from `state.json`, not from app-data,
so each run writes its own `state.json` in an isolated data root before launch:

- copy the fixture book to `<temp>/library/<id>`;
- write `{ "libraryRoot": "<temp>/library", "lastBook": "<temp>/library/<id>" }`;
- on Linux, point the app at it with `XDG_DATA_HOME` (and a temp `HOME`), which the app
  honors through `dirs`;
- on Windows, Known Folders ignore `APPDATA`, so the seeding helper writes the real
  `%APPDATA%\dev.scriptorium.app\state.json` (with the fixture in a temp library) and
  removes both afterwards. That runs only on a disposable runner or VM, never against a
  developer's real profile; a local Windows run needs an app-level data-dir override,
  which this plan does not add.

**Fixture text.** The generated fixture book has no `ocr/` layer, so search cannot find
anything in it. Extend `scripts/generate-fixture-book.py` (or the E2E helper) to write
`ocr/<NNNN>.json` schema-v1 pages with known text on the pages the scenarios use, or use a
real OCRed book slice. The plan proposes extending the generator, so the Rust tests and
the E2E share one fixture. Each written page must satisfy `ocr.v1.schema.json` in full
(`engine`, `generatedAt`, `runId`, `imageSha256`, `text`, `lines`); `imageSha256` need not
match the PNG, but it must be a schema-valid value. Page files are numbered with at least
four digits (`<NNNN>`).

Scenarios, in one session:

1. The fixture book auto-opens from `lastBook` (the only drivable open path: the Open
   dialog is a native picker).
2. Turn a page and confirm the page indicator changes.
3. Search a known fixture word and jump to its hit.
4. Open **Text → Show text** and confirm the panel shows the page.
5. Toggle **Select text** and confirm the state is reflected.

A first step probes WebGL2: the reader requires it, headless WebKitGTK only has it
through Mesa llvmpipe, so the suite fails with a clear message rather than a mystery
engine error if the runner cannot provide it.

### 3. Trigger and budget

A new `.github/workflows/e2e.yml`, never on every push. Triggers are explicit:
`workflow_dispatch`, a `push` on version tags (`v*`, a non-blocking release signal), and
`pull_request: types: [labeled, synchronize]` guarded by the `e2e` label (`github.event.label.name == 'e2e'` for a labeled event, and
`contains(github.event.pull_request.labels.*.name, 'e2e')` for synchronize, so later pushes
re-run). The schedule is weekly (owner decision 2026-12-23): a nightly rebuild was
disproportionate, and a weekly run matches the Bundle drift check's cadence.

To reuse the Bundle job's packaging, `e2e.yml` calls `bundle.yml` directly: `bundle.yml`
gains `workflow_call`, and its Linux and Windows jobs upload the built `.deb` and NSIS
`*-setup.exe` as short-retention artifacts (pinned `upload-artifact`). `e2e.yml` downloads
them from the same run (pinned `download-artifact`), so there is no cross-run matching, no
head-SHA rule, and no drifting copy of the build. The artifacts are installers: the Linux
`.deb` is installed through apt and the Windows setup is silently installed, never unpacked
into a bare executable. `e2e.yml` declares `actions: read` alongside `contents: read`.

Measured budget (2026-12-22, per [GitHub Actions usage policy](../../../policies/github-actions-usage.md)): a warm run's
jobs took 8m04s (Bundle Linux) and 5m17s (E2E Linux), about 13.5 runner-minutes. Across
eight successful runs the wall clock was 13m51s-26m22s including queue, and the first run
took 17m53s. The weekly schedule costs roughly 54 runner-minutes (~0.9 hours) a month,
where a nightly would have been ~405 (~6.8 hours); labeled and dispatched runs are extra. The uploaded installers (~26 MB per run) with 7-day retention hold
well under 0.5 GB. Public-repo runners are free; a private fork would pay those minutes.
On failure the suite writes a screenshot and the error text into a per-run directory
under `tmp/`, and `e2e.yml` uploads that directory.

### 4. macOS stays manual

Document in `docs/ci-and-hooks.md` that macOS has no `tauri-driver` support for its
webview, so the manual script covers the native macOS webview there; `pnpm shots` is a
browser screenshot check with a stubbed bridge, not webview coverage. No macOS E2E job is
proposed. The service's embedded provider would cover macOS too, but it needs two Tauri
plugins in the app - the same owner decision as the Windows blocker.

## Proposed file changes

- `.github/workflows/e2e.yml` (new), `.github/workflows/bundle.yml` (launch smoke,
  `workflow_call`, and bundle artifact upload).
- `e2e/` (new): WebDriver config, specs, and a fixture-seeding helper.
- `scripts/generate-fixture-book.py` (optional OCR layer for the E2E fixture).
- `package.json` (dev dependency and `e2e` script), `pnpm-lock.yaml`.
- `docs/ci-and-hooks.md`, `docs/development.md` (how to run the E2E suite locally).
- `to_do.md`, this plan.

## Phases & checklist

Code items are ticked when implemented; items that need a CI run stay open until one is green.

### Phase 1: launch smoke
- [x] Launch the bundled binary on Linux (xvfb) and Windows, assert it stays up five
      seconds, then terminate it.
- [x] Fail the job with logs when the launch fails.

### Phase 2: Linux E2E
- [x] Install `webkit2gtk-driver`, `xvfb`, and Mesa software GL; add the WebGL2 probe.
- [x] Harness with the seeded `state.json`, isolated data root, and an OCR-bearing fixture.
- [x] The five scenarios pass (PR #130 E2E Linux run, 2026-12-22).
- [x] Artifacts on failure: a failed test writes a screenshot and the error text under
      `tmp/`, and `e2e.yml` uploads that directory.
- [ ] Ten consecutive green runs before enabling the label. Deferred: [`to_do.md`](../../../to_do.md)
      Icebox, E2E stability gate and budget.

### Phase 3: Windows E2E (blocked on hosted runners)
- [ ] Blocked: on GitHub-hosted Windows runners WebView2 will not open msedgedriver's
      remote-debugging port ("DevToolsActivePort file doesn't exist"; observed 2026-12-22
      with a version-matched driver). It needs a self-hosted interactive Windows runner, or
      the service's embedded provider (which needs Tauri plugins in the app) - an owner
      decision. The Windows bundle still builds and is checked.
- [x] Budget measured and recorded (2026-12-22: 8m04s Bundle Linux + 5m17s E2E Linux
      warm, ~13.5 runner-minutes).

### Phase 4: gating and docs
- [x] `e2e.yml` with dispatch and the `e2e` label.
- [x] Document local runs, the macOS limitation, and the runtime budget.
- [x] Close-out: changelogs, `to_do.md`, archive this plan (after a green CI run).

### Phase 5: seeding failure-path tests
The seeding helper is safety-critical I/O whose guards so far are protected only by
review. Add `e2e/seed-book.test.mjs`, run by Vitest after `vitest.config.ts` includes
`e2e/**/*.test.mjs`, with real files in a temp directory and no mocks:

- a held lock is refused with an error naming it, and the lock is left in place;
- a leftover `state.json.e2e-backup-*` is refused before a library is generated;
- an existing `state.json` is backed up and restored by cleanup;
- cleanup removes this run's book and leaves a pre-existing book in the library;
- a harness book older than a day is swept while a fresh one is kept.

Fault injection for write/unlink errors is out of scope: it is brittle and proves little
beyond the guarded code. Each case gets its own temp app-data root and cleans up.

- [x] The five cases in `e2e/seed-book.test.mjs`.
- [x] `vitest.config.ts` include extended.
- [x] `pnpm test` passes, and each case fails when its guard is removed (checked by hand).

## Verification

These items stay open. Each one is deferred to its `to_do.md` Icebox entry; none of
them is satisfied by this archive.

- [ ] The launch smoke fails when the binary is removed or broken (a deliberate mutation).
      Deferred: [`to_do.md`](../../../to_do.md) Icebox, E2E mutation checks.
- [ ] The E2E suite fails when a scenario's command is broken (for example, search returns
      nothing) rather than passing on a missing element.
      Deferred: [`to_do.md`](../../../to_do.md) Icebox, E2E mutation checks.
- [ ] Ten consecutive green runs on Linux and Windows before the label is
      enabled; after that, any failure is investigated rather than silently retried.
      Deferred: [`to_do.md`](../../../to_do.md) Icebox, E2E stability gate and budget.
      Windows remains blocked: [`to_do.md`](../../../to_do.md) Icebox, Windows E2E.
- [ ] The measured runtime is recorded, and nothing runs on an ordinary push.
      Deferred: [`to_do.md`](../../../to_do.md) Icebox, E2E stability gate and budget.

## Open questions

- WebdriverIO (for runtime driver matching) or the raw WebDriver protocol with a small
  resolver? WebdriverIO is proposed despite its dependency tree.
- On Windows, drive the raw `.exe` or the MSIX once it exists?
- Should the `e2e` label require owner approval to run on a PR?
- Do we want the screenshots kept as artifacts for a manual glance, or only on failure?
- Should the app gain a test-only data-dir environment override so the suite can run on a
  developer's Windows machine without touching their real profile? Proposed: only if local
  Windows runs are wanted; CI runners are disposable.

## Risks

| Risk | Likelihood | Impact | Mitigation |
|---|---|---|---|
| WebDriver flakes on startup | med | med | One bounded retry for launch only, artifacts, and ten consecutive green runs before enabling. |
| WebKitGTK/Edge Driver versions drift on runners | med | med | Resolve msedgedriver against the installed WebView2 at runtime (WebdriverIO), pin only the Linux driver package, log versions, and let a periodic run catch drift. |
| tauri-driver loses support for a Tauri upgrade | low | med | The suite is gated; a broken run is a signal, not a blocked release. |
| Fixture book drifts from the app's format | low | low | Extend the shared generator (with its OCR layer) rather than a second fixture. |
| WebGL2 unavailable under Xvfb | med | high | Install Mesa software GL, set `LIBGL_ALWAYS_SOFTWARE`, and probe before the scenarios so a failure reads as an environment problem, not an app bug. |
| Cost: minutes per run | med | low | Weekly, `v*` tags, dispatch, and the `e2e` label only; measured budget recorded. |

## Carried forward (after completion)

- **Ten consecutive green runs**: the `e2e` label is active and runs
  accumulate the record; the suite is green on Linux (PR #130 run, 5m22s). Deferred to
  the `to_do.md` Icebox entry "E2E stability gate and budget".
- **Measured budget**: warm times are recorded (8m04s + 5m17s); cold times as runs
  accumulate. Deferred to the same Icebox entry.
- **Windows E2E is blocked on hosted runners**: WebView2 there refuses msedgedriver's
  remote-debugging port. It needs a self-hosted interactive Windows runner, or the
  service's embedded provider (which requires Tauri plugins in the app) - an owner
  decision, tracked in `to_do.md`.
- **Mutation checks are unverified**: the two Verification items that prove the suite can
  fail (a deliberately broken launch binary fails the canary, and a broken scenario
  command fails the suite) need one deliberate break in a labeled run. Tracked in
  `to_do.md`.
