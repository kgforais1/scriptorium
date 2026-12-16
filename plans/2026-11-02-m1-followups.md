# Plan: M1 follow-ups after 0.2.0

Last reviewed: 2026-12-16
Date: 2026-11-02
Author: Claude (release 0.2.0)
Status: in-progress
Linked issue/PR: [#74](https://github.com/kgforais1/scriptorium/pull/74)
Follows: [M1 scan viewer](archive/completed/2026-08-23-m1-scan-viewer.md) (archived; history only)

## Goal

Close the checks that the M1 plan left open when 0.2.0 shipped. The main flows passed a manual
run on 2026-11-02. These items are the rest. Section links point at the archived plan for detail.

## Out of scope

- New features. Those belong to M1.5 and later in the [roadmap](2026-08-23-product-roadmap.md).

## Checklist

### Manual verification

- [ ] Run [`docs/manual-test-m1.md`](../docs/manual-test-m1.md) exhaustively on macOS, and record
      the results.
- [ ] Check acceptance A1–A9, plus the keyboard, accessible-name and reduced-motion checks.
- [ ] Take the A9 measurements on the Dulac corpus: open to first turn, RSS with the texture
      height, and mean fps over ten turns.
- [ ] Run a Windows release build under WebView2, including page paths and the
      `https://asset.localhost` form.
- [ ] M1.5: import a scanned public-domain PDF of at least 200 pages in the built macOS app, and
      record the import time and peak memory.
- [ ] M1.5: in Windows and Linux release builds, check that the pdfium library is bundled and
      that a PDF imports. CI never runs `tauri build`.
- [ ] M2c (merged in #122 after a partial desktop pass): on a few preserved Dulac pages and a
      PDF fixture, view the text panel, move the highlight slider and confirm no OCR runs,
      edit/split/merge, import to an engine-failed/empty/PDF-only page, re-run OCR and confirm
      the correction survives, restore from history, mark reviewed, skip/unskip, and repair a
      copied package with an invalid page (backup, receipt, retry).

### Engine gate ([Phase 0](archive/completed/2026-08-23-m1-scan-viewer.md#phase-0--integration-gate-adr-already-done))

- [x] Verify the [asset-protocol checklist](archive/completed/2026-08-23-m1-scan-viewer.md#tauri-asset-protocol-checklist-required-before-reader-phase)
      against the shipped code: all eight items in the
      [M1 hardening findings table](archive/completed/2026-11-05-m1-hardening.md#3-asset-protocol-checklist-eight-items-hold-and-none-need-a-code-change)
      hold with no code change. Runtime confirmation of Windows `https://asset.localhost`
      (and page paths under WebView2) stays the manual bullet above; do not conflate with
      config-only checklist rows.
- [ ] Close ADR-0001's open items: WebGL2 on WebView2 and WebKitGTK, touch on real hardware,
      WKWebView frame rate, and an RSS sample.
- [x] Mark the `rust-cross` CI job required on Windows and macOS in the branch ruleset (done 2026-11-06, with `Lint & test (TypeScript)` and `Third-party licences`).
- [ ] Decide single versus spread layout defaults.

### Reader feedback (2026-12-13)

- [ ] Fix the page-shading jump when the pointer is released at the end of a drag (and the
      mirrored case on the other side of the spread); make the shading slightly less prominent
      and fade in smoothly. See the
      [feedback assessment](../assessments/2026-12-13-reader-feedback.md). The scrubber, wheel,
      page-number, zoom, library/public-mode, and text-view items are routed to M7, M5, and M2c;
      they are not additions to this plan.
      **Update 2026-12-16:** the fix is written and its automated gates are green — Chunks 1–3
      (tests that pin the defect, one shared shading curve, the `0.72`/`0.20` retune) plus
      lint/typecheck/test/coverage/skin/file-size/doc-link gates are recorded in
      [2026-12-16-page-shading-release-fix.md](2026-12-16-page-shading-release-fix.md). This
      item stays **open**: the code is in [PR #124](https://github.com/kgforais1/scriptorium/pull/124)
      (not merged when this note was written), and the interactive visual pass (hold-and-release both directions, mid-drag release, flick,
      keyboard, reduced motion, peek, prominence by eye) has not been run. Tick only after a
      human walks the plan's manual checklist on a dev build.
- [ ] Follow-up (from the same fix, not from the 2026-12-13 feedback list): the release-settle
      easing starts a settle at 3x its average speed, so a slow release has a brief
      acceleration before the coast. A feel decision on hardware; see the deferred note in
      [2026-12-16-page-shading-release-fix.md](2026-12-16-page-shading-release-fix.md).

### Hardening ([M0 review follow-ups](archive/completed/2026-08-23-m1-scan-viewer.md#follow-ups-from-m0-senior-reviews-2026-08-25))

- [x] Confirm A10–A12 have tests (named in [M1 hardening](archive/completed/2026-11-05-m1-hardening.md) findings; no new Rust tests).
- [x] Static pytest locks production CSP, empty asset scope, and default capabilities (`tests/test_tauri_csp.py`).
- [ ] Re-check A13 CSP in a release build (manual script section 8; Windows WebView2 bullet above).
- [x] Add a debug `cargo build` to CI (LC-M2).
- [x] Cap optional `pageLabel` at 256 Unicode characters in v1/v2 schema and Rust (**LC-T11**); no `formatVersion` bump (field already existed).

## Verification

- [ ] Every item above is ticked or moved to a later plan with a reason.
