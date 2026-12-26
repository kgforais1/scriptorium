#!/usr/bin/env bash
# publish_github_release.sh — publish a GitHub Release only after every asset is uploaded.
#
# What it does:
#   Refuses a tag that already has a published release. Removes a leftover draft
#   only when that draft carries this workflow's ownership marker. Creates a new
#   draft, uploads the four packages and SHA256SUMS, checks the draft's asset
#   names, and only then publishes the draft.
#
# Inputs:
#   GITHUB_REF_NAME   the v*.*.* tag
#   GITHUB_REPOSITORY owner/name
#   VERSION           the app version, used in the release title
#   GH_TOKEN          a token that can write releases
#   notes.md          release notes
#   release-assets/   exactly one .deb, one .AppImage, one *-setup.exe, one .dmg,
#                     and SHA256SUMS
#
# Output:
#   Exit 0 after the release is public with those five assets. On failure after
#   this run creates its draft, that draft is deleted by release id and the tag
#   is left in place so the workflow can be re-run.
#
# Requirements:
#   gh, and a tag that already exists. The tag is never deleted: the person who
#   pushed it owns it.
set -euo pipefail

repo="${GITHUB_REPOSITORY:?GITHUB_REPOSITORY is required}"
tag="${GITHUB_REF_NAME:?GITHUB_REF_NAME is required}"
version="${VERSION:?VERSION is required}"
marker='<!-- scriptorium-release-workflow -->'
owned_release_id=""

if [ ! -f notes.md ]; then
  echo "notes.md is missing" >&2
  exit 1
fi

shopt -s nullglob
debs=(release-assets/*.deb)
appimages=(release-assets/*.AppImage)
setups=(release-assets/*-setup.exe)
dmgs=(release-assets/*.dmg)
test "${#debs[@]}" -eq 1
test "${#appimages[@]}" -eq 1
test "${#setups[@]}" -eq 1
test "${#dmgs[@]}" -eq 1
test -f release-assets/SHA256SUMS

assets=(
  "${debs[0]}"
  "${appimages[0]}"
  "${setups[0]}"
  "${dmgs[0]}"
  release-assets/SHA256SUMS
)

# Delete only the draft this run created, and only while it is still a draft.
cleanup_owned_draft() {
  if [ -n "${owned_release_id}" ]; then
    echo "removing draft release ${owned_release_id}" >&2
    gh api --method DELETE "repos/${repo}/releases/${owned_release_id}" > /dev/null || true
    owned_release_id=""
  fi
}

release_field() {
  gh release view "${tag}" --repo "${repo}" --json "$1" --jq ".$1"
}

# A published release is final. A draft is removed only when this workflow wrote
# its ownership marker; any other draft is left alone.
if gh release view "${tag}" --repo "${repo}" > /dev/null 2>&1; then
  draft_state="$(release_field isDraft)"
  if [ "${draft_state}" = "false" ]; then
    echo "release ${tag} already exists" >&2
    exit 1
  fi
  if [ "${draft_state}" != "true" ]; then
    echo "release ${tag} has an unexpected draft state: ${draft_state}" >&2
    exit 1
  fi
  existing_body="$(release_field body)"
  case "${existing_body}" in
    *"${marker}"*) ;;
    *)
      echo "draft ${tag} was not created by this workflow" >&2
      exit 1
      ;;
  esac
  existing_id="$(release_field databaseId)"
  echo "removing leftover draft ${tag} (${existing_id})"
  gh api --method DELETE "repos/${repo}/releases/${existing_id}" > /dev/null
fi

notes_file="$(mktemp)"
cat notes.md > "${notes_file}"
printf '\n%s\n' "${marker}" >> "${notes_file}"

gh release create "${tag}" \
  --repo "${repo}" \
  --verify-tag \
  --draft \
  --title "Scriptorium ${version}" \
  --notes-file "${notes_file}"
rm -f "${notes_file}"

owned_release_id="$(release_field databaseId)"
# EXIT covers an explicit exit, including an asset-list mismatch.
trap cleanup_owned_draft EXIT
created_body="$(release_field body)"
created_draft="$(release_field isDraft)"
case "${created_body}" in
  *"${marker}"*) ;;
  *)
    echo "new draft ${tag} is missing the workflow marker" >&2
    exit 1
    ;;
esac
if [ "${created_draft}" != "true" ]; then
  echo "new release ${tag} is not a draft" >&2
  exit 1
fi

gh release upload "${tag}" --repo "${repo}" "${assets[@]}"

expected="$(
  for asset in "${assets[@]}"; do
    basename "${asset}"
  done | sort | tr '\n' ' ' | sed 's/[[:space:]]*$//'
)"
uploaded="$(gh release view "${tag}" --repo "${repo}" --json assets --jq '[.assets[].name] | sort | join(" ")')"
if [ "${uploaded}" != "${expected}" ]; then
  echo "draft ${tag} has assets: ${uploaded}" >&2
  echo "expected: ${expected}" >&2
  exit 1
fi

# Disarm before publishing. If the edit reports an error after GitHub has already
# made the release public, deleting it would remove a release users can see.
owned_release_id=""
trap - EXIT
gh release edit "${tag}" --repo "${repo}" --draft=false || {
  echo "publishing ${tag} reported an error; check its state by hand:" >&2
  gh release view "${tag}" --repo "${repo}" --json isDraft,assets >&2 || true
  exit 1
}
