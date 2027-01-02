# Scriptorium — CI & hooks

Last reviewed: 2026-12-26

## Recommendation (what runs where)

| Check | Pre-commit | Pre-push | CI fast (`ci.yml`) | CI slow (`security.yml`) |
|---|---|---|---|---|
| **File line count** | ✅ `check-file-size` | — | ✅ all tracked files | — |
| **Living backlog size** | ✅ `check-todo-limits` | — | ✅ `to_do.md` | — |
| **Backlog ↔ plans sync** | ✅ `check-todo-plan-sync` (advisory) | — | ✅ advisory (allowed to fail) | — |
| **Complexity** | ✅ ruff `C901` and `PLR0912`; ESLint `complexity` (`ts: eslint`) | — | ✅ same, plus clippy `cognitive_complexity` in `Rust (src-tauri)` | — |
| **Secrets** | ✅ gitleaks + private-key | — | ✅ gitleaks full history | TruffleHog weekly (advisory) |
| **Lint** | ✅ ruff, markdownlint, shellcheck | — | ✅ same + actionlint | — |
| **Lint (TypeScript)** | ✅ `ts: eslint` on staged `.ts`/`.tsx` | — | ✅ `pnpm lint` (`Lint & test (TypeScript)`) | — |
| **Doc comments** | ✅ `ts: eslint` (`jsdoc/require-jsdoc`, exports only) | — | ✅ same, plus `missing_docs` in `Rust (src-tauri)` | — |
| **Type check (Python)** | — | ✅ basedpyright | ✅ basedpyright | — |
| **Rust fmt / clippy / test** | — | — | ✅ required from **M0** once `src-tauri/` exists | — |
| **Type check (TypeScript)** | ✅ `types: tsc` on `.ts`/`.tsx` changes | — | ✅ `pnpm typecheck` (app and config files) | — |
| **Audit (pnpm + cargo)** | — | — | ✅ required (`Dependency audit`; informational findings pass, audit and tooling failures fail closed) | ✅ weekly re-run (`Dependency audit (weekly)`) |
| **Tests + coverage** | — | — | ✅ pytest-cov (`fail_under` 46) | — |
| **Tests + coverage (TypeScript)** | — | — | ✅ `pnpm test:coverage` (Vitest; lines ≥ 80 on `src/lib/**`) | — |
| **Rust coverage** | — | — | ✅ `cargo llvm-cov --fail-under-lines 80` (82.25% lines on Linux, 2026-11-06) | — |
| **SAST** | — | — | — | ✅ Semgrep on PR (whole repo; templates/scratch in `.semgrepignore`) |
| **SonarQube (local, opt-in)** | `sonar-freshness` (no-op unless `SONAR_FRESHNESS_GATE=1`) | `sonar-freshness-push` (same opt-in) | — never | — never |
| **CodeQL** | — | — | — | ✅ already required: GitHub default setup, ruleset code scanning (not a job in `security.yml`) |

SonarQube is local and manual: see [`sonarqube.md`](sonarqube.md). CI never needs `SONAR_TOKEN`.

Dependabot covers pip, npm, github-actions and cargo (`.github/dependabot.yml`). CodeQL is the ruleset code-scanning requirement above. **Rust fmt/clippy/test belong in M0**, not M0.5 — see foundation plan.

## Quick start

```bash
pip install pre-commit
pre-commit install --hook-type pre-commit --hook-type pre-push
pre-commit run --all-files
pre-commit run --all-files --hook-stage pre-push   # basedpyright
```

## Required GitHub checks

The default-branch ruleset requires every check below except `Rust coverage`, which is proposed. The four added on 2026-11-06 are `Rust (windows-latest)`, `Rust (macos-latest)`, `Lint & test (TypeScript)` and `Third-party licences`. The ruleset also has a `code_quality` rule (blocks on errors) and a `code_coverage` rule with `max_coverage_drop: 0` and no minimum line coverage. GitHub's docs disagree on what 0 means for the drop: the UI guide says 0 disables a threshold, while the REST reference says a PR that lowers coverage by more than this amount is blocked, which at 0 would forbid any drop. The rule has no data: Code Quality is enabled, but coverage upload returns HTTP 404 on this personal-account repo (tried in #80). Coverage is enforced in CI instead, by Python `fail_under`, the Vitest thresholds and the Rust floor.

- `Policy (file size, docs, backlog)`
- `Lint & format`
- `Type check (Python)`
- `Tests & coverage`
- `Secret scan (gitleaks)`
- `SAST — Semgrep` (from Security workflow)
- `Rust (src-tauri)` — **required from M0** once `src-tauri/` exists (`cargo fmt`, then `clippy` / `test` / `check` with `--locked`, then `pnpm build` and `cargo build --locked --features tauri/custom-protocol`; exact job name must match `ci.yml`). Plain `cargo build` without that feature does not embed `frontendDist` in Tauri 2 (dev builds use `devUrl`), so the extra step fails when `dist/` is missing — the gap **LC-M2** called out after M0 review.
- `Rust (windows-latest)` and `Rust (macos-latest)` — the `rust-cross` matrix (`clippy --locked --all-targets`, `test --locked`)
- `Type check (TypeScript)` — `pnpm install` + `pnpm typecheck` (app and config files)
- `Lint & test (TypeScript)` — `pnpm install` + `pnpm lint` (ESLint) + `pnpm skin:check` (step "Skin CSS is current": the committed `src/styles/skin-<id>.css` matches `design/skins/<id>/tokens.json`; fix with `pnpm skin:css`) + `pnpm skin:lint` (step "Skin literals": no colour, font-family, radius, or filter literals in `src/features/reader/` CSS and TSX outside `engine/`) + `pnpm test:coverage` (Vitest, lines ≥ 80 on `src/lib/**`) + `pnpm build` (the production bundle)
- `Third-party licences` — `pnpm licenses:check` runs `scripts/gen-licenses.mjs --check`: `cargo about` (config `src-tauri/about.toml`) must accept the licence of every Rust crate the app ships (it skips crates used only as dev or build dependencies), and the committed `THIRD_PARTY_LICENSES.generated.md` must match. Fix with `pnpm licenses:gen` (needs the cargo-about version in `package.json` `config.cargoAboutVersion`, which CI also installs).
- `Rust coverage` — *proposed*. `cargo llvm-cov --fail-under-lines 80` (job summary and the `rust-lcov` artifact). Linux skips the macOS `sips` fixtures, so ingest reads low.
- `Dependency audit` — `pnpm audit --prod` + `cargo audit` (uses `src-tauri/.cargo/audit.toml`). Informational findings pass. The job fails closed on a vulnerability and when the audit did not complete: an advisory-database fetch failure, a command error, or exhausted registry retries.
- `CodeQL` — GitHub **default setup** (`dynamic/github-code-scanning/codeql`). Already required by the branch ruleset as code scanning (alert threshold errors; security alerts high or higher), not a status-check context and not a workflow file

`Dependency audit` replaced the old `Audit (advisory)` job (`rustsec/audit-check` + `continue-on-error`), which failed spuriously on `main` for missing `checks: write` while still going green on PRs.

### When `Dependency audit` goes red

The job in `.github/workflows/ci.yml` fails if either step fails: `pnpm audit --prod`, then
`cargo audit` in `src-tauri`. Read the failing step name in the log before doing anything else.

`cargo audit` (CI installs `cargo-audit` 0.22.2) fails this job for a vulnerability in
`src-tauri/Cargo.lock`. It also exits non-zero when the advisory database cannot be fetched
or the audit command itself errors — read that error before changing a dependency.
Unmaintained, unsound, notice, and yanked findings are warnings that exit 0 — this job
passes no `--deny`. Do not suppress a warning to clear this check.

If the failing step is `pnpm audit --prod`, read the annotation before bumping anything.
`ci/scripts/pnpm-audit.sh` installs the pnpm version from `package.json` `packageManager`
and retries only registry-shaped output (default 3 attempts, `PNPM_AUDIT_ATTEMPTS` 1–5).
Exhausted `pnpm audit` retries fail with `Audit did not run`. A failed `corepack enable`
or a missing `pnpm` reports `Audit tooling unavailable` (missing `pnpm` exits 127).
`corepack prepare` retries only when its output is a registry error; after those retries
it reports `Audit tooling unavailable`. A permanent prepare or `packageManager` failure
reports `pnpm setup failed` — read that log and fix the toolchain, and do not rerun the
job as if it were a registry flake. `Audit did not run` and an exhausted registry
`Audit tooling unavailable` are infrastructure: re-run the job, do not bump a package,
and do not read the run as a clean audit. A non-transient `pnpm audit` failure reports
`pnpm audit failed`; read the log above that annotation before changing a dependency. If the
annotation is `Vulnerabilities found`, the cargo steps below do not apply. Inspect each
affected production dependency in the log and choose the update that contains the fix:
a lockfile update when a patched version is already inside the declared range, or a
`package.json` range change plus a lockfile update when the range blocks it. Re-run
`pnpm audit --prod`. This repo has no pnpm ignore file.

Dependabot security updates are not a backstop until GitHub has imported the advisory. A
compatible bump can still arrive as a version update after `cooldown.default-days`, on the
cargo schedule (monthly, grouped into one minor/patch PR), with no advisory import, so
that path can take up to about five weeks. Do not wait for it; apply the fix by hand. As of 2026-10-24,
RUSTSEC-2026-0382 (published 2026-10-20) and RUSTSEC-2026-0383 (published 2026-10-19), both
aliased to `CVE-2026-111943`, were absent from GitHub's advisory database, and this repo had
neither a Dependabot alert nor a Dependabot security-update PR for `rustls-webpki` or
`webpki-root-certs` (PR #49 is the hand-written fix). Re-check with
`gh api "/advisories?cve_id=CVE-2026-111943"` before assuming that gap is still open.
`cooldown` does not delay security updates; it only delays version updates.

The weekly `Dependency audit (weekly)` job (`security.yml`, Mondays 04:00 UTC, skipped on pull
requests) re-runs both audits plus the expiry script, so a quiet repo turns red within a week.
It is a separate Security workflow run, not the ruleset-required `Dependency audit` check.

For a `cargo audit` vulnerability, work in `src-tauri` and decide from the patched version in
the log:

1. **Patched version is inside the current requirement.** `cargo update -p <crate> --dry-run`
   and apply only if the dry-run moves that crate to the patched version — `Locking 0 packages`
   means the compatible set did not move. Drop `--dry-run` to write `src-tauri/Cargo.lock`.
2. **Patched version is outside the requirement, and the bound is a direct dependency this
   repo controls.** Bump it in `src-tauri/Cargo.toml`, then update the lockfile. That is a
   manifest change, not a suppression.
3. **No version you can select contains the fix, because a third-party requirement blocks it.**
   Add the ID under `advisories.ignore` in `src-tauri/.cargo/audit.toml`. In
   `src-tauri/.cargo/audit-exceptions.toml`, replace `exceptions = []` with the first
   `[[exceptions]]` row (`id`, `expires` as a quoted `YYYY-MM-DD` string, for example
   `expires = "2027-01-31"`, and `reason`). Add each later
   exception as another `[[exceptions]]` row. Do not leave `exceptions = []` beside those
   rows: before the rows TOML rejects the key and a `[[exceptions]]` table; after them the
   array becomes a stray field of the last row. `cargo audit` stays
   green while the ignore is present; required `Policy (file size, docs, backlog)` fails once
   `today` is after `expires`. Do this only for a vulnerability. An unsound, unmaintained,
   notice, or yanked finding already exits 0, and suppressing it hides the warning.
   `RUSTSEC-2024-0429` was that kind before the Tauri 2.13 update: `glib` 0.18.5 via
   `gtk` 0.18.2, required by tauri 2.12.5, fixed in `glib` 0.20. The current lockfile uses
   `glib` 0.22.11, so `cargo audit` no longer prints it; it was never ignored.

Then `cargo audit` (expect exit 0) and `cargo test`, both from `src-tauri`. PR the lockfile —
and `Cargo.toml` when step 2 applied.

Worked example: RUSTSEC-2026-0382/0383, lockfile-only, PR #49.

## E2E (`e2e.yml`)

The `E2E` workflow drives the built app through `tauri-driver` with WebdriverIO. It runs
weekly (Tuesdays 05:41 UTC), on a `v*` tag push, on `workflow_dispatch`, and on a PR
labeled `e2e` - never on every push. It calls the
Bundle workflow in the same run, downloads its Linux `.deb`, installs the app, and runs
`pnpm e2e`. Linux uses WebKitWebDriver under Xvfb with Mesa software GL;
Windows is blocked on hosted runners (WebView2 refuses the Edge Driver's debugging port),
so only Linux runs. macOS is not automated either: `tauri-driver` does not support it, so
the manual pass covers the native macOS webview. `pnpm shots` is a separate browser
screenshot check (Chromium against Vite with a stubbed Tauri bridge), not webview or IPC
coverage. A run is a smoke of the real IPC seam, not a replacement for the manual script.

## Release (`release.yml`)

The `Release` workflow builds the macOS DMG, the Windows NSIS installer, and the Linux
`.deb` and AppImage, then smoke-tests those packages before upload. A `workflow_dispatch`
run keeps the files as artifacts and publishes nothing. A `v*.*.*` tag push publishes them
to a GitHub Release when the tag matches `VERSION`, the tagged commit is on `main`, the remote
tag still points at that commit, and the required checks for that commit passed from the
expected GitHub Actions workflows. The release is drafted, assets are uploaded to that draft
id, matching digests are reused, and only then is it published. The packages are unsigned.
A failed upload can leave a draft asset in `starter` state that a retry refuses.
[`docs/release.md`](release.md) says how to confirm the draft, remove only that `starter`
asset, and rerun the publish job. An uploaded asset with a different digest is compared
with the original artifacts before anything is removed.

## Bundled C library CVEs

`cargo audit`, Dependabot and OSV match advisories to crate versions, so they cannot see C
sources vendored inside `-sys` crates. They also cannot see the C libraries built into the
Tesseract sidecar. `ci/scripts/check_bundled_c_cves.py` closes both gaps. For a
`source = "crate"` entry it takes the crate version from `src-tauri/Cargo.lock`, reads the C
version from the crate source (`$CARGO_HOME/registry/src`, or `$CARGO_HOME/git/checkouts` for a
crate patched to a git source, where the checkout's HEAD must be the locked commit). For a
`source = "script"` entry it reads the version with a regex from a repository file. That is how
the seven sidecar libraries pinned in `scripts/build_tesseract.sh` are tracked: Tesseract,
Leptonica, zlib, libpng, libjpeg-turbo, libtiff, and libwebp. The script then asks the NVD CVE
API 2.0 (`cpeName=...`, which expands version ranges) for CVEs on that exact version. It exits
non-zero for any CVE not in `ci/bundled-c-exceptions.toml`, for an expired exception, for a
missing crate source, and when the NVD is unreachable or keeps rate limiting (it fails closed).

The `bundled-c-cves` job in `security.yml` runs weekly, on manual dispatch, and on PRs that change
`src-tauri/Cargo.lock`, the manifest, the exceptions, the checker, or
`scripts/build_tesseract.sh`. An optional `NVD_API_KEY` repository secret speeds it up; without
one the script sleeps about 7 seconds between requests.

- **Run locally:** `cargo fetch --manifest-path src-tauri/Cargo.toml`, then
  `python3 ci/scripts/check_bundled_c_cves.py`.
- **Add a library:** add a `[[library]]` to `ci/bundled-c.toml`. For a `-sys` crate, set `crate`,
  the `version_file` inside the crate, and the `version_regex`: capture groups are joined with
  `.`. For a script pin, set `source = "script"`, a `version_file` relative to the repository
  root, and a `version_regex` that captures the version from that file. Every entry also needs the NVD `cpe_vendor` and `cpe_product`. Every entry also needs a
  canary: a `canary_version` and a `canary_cve` that NVD lists for that version under the same
  CPE. Verify it live with
  `cves/2.0?cpeName=cpe:2.3:a:<vendor>:<product>:<canary_version>:*:*:*:*:*:*:*`. The script queries
  the canary first and exits 2 if the CVE is missing, because a wrong CPE returns zero CVEs and
  would pass forever (NVD files Little CMS under `little_cms`, not `little_cms_color_engine`). If
  no canary exists, set `canary = "none"` and a `canary_note`; the script then warns on every run.
  Check the version by hand in `~/.cargo/registry/src` (or `~/.cargo/git/checkouts` for a git patch),
  or in the pin script.
- **Git-patched crates:** `cargo audit` cannot match a crate patched to a git source, and
  Dependabot does not move a pinned `rev`. For `openjpeg-sys` (patched to OpenJPEG 2.5.4), this
  check is the only CVE tripwire. Drop the patch per `to_do.md` once a release bundles 2.5.4.
- **Add or extend an exception:** add an `[[exceptions]]` row with `id`, `library`, `reason` and
  `expires` (`YYYY-MM-DD`). Extend only after re-checking, and keep the reason current.

## pdfium bump policy

PDF import loads a prebuilt pdfium library from
[bblanchon/pdfium-binaries](https://github.com/bblanchon/pdfium-binaries) (the build without V8
and XFA). `scripts/fetch_pdfium.sh` pins one release and a SHA-256 for each platform's archive.
No tool watches pdfium: it has no NVD CPE, so `check_bundled_c_cves.py` cannot track it, and
Dependabot does not see the script.

- **Cadence:** the maintainer moves to the latest pdfium-binaries release at least once per app
  release, and at once when pdfium publishes a security fix.
- **How:** change `PDFIUM_RELEASE`, download each archive yourself, and replace each hash with
  the `sha256sum` of what you downloaded. Never copy a hash from the release page unchecked.
  The CI cache key hashes the script, so it changes by itself.
- **Check the crate:** `pdfium-render` binds one pdfium API version (its `pdfium_latest` feature).
  A newer pdfium than the crate's is fine until a function it needs is missing. If the crate has
  a newer release, bump it in the same change. Run `cargo test`, which renders every PDF fixture.
- **Notices:** replace the pdfium section of `THIRD_PARTY_NOTICES.md` with the `LICENSE` file and
  `licenses/` directory of the new archive, and update the version line there.
- **Advisories:** at each release, search for pdfium advisories against the pinned version and
  record the result in the advisory section of `THIRD_PARTY_NOTICES.md`.

## Tesseract bump policy

The `scriptorium-tesseract` sidecar statically links Tesseract, Leptonica, zlib, libpng,
libjpeg-turbo, libtiff, and libwebp. [`scripts/build_tesseract.sh`](../scripts/build_tesseract.sh)
pins every version and SHA-256. `ci/bundled-c.toml` reads those pins, so the bundled-C CVE check
watches them too.

- **Cadence:** bump when an upstream release has a security fix, or when
  `check_bundled_c_cves.py` reports a CVE for a pinned version. A library bump alone does not
  change the engine id.
- **How:** change the version and its SHA-256 in `scripts/build_tesseract.sh`. Check the hash
  against the project's published checksum or signature where one exists. Open a PR, and let the
  `Tesseract build` workflow pass on all three platforms.
- **Publish:** the publish job runs only from `main`, so merge the bump PR first. Then, after
  approval, dispatch `Tesseract build` on `main` with a new release tag,
  `tesseract-<version>-r<n>`. Raise the `r` number when only the bundled libraries changed. The
  publish job refuses an existing tag or release.
- **Pin the app:** in a follow-up PR, set `TESSERACT_RELEASE` in `scripts/fetch_tesseract.sh`
  to the new tag, then copy in the hashes from the release's `SHA256SUMS`. In
  `src-tauri/src/ocr/tesseract.rs`, set `TESSERACT_RELEASE` to the same tag and
  `TESSERACT_VERSION` to the new version. Update the expected `id()` in
  `src-tauri/src/ocr/tesseract/tests.rs`. Run `pnpm tesseract:fetch` and `cargo test`.
- **Engine version:** if Tesseract itself changed, rerun `python3 scripts/ocr_spike.py` with the
  flags in its `--help`, record the result in [`docs/ocr.md`](../docs/ocr.md), and note that a new
  engine id redoes OCR for every book.
- **Notices:** update the version lines and any changed licence texts in
  `THIRD_PARTY_NOTICES.md`.
- **Exceptions:** `check_bundled_c_cves.py` fails closed. Add an exception only with a reason and
  a near expiry in `ci/bundled-c-exceptions.toml`, and prefer the bump.

## Thresholds

- Source lines: soft **600** / hard **1000** — [`policies/file-size-and-counts.md`](../policies/file-size-and-counts.md)
- Complexity: cyclomatic **15**, branches **15**, statements **100** — `ruff.toml`
- Coverage: measured on `hooks/scripts`, `ci/scripts` and `scripts`, with `fail_under = 46` in `pyproject.toml`. CI measured 48.2% on 2026-11-06 (Ubuntu, Python 3.12), and the floor sits 2 points below. Many scripts are tested by subprocess, which coverage does not see, so an untested 100-statement script costs about 4.5 points. Raise the floor when in-process tests lift the total.

## Temp files

Use gitignored [`tmp/`](../tmp/) for scratch runs; never commit large scan corpora.
