# Plan: M2a Phase 4 Chunk 7 remediation

Last reviewed: 2026-12-12
Date: 2026-12-09
Author: step-5-preview (opencode/nvidia)
Status: complete
Linked issue/PR: [#116](https://github.com/kgforais1/scriptorium/pull/116)

## Goal

Make the calibration work in PR #116 honest enough to merge. Greptile's review raised ten
findings — **four P1** and six P2 — and verifying them in the code confirmed the P1s. They mean
the recorded threshold (0.9454) and the committed corpus are not trustworthy. Each finding is
fixed with a regression test that fails before the fix, the corpus is re-pinned, the measurement
is re-run and re-recorded, and only then is the branch pushed.

## Out of scope

- **Publishing anything.** The `ocr-calibration-v1` archive stays unwritten; decision 14 gates
  it. `--pack-images` is local-only.
- **M2c adoption.** No production cutoff is set here.
- **Merging any PR.** The user merges.
- **Rewriting `main`.** `f012fd0`'s message is not amended.
- **Triggering a Greptile review.** Existing threads are answered with evidence; none is
  triggered. No new review is requested until the full-branch review.
- **Rebasing #116.** The clean merge of `main` in the worktree is kept; rebasing would
  invalidate the reviewed commit SHAs.
- **Chunk 8** of `plans/archive/completed/2026-11-23-m2a-phase4-ocr-job.md` (docs/book-format.md,
  docs/development.md, both changelogs) stays there. It is a *section* of that plan, not a
  separate plan — this file does not replace it. The developer-changelog entry for the
  remediation is recorded in step G below rather than left implicit.

## Background

PR #116 adds the fetcher (`scripts/fetch_calibration_*.py`), the threshold measurement
(`scripts/ocr_{spike,common,calibration}.py`), a 135-page corpus
(`tests/fixtures/ocr-calibration/manifest.json`), tests, and docs. Its CI showed three failing
checks: the dependency audit (already fixed on `main` by #117), a Semgrep finding I introduced
in a test stub (fixed locally, not pushed), and SonarCloud taint findings (false positives,
step G). The substantive problem is Greptile's ten findings.

## The findings

| # | Sev | Where | Defect | Verified |
|---|---|---|---|---|
| 0 | **P1** | `fetch_calibration_set.py:461-468` | The advertised rebuild does not restore the corpus: with no `--sources` it only validates the manifest and downloads nothing; with sources it re-collects current revisions and overwrites the pins. | confirmed in code |
| 1 | **P1** | `fetch_calibration_reference.py:164` | Text-bearing templates map to no-text and delete visible words (`{{right\|t}}`, `{{block center\|<poem>…}}`). | confirmed in code |
| 2 | **P1** | `ocr_calibration.py:582-624` | The reference is ligature/dehyphenation-normalised; the OCR side is not, so correct OCR counts as errors. | confirmed by reading |
| 3 | **P1** | `fetch_calibration_reference.py:188` | `''emphasis''` and `&` stay literal in the reference, so correct OCR can never match. | confirmed by reading |
| 4 | P2 | `fetch_calibration_reference.py:176` | `<br>` is removed without a word break, so `one<br/>two` becomes `onetwo`. | confirmed by reading |
| 5 | P2 | `ocr_calibration.py:224` | Number-only candidates reach the fuzzy match before the exact page-number check, so `123` can match section `1234` and be removed. | confirmed in code |
| 6 | P2 | `ocr_calibration.py` | `running_head_lines` reviewer marks are never read, and nothing in the corpus records a mark. | confirmed |
| 7 | P2 | `fetch_calibration_set.py:15,450-459` | `--pack-images` advertised in the docstring, absent from the parser. | confirmed: `unrecognized arguments` |
| 8 | P2 | `docs/ocr.md` | Per-book table and the 91-line removal audit survive only in uncommitted `tmp/` output. | confirmed |
| 9 | P2 | `docs/ocr.md:222` | "31% of correctly read words" overstates it: the rate is of **all** OCR words. | confirmed |

A finding that turns out wrong on inspection is answered with evidence, not "fixed" — a wrong fix
is worse than the finding.

**Complication found while planning:** `NUMBER_TOKEN_RE` (`r"\d+|[ivxlcdm]+"`) also matches
ordinary English words, and "mix" decodes to Roman 1009 while "did" decodes to 999 — both
*valid* numerals. Finding 5 is therefore worse than stated, and a syntactic test cannot fix it;
the rule must be contextual. Fixed in step E.

## Open questions

- **Should the text-only re-pin be a separate mode?** Decided yes: an explicit `--repin` mode
  that may alter *only* the three text-hash fields. A bare "rewrite the manifest" path would
  silently accept any drift, so `--repin` is guarded by a receipt (step B).
- **Does the rebuild re-download images?** No. An image whose SHA-256 already matches the pin is
  kept; only missing or mismatched images are fetched, and a re-downloaded byte string is checked
  against the pinned SHA-256 *before* it overwrites a mismatched file.
- **Can a step leave the branch unable to run?** `pytest` stays green throughout, because every
  phase's tests are fixture-only. A *corpus restore* only works from step B onward — the
  advertised rebuild is broken until then (that is finding 0) — and the plan says so rather than
  implying it works earlier.
- **Who records the running-head marks?** The repository owner, by hand, on a page they judge
  ambiguous; this plan only makes the scorer honour them and tests non-empty and unmatched
  marks. Corpus-level removal therefore stays unmeasured until a person marks a page.

## Approach

Fix in the order the dependency forces: land the already-written test fix, then make the rebuild
and re-pin machinery exist and prove it restores the corpus, then fix the normalisation with its
re-pin in the same commit so no committed state is inconsistent, then the OCR-side folding, then
the running-head rules, then the reporter, then one measurement-and-docs commit, then land it.

### The dependency that sets the order

`write_reference_sections` hashes exactly the normalised text it writes
(`fetch_calibration_reference.py:243-258`), the manifest pins those hashes
(`fetch_calibration_common.py` `PAGE_FIELDS`), and the scorer enforces them
(`ocr_calibration.py:427-448`). Changing the normaliser does **not** invalidate bytes on disk —
only *regenerating* a page changes its text hash. So the re-pin must follow the change that
regenerates text, in the same commit; otherwise the branch is left in a state where a restore
produces hashes the manifest refuses. Step D (OCR-side folding) does **not** change the fetcher's
stored reference text — it scores OCR output at run time — so it needs no re-pin, and step D must
prove that with a byte-identical pinned-output test.

### Alternatives considered

| Option | Why not chosen |
|---|---|
| Fix the P1s only, defer the P2s | Findings 5-9 all affect the recorded measurement or the documented commands; deferring them means re-doing the measurement. |
| Re-base and open a fresh PR | Rebasing invalidates Cursor Composer's per-step clearances and every SHA-anchored review comment on a PR under review. |
| Suppress findings as false positives | Four are real; suppressing a real defect to clear a gate is the failure mode this repo's policies forbid. |
| Re-fetch the corpus before fixing the normaliser | Wasted work — the new references would be re-pinned anyway. |
| Apply `normalise_reference` to the OCR side too | That feeds wikitext emphasis and entity rules to OCR output and eats apostrophes in ordinary words. |

## Proposed file changes

```
scripts/fetch_calibration_set.py    — rebuild from pins; --repin (+ receipt); --pack-images
scripts/fetch_calibration_reference.py — exhaustive template classification; emphasis and
                                          entity decoding; <br> as a word break
scripts/fetch_calibration_common.py  — template/entity/allowlist sets those rules need
scripts/ocr_calibration.py          — shared folding helper for both sides; number-candidate
                                          rule and token fix; reviewer marks; page-linked audit
tests/test_fetch_calibration_set.py — regression tests per fix
tests/test_ocr_calibration.py       — regression tests per fix
tests/fixtures/ocr-calibration/manifest.json — text-only re-pin, same commit as step C
tests/fixtures/ocr-calibration/report.json   — durable per-book table + removal audit
docs/ocr.md                        — corrected wording; durable report link; review date bumped
to_do.md                           — Active plans + Next Up rows for this plan; restore chunk 6
CHANGELOG.dev.md                   — one entry for this remediation (assigned here, not chunk 8)
plans/2026-12-09-m2a-phase4-calibration-remediation.md — this plan
```

## Phases

Each phase is one commit, reviewed by SubQ Savant 1.4 Free and DeepSeek V4.1 Flash (opencode-go)
before it is made.

### A — Land the already-written Semgrep fix

- [x] Fix the finding without a suppression: `os.chmod(script, 0o700)` became `0o500`, which
      the CI ruleset does not flag, so no `# nosemgrep` was needed (verified locally with
      `semgrep` 0 findings under that ruleset; 34 tests pass at the time)
- [x] Confirm `git status` then shows a clean, single-purpose diff

### B — Rebuild, receipt, re-pin machinery (finding 0, P1)

- [x] `main()` branches on manifest existence: manifest present and `--check` unset → rebuild from
      its pins; `--sources` is read only for initial creation
- [x] New `rebuild_manifest` / per-page helper; reuse `query_reference`, `query_commons`,
      `retry_transport`, `write_reference_sections`, `write_atomic`, `sha256_bytes`; do **not** call
      `query_page_batch` and do not collect current revisions
- [x] Validate the manifest before trusting its pins; group pages by book for `commons_file`;
      preserve `running_head_lines`
- [x] Images: keep when SHA-256 matches the pin; re-download when missing or mismatched, check the
      new bytes against the pinned SHA-256 **before** overwriting the mismatched file, and stop if
      they do not match
- [x] Source drift (upload timestamp or SHA-1 differs, page unavailable) stops and names the page,
      with the release fallback when a release exists — none does, so refuse
- [x] **Every page's sections are written** — written when missing, rewritten when their hash differs
      — not only drifting ones, so a rebuild over a wiped tree reproduces the whole corpus rather
      than leaving texts absent
- [x] Normaliser drift (re-normalised text hash differs) writes the text, records it, and continues
- [x] **The receipt is only emitted after a complete traversal.** The rebuild visits **every** page
      and accumulates *all* normaliser drift rather than stopping at the first. A page the pass did
      not reach **invalidates the receipt** — it gets no `new` and is not written as `old`. When the
      pass is complete, the rebuild writes `tmp/ocr-calibration/repin-expected.json` and exits
      non-zero; when the pass is complete and found no drift it exits zero and writes no receipt,
      because there is nothing to re-pin. Either way any prior receipt is deleted when a rebuild
      starts and on every other failure, so a source-drift abort, a network failure, or a partial
      pass leaves no receipt at all. No receipt, no re-pin.
- [x] **The receipt's shape.** It carries the canonical texts root, the source manifest's whole-file
      SHA-256, a complete-pass marker, a **normaliser digest** — a hash of the normaliser source in
      `scripts/fetch_calibration_reference.py`, `scripts/fetch_calibration_common.py`, and
      `scripts/ocr_text.py`, which holds the fold that decides reference words; there is
      no package version under `scripts/`, so the source hash is the only implementable form — and
      exactly one entry per manifest page and section — no missing, extra or
      duplicate keys, enforced both when emitting and when re-pinning. Every `new` comes from
      `write_reference_sections`' returned hashes (`fetch_calibration_reference.py:243-258`), so a
      page without drift naturally yields `new == old` and a hand-edited text file can never be
      blessed.
- [x] **`--repin`** requires a current receipt: the texts root must equal the receipt's, the
      receipt must carry its complete-pass marker, the manifest's **whole-file** digest must equal
      the receipt's (so an added or removed page is refused, not just a changed field), the
      **normaliser digest must equal the running code's** — so a receipt produced by the
      pre-change normaliser cannot re-pin stale outputs — each receipt entry's `old` must still match
      the manifest, and each file on disk must hash to the receipt's `new`. It alters only
      `body/header/footer_text_sha256`, prints a per-page diff, and goes through `commit_manifest`.
      A missing, stale, partial or version-mismatched receipt, an altered text, or a diff the receipt
      does not describe are all refused.
- [x] **The receipt is unauthenticated.** It is a plain JSON file in a gitignored `tmp/`, so whoever
      can edit a text file can edit the receipt too. That is accepted: the recipient is the operator
      running the re-pin on their own machine, and the receipt's job is to make a normaliser change
      *reviewable*, not to defend against a hostile local process.
- [x] **Restoration acceptance.** Restoring is not "the manifest validates":
      `validate_manifest` never inspects files. Require independent verification that every expected
      image and text exists, is non-empty where applicable, and matches its pin — reusing
      `ocr_calibration._verify` (`ocr_calibration.py:427-439`) or a new `--verify` mode, noting that
      `_verify` checks existence and SHA-256 only, so the non-empty check is added alongside it.
      This guarantee starts at step B, not before.
- [x] Prove it: wipe `tmp/ocr-calibration/`, run the rebuild, confirm the restore check passes —
      with the normaliser unchanged, so no re-pin is needed here
- [x] Tests: rebuild with a fake session; `--sources` ignored when the manifest exists;
      timestamp/SHA-1 mismatch; refused page named; images kept when the hash matches; re-downloaded
      bytes checked before overwriting; restore acceptance; `--repin` with a missing receipt, a
      stale receipt, an altered text, and an unrecorded diff
- [x] **Partial-pass tests:** several drifting pages in one pass accumulate into one receipt and
      re-pin cleanly; drift in an early page followed by a later source or network failure leaves no
      receipt and a re-pin is refused; an unreached page produces no receipt entry and no re-pin; a
      hand-edited text file can never become a receipt's `new`; a receipt whose normaliser digest does
      not match the running code is refused; a receipt with a missing, extra or duplicate page/section
      key is refused

### C — Reference text keeps its words (findings 1, 3, 4)

- [x] Classify every template exhaustively as visible-text or no-text, rather than deleting what
      happens to sit in `NO_TEXT_TEMPLATES` (dead code today, and it stays dead:
      `ALLOWED_TEMPLATES` is the union)
- [x] Refuse a text-bearing template whose text cannot be placed — the plan's original rule
- [x] Decode wiki emphasis `''`, `'''`, `'''''` to the words they wrap, leaving apostrophes inside
      ordinary words untouched
- [x] Decode only the supported HTML entities (today only `&nbsp;`,
      `fetch_calibration_reference.py:181`) and refuse a page carrying an unsupported one
- [x] `<br>` and `<br/>` yield a word break, not nothing
- [x] Invert the test that currently expects the `{{block center|<poem>…}}` stanza to disappear
- [x] **If a page is newly refused:** support the construct first, because the two books sitting at
      exactly five pages — *An Index of Prohibited Books (1840).djvu* and *The War and the
      Churches.djvu* — cannot lose one (≥120 total at `fetch_calibration_manifest.py:233-234`, ≥5 per
      book at `:242-244`). The other sixteen books have at least six pages and may lose one **if
      validation still passes**, which includes keeping their content-tag cover (`:248-250`) — so a
      drop is a recorded decision, never a silent one. When support is impossible: take a **scratch
      copy** of `tmp/calibration-sources.json` (never trim the curated file in place), trim the copy
      to that book with its `pages` holding **only** the new candidate — `collect_book` processes
      every page it lists, so keeping the book's existing pages would rewrite their texts under the
      new normaliser while only one record is merged — and call `collect_book` **directly** — not through
      `main()`, whose initial path always calls `commit_manifest` and would run the full
      `validate_manifest` over a one-book subset and fail (`fetch_calibration_set.py:466-468`) —
      then merge the single page record into the full existing manifest and call `commit_manifest`,
      which validates the merged corpus. Candidate pages must satisfy `_validate_page_fields`
      (quality 4, width 2000, deterministic basenames — `:113-158`) and the uniqueness checks in
      `_validate_pages` (`:198-201`). If no page can be added, stop and report rather than drop.
- [x] **When the rebuild exits zero** there is no receipt and nothing to re-pin, which is the normal
      case for step B. If step C's regeneration produces no drift, the manifest is already correct;
      drift is the case the receipt exists for.
- [x] Regenerate the text and run `--repin` **in this same commit**, listing the pages whose hashes
      moved — a committed state where the code and the pins disagree is not acceptable
- [x] Document the resulting template, entity and tokenisation rules in `docs/ocr.md`
- [x] Tests per rule, including a page refused for an unplaceable template

### D — Both sides fold the same way (finding 2, P1)

- [x] Factor the folding tail (long s, ligatures, line-aware dehyphenation) into one helper applied
      to calibration and spike paths, **after** running-head removal so a deleted head does not join
      two lines
- [x] The OCR side gets printed-text folding only — not `normalise_reference`'s wikitext rules
- [x] When two words join, keep the conservative confidence (the minimum) and say so
- [x] **Pinned-output test:** the refactor must leave `normalise_reference` byte-identical on the
      corpus's reference text, which is what lets D skip a re-pin; a rebuild check at D confirms it,
      and a **failing** rebuild check stops step D there rather than silently re-pinning
- [x] Tests: `wonder-` + `ful` no longer counts as two errors against `wonderful`; confidence is
      preserved on both paths; a line break inside a removed head does not join words

### E — Running-head rules and reviewer marks (findings 5, 6)

- [x] Decide number-only candidates by exact equality with the header/footer page number **before**
      any fuzzy match
- [x] A numeral test cannot exclude *mix* (Roman 1009) or *did* (Roman 999) — they are valid
      numerals — so the rule must be **contextual**: never remove a body line on numeral ambiguity
      alone, and require the candidate to be determinate from the section rather than merely
      numeral-shaped. Tests must cover *mix* and *did*, not only *civil*.
- [x] Read `running_head_lines` from the manifest and apply the marks before alignment, listing the
      approved removals in the report; validate their shape in `_validate_page_fields` and report a
      stale mark rather than ignoring it
- [x] Tests: `123` is not removed by section `1234`; `mix` and `did` are not treated as page numbers;
      a marked line is removed and listed; a malformed mark is reported

### F — `--pack-images` and durable reporter (findings 7, 8)

- [x] Register `--pack-images <archive>` and pack locally, deterministically (sorted names, fixed
      mtimes), verifying each image against the manifest before packing; nothing is published
- [x] Write the per-book table with intervals and the page-linked removal audit to a **tracked**
      path, `tests/fixtures/ocr-calibration/report.json` — `tmp/` is gitignored and must not be
      linked from tracked docs. **The audit and the `--json` path are ready; the file is written
      by step G's re-measurement, and the `docs/ocr.md` link lands with it.**
- [x] Give `PageScore` page identity, and keep removed **and** review records keyed by book and
      page so the audit is linkable
- [x] Link the report from `docs/ocr.md`
- [x] Tests: the packer's archive contents; the report's per-book intervals; the audit's
      page-linked contents

### G — Re-measure, record it, land it (finding 9)

- [x] Re-run `--calibration` with `--json tests/fixtures/ocr-calibration/report.json`, so the durable
      report is regenerated by the same run rather than duplicated by hand
- [x] Replace the recorded threshold, counts and intervals in `docs/ocr.md` from that report; state
      plainly whether it holds against the plan's three conditions
- [x] Report the flagged-word rate **as re-measured, over all OCR words** — not the hard-coded
      31.21% — and not as a share of correctly read words, which the published aggregates cannot
      support
- [x] Bump `docs/ocr.md`'s `Last reviewed` and refresh every derived value, including the book list
      and the removal count
- [x] Three targeted `# NOSONAR` markers on the flagged lines (`ocr_calibration.py:494`,
      `fetch_calibration_common.py:400,529`), each justified as an intentional same-user CLI path
      read or write. Not a `scripts/**` rule exclusion: `fetch_calibration_*` does handle network
      data, so a broad exclusion would hide a future real finding
- [x] Keep the merge of `main` already in the worktree; do not rebase
- [x] `to_do.md`: add this plan's Active plans row and a Next Up pointer, and restore chunk 6 (#114)
      to the Active row that dropped it
- [x] `CHANGELOG.dev.md`: one entry for this remediation
- [x] Size policy: `ocr_calibration.py` is 666 lines, `fetch_calibration_set.py` 486,
      `tests/test_fetch_calibration_set.py` 592. Split a focused module or add a justified
      `# policy:file-size allow=` where a file must exceed 600; do not grow them blindly.
      **Done:** the report rendering moved to `ocr_report.py` and the scorer now carries a
      justified `# policy:file-size` marker for the pipeline it still holds.
- [x] Gates: `pytest`, `ruff`, `basedpyright`, `check_file_size.py`, `pnpm licenses:check`,
      `cargo audit`, `bash scripts/sonar_scan.sh`, `semgrep` on changed files
- [x] Push; confirm #116's checks re-run green on the new head; answer every Greptile thread with
      evidence; trigger no new review. **Done:** head `ecb0804` is 23 passing, 0 failing, 4
      skipped; all ten Greptile threads carry a reply naming the commit and the test that covers
      the finding; no review was triggered.

### H — Post-merge, not branch work

- [x] On #117, post the corrected IPC chain: `protocol.rs:381` → `format_result_raw` →
      `serialize_js_with` → `RawValue::from_string` (`format_callback.rs:50`).
      `format_callback.rs:173` is a `#[cfg(test)]` helper and is not the production path. The
      caveat in `f012fd0` was therefore valid; amend no history, correct the record on the PR
      thread. **Done:** posted at
      [#117](https://github.com/kgforais1/scriptorium/pull/117#issuecomment-7613300397), with the
      test-module boundary at `:143` named so the other `from_string` sites are not mistaken for
      production.
- [ ] Run the packaged-app smoke test on the largest realistic book (open, turn and save, reopen,
      OCR) and report the result before treating that caveat as closed. **Recorded for after the
      merge:** [`to_do.md`](../../../to_do.md) under Unplanned / small; the caveat is not closed.

## Verification

- [x] Every finding has a failing-before, passing-after regression test
- [x] Wiping `tmp/ocr-calibration/` and running the rebuild restores the corpus, verified file by
      file against the pins — not merely by `validate_manifest`
- [x] `--repin` is refused for a missing receipt, a stale receipt, a partial receipt, a
      version-mismatched receipt, an altered text, and an unrecorded diff
- [x] No committed state has code and pins that disagree — C's re-pin rides with C's fix
- [x] Step D's pinned-output test proves `normalise_reference` is byte-identical after the refactor
- [x] The re-measured threshold is committed with its intervals and per-book table, and the
      hold/fail verdict matches the plan's three conditions
- [x] Each phase was reviewed before commit; no unreviewed code reached the branch

## Risks

- **A repaired rebuild is only correct if it is faithful.** Proved by the wipe-and-restore check,
  verified file by file rather than by manifest validation alone.
- **Re-pinning hides a regression.** `--repin` requires a complete-pass receipt bound to the texts
  root, the source manifest's whole-file digest and the normaliser's own digest, and must match the
  rebuild's mismatches, so a normaliser change is a reviewable act. The receipt is unauthenticated
  JSON in a gitignored `tmp/`; that is accepted, because the recipient is the operator on their own
  machine.
- **Step C may refuse a page it cannot support.** Two books cannot lose a page at all; others may,
  as a recorded decision. Substitution means newly curating a page, which needs the sources file
  copied into the worktree.
- **Numeral ambiguity is unfixable by syntax.** *mix* and *did* are valid Roman numerals, so the
  rule stays contextual and conservative.
- **The re-measured threshold may still not hold.** An acceptable, recordable outcome; the plan
  requires reporting, not a particular number.
- **Follow-up after this plan:** `ocr_calibration.py` is 747 lines under a documented
  `allow=750`. The next change to it should move the running-head rules and `apply_reviewer_marks`
  into their own module, which first needs `OcrWord` moved out of the scorer to break the import
  cycle. Recorded in [`to_do.md`](../../../to_do.md); the marker is a cap, not a home.
- **File-size pressure.** New code in files already past the 600-line soft cap needs a split, not a
  blanket allowance.

## Completion

- [x] Every finding has a test; the corpus restores file by file; `--repin` is receipt-guarded
- [x] The re-measured threshold, intervals and per-book table are committed and linked
- [x] `to_do.md` and `plans/README.md` listed this plan as active, and #116 linked it
- [x] On merge: this plan moved to `plans/archive/completed/` and `plans/README.md` was updated

## Branch, PR and review protocol

Work continues on `feat/ocr-chunk7-calibration` in the gitignored worktree
`tmp/wt/verify116`, which holds the clean merge of `origin/main`. Commits accumulate there and
nothing is pushed until step G. #116 is already the PR for this branch, so "open PR" means push it
and confirm its checks — no new PR, no merge, no rebase.

Per user instruction: SubQ Savant 1.4 Free and DeepSeek V4.1 Flash (opencode-go) review each
phase's diff before commit; Kimi K3.1 Pro reviews the full branch before the PR is presented. All
three work read-only; none triggers CI, a Greptile review, or a merge.

## Progress

- **Phase A** (commit `972ecc9`): the Semgrep stub-permission fix, reviewed and committed.
- **Phase B** (commit `2ad952f`): the rebuild and `--repin` machinery, reviewed and committed.
- **Phase C** (commit `476c6c4`): findings 1, 3 and 4 — printed words kept, the emphasis run
  rule, entity decoding, `<br>` as a line break, nowiki shielding. The corpus was regenerated
  and re-pinned (only the three per-page text hashes moved), and the net change is +87 words
  with no printed word lost.
- **Sonar refactor** (commit `246e154`): the scan flagged 22 issues in the new code, all fixed.
  The root cause was real: every template name was listed three times, so the allowlist is now
  derived from the sets that classify each template. Five over-complex functions were split,
  and the unused `ApiLimitError` and a pure-rethrow handler were removed. Both reviewers loaded
  the old and new modules side by side and replayed 9,540 generated inputs through both; the
  only difference was `border`, which is the intended fix.
- **Suppressions** (commit `b5d2574`): the three operator-path sinks SonarCloud reports as
  tainted carry a bare `# NOSONAR` with the reason on the line above. This server rejects the
  rule-key and trailing-text forms, so bare is the form that works. Verified: the local scan
  reports 22 issues, none in these files.
- **Phase G** (commit `62af2f4`): the re-measurement and the landing. The run wrote
  `tests/fixtures/ocr-calibration/report.json`, and `docs/ocr.md` records the measured cutoff with
  the per-book table, the intervals, and both sets' flagged rates over all OCR words. The verdict
  it reached — the spike set far outside the calibration interval, and several books below it —
  has survived every later correction. The exact numbers have not: the CodeRabbit round below is
  the measurement this branch stands behind.
- **CodeRabbit round** (this commit): the PR review posted 13 findings, all valid, each fixed with
  a test. Two of them moved the measurement. The old join split on `-\n` and dropped the hyphen,
  so every hyphen at a line end was deleted whether or not it continued a word. Joining only
  between two letter stems keeps it, which shifted 14 reference sections and forced a re-pin
  through a fresh complete pass: nine are word stems in index and hyphenated text, one page's
  sixteen price marks (`x/-`) had each been glued to the next title, and four are table rows
  whose separator had been folded into the cell. The second is `SequenceMatcher`'s autojunk heuristic,
  which stops matching any word that appears on more than one percent of a page, so `the` and
  `and` were dropped from every long page's alignment. The re-measured cutoff is **0.9313**:
  calibration catch 68.93% (67.81-70.02), 6707 errors, 25.29% flagged; spike catch 30.47%
  (24.92-36.66); **seven** books below the calibration lower bound, with Sturla the Historian
  joining the six. The verdict does
  not change. The rest are correctness fixes with their own tests: the receipt digest now covers
  `scripts/ocr_text.py`; a bare `1` prints as text; block tags separate words while inline and
  self-closing ones do not; `<nowiki>` is shielded before comments and footnotes; a body that ends
  with declared bytes owed is refused rather than returned; a joined OCR word keeps the line of
  its last part; the recovery command quotes the manifest path; and `--ocr-page` is resolved to an
  absolute path. Two tests had been patching `BACKOFF_S` on the fetcher instead of the module that
  sleeps, so the suite spent 75 seconds asleep, and one running-head assertion iterated an empty
  list and could never fail.
- **Table refusal round** (this commit): the full review found that wikitext tables passed
  through the normaliser as reference words. Four pages carried five table sections, and their
  markup (`{|`, `|-`, `|colspan=2`, style attributes) scored as omissions: 628 of the pooled
  errors were phantom, and Chartism's 52.82% catch was mostly markup. One page's table is split
  across its header, footer, and body, so converting it would mean guessing where a cell ends;
  the normaliser now refuses `{|` with its page, as the parent plan requires for constructs it
  cannot place. The corpus drops the four affected pages, and with them the *Last Cruise of the
  Spitfire* book, because its remaining four pages would fall below the five-page minimum. That
  leaves 17 books and 135 pages, still above the corpus gates; the 1900-1920 band keeps six
  books. The same round refuses external links and magic words and treats a horizontal rule as
  a line break, none of which occur in the corpus, and reads a numbered parameter (`2=`) as
  positional instead of inventing `2=text`. Re-measured: cutoff 0.9313, calibration catch
  69.01% (67.83-70.16), 6079 errors, 24.70% flagged; spike unchanged at 30.47%; six books below
  the bound, Chartism having left it. The verdict is unchanged.
- **Phase F** (commit `4b1ea06`): findings 7 and 8. `--pack-images` is registered and packs the
  restored corpus into one deterministic archive — sorted names, fixed timestamps and owners, no
  gzip clock — after hashing every image against its pin, and it leaves no archive behind when a
  check fails. Nothing is uploaded; decision 14 still gates the release asset. `PageScore` carries
  its page number and the result carries an `audit` list keyed by book and page, so the durable
  report can say which page lost a line rather than only how many lines were lost. The report file
  itself is generated by the re-measurement in step G, which is also when `docs/ocr.md` links it.
- **Phase E** (commit `31f27a2`): findings 5 and 6. A numeral-shaped line is decided by exact
  equality with a page number the header or footer states, never by similarity, so `123` no
  longer stands in for `1234` and `mix`/`did` — valid roman numerals as well as words — are not
  removed on shape alone. Reviewer marks (`running_head_lines`) are applied before alignment,
  listed in the report as approved removals, and a mark that matches nothing is reported as
  stale rather than ignored; the manifest validator requires single-line, non-duplicated marks.
- **Phase D** (commit `5f0aeb5`): step D, the symmetric OCR-side fold. `scripts/ocr_text.py` holds
  the printed-text fold both sides now use, so they cannot drift. `fold_ocr_words` rejoins a
  word whose hyphen ends a line and keeps the lower confidence; a hyphen inside a line and a
  bare `-` are left alone. `ocr_report.py` takes the report rendering out of the scorer, and the
  normaliser tests moved to `tests/test_fetch_calibration_normaliser.py`. `test_fetch_calibration_set.py`
  came back under the cap; `ocr_calibration.py` (727) and `test_ocr_calibration.py` (657) carry
  justified `# policy:file-size` markers for one pipeline and its test surface, and a follow-up
  below records the split that would remove the second marker. Verified byte-identical: all 405 reference sections across the 135
  pinned pages still hash to their manifest values.
- **Merge** (commit `9bc2723`): #116 merged on 2026-12-12. The branch and its worktree were
  removed. The packaged-app smoke test (Phase H) stays open and is recorded in
  [`to_do.md`](../../../to_do.md).
