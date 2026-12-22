# Plan: Release and distribution

Last reviewed: 2026-12-21
Date: 2026-12-21
Author: drafted with the owner in the M2b session
Status: draft
Linked issue/PR: n/a
Roadmap: [M8 — Platform & interop](2026-08-23-product-roadmap.md#m8--platform--interop-later)
crossing [M1](archive/completed/2026-08-23-m1-scan-viewer.md) (the shipped app)
Depends on: an Apple Developer ID certificate (the owner has one); a Microsoft Partner
Center account (to create); a Windows code-signing certificate (only for sideloading)

## Goal

Ship Scriptorium as a real release on both desktop platforms instead of a hand-built DMG:

- a signed, notarized, stapled macOS app (one universal binary), so a downloaded copy opens
  without the **Open Anyway** detour;
- a Windows MSIX that installs cleanly and can be submitted to the Microsoft Store;
- one automated release workflow that builds, signs, and publishes both from a version tag,
  so a release is a checklist, not a sequence of manual shell commands.

## Out of scope

- Auto-update (the Tauri updater, an update feed, or Store-managed updates). Possible
  follow-up once signed releases exist.
- iOS/Android builds.
- The Linux release artifacts beyond what the existing Bundle job already proves; Linux
  packages can join the workflow later.
- Store marketing, screenshots beyond what the Store listing needs, and pricing decisions
  beyond "free".
- Anything in the reader itself. This plan touches packaging, CI, and docs only.

## Current state

- **macOS**: `pnpm tauri build` produces an ad-hoc signed `Scriptorium.app` and
  `Scriptorium_<version>_aarch64.dmg` for the host architecture only. There is no
  notarization, so Gatekeeper requires **Privacy & Security → Open Anyway** (documented in
  `README.md` and `docs/user/getting-started.md`). `docs/ocr.md` records that a real signing
  identity is still needed for the full Gatekeeper check.
- **Release builds on macOS** need `CARGO_PROFILE_RELEASE_STRIP=none` while the Xcode 27.2
  SDK and current Rust toolchain are in use; documented in `docs/development.md` and tracked
  in `to_do.md` so it can be dropped when the toolchain fixes the LINKEDIT corruption.
- **Windows**: Tauri bundles build in CI (`Bundle (Windows)` passes), but nothing is signed or
  packaged for the Store. There is no MSIX, no Partner Center identity, and no Windows
  certificate.
- **Releases**: no release workflow. `.github/workflows/bundle.yml` only verifies that
  bundles carry the Tesseract sidecar; it publishes nothing. v0.2.0 was a manual DMG upload
  to GitHub Releases. `templates/release-checklist.md` is a generic harness template.
- **Versioning**: the version appears in `package.json` (0.2.0), `src-tauri/tauri.conf.json`,
  and the changelogs; there is no single source of truth checked by CI.

## Approach

### macOS: sign, notarize, staple (universal when possible)

1. **Sign with Developer ID Application** (not ad-hoc). Tauri signs the app and nested code
   (the `scriptorium-tesseract` sidecar, `libpdfium.dylib`, and any framework) with the
   configured identity. Enable the hardened runtime and shrink the existing
   `src-tauri/Entitlements.plist` (already wired through
   `src-tauri/tauri.macos.conf.json`): remove
   `com.apple.security.cs.disable-library-validation`, whose own comment says it only covers
   ad-hoc signing and should go once the bundle has a Developer ID (keep it only if
   notarization proves it still needed). Add `macOS.hardenedRuntime` where the macOS
   configuration lives. The sidecar must carry the same identity and runtime, or
   notarization rejects the bundle.
2. **Notarize** with `xcrun notarytool submit ... --wait` using either an app-specific
   password + team id or an App Store Connect API key. Prefer the API key for CI. Then
   `xcrun stapler staple` the `.app` and the DMG, and verify with
   `spctl -a -t exec -vv` / `xcrun stapler validate`.
3. **Universal binary**: install both targets and build with
   `--target universal-apple-darwin` (`rustup target add aarch64-apple-darwin
   x86_64-apple-darwin`). Both fetch scripts follow the host architecture, so the nested
   binaries need target-aware fetching or assembly:
   - `scripts/fetch_tesseract.sh` has no pinned macOS x86_64 asset today; build or fetch
     an Intel Tesseract slice before `lipo`-ing the sidecar.
   - `scripts/fetch_pdfium.sh` downloads the host archive; fetch both macOS archives and
     merge the dylibs with `lipo`.
   Check `lipo -info` on every nested executable before notarizing. Keep the DMG as the
   single download. If no Intel Tesseract sidecar can be built, defer Intel support
   explicitly (Apple silicon only) rather than shipping an Intel download without OCR.
4. **Keep the strip workaround** (`CARGO_PROFILE_RELEASE_STRIP=none`) in the release
   environment until the toolchain no longer needs it; link the `to_do.md` item.

### Windows: MSIX and the Microsoft Store

1. **Confirm the packaging path.** Check whether the pinned Tauri version emits MSIX. If it
   does, drive it from `tauri.conf.json`. If not, build the release binary and assemble the
   MSIX with `makeappx` from a checked-in `Package.appxmanifest`, including everything the
   bundle carries at the same bundle-relative paths `tauri.conf.json` uses: the executable,
   the Tesseract sidecar, the PDFium DLL, `ocr-check.png`, `tessdata/eng.traineddata`, and
   the licence/notice files. Prefer a checked-in manifest and a small script over GUI
   tooling, so CI can repeat it.
2. **Partner Center**: reserve the app name, record the identity triple
   (`Package/Identity/Name`, `Publisher`, `PublisherDisplayName`), the supported
   architectures (`x64`, `arm64`), and the minimum Windows version. The Store re-signs
   submitted MSIX packages; a certificate is only needed for sideload/installer builds.
3. **Submit and certify**: upload the MSIX, pass the Windows App Certification Kit checks
   (no admin install, no unsupported APIs, clean uninstall), and keep the listing minimal
   (description, screenshots, privacy policy if network is ever used).
4. **Sideload build** (optional, for the owner to test): keep a separate test
   `Package.appxmanifest` with its own test identity for unsigned installs
   (`Add-AppxPackage -AllowUnsigned` in Developer Mode), or sign it with a trusted
   certificate. The Store package keeps the Partner Center identity unchanged; never put a
   test-only publisher OID in it.

### One release workflow

Add `.github/workflows/release.yml`, triggered on a `v*.*.*` tag (and `workflow_dispatch`
for a dry run), with a macOS job and a Windows job:

- Gate on the same checks as a PR (tests, lint, typecheck) plus a clean Sonar scan and the
  release checklist.
- macOS: build universal with the strip override when the Intel Tesseract slice exists;
  otherwise build aarch64 only and say so in the release notes. Then sign, notarize, staple,
  verify, and keep the DMG.
- Windows: build, assemble MSIX, and keep it as an artifact (Store submission can stay
  manual at first).
- Upload both to a GitHub Release with checksums, and attach the generated licence notices
  already bundled in the app.
- Secrets (GitHub Actions, never the repo): Apple Developer ID certificate (`.p12` + password),
  Apple notarization credentials (API key id/issuer/key, or Apple ID + app password + team
  id), and a Windows signing certificate only if sideloading is shipped. Document rotation in
  the workflow header.
- Keep a single version source: today `VERSION`, `package.json`, and
  `src-tauri/tauri.conf.json` each carry 0.2.0. Pick one, check the others in CI, and tag
  from it.

### Documentation

- `docs/development.md`: how to make a signed/notarized local build, and the universal target
  prerequisites.
- `README.md` and `docs/user/getting-started.md`: once the notarized release ships, drop the
  "not notarized" caveat in both (either architecture). Intel macOS build-from-source fails
  today (`tesseract:fetch` has no Intel macOS asset, and `build_tesseract.sh` does not
  support that host), so for an Apple-silicon-only release say Intel is unsupported until an
  Intel sidecar ships instead of keeping a command that fails; restore the guidance only
  when that path exists. Keep the Open Anyway text only for the old release.
- A short `docs/release.md` (or a section in `docs/development.md`) covering the tag →
  workflow → Store submission path and where each secret lives.

## Proposed file changes

- `src-tauri/tauri.macos.conf.json` (signing identity, hardened runtime, using the existing
  `Entitlements.plist`), `src-tauri/Entitlements.plist` (drop the ad-hoc-only library
  validation), `src-tauri/tauri.conf.json` (bundle targets), `src-tauri/Info.plist`
  additions if any.
- `.github/workflows/release.yml` (new); possibly `bundle.yml` untouched.
- `scripts/package-msix.sh` or `.ps1` (new) plus `src-tauri/msix/Package.appxmanifest` (new)
  if Tauri cannot emit MSIX directly.
- `docs/development.md`, `README.md`, `docs/user/getting-started.md`, `docs/release.md`
  (new), `CHANGELOG.md`, `CHANGELOG.dev.md`, `to_do.md`, this plan.

## Phases & checklist

### Phase 1: Decisions and prerequisites
- [ ] Confirm the Apple team id, certificate name, and notarization credential type.
- [ ] Create the Partner Center account; reserve the Store name and record the identity.
- [ ] Check the Tauri version's MSIX support; pick the packaging path.
- [ ] Decide universal DMG, per-architecture downloads, or aarch64-only when no Intel
      sidecar exists, and whether the NSIS/MSI installer still ships beside the MSIX.

### Phase 2: macOS signed and notarized build
- [ ] Developer ID signing with hardened runtime and a minimal entitlements file; nested
      sidecar/dylib signed too.
- [ ] notarytool submit + wait + staple the app and DMG; spctl/stapler verification.
- [ ] Universal binary when the Intel Tesseract slice exists (otherwise aarch64-only, said
      in the release notes), with `lipo -info` checked on every nested executable.
- [ ] Document the local command in `docs/development.md`.

### Phase 3: Windows MSIX
- [ ] Manifest with the Partner Center identity and both architectures.
- [ ] Packaging script; install, launch, and uninstall on a clean Windows VM.
- [ ] WACK passes; a signed sideload build for the owner's machine.

### Phase 4: Store submissions
- [ ] First Microsoft Store submission certified and published (or submitted for review).
- [ ] Keep the macOS DMG on GitHub Releases (no Mac App Store in this plan).

### Phase 5: Automated release workflow
- [ ] `release.yml` on tags with macOS and Windows jobs, secrets documented, checksums and
      artifacts uploaded; the macOS job takes the universal path only when the Intel
      Tesseract slice exists, and says so otherwise.
- [ ] One version source with a CI consistency check.
- [ ] One dry-run tag on a scratch branch proves the workflow.

### Phase 6: Docs and close-out
- [ ] `docs/release.md`, getting-started notarization update, changelogs, `to_do.md`, and
      archive this plan.

## Verification

- [ ] macOS: `codesign --verify --deep --strict` and `spctl -a -t exec -vv` pass;
      `xcrun stapler validate` succeeds on the DMG; a downloaded copy opens on a clean Mac
      with no Open Anyway. Check Apple silicon always, and Intel too when the release is
      universal.
- [ ] Windows: the MSIX installs, launches, recognises text on one OCR page (the smoke
      test), and uninstalls on a clean Windows VM; WACK passes; the Store certification
      passes.
- [ ] The release workflow produces the same artifacts from a tag on a scratch branch.
- [ ] `cargo test`, `pnpm test`, lint, typecheck, coverage, and local Sonar stay clean (this
      plan should add no product code).

## Open questions

- Universal DMG (one download, bigger) or separate arm64/x86_64 artifacts?
- Does the pinned Tauri version emit MSIX, or do we script `makeappx`?
- Do we keep the current NSIS/MSI installers beside the MSIX, or is the Store the only
  Windows channel?
- Auto-update now that releases are signed, or later?
- Does the Mac App Store ever matter, or is Developer ID + notarization the only Mac channel?
- Where do the signing secrets live long term (GitHub environment with required reviewers
  is the default proposal)?

## Risks

| Risk | Likelihood | Impact | Mitigation |
|---|---|---|---|
| Notarization rejects a nested binary (sidecar/dylib) | med | med | Sign every nested executable with the same identity + runtime; `lipo` and `codesign` checks before submitting. |
| MSIX identity does not match Partner Center | med | high | Copy the identity triple from Partner Center into the manifest verbatim and check it in CI. |
| Signing secrets leak into logs | low | high | GitHub encrypted secrets only; never echo the certificate or password; mask in the workflow. |
| Universal build breaks the sidecar | med | med | Verify each nested binary's architectures; build the sidecar universal, or fall back to an aarch64-only release when no Intel slice can be built. |
| macOS strip bug returns with a new runner image | med | low | Keep `CARGO_PROFILE_RELEASE_STRIP=none` until the toolchain fix; the `to_do.md` item tracks it. |
| Store certification rejects the package | med | low | Run WACK locally first; keep the package a plain desktop app with no privileged install. |

## Completion steps (when status = complete)

Follow [`prompts/cleanup-completed-work.md`](../prompts/cleanup-completed-work.md): set the
status, move this file to `plans/archive/completed/`, log the completion in the changelogs,
remove it from `to_do.md`, and clean `.context/` scratch files.
