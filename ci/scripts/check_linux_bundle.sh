#!/usr/bin/env bash
# check_linux_bundle.sh — prove a Linux release build carries a working OCR sidecar.
#
# What it does:
#   Unpacks the .deb and the AppImage, checks the sidecar, tessdata, pdfium, and
#   notices layout, runs the OCR smoke image through each sidecar, then installs
#   the .deb and confirms the app stays up for five seconds.
#
# Inputs:
#   Run from the repository root after `pnpm tauri build --bundles deb,appimage`.
#   Reads the packages under src-tauri/target/release/bundle/ and
#   tests/fixtures/ocr/smoke.png.
#
# Output:
#   Exit 0 when both packages pass. Exit 1 with the missing path or smoke output
#   when a check fails.
#
# Requirements:
#   dpkg-deb, xvfb-run, timeout, and a Linux host with the Tauri runtime libraries.
#   bundle.yml and release.yml both call this script so a release package gets the
#   same check as the Bundle workflow.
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

# The sidecar belongs on PATH as usr/bin/<name>, and the data under usr/lib/<name>.
require_linux_layout() {
  local bin="$1" tessdata="$2" label="$3"
  case "${bin}" in
    */usr/bin/scriptorium-tesseract) ;;
    *) echo "${label}: sidecar is not under usr/bin: ${bin}" >&2; exit 1 ;;
  esac
  case "${tessdata}" in
    */usr/lib/*/tessdata/eng.traineddata) ;;
    *) echo "${label}: tessdata is not under usr/lib/*/tessdata: ${tessdata}" >&2; exit 1 ;;
  esac
}

smoke() {
  local label="$1" bin="$2" tessdata="$3" work bin_abs tessdata_dir
  # The child runs in the temp directory, so both paths must be absolute first.
  bin_abs="$(cd "$(dirname "${bin}")" && pwd)/$(basename "${bin}")"
  tessdata_dir="$(cd "$(dirname "${tessdata}")" && pwd)"
  echo "smoke ${label}: sidecar=${bin_abs} tessdata_dir=${tessdata_dir}"
  work="$(mktemp -d)"
  cp tests/fixtures/ocr/smoke.png "${work}/smoke.png"
  (cd "${work}" && env -i "${bin_abs}" smoke.png out --tessdata-dir "${tessdata_dir}" \
    --psm 3 --oem 1 -c tessedit_create_tsv=1 -c tessedit_create_txt=0)
  if ! grep -qi "PRINCESS" "${work}/out.tsv"; then
    echo "${label}: out.tsv has no PRINCESS" >&2
    cat "${work}/out.tsv" >&2 || true
    rm -rf "${work}"
    exit 1
  fi
  echo "${label}: PRINCESS found in out.tsv"
  rm -rf "${work}"
}

if command -v tesseract > /dev/null 2>&1; then
  echo "system tesseract on PATH" >&2
  exit 1
fi

rm -rf tmp/bundle-deb tmp/bundle-appimage
mkdir -p tmp/bundle-deb tmp/bundle-appimage

deb="$(find src-tauri/target/release/bundle/deb -maxdepth 1 -name '*.deb' -print -quit)"
require_file "${deb}" src-tauri/target/release/bundle/deb
dpkg-deb -x "${deb}" tmp/bundle-deb
deb_root=tmp/bundle-deb
find_one "${deb_root}" '*/usr/bin/scriptorium-tesseract' exec "deb sidecar"
deb_bin="${FOUND}"
find_one "${deb_root}" '*/usr/lib/*/tessdata/eng.traineddata' file "deb tessdata"
deb_tessdata="${FOUND}"
find_one "${deb_root}" '*/libpdfium.so' file "deb pdfium"
find_one "${deb_root}" '*/THIRD_PARTY_NOTICES.md' file "deb notices"
require_linux_layout "${deb_bin}" "${deb_tessdata}" deb

appimage="$(find src-tauri/target/release/bundle/appimage -maxdepth 1 -name '*.AppImage' -print -quit)"
require_file "${appimage}" src-tauri/target/release/bundle/appimage
chmod +x "${appimage}"
# --appimage-extract runs the runtime without mounting, so no FUSE is needed here.
workspace="${GITHUB_WORKSPACE:-$(pwd)}"
(cd tmp/bundle-appimage && "${workspace}/${appimage}" --appimage-extract > /dev/null)
appimage_root=tmp/bundle-appimage/squashfs-root
find_one "${appimage_root}" '*/usr/bin/scriptorium-tesseract' exec "appimage sidecar"
appimage_bin="${FOUND}"
find_one "${appimage_root}" '*/usr/lib/*/tessdata/eng.traineddata' file "appimage tessdata"
appimage_tessdata="${FOUND}"
find_one "${appimage_root}" '*/libpdfium.so' file "appimage pdfium"
find_one "${appimage_root}" '*/THIRD_PARTY_NOTICES.md' file "appimage notices"
require_linux_layout "${appimage_bin}" "${appimage_tessdata}" appimage

smoke deb "${deb_bin}" "${deb_tessdata}"
smoke appimage "${appimage_bin}" "${appimage_tessdata}"

# Starts the installed app for five seconds. It is a startup canary, not a UI test:
# it catches missing shared libraries and startup crashes, not OCR or the sidecar.
[[ -n "${deb}" ]]
# Install through apt so the package's runtime dependencies resolve.
sudo apt-get -o Acquire::Retries=3 install -y "./${deb}"
work="$(mktemp -d)"
export XDG_DATA_HOME="${work}/data"
export LIBGL_ALWAYS_SOFTWARE=1
status=0
timeout --signal=TERM --kill-after=5 5 xvfb-run -a -s "-screen 0 1280x900x24" scriptorium || status=$?
# 124 is timeout's "still running when the five seconds ended", the pass case.
if [[ "${status}" -ne 124 ]]; then
  echo "the app exited with ${status} instead of staying up for five seconds" >&2
  exit 1
fi
echo "launch canary: the app stayed up for five seconds"
