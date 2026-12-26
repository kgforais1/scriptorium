#!/usr/bin/env bash
# publish_github_release.sh — publish a GitHub Release only after every asset is uploaded.
#
# What it does:
#   Refuses a tag that already has a published release, and refuses a tag whose
#   remote commit is not the commit this workflow built. Resumes a leftover draft
#   only when one lookup shows it is still a draft and carries this workflow's
#   marker. Otherwise creates a draft and records the id from that create
#   response. Uploads each missing asset to that id's upload URL. An asset that
#   is already on the draft is reused only when its digest matches the local
#   file. The script then checks that same id's asset names and digests, checks
#   the remote tag again, and only then publishes that id.
#
# Inputs:
#   GITHUB_REF_NAME   the v*.*.* tag
#   GITHUB_REPOSITORY owner/name
#   GITHUB_RUN_ID     this workflow run, written into the ownership marker
#   GITHUB_SHA        the commit this workflow built
#   VERSION           the app version, used in the release title
#   GH_TOKEN          a token that can write releases
#   notes.md          release notes
#   release-assets/   exactly one .deb, one .AppImage, one *-setup.exe, one .dmg,
#                     and SHA256SUMS
#
# Output:
#   Exit 0 after the release is public with those five assets. A failure leaves
#   the draft private. A retry resumes that same workflow-owned draft by id.
#   The script never deletes a release or an asset. GitHub's delete calls cannot
#   require the release to still be a draft, and --clobber deletes an asset
#   before the replacement upload finishes.
#
# Requirements:
#   gh, jq, and sha256sum, and a tag that already exists. The tag is never deleted.
set -euo pipefail

repo="${GITHUB_REPOSITORY:?GITHUB_REPOSITORY is required}"
tag="${GITHUB_REF_NAME:?GITHUB_REF_NAME is required}"
run_id="${GITHUB_RUN_ID:?GITHUB_RUN_ID is required}"
built_sha="${GITHUB_SHA:?GITHUB_SHA is required}"
version="${VERSION:?VERSION is required}"
marker_prefix='<!-- scriptorium-release-workflow'
marker="<!-- scriptorium-release-workflow run=${run_id} -->"
release_id=""
release_json=""
upload_url=""

if [[ ! -f notes.md ]]; then
  echo "notes.md is missing" >&2
  exit 1
fi

shopt -s nullglob
debs=(release-assets/*.deb)
appimages=(release-assets/*.AppImage)
setups=(release-assets/*-setup.exe)
dmgs=(release-assets/*.dmg)
[[ "${#debs[@]}" -eq 1 ]]
[[ "${#appimages[@]}" -eq 1 ]]
[[ "${#setups[@]}" -eq 1 ]]
[[ "${#dmgs[@]}" -eq 1 ]]
[[ -f release-assets/SHA256SUMS ]]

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

# sha256sum prints the digest and the file name. Keep only the digest.
local_digest() {
  printf 'sha256:%s' "$(sha256sum -- "$1" | awk '{print $1}')"
}

# The release source archive follows the remote tag. Refuse a tag that no longer
# points at the commit this workflow built. The commits endpoint peels an
# annotated tag to that commit.
require_tag_matches_build() {
  local tag_sha
  tag_sha="$(gh api "repos/${repo}/commits/${tag}" --jq .sha)"
  if [[ "${tag_sha}" != "${built_sha}" ]]; then
    echo "tag ${tag} points at ${tag_sha}, not built commit ${built_sha}" >&2
    exit 1
  fi
}

# Read one release by id and require that it is still this workflow's draft.
# The upload URL must name that same id, so a later upload cannot follow the tag
# onto a different release.
require_owned_draft() {
  local draft body expected_upload
  release_json="$(gh api "repos/${repo}/releases/${release_id}")"
  draft="$(printf '%s' "${release_json}" | jq -r .draft)"
  body="$(printf '%s' "${release_json}" | jq -r .body)"
  upload_url="$(printf '%s' "${release_json}" | jq -r .upload_url)"
  if [[ "${draft}" != "true" ]]; then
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
  expected_upload="https://uploads.github.com/repos/${repo}/releases/${release_id}/assets{?name,label}"
  if [[ "${upload_url}" != "${expected_upload}" ]]; then
    echo "release ${release_id} has an unexpected upload URL" >&2
    exit 1
  fi
}

# Upload one file to the verified draft id. Reuse an asset already on that draft
# only when it is fully uploaded and its digest matches. A different digest stops
# the run. The existing asset is left in place.
upload_or_reuse() {
  local path="$1"
  local name digest matches count state remote_digest encoded uploaded_json
  name="$(basename "${path}")"
  digest="$(local_digest "${path}")"
  require_owned_draft
  matches="$(printf '%s' "${release_json}" | jq -c --arg name "${name}" '[.assets[] | select(.name == $name)]')"
  count="$(printf '%s' "${matches}" | jq 'length')"
  if [[ "${count}" -gt 1 ]]; then
    echo "draft ${release_id} has more than one asset named ${name}" >&2
    exit 1
  fi
  if [[ "${count}" -eq 1 ]]; then
    state="$(printf '%s' "${matches}" | jq -r '.[0].state')"
    remote_digest="$(printf '%s' "${matches}" | jq -r '.[0].digest')"
    if [[ "${state}" == "starter" ]]; then
      echo "draft ${release_id} asset ${name} is in starter state" >&2
      echo "see docs/release.md to remove that starter asset and rerun the publish job" >&2
      exit 1
    fi
    if [[ "${state}" != "uploaded" || "${remote_digest}" != "${digest}" ]]; then
      echo "draft ${release_id} asset ${name} does not match the local file" >&2
      echo "if the asset is uploaded, compare it with the original workflow artifacts before removing anything" >&2
      exit 1
    fi
    echo "reusing ${name}"
    return
  fi
  encoded="$(jq -rn --arg name "${name}" '$name|@uri')"
  # Check the draft again immediately before the upload. The upload call itself
  # cannot require the release to still be a draft.
  require_owned_draft
  uploaded_json="$(
    gh api --method POST \
      -H "Accept: application/vnd.github+json" \
      -H "Content-Type: application/octet-stream" \
      --input "${path}" \
      "https://uploads.github.com/repos/${repo}/releases/${release_id}/assets?name=${encoded}"
  )"
  state="$(printf '%s' "${uploaded_json}" | jq -r .state)"
  remote_digest="$(printf '%s' "${uploaded_json}" | jq -r .digest)"
  if [[ "${state}" == "starter" ]]; then
    echo "upload of ${name} to draft ${release_id} left a starter asset" >&2
    echo "see docs/release.md to remove that starter asset and rerun the publish job" >&2
    exit 1
  fi
  if [[ "${state}" != "uploaded" || "${remote_digest}" != "${digest}" ]]; then
    echo "upload of ${name} to draft ${release_id} did not match the local file" >&2
    echo "if the asset is uploaded, compare it with the original workflow artifacts before removing anything" >&2
    exit 1
  fi
}

# Require the verified draft to hold exactly the local files, with matching digests.
require_matching_assets() {
  local assets_json uploaded asset name digest matches count state remote_digest
  require_owned_draft
  assets_json="$(gh api "repos/${repo}/releases/${release_id}/assets?per_page=100")"
  uploaded="$(printf '%s' "${assets_json}" | jq -r '[.[].name] | sort | join(" ")')"
  if [[ "${uploaded}" != "${expected}" ]]; then
    echo "draft ${release_id} has assets: ${uploaded}" >&2
    echo "expected: ${expected}" >&2
    exit 1
  fi
  for asset in "${assets[@]}"; do
    name="$(basename "${asset}")"
    digest="$(local_digest "${asset}")"
    matches="$(printf '%s' "${assets_json}" | jq -c --arg name "${name}" '[.[] | select(.name == $name)]')"
    count="$(printf '%s' "${matches}" | jq 'length')"
    state="$(printf '%s' "${matches}" | jq -r '.[0].state')"
    remote_digest="$(printf '%s' "${matches}" | jq -r '.[0].digest')"
    if [[ "${count}" -eq 1 && "${state}" == "starter" ]]; then
      echo "draft ${release_id} asset ${name} is in starter state" >&2
      echo "see docs/release.md to remove that starter asset and rerun the publish job" >&2
      exit 1
    fi
    if [[ "${count}" -ne 1 || "${state}" != "uploaded" || "${remote_digest}" != "${digest}" ]]; then
      echo "draft ${release_id} asset ${name} does not match the local file" >&2
      echo "if the asset is uploaded, compare it with the original workflow artifacts before removing anything" >&2
      exit 1
    fi
  done
}

require_tag_matches_build

# A published release is final. A leftover draft is resumed only when one lookup
# shows it is still a draft and carries this workflow's marker.
if existing="$(gh release view "${tag}" --repo "${repo}" --json databaseId,isDraft,body 2> /dev/null)"; then
  draft_state="$(printf '%s' "${existing}" | jq -r .isDraft)"
  release_id="$(printf '%s' "${existing}" | jq -r .databaseId)"
  existing_body="$(printf '%s' "${existing}" | jq -r .body)"
  if [[ "${draft_state}" == "false" ]]; then
    echo "release ${tag} already exists" >&2
    exit 1
  fi
  if [[ "${draft_state}" != "true" ]]; then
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
  if [[ "${release_id}" == "null" || -z "${release_id}" ]]; then
    echo "release create did not return an id" >&2
    exit 1
  fi
fi

for asset in "${assets[@]}"; do
  upload_or_reuse "${asset}"
done

require_matching_assets
require_tag_matches_build

# Publish the verified id. A failed draft stays private for the next retry.
gh api --method PATCH "repos/${repo}/releases/${release_id}" -F draft=false > /dev/null || {
  echo "publishing release ${release_id} reported an error; check its state by hand:" >&2
  gh api "repos/${repo}/releases/${release_id}" --jq '{draft, assets: [.assets[].name]}' >&2 || true
  exit 1
}
