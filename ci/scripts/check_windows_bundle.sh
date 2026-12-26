#!/usr/bin/env bash
# check_windows_bundle.sh — prove a Windows NSIS build carries a working OCR sidecar.
#
# What it does:
#   Checks the release tree NSIS packages, installs the *-setup.exe silently,
#   checks the installed sidecar, tessdata, pdfium, and notices, runs the OCR
#   smoke image, and confirms the installed app stays up for five seconds.
#
# Inputs:
#   Run from the repository root, in Git Bash, after `pnpm tauri build --bundles nsis`.
#   Reads src-tauri/target/release, the NSIS installer, and tests/fixtures/ocr/smoke.png.
#   RUNNER_TEMP, when set, is the install directory parent.
#
# Output:
#   Exit 0 when the package passes. Exit 1 with the missing path or smoke output
#   when a check fails.
#
# Requirements:
#   Git Bash, cygpath, and a Windows host. bundle.yml and release.yml both call
#   this script so a release package gets the same check as the Bundle workflow.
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

release=src-tauri/target/release
find_one "${release}" '*/scriptorium-tesseract.exe' exec "release sidecar"
find_one "${release}" '*/tessdata/eng.traineddata' file "release tessdata"
find_one "${release}" '*/pdfium.dll' file "release pdfium"
find_one "${release}" '*/THIRD_PARTY_NOTICES.md' file "release notices"

setup="$(find src-tauri/target/release/bundle/nsis -maxdepth 1 -name '*-setup.exe' -print -quit)"
require_file "${setup}" src-tauri/target/release/bundle/nsis
install="${RUNNER_TEMP:-${TMPDIR:-/tmp}}/scriptorium-install"
rm -rf "${install}"
mkdir -p "${install}"
install_win="$(cygpath -w "${install}")"
# /D=<path> must be the last argument and unquoted as a whole switch, and the temp path
# has no spaces. MSYS_NO_PATHCONV keeps Git Bash from rewriting the switches as paths.
# shellcheck disable=SC2086
MSYS_NO_PATHCONV=1 "./${setup}" /S /D=${install_win}

find_one "${install}" '*/scriptorium-tesseract.exe' exec "installed sidecar"
install_bin="${FOUND}"
find_one "${install}" '*/tessdata/eng.traineddata' file "installed tessdata"
install_tessdata="${FOUND}"
find_one "${install}" '*/pdfium.dll' file "installed pdfium"
find_one "${install}" '*/THIRD_PARTY_NOTICES.md' file "installed notices"

if command -v tesseract > /dev/null 2>&1; then
  echo "system tesseract on PATH" >&2
  exit 1
fi
bin="$(cygpath -w "${install_bin}")"
tessdata="$(cygpath -w "$(dirname "${install_tessdata}")")"
work="$(mktemp -d)"
cp tests/fixtures/ocr/smoke.png "${work}/smoke.png"
echo "smoke windows: sidecar=${bin} tessdata_dir=${tessdata}"
# A native program still needs SystemRoot to start; nothing else is passed.
(cd "${work}" && env -i "SystemRoot=${SYSTEMROOT:-C:\\Windows}" "${bin}" smoke.png out \
  --tessdata-dir "${tessdata}" --psm 3 --oem 1 \
  -c tessedit_create_tsv=1 -c tessedit_create_txt=0)
if ! grep -qi "PRINCESS" "${work}/out.tsv"; then
  echo "out.tsv has no PRINCESS" >&2
  cat "${work}/out.tsv" >&2 || true
  rm -rf "${work}"
  exit 1
fi
echo "PRINCESS found in out.tsv"
rm -rf "${work}"

# Launch canary: the installed app must start and stay up for five seconds.
app="$(find "${install}" -maxdepth 2 -iname 'scriptorium.exe' -print -quit)"
require_exec "${app}" "${install}"
echo "launch canary: starting ${app}"
"${app}" &
app_pid=$!
sleep 5
if ! kill -0 "${app_pid}" 2>/dev/null; then
  echo "the app exited instead of staying up for five seconds" >&2
  exit 1
fi
# kill takes the MSYS pid; taskkill by image name is the reliable Windows fallback.
kill "${app_pid}" 2>/dev/null || taskkill //F //IM scriptorium.exe > /dev/null 2>&1 || true
echo "launch canary: the app stayed up for five seconds"
