#!/usr/bin/env bash
# check_macos_bundle.sh — prove the macOS DMG being published carries a working OCR sidecar.
#
# What it does:
#   Mounts the built DMG and checks the Scriptorium.app inside it for the sidecar,
#   tessdata, pdfium, and notices, verifies the ad-hoc signature, and runs the OCR
#   smoke image against that same app.
#
# Inputs:
#   Run from the repository root after `pnpm tauri build --bundles app,dmg`.
#   Reads the single .dmg under src-tauri/target/release/bundle/dmg and
#   tests/fixtures/ocr/smoke.png.
#
# Output:
#   Exit 0 when the app inside the DMG passes. Exit 1 with the missing path or
#   smoke output when a check fails.
#
# Requirements:
#   macOS with codesign and hdiutil. The Bundle workflow has no macOS job, so the
#   release workflow runs this check on the DMG it is about to upload.
set -euo pipefail

dump_tree() {
  find "$1" -maxdepth 5 -print 2> /dev/null || true
}

require_file() {
  if [[ -z "$1" || ! -f "$1" ]]; then
    echo "expected file missing: ${1:-<none found>}" >&2
    echo "bundle tree under $2:" >&2
    dump_tree "$2" >&2
    exit 1
  fi
}

require_exec() {
  require_file "$1" "$2"
  if [[ ! -x "$1" ]]; then
    ls -l "$1" >&2 || true
    echo "expected an executable at $1" >&2
    exit 1
  fi
}

FOUND=""

# find_one sets FOUND to the first match for pattern under root, then checks it.
find_one() {
  local root="$1" pattern="$2" kind="$3" what="$4"
  FOUND="$(find "${root}" -path "${pattern}" -print -quit)"
  if [[ -z "${FOUND}" ]]; then
    echo "expected ${what}, no match for ${pattern} under ${root}" >&2
    dump_tree "${root}" >&2
    exit 1
  fi
  if [[ "${kind}" == exec ]]; then
    require_exec "${FOUND}" "${root}"
  else
    require_file "${FOUND}" "${root}"
  fi
  echo "found ${what}: ${FOUND}"
}

dmg_count="$(find src-tauri/target/release/bundle/dmg -maxdepth 1 -name '*.dmg' | wc -l | tr -d ' ')"
if [[ "${dmg_count}" -ne 1 ]]; then
  echo "expected exactly one DMG, found ${dmg_count}" >&2
  exit 1
fi
dmg="$(find src-tauri/target/release/bundle/dmg -maxdepth 1 -name '*.dmg' -print -quit)"
require_file "${dmg}" src-tauri/target/release/bundle/dmg

mount_point="$(mktemp -d)"
cleanup_mount() {
  hdiutil detach "${mount_point}" -quiet || true
  rmdir "${mount_point}" 2> /dev/null || true
}
trap cleanup_mount EXIT
hdiutil attach -nobrowse -readonly -mountpoint "${mount_point}" "${dmg}" > /dev/null

# Check the app inside the DMG, which is the copy the release publishes.
app="${mount_point}/Scriptorium.app"
if [[ ! -d "${app}" ]]; then
  echo "DMG does not contain Scriptorium.app: ${dmg}" >&2
  dump_tree "${mount_point}" >&2
  exit 1
fi

find_one "${app}" '*/Contents/MacOS/scriptorium-tesseract' exec "macos sidecar"
sidecar="${FOUND}"
find_one "${app}" '*/Contents/Resources/tessdata/eng.traineddata' file "macos tessdata"
tessdata="${FOUND}"
find_one "${app}" '*/libpdfium.dylib' file "macos pdfium"
find_one "${app}" '*/THIRD_PARTY_NOTICES.md' file "macos notices"

codesign --verify --deep --strict "${app}"
codesign --verify --strict "${sidecar}"

if command -v tesseract > /dev/null 2>&1; then
  echo "system tesseract on PATH" >&2
  exit 1
fi

bin_abs="$(cd "$(dirname "${sidecar}")" && pwd)/$(basename "${sidecar}")"
tessdata_dir="$(cd "$(dirname "${tessdata}")" && pwd)"
echo "smoke macos: sidecar=${bin_abs} tessdata_dir=${tessdata_dir}"
work="$(mktemp -d)"
cp tests/fixtures/ocr/smoke.png "${work}/smoke.png"
(cd "${work}" && env -i "${bin_abs}" smoke.png out --tessdata-dir "${tessdata_dir}" \
  --psm 3 --oem 1 -c tessedit_create_tsv=1 -c tessedit_create_txt=0)
if ! grep -qi "PRINCESS" "${work}/out.tsv"; then
  echo "macos: out.tsv has no PRINCESS" >&2
  cat "${work}/out.tsv" >&2 || true
  rm -rf "${work}"
  exit 1
fi
echo "macos: PRINCESS found in out.tsv"
rm -rf "${work}"
