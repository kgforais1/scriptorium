#!/usr/bin/env bash
# publish_github_release.sh — publish a GitHub Release only after every asset is uploaded.
#
# What it does:
#   Refuses a tag that already has a published release. Removes a leftover draft
#   only when one lookup shows it is still a draft and carries this workflow's
#   marker. Creates a draft, records the id from that create response, uploads
#   the four packages and SHA256SUMS, checks the asset names, and only then
#   publishes the draft.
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
#   Exit 0 after the release is public with those five assets. On failure after
#   this run creates its draft, cleanup deletes that id only if the release is
#   still a draft carrying this run's marker. The tag is left in place.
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

# Re-read the release by id. Delete it only while it is still this run's draft.
cleanup_owned_draft() {
  local release_json draft body
  if [ -z "${owned_release_id}" ]; then
    return
  fi
  if ! release_json="$(gh api "repos/${repo}/releases/${owned_release_id}")"; then
    echo "could not re-read draft release ${owned_release_id}" >&2
    owned_release_id=""
    return
  fi
  draft="$(printf '%s' "${release_json}" | jq -r .draft)"
  body="$(printf '%s' "${release_json}" | jq -r .body)"
  if [ "${draft}" != "true" ]; then
    echo "release ${owned_release_id} is no longer a draft; leaving it" >&2
    owned_release_id=""
    return
  fi
  case "${body}" in
    *"${marker}"*) ;;
    *)
      echo "release ${owned_release_id} is not this run's draft; leaving it" >&2
      owned_release_id=""
      return
      ;;
  esac
  echo "removing draft release ${owned_release_id}" >&2
  gh api --method DELETE "repos/${repo}/releases/${owned_release_id}" > /dev/null || true
  owned_release_id=""
}

# A published release is final. A leftover draft is removed only when one lookup
# shows it is still a draft and carries this workflow's marker.
if existing="$(gh release view "${tag}" --repo "${repo}" --json databaseId,isDraft,body 2> /dev/null)"; then
  draft_state="$(printf '%s' "${existing}" | jq -r .isDraft)"
  existing_id="$(printf '%s' "${existing}" | jq -r .databaseId)"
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
  echo "removing leftover draft ${tag} (${existing_id})"
  gh api --method DELETE "repos/${repo}/releases/${existing_id}" > /dev/null
fi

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
owned_release_id="$(printf '%s' "${created}" | jq -r .id)"
if [ "${owned_release_id}" = "null" ] || [ -z "${owned_release_id}" ]; then
  echo "release create did not return an id" >&2
  exit 1
fi
trap cleanup_owned_draft EXIT
created_draft="$(printf '%s' "${created}" | jq -r .draft)"
created_body="$(printf '%s' "${created}" | jq -r .body)"
case "${created_body}" in
  *"${marker}"*) ;;
  *)
    echo "new draft ${tag} is missing this run's marker" >&2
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
