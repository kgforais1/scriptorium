# Plan: End-to-end and built-app smoke testing

Last reviewed: 2026-12-21
Date: 2026-12-21
Author: drafted with the owner after the M2b manual pass
Status: draft
Linked issue/PR: n/a
Roadmap: cross-cutting test harness (see [`docs/ci-and-hooks.md`](../docs/ci-and-hooks.md))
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
  remains the manual pass ([`docs/manual-test-m1.md`](../docs/manual-test-m1.md),
  [`assessments/2026-12-21-m2b-manual-pass.md`](../assessments/2026-12-21-m2b-manual-pass.md)).
- Visual regression or screenshot diffing. `pnpm shots` stays the quick look.
- Performance, accessibility-audit, or packaging tests. Packaging has its own Bundle
  workflow and the [release plan](2026-12-21-release-and-distribution.md).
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

After the existing Bundle job builds the package, launch the binary with an isolated
app-data directory, wait a few seconds, quit, and fail if it exited early or never
started. Linux needs `xvfb-run` and the WebKitGTK dependencies the job already installs;
Windows starts the `.exe` and stops it. This proves the bundle starts with its sidecar and
resources in place, without driving it. It stays in `bundle.yml`, which is already path
filtered and weekly.

### 2. Gated end-to-end with `tauri-driver`

A new `e2e/` suite using WebdriverIO (or the raw WebDriver protocol if the dependency is
not worth it) against `tauri-driver`:

- **Linux**: WebKitWebDriver under `xvfb-run`.
- **Windows**: Edge WebDriver (`msedgedriver`) against the built `.exe`.

Each run seeds an isolated app-data directory with the generated fixture book, so it
never touches a real library. Scenarios, in one session:

1. Open the fixture book (last book or the Open dialog path, whichever is drivable).
2. Turn a page and confirm the page indicator changes.
3. Search a word that exists in the fixture's OCR text and jump to its hit.
4. Open **Text → Show text** and confirm the panel shows the page.
5. Toggle **Select text** and confirm the state is reflected.

### 3. Trigger and budget

A new `.github/workflows/e2e.yml`, on `workflow_dispatch`, a nightly schedule, and PRs
labeled `e2e` - never every push. Target budget: under 15 minutes on Linux and under 20
on Windows including the app build; the job uploads logs and screenshots on failure.

### 4. macOS stays manual

Document in `docs/ci-and-hooks.md` that macOS has no WebDriver support for its webview,
so the manual script and `pnpm shots` are the coverage there. No macOS E2E job is
proposed.

## Proposed file changes

- `.github/workflows/e2e.yml` (new), `.github/workflows/bundle.yml` (launch smoke).
- `e2e/` (new): WebDriver config, specs, and a fixture-seeding helper.
- `package.json` (dev dependency and `e2e` script), `pnpm-lock.yaml`.
- `docs/ci-and-hooks.md`, `docs/development.md` (how to run the E2E suite locally).
- `to_do.md`, this plan.

## Phases & checklist

### Phase 1: launch smoke
- [ ] Launch the bundled binary on Linux (xvfb) and Windows, assert it stays up, quit cleanly.
- [ ] Fail the job with logs when the launch fails.

### Phase 2: Linux E2E
- [ ] Harness with the isolated data dir and fixture book.
- [ ] The five scenarios pass.
- [ ] Artifacts on failure; a 3-run flake check.

### Phase 3: Windows E2E
- [ ] Edge Driver setup and the same scenarios.
- [ ] Budget measured and recorded.

### Phase 4: gating and docs
- [ ] `e2e.yml` with dispatch, nightly, and the `e2e` label.
- [ ] Document local runs, the macOS limitation, and the runtime budget.
- [ ] Close-out: changelogs, `to_do.md`, archive this plan.

## Verification

- [ ] The launch smoke fails when the binary is removed or broken (a deliberate mutation).
- [ ] The E2E suite fails when a scenario's command is broken (for example, search returns
      nothing) rather than passing on a missing element.
- [ ] Three consecutive green runs on Linux and Windows.
- [ ] The runtime budget holds, and nothing runs on an ordinary push.

## Open questions

- WebdriverIO or the raw WebDriver protocol? Pick after a spike; WebdriverIO brings a
  large dependency tree.
- Which fixture book: the deterministic generated one, or a small Dulac slice? The
  generated book has known OCR text, so it is proposed.
- On Windows, drive the raw `.exe` or the MSIX once it exists?
- Should the `e2e` label require owner approval to run on a PR?
- Do we want the screenshots kept as artifacts for a manual glance, or only on failure?

## Risks

| Risk | Likelihood | Impact | Mitigation |
|---|---|---|---|
| WebDriver flakes on startup | med | med | One bounded retry for launch only, artifacts, and a 3-run stability check before enabling. |
| WebKitGTK/Edge Driver versions drift on runners | med | med | Pin the driver setup step and log versions; nightly catches drift. |
| tauri-driver loses support for a Tauri upgrade | low | med | The suite is gated; a broken run is a signal, not a blocked release. |
| Fixture book drifts from the app's format | low | low | Use the generator the Rust tests already use. |
| Cost: minutes per run | med | low | Label, nightly, and dispatch only; measured budget in the plan. |
