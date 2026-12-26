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
checks that the tag matches `VERSION`, that the tagged commit is on `main`, that the remote
tag still points at that commit, and that the required checks for that commit passed from the
expected workflow path and event. Semgrep is read only from the pull-request run on the merged
pull request head. The workflow then builds and smoke-tests:

- macOS Apple silicon: `Scriptorium_<version>_aarch64.dmg`
- Windows: the NSIS `*-setup.exe`
- Linux: the `.deb` and the AppImage

Linux and Windows use the same package checks as [`bundle.yml`](../.github/workflows/bundle.yml):
the sidecar layout, the OCR smoke image, and a five-second launch. macOS mounts the DMG and
runs the signature, resource, and OCR checks against the `Scriptorium.app` inside it.

The GitHub Release is created as a draft. The workflow uploads those files and `SHA256SUMS`
to that draft's id. An asset already on the draft is reused only when its digest matches the
local file. A different digest stops the run and leaves the existing asset in place. The
workflow then checks that the draft has exactly those assets and digests, checks that the
remote tag still points at the built commit, and publishes that same release id. A failure
leaves the draft private. A retry resumes the draft only when it still carries this
workflow's marker, and publishes it only after the full asset set is present. A draft without
that marker is left alone. A tag that already has a published release is refused.

Protect `v*.*.*` tags before pushing the release tag. A repository admin creates a tag
ruleset, targets tags matching `v*.*.*`, enables **Restrict updates** and **Restrict
deletions**, and leaves **Restrict creations** off so the release tag can still be pushed.
Set enforcement to Active and grant no bypass. The publish check refuses a tag that has
already moved. The ruleset closes the gap between that check and publication, and it keeps
the tag from moving after the release is public. The API form of that target is
`refs/tags/v*.*.*`.

## Retry a failed draft

A failed upload can leave an empty asset in `starter` state. The next publish run refuses
that asset and does not delete it. A maintainer finishes that retry by hand:

1. Confirm the release is still a draft. `GET /repos/{owner}/{repo}/releases/tags/{tag}`
   returns only a published release, so use the release view instead:

   ```sh
   gh release view vMAJOR.MINOR.PATCH --repo kgforais1/scriptorium --json isDraft,databaseId,assets
   ```

   Stop if `isDraft` is false. Do not delete an asset from a public release.
2. List that draft's assets:

   ```sh
   gh api "repos/kgforais1/scriptorium/releases/RELEASE_ID/assets" --jq '.[] | {id, name, state, size, digest}'
   ```

   Remove an asset only when its `state` is `starter`. A `starter` asset is the failed
   upload placeholder.
3. If an asset is `uploaded` and its digest differs from the local file, stop. Compare
   that asset with the original workflow artifacts before removing anything. A rebuilt
   package can have a different digest from a valid draft asset.
4. Delete only a confirmed `starter` asset. Leave the draft and the tag in place:

   ```sh
   gh api --method DELETE "repos/kgforais1/scriptorium/releases/assets/ASSET_ID"
   ```

5. Rerun the failed **Publish the GitHub Release** job while that workflow run's artifacts
   are still available. Those artifacts are kept for 7 days. The retry resumes the same
   workflow-owned draft and uploads the missing file.

Intel Mac builds are not published. `scripts/fetch_tesseract.sh` has no macOS x86_64
sidecar.

## Local macOS build

```sh
CARGO_PROFILE_RELEASE_STRIP=none pnpm tauri build --bundles dmg
```

See [Release build on macOS](development.md#release-build-on-macos).
