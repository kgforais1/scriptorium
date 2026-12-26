# Plan: Release and distribution

Last reviewed: 2026-12-26
Date: 2026-12-21
Author: drafted with the owner in the M2b session
Status: approved
Linked issue/PR: n/a
Roadmap: [M8 — Platform & interop](2026-08-23-product-roadmap.md#m8--platform--interop-later)
crossing [M1](archive/completed/2026-08-23-m1-scan-viewer.md) (the shipped app)
Depends on: an Apple Developer ID certificate (the owner has one); a Microsoft Partner
Center account (to create); a Windows code-signing certificate when the Store submission
is an EXE or MSI installer, or when a sideload build is signed. A Microsoft Store MSIX
does not need that certificate, because the Store re-signs the package.

## Goal

Ship Scriptorium as a real release instead of a hand-built Apple silicon DMG:

- a signed, notarized, stapled macOS app, so a downloaded copy opens without the
  **Open Anyway** detour. The first signed release is Apple silicon only. A universal
  binary stays the target once an Intel Tesseract sidecar can be built;
- a Windows package that installs cleanly and can be submitted to the Microsoft Store;
- GitHub Release assets for the desktop packages the project can already build: the
  macOS DMG, the Windows NSIS installer, and the Linux `.deb` and AppImage;
- one automated release workflow that builds, signs where credentials exist, and
  publishes from a version tag, so a release is a checklist, not a sequence of manual
  shell commands.

Owner decision 2026-12-25: publish the current code on GitHub as 0.3.0, unsigned, the
same posture as v0.2.0. Signing, notarization, and the Microsoft Store stay later phases
of this plan. [v0.3.0](https://github.com/kgforais1/scriptorium/releases/tag/v0.3.0)
was published on 2026-12-26.

## Out of scope

- Auto-update (the Tauri updater, an update feed, or Store-managed updates). Possible
  follow-up once signed releases exist.
- iOS/Android builds.
- Linux signing and any Linux store listing.
- Store marketing, screenshots beyond what the Store listing needs, and pricing decisions
  beyond "free".
- Anything in the reader itself. This plan touches packaging, CI, and docs only.
- An Intel macOS download, until `scripts/fetch_tesseract.sh` and
  `scripts/build_tesseract.sh` can produce a macOS x86_64 sidecar. Both refuse that host
  today.

## Current state

- **Last app release**: [v0.3.0](https://github.com/kgforais1/scriptorium/releases/tag/v0.3.0)
  was published 2026-12-26 from commit `39b5803`. It carries
  `Scriptorium_0.3.0_aarch64.dmg`, `Scriptorium_0.3.0_x64-setup.exe`,
  `Scriptorium_0.3.0_amd64.deb`, `Scriptorium_0.3.0_amd64.AppImage`, and `SHA256SUMS`.
  The packages are unsigned. The tag run of `.github/workflows/release.yml` built and
  published them. [v0.2.0](https://github.com/kgforais1/scriptorium/releases/tag/v0.2.0),
  published 2026-11-02, carried only a manual Apple silicon DMG.
- **macOS**: `pnpm tauri build` produces an ad-hoc signed `Scriptorium.app` and
  `Scriptorium_<version>_aarch64.dmg` for the host architecture only.
  `src-tauri/tauri.conf.json` sets `signingIdentity` to `"-"`. There is no notarization, so
  Gatekeeper requires **Privacy & Security → Open Anyway** (documented in `README.md` and
  `docs/user/getting-started.md`). `src-tauri/Entitlements.plist` still disables library
  validation for that ad-hoc signature. The release workflow runs the macOS bundle
  check (`ci/scripts/check_macos_bundle.sh`). `.github/workflows/bundle.yml` has no
  macOS job.
- **Intel Mac**: `scripts/fetch_tesseract.sh` has no macOS x86_64 asset, and
  `scripts/build_tesseract.sh` exits on that host. `scripts/fetch_pdfium.sh` does have a
  macOS x86_64 archive. An Intel download without OCR stays out of scope.
- **Release builds on macOS** need `CARGO_PROFILE_RELEASE_STRIP=none` while the Xcode 27.2
  SDK and current Rust toolchain are in use; documented in `docs/development.md` and tracked
  in `to_do.md` so it can be dropped when the toolchain fixes the LINKEDIT corruption.
- **Windows**: CI builds an unsigned NSIS `*-setup.exe` (`Bundle (Windows)`), installs it,
  and smoke-tests the sidecar. v0.3.0 publishes that installer. Nothing is signed or
  submitted to the Store. There is no
  MSIX, no Partner Center identity, and no Windows certificate. The installed Tauri CLI is
  2.12.6 and the `tauri` crate is 2.12.7. Tauri 2 bundle targets are `deb`, `rpm`,
  `appimage`, `pacman`, `nsis`, `msi`, `app`, and `dmg`. There is no MSIX target.
- **Linux**: CI builds a `.deb` and an AppImage and smoke-tests both. The Bundle job uploads
  only the `.deb`, as a short-lived workflow artifact. The release workflow publishes both.
  v0.3.0 carries the Linux x86-64 packages.
- **Microsoft Store**: the repo has no Store packaging beyond this plan. Tauri's
  [Microsoft Store guide](https://v2.tauri.app/distribute/microsoft-store/) submits an EXE
  or MSI installer. That installer must use the offline WebView2 installer, install
  silently (`/S` for NSIS), and be Authenticode-signed by the publisher. Microsoft also
  accepts an MSIX, which the Store re-signs, so a Store MSIX needs no publisher
  certificate. Phase 1 picks the path.
- **Releases**: `.github/workflows/bundle.yml` verifies that bundles carry the Tesseract
  sidecar and publishes nothing. `.github/workflows/release.yml` builds the macOS DMG, the
  Windows NSIS installer, and the Linux packages, and publishes them on a `v*.*.*` tag.
  `templates/release-checklist.md` is a generic harness template. [`docs/release.md`](../docs/release.md)
  describes the unsigned GitHub Release path.
- **Versioning**: `VERSION`, `package.json`, `src-tauri/Cargo.toml`,
  `src-tauri/Cargo.lock`, `src-tauri/tauri.conf.json`, and `pyproject.toml` carry 0.3.0.
  The release workflow checks that those files agree, and that a tag matches `VERSION`.

## Approach

### macOS: sign, notarize, staple (Apple silicon first)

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
3. **Architecture**: ship an Apple silicon DMG. A universal binary needs both targets
   (`rustup target add aarch64-apple-darwin x86_64-apple-darwin`) and
   `--target universal-apple-darwin`. Both fetch scripts follow the host architecture, so
   the nested binaries need target-aware fetching or assembly:
   - `scripts/fetch_tesseract.sh` has no pinned macOS x86_64 asset today, and
     `scripts/build_tesseract.sh` does not support that host. Build or fetch an Intel
     Tesseract slice before `lipo`-ing the sidecar.
   - `scripts/fetch_pdfium.sh` downloads the host archive; fetch both macOS archives and
     merge the dylibs with `lipo`.
   Check `lipo -info` on every nested executable before notarizing. Keep the DMG as the
   single download. Until an Intel Tesseract sidecar exists, ship Apple silicon only and
   say so in the release notes.
4. **Keep the strip workaround** (`CARGO_PROFILE_RELEASE_STRIP=none`) in the release
   environment until the toolchain no longer needs it; link the `to_do.md` item.

### Windows: Store package, and the NSIS installer CI already builds

1. **Pick the Store packaging path in Phase 1.** Tauri 2 cannot emit MSIX.
   - **MSIX**: build the release binary and assemble the package with `makeappx` from a
     checked-in `Package.appxmanifest`, including everything the bundle carries at the same
     bundle-relative paths `tauri.conf.json` uses: the executable, the Tesseract sidecar,
     the PDFium DLL, `ocr-check.png`, `tessdata/eng.traineddata`, and the licence/notice
     files. Prefer a checked-in manifest and a small script over GUI tooling, so CI can
     repeat it. The Store re-signs this package.
   - **EXE or MSI**: follow Tauri's Store guide. Build the NSIS or MSI installer with
     `webviewInstallMode` set to `offlineInstaller`, Authenticode-sign the installer and
     its PE files, and host it at a versioned HTTPS URL. NSIS silent install is `/S`.
     This path needs a Windows code-signing certificate before Store submission.
   GitHub Releases attach the NSIS installer CI already builds, whichever Store path is
   chosen. Say in the notes when that installer is still unsigned.
2. **Partner Center**: reserve the app name. For an MSIX, record the identity triple
   (`Package/Identity/Name`, `Publisher`, `PublisherDisplayName`), the supported
   architectures (`x64`, `arm64`), and the minimum Windows version. For an EXE or MSI
   product, record the silent-install parameters and the hosted installer URL.
3. **Submit and certify**: upload the chosen package, pass the matching certification
   checks (for MSIX: Windows App Certification Kit, no admin install, no unsupported APIs,
   clean uninstall), and keep the listing minimal (description, screenshots, privacy
   policy if network is ever used).
4. **Sideload build** (optional, for the owner to test): an unsigned NSIS install is
   enough for a local check. An MSIX sideload needs its own test
   `Package.appxmanifest` (`Add-AppxPackage -AllowUnsigned` in Developer Mode) or a
   trusted certificate. A Store MSIX keeps the Partner Center identity unchanged; never
   put a test-only publisher OID in it.

### Linux: publish what CI already builds

Attach the `.deb` and the AppImage to the GitHub Release. The Bundle job already builds
and smoke-tests both. Extend that job, or the release workflow, so the AppImage is kept
as an artifact as well as the `.deb`. Release notes say the Linux packages are unsigned.

### One release workflow

Add `.github/workflows/release.yml`, triggered on a `v*.*.*` tag (and `workflow_dispatch`
for a dry run), with macOS, Windows, and Linux jobs:

- Gate on the same checks as a PR (tests, lint, typecheck) plus a clean Sonar scan and the
  release checklist.
- macOS: build aarch64 with the strip override, sign, notarize, staple, verify, and keep
  the DMG. Take the universal path only when the Intel Tesseract slice exists, and say so
  in the release notes otherwise.
- Windows: build the NSIS installer and the Store package chosen in Phase 1. Keep both as
  artifacts. Store submission can stay manual at first.
- Linux: build the `.deb` and the AppImage and keep both.
- Upload the GitHub assets with checksums, and attach the generated licence notices
  already bundled in the app.
- Secrets (GitHub Actions, never the repo): Apple Developer ID certificate (`.p12` +
  password), Apple notarization credentials (API key id/issuer/key, or Apple ID + app
  password + team id), and a Windows signing certificate when the Store path or a
  sideload build needs one. Document rotation in the workflow header.
- Keep a single version source: `VERSION`, `package.json`, `src-tauri/Cargo.toml`,
  `src-tauri/Cargo.lock`, `src-tauri/tauri.conf.json`, and `pyproject.toml` carry 0.3.0.
  The release workflow checks that those files agree, and a tag must match `VERSION`.
  The next app tag is a new version, not `v0.3.0`.

### Documentation

- `docs/development.md`: how to make a signed/notarized local build, and the universal
  target prerequisites for when an Intel sidecar exists.
- `README.md` and `docs/user/getting-started.md`: once the notarized release ships, drop
  the "not notarized" caveat. Point Windows and Linux users at the published packages.
  Intel macOS build-from-source fails today, so say Intel is unsupported until an Intel
  sidecar ships. Keep the Open Anyway text only for the old release.
- A short `docs/release.md` (or a section in `docs/development.md`) covering the tag →
  workflow → Store submission path and where each secret lives.
- `CHANGELOG.md`: move the Unreleased user-facing notes into the new version when that
  release is cut.

## Proposed file changes

- `src-tauri/tauri.macos.conf.json` (signing identity, hardened runtime, using the existing
  `Entitlements.plist`), `src-tauri/Entitlements.plist` (drop the ad-hoc-only library
  validation), `src-tauri/tauri.conf.json` (bundle targets, and `bundle.publisher` if the
  Store path needs it), `src-tauri/Info.plist` additions if any.
- `src-tauri/tauri.microsoftstore.conf.json` (new) if the Store path is the offline
  NSIS/MSI installer.
- `.github/workflows/release.yml` (new); `bundle.yml` gains an AppImage artifact if the
  release workflow does not build Linux itself.
- `scripts/package-msix.sh` or `.ps1` (new) plus `src-tauri/msix/Package.appxmanifest`
  (new) if Phase 1 keeps the MSIX path.
- `docs/development.md`, `README.md`, `docs/user/getting-started.md`, `docs/release.md`
  (new), `CHANGELOG.md`, `CHANGELOG.dev.md`, `to_do.md`, this plan.

## Phases & checklist

### Phase 1: Decisions and prerequisites
- [ ] Confirm the Apple team id, certificate name, and notarization credential type.
- [ ] Create the Partner Center account; reserve the Store name and record the identity
      or the EXE/MSI listing fields.
- [ ] Pick the Store packaging path. Tauri 2.12.6 does not emit MSIX. The remaining
      choice is a `makeappx` MSIX, which the Store re-signs, or a publisher-signed
      NSIS/MSI installer, which needs a Windows code-signing certificate.
- [ ] Confirm the first macOS download is Apple silicon only until an Intel Tesseract
      sidecar exists, and that GitHub Releases also attach the NSIS installer, the
      `.deb`, and the AppImage.
      v0.3.0 attaches those packages and is Apple silicon only. This confirmation
      stays open with the other Phase 1 owner decisions.

### Phase 2: macOS signed and notarized build
- [ ] Developer ID signing with hardened runtime and a minimal entitlements file; nested
      sidecar/dylib signed too.
- [ ] notarytool submit + wait + staple the app and DMG; spctl/stapler verification.
- [ ] Apple silicon DMG, with a universal binary only when the Intel Tesseract slice
      exists, and `lipo -info` checked on every nested executable in that case.
- [ ] Document the local command in `docs/development.md`.

### Phase 3: Windows package
- [ ] Build the Store package chosen in Phase 1, for the architectures that package
      supports.
- [ ] Packaging or signing script; install, launch, and uninstall on a clean Windows VM.
- [ ] Certification checks for the chosen path pass; a sideload or unsigned NSIS install
      works on the owner's machine.

### Phase 4: Store submission and GitHub assets
- [ ] First Microsoft Store submission certified and published (or submitted for review).
- [x] GitHub Release carries the macOS DMG, the Windows NSIS installer, and the Linux
      `.deb` and AppImage (no Mac App Store in this plan).
      v0.3.0 carries those four packages and `SHA256SUMS`.

### Phase 5: Automated release workflow
- [ ] `release.yml` on tags with macOS, Windows, and Linux jobs, secrets documented,
      checksums and artifacts uploaded; the macOS job takes the universal path only when
      the Intel Tesseract slice exists, and says so otherwise.
      Tag run 51913728091 published the unsigned v0.3.0 packages, with checksums.
      The unsigned path uses no signing secrets, and `release.yml` documents no
      signing secrets.
      The macOS job builds the Apple silicon DMG only, and the release notes say so,
      because no Intel Tesseract sidecar exists. Signing secrets and the universal
      path stay open for the later signed release.
- [x] One version source with a CI consistency check.
      The release workflow checks that the version files agree. That check passed on
      the v0.3.0 tag run and on the main dry run.
- [ ] One manual `workflow_dispatch` run on a branch proves the workflow builds the packages.
      The successful dry run 51911549091 was dispatched on `main`, not on a branch.

### Phase 6: Docs and close-out
- [ ] `docs/release.md`, getting-started install update, changelogs, `to_do.md`, and
      archive this plan.
      `docs/release.md` already described the unsigned tag path on `main` and needed
      no edit. The install docs, changelogs, and `to_do.md` now record the published
      unsigned release. Archive waits until signing, notarization, and the Store are done.

## Verification

- [ ] macOS: `codesign --verify --deep --strict` and `spctl -a -t exec -vv` pass;
      `xcrun stapler validate` succeeds on the DMG; a downloaded copy opens on a clean
      Apple silicon Mac with no Open Anyway. Check Intel too only when the release is
      universal.
- [ ] Windows: the Store package and the NSIS installer each install, launch, recognise
      text on one OCR page (the smoke test), and uninstall on a clean Windows VM; the
      matching certification checks pass.
- [x] Linux: the published `.deb` and AppImage each install or launch far enough to run
      the same OCR smoke test.
      The v0.3.0 Linux job ran `ci/scripts/check_linux_bundle.sh` on the packages it
      published: both sidecars read the smoke image, and the installed `.deb` stayed up.
- [ ] The release workflow produces the same artifacts from a manual run on a branch.
- [ ] `cargo test`, `pnpm test`, lint, typecheck, coverage, and local Sonar stay clean
      (this plan should add no product code).

## Open questions

- Store package: `makeappx` MSIX, or the signed NSIS/MSI path in Tauri's Store guide?
- Auto-update now that releases are signed, or later?
- Does the Mac App Store ever matter, or is Developer ID + notarization the only Mac
  channel?
- Where do the signing secrets live long term (GitHub environment with required reviewers
  is the default proposal)?

## Risks

| Risk | Likelihood | Impact | Mitigation |
|---|---|---|---|
| Notarization rejects a nested binary (sidecar/dylib) | med | med | Sign every nested executable with the same identity + runtime; `lipo` and `codesign` checks before submitting. |
| MSIX identity does not match Partner Center | med | high | Copy the identity triple from Partner Center into the manifest verbatim and check it in CI. |
| EXE/MSI Store submission is rejected for a missing signature, a web installer, or a mutable URL | med | high | Sign with a Trusted Root certificate, use the offline WebView2 installer, and host a versioned URL that does not change after submission. |
| Signing secrets leak into logs | low | high | GitHub encrypted secrets only; never echo the certificate or password; mask in the workflow. |
| Universal build breaks the sidecar | med | med | Ship Apple silicon only until an Intel sidecar exists; when it does, verify each nested binary's architectures before notarizing. |
| macOS strip bug returns with a new runner image | med | low | Keep `CARGO_PROFILE_RELEASE_STRIP=none` until the toolchain fix; the `to_do.md` item tracks it. |
| Store certification rejects the package | med | low | Run the matching certification checks locally first; keep the package a plain desktop app with no privileged install. |
| An unsigned Windows or Linux download is treated as the finished release | med | med | Say in the release notes which assets are unsigned, and keep Store submission on the signed or Store-resigned path. |

## Completion steps (when status = complete)

Follow [`prompts/cleanup-completed-work.md`](../prompts/cleanup-completed-work.md): set the
status, move this file to `plans/archive/completed/`, log the completion in the changelogs,
remove it from `to_do.md`, and clean `.context/` scratch files.
