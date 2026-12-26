#!/usr/bin/env bash
# publish_github_release.sh — publish a GitHub Release only after every asset is uploaded.
#
# What it does:
#   Refuses a tag that already has a published release. Resumes a leftover draft
#   only when one lookup shows it is still a draft and carries this workflow's
#   marker. Otherwise creates a draft and records the id from that create
#   response. Uploads the four packages and SHA256SUMS, checks that same id's
#   asset names, and only then publishes that id.
#
# Inputs:
#   GITHUB_REF_NAME   the v*.*.* tag
#   GITHUB_REPOSITORY owner/name
#   GITHUB_RUN_ID     this workflow run, written into the ownership marker
#   VERSION           the app version, used in the release title
#   GH_TOKEN          a token that can write releases
#   notes.md          release notes
#   release-assets/   exactly one .deb, one .AppImage, one *-setup.exe, one .dmg,
#                     and SHA256SUMS
#
# Output:
#   Exit 0 after the release is public with those five assets. A failure leaves
#   the draft private. A retry resumes that same workflow-owned draft by id.
#   The script never deletes a release, because GitHub's delete call cannot
#   require the release to still be a draft.
#
# Requirements:
#   gh and jq, and a tag that already exists. The tag is never deleted.
set -euo pipefail

repo="${GITHUB_REPOSITORY:?GITHUB_REPOSITORY is required}"
tag="${GITHUB_REF_NAME:?GITHUB_REF_NAME is required}"
run_id="${GITHUB_RUN_ID:?GITHUB_RUN_ID is required}"
version="${VERSION:?VERSION is required}"
marker_prefix='<!-- scriptorium-release-workflow'
marker="<!-- scriptorium-release-workflow run=${run_id} -->"
release_id=""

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

expected="$(
  for asset in "${assets[@]}"; do
    basename "${asset}"
  done | sort | tr '\n' ' ' | sed 's/[[:space:]]*$//'
)"

# Read one release by id and require that it is still this workflow's draft.
require_owned_draft() {
  local release_json draft body
  release_json="$(gh api "repos/${repo}/releases/${release_id}")"
  draft="$(printf '%s' "${release_json}" | jq -r .draft)"
  body="$(printf '%s' "${release_json}" | jq -r .body)"
  if [ "${draft}" != "true" ]; then
    echo "release ${release_id} is not a draft" >&2
    exit 1
  fi
  case "${body}" in
    *"${marker_prefix}"*) ;;
    *)
      echo "release ${release_id} was not created by this workflow" >&2
      exit 1
      ;;
  esac
}

# A published release is final. A leftover draft is resumed only when one lookup
# shows it is still a draft and carries this workflow's marker.
if existing="$(gh release view "${tag}" --repo "${repo}" --json databaseId,isDraft,body 2> /dev/null)"; then
  draft_state="$(printf '%s' "${existing}" | jq -r .isDraft)"
  release_id="$(printf '%s' "${existing}" | jq -r .databaseId)"
  existing_body="$(printf '%s' "${existing}" | jq -r .body)"
  if [ "${draft_state}" = "false" ]; then
    echo "release ${tag} already exists" >&2
    exit 1
  fi
  if [ "${draft_state}" != "true" ]; then
    echo "release ${tag} has an unexpected draft state: ${draft_state}" >&2
    exit 1
  fi
  case "${existing_body}" in
    *"${marker_prefix}"*) ;;
    *)
      echo "draft ${tag} was not created by this workflow" >&2
      exit 1
      ;;
  esac
  echo "resuming draft ${tag} (${release_id})"
else
  # The tag must already exist. Creating the release must not invent one.
  gh api "repos/${repo}/git/ref/tags/${tag}" > /dev/null
  payload="$(mktemp)"
  jq -n \
    --arg tag "${tag}" \
    --arg title "Scriptorium ${version}" \
    --rawfile notes notes.md \
    --arg marker "${marker}" \
    '{tag_name: $tag, name: $title, body: ($notes + "\n" + $marker + "\n"), draft: true}' \
    > "${payload}"
  created="$(gh api --method POST "repos/${repo}/releases" --input "${payload}")"
  rm -f "${payload}"
  # The id comes from the create response, not from a later lookup by tag.
  release_id="$(printf '%s' "${created}" | jq -r .id)"
  if [ "${release_id}" = "null" ] || [ -z "${release_id}" ]; then
    echo "release create did not return an id" >&2
    exit 1
  fi
fi

require_owned_draft

# --clobber lets a retry replace a partial upload on the same draft.
gh release upload "${tag}" --repo "${repo}" --clobber "${assets[@]}"

require_owned_draft
uploaded="$(gh api "repos/${repo}/releases/${release_id}" --jq '[.assets[].name] | sort | join(" ")')"
if [ "${uploaded}" != "${expected}" ]; then
  echo "draft ${release_id} has assets: ${uploaded}" >&2
  echo "expected: ${expected}" >&2
  exit 1
fi

# Publish the verified id. A failed draft stays private for the next retry.
gh api --method PATCH "repos/${repo}/releases/${release_id}" -F draft=false > /dev/null || {
  echo "publishing release ${release_id} reported an error; check its state by hand:" >&2
  gh api "repos/${repo}/releases/${release_id}" --jq '{draft, assets: [.assets[].name]}' >&2 || true
  exit 1
}
