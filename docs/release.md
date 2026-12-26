# Releasing Scriptorium

Last reviewed: 2026-12-26

How to publish a GitHub Release of the desktop app. Signing, notarization, and the
Microsoft Store stay in the [release plan](../plans/2026-12-21-release-and-distribution.md).
The packages this path publishes are unsigned, the same posture as v0.2.0: the macOS app
is ad-hoc signed and not notarized.

## Version

Keep these files on the same `MAJOR.MINOR.PATCH` value:

- [`VERSION`](../VERSION)
- [`package.json`](../package.json)
- [`src-tauri/Cargo.toml`](../src-tauri/Cargo.toml) and [`src-tauri/Cargo.lock`](../src-tauri/Cargo.lock)
- [`src-tauri/tauri.conf.json`](../src-tauri/tauri.conf.json)
- [`pyproject.toml`](../pyproject.toml)

[`ci/scripts/check_app_version.py`](../ci/scripts/check_app_version.py) checks that those
files agree. The release workflow runs it, and a tag must match `VERSION`.

Move the Unreleased notes in [`CHANGELOG.md`](../CHANGELOG.md) and
[`CHANGELOG.dev.md`](../CHANGELOG.dev.md) into a dated section for that version. The
release workflow reads the public changelog section for the GitHub Release notes.

## Build and publish

1. Merge the version bump to `main`.
2. Optionally run the **Release** workflow by hand on a branch. That builds the packages
   and keeps them as workflow artifacts. It publishes nothing. Do not push a scratch tag
   to dry-run the workflow.
3. Tag the merge commit `vMAJOR.MINOR.PATCH` and push the tag.

The tag push starts [`.github/workflows/release.yml`](../.github/workflows/release.yml). It
checks that the tag matches `VERSION`, that the tagged commit is on `main`, and builds:

- macOS Apple silicon: `Scriptorium_<version>_aarch64.dmg`
- Windows: the NSIS `*-setup.exe`
- Linux: the `.deb` and the AppImage

and creates the GitHub Release with those files and `SHA256SUMS`. A tag that already has
a release is refused.

Intel Mac builds are not published. `scripts/fetch_tesseract.sh` has no macOS x86_64
sidecar.

## Local macOS build

```sh
CARGO_PROFILE_RELEASE_STRIP=none pnpm tauri build --bundles dmg
```

See [Release build on macOS](development.md#release-build-on-macos).
