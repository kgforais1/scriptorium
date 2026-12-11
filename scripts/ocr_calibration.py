#!/usr/bin/env python3
"""Measure the OCR confidence threshold on the public-domain calibration set (M2a Phase 4).

The threshold is a confidence cutoff below which an OCR word is presumed wrong. It is
measured on a committed calibration manifest: public-domain Wikisource pages whose rendered
images and normalized reference text are pinned by SHA-256 under `tmp/ocr-calibration/`,
then re-verified here before any of it is used.

Each page is read through the app's own OCR path (`ocr_page`, decision 13), stripped of its
running heads, aligned against its reference body with `SequenceMatcher`, and pooled so that
every distinct observed confidence is tried as a cutoff. The best cutoff maximises F2 and
ties go to the lower cutoff; the same cutoff is then applied to the 12 committed spike
pages, which are the set the production engine already scored.

Usage:
    python3 scripts/ocr_spike.py --calibration tests/fixtures/ocr-calibration/manifest.json
    python3 scripts/ocr_spike.py --calibration <manifest> --ocr-page src-tauri/target/debug/ocr_page

A missing manifest, pinned image, or pinned text file prints the fetcher's rebuild command
and stops: the committed manifest is the durable record and `tmp/` is rebuilt from it.
"""

from __future__ import annotations

import hashlib
import json
import math
import re
import subprocess
from dataclasses import dataclass, field
from difflib import SequenceMatcher
from pathlib import Path
from typing import Any, Callable, Dict, Iterable, List, Optional, Sequence, Tuple

from fetch_calibration_manifest import validate_manifest
from ocr_common import (
    DEFAULT_CORPUS,
    DEFAULT_TRUTH,
    PAGE_TIMEOUT_S,
    REPO,
    BookScoreError,
    Page,
    is_batch_file,
    load_pages,
    normalize,
    single_thread_env,
    which_or_none,
)

__all__ = [
    "CALIBRATION_ROOT",
    "MissingCalibrationInput",
    "OcrWord",
    "PageScore",
    "RUNNING_HEAD_RATIO",
    "align_words",
    "calibration_rebuild_command",
    "candidate_thresholds",
    "choose_threshold",
    "f2_score",
    "format_calibration_report",
    "ocr_lines",
    "reading_thresholds",
    "remove_running_heads",
    "score_calibration",
    "score_confidences",
    "score_spike_pages",
    "share_rate",
    "wilson_interval",
]

# Images and texts are gitignored and rebuilt from the committed manifest.
CALIBRATION_ROOT = REPO / "tmp" / "ocr-calibration"
DEFAULT_MANIFEST = REPO / "tests" / "fixtures" / "ocr-calibration" / "manifest.json"
# Decision 13: the app's own OCR path, gated behind the dev-tools feature.
OCR_PAGE_CARGO_COMMAND = (
    "cargo",
    "run",
    "--manifest-path",
    "src-tauri/Cargo.toml",
    "--features",
    "dev-tools",
    "--bin",
    "ocr_page",
)
# A candidate running head must match its page header or footer this well to be dropped.
RUNNING_HEAD_RATIO = 0.8
# The printed table reads in 0.05 steps; the chosen cutoff is an observed confidence.
READING_STEP = 0.05
# z for a two-sided 95% interval.
WILSON_Z = 1.959963984540054
NUMBER_TOKEN_RE = re.compile(r"\d+|[ivxlcdm]+")


class MissingCalibrationInput(BookScoreError):
    """A pinned image, text file, or manifest is missing; the fetcher rebuild path fixes it."""


@dataclass(frozen=True)
class OcrWord:
    """One recognised word, its confidence, and the line index the engine reported."""

    text: str
    conf: float
    line: int


@dataclass
class PageScore:
    """One page's aligned errors, pooled later at any candidate threshold."""

    book: str
    wrong: List[OcrWord]
    right: List[OcrWord]
    errors: int
    # Only the calibration pages carry header and footer text, so only they can have
    # running-head furniture to remove or an ambiguous edge to leave for review.
    removed_lines: List[str] = field(default_factory=list)
    review_lines: List[str] = field(default_factory=list)


def calibration_rebuild_command(manifest: Path) -> str:
    """Return the exact fetcher command that rebuilds a calibration manifest."""
    return (
        f"python3 scripts/fetch_calibration_set.py --manifest {manifest} "
        "--images tmp/ocr-calibration --texts tmp/ocr-calibration"
    )


def share_rate(num: int, den: int) -> Optional[float]:
    """num/den, or None when the denominator is zero, which reports as N/A.

    A zero denominator is not a score: reporting 0% or 100% there would claim knowledge
    the set does not have.
    """
    return num / den if den else None


def align_words(
    reference_words: Sequence[str], ocr_words: Sequence[OcrWord]
) -> Tuple[List[OcrWord], int]:
    """Align OCR words to reference words and count wrong OCR words and omissions.

    Reference words are the left sequence, so `SequenceMatcher` `insert` spans OCR-only
    words and `delete` spans reference-only words. A `replace` block pairs words up to the
    shorter side, counts each pair as one wrong OCR word, and counts leftovers as wrong
    OCR words on the OCR side and omissions on the reference side.
    """
    reference_tokens = list(reference_words)
    ocr_tokens = [word.text for word in ocr_words]
    matcher = SequenceMatcher(None, reference_tokens, ocr_tokens)
    wrong: List[OcrWord] = []
    omissions = 0
    for kind, i1, i2, j1, j2 in matcher.get_opcodes():
        if kind == "equal":
            continue
        if kind == "replace":
            paired = min(i2 - i1, j2 - j1)
            wrong.extend(ocr_words[j1 : j1 + paired])
            wrong.extend(ocr_words[j1 + paired : j2])
            omissions += (i2 - i1) - paired
        elif kind == "insert":
            wrong.extend(ocr_words[j1:j2])
        elif kind == "delete":
            omissions += i2 - i1
    return wrong, omissions


def remove_running_heads(
    ocr_lines: List[List[OcrWord]],
    header_text: str,
    footer_text: str,
    body_text: str,
) -> Tuple[List[List[OcrWord]], List[str], List[str]]:
    """Remove candidate running-head and page-number lines, and list ambiguous ones.

    Only the first and last OCR lines are candidates, because a running head can only sit
    at an edge. A candidate is compared with its page header or footer; a match at
    `RUNNING_HEAD_RATIO` or better is removed only when the candidate does not also match
    the same number of words at the matching edge of the reference body, since that match
    could be body text rather than furniture. A candidate that holds only an Arabic number
    or a roman numeral is removed only when that token is the header or footer's page
    number, so a stray number in the body survives.

    Ambiguous candidates stay in the body and are returned for review, where a reviewer can
    mark them in the manifest for a later removal. Removed lines are returned as
    normalized text so every removal is listed.
    """
    if not ocr_lines:
        return [], [], []
    body_words = body_text.split()
    candidates = [(0, header_text, True)]
    if len(ocr_lines) > 1:
        candidates.append((len(ocr_lines) - 1, footer_text, False))
    removed: List[str] = []
    review: List[str] = []
    dropped: set[int] = set()
    for index, section_text, first in candidates:
        line = ocr_lines[index]
        candidate = normalize(" ".join(word.text for word in line))
        edge = _body_edge(body_words, len(line), first)
        decision = _running_head_decision(candidate, section_text, edge)
        if decision == "remove":
            dropped.add(index)
            removed.append(candidate)
        elif decision == "review":
            review.append(candidate)
    return [line for i, line in enumerate(ocr_lines) if i not in dropped], removed, review


def _body_edge(body_words: Sequence[str], count: int, first: bool) -> str:
    """The first or last ``count`` reference body words, for the ambiguity test."""
    if count <= 0 or not body_words:
        return ""
    chosen = body_words[:count] if first else body_words[-count:]
    return " ".join(chosen)


def _running_head_decision(candidate: str, section_text: str, body_edge: str) -> str:
    """Return ``remove``, ``review``, or ``keep`` for one candidate running-head line."""
    if not candidate:
        return "keep"
    section = normalize(section_text)
    if section and SequenceMatcher(None, section, candidate).ratio() >= RUNNING_HEAD_RATIO:
        if body_edge and SequenceMatcher(None, body_edge, candidate).ratio() >= RUNNING_HEAD_RATIO:
            return "review"
        return "remove"
    if _is_number_token(candidate) and candidate in section.split():
        return "remove"
    return "keep"


def _is_number_token(text: str) -> bool:
    """True for an Arabic number or a single-token roman numeral, upper or lower case."""
    return bool(text) and bool(NUMBER_TOKEN_RE.fullmatch(text.lower()))


def ocr_lines(words: Sequence[OcrWord]) -> List[List[OcrWord]]:
    """Group OCR words into the lines the engine reported, in ascending line order."""
    grouped: Dict[int, List[OcrWord]] = {}
    for word in words:
        grouped.setdefault(word.line, []).append(word)
    return [grouped[line] for line in sorted(grouped)]


def score_confidences(
    wrong_confidences: Iterable[float],
    right_confidences: Iterable[float],
    total_errors: int,
    threshold: float,
) -> Dict[str, Any]:
    """Count TP, FN, and FP at one threshold, with both rates.

    A word is flagged if and only if its confidence is strictly below the threshold, so a
    word whose confidence equals the threshold is never flagged. Omissions are errors no
    threshold can catch, so they count as FN and never as TP.
    """
    wrong = list(wrong_confidences)
    right = list(right_confidences)
    tp = sum(1 for conf in wrong if conf < threshold)
    fn = max(total_errors - tp, 0)
    fp = sum(1 for conf in right if conf < threshold)
    return {
        "tp": tp,
        "fn": fn,
        "fp": fp,
        "catch_rate": share_rate(tp, total_errors),
        "flagged_rate": share_rate(tp + fp, len(wrong) + len(right)),
    }


def candidate_thresholds(confidences: Iterable[float]) -> List[float]:
    """Return every distinct observed confidence plus one value above the highest.

    The extra value is the only cut that flags nothing, so every possible cut over the
    observed confidences is tried exactly once.
    """
    values = sorted(set(confidences))
    if not values:
        return []
    return values + [math.nextafter(values[-1], math.inf)]


def f2_score(tp: int, fn: int, fp: int) -> float:
    """Return 5TP / (5TP + 4FN + FP), or 0.0 when its denominator is zero."""
    denominator = 5 * tp + 4 * fn + fp
    if denominator == 0:
        return 0.0
    return 5 * tp / denominator


def wilson_interval(
    successes: int, total: int, z: float = WILSON_Z
) -> Optional[Tuple[float, float]]:
    """Return the Wilson score interval for ``successes/total``, or None when total is zero."""
    if total == 0:
        return None
    p = successes / total
    z2 = z * z
    denominator = 1 + z2 / total
    center = p + z2 / (2 * total)
    margin = z * math.sqrt((p * (1 - p) + z2 / (4 * total)) / total)
    return ((center - margin) / denominator, (center + margin) / denominator)


def reading_thresholds() -> List[float]:
    """Return the 0.05-step cutoffs the printed table reads at."""
    return [round(READING_STEP * step, 2) for step in range(21)]


def calibration_table_rows(
    wrong: Sequence[float],
    right: Sequence[float],
    total_errors: int,
    thresholds: Iterable[float],
) -> List[Dict[str, Any]]:
    """Return one scorable row per requested threshold, in ascending order."""
    return [
        _summary(wrong, right, total_errors, threshold) for threshold in sorted(set(thresholds))
    ]


def choose_threshold(rows: Sequence[Dict[str, Any]]) -> Optional[Dict[str, Any]]:
    """Return the highest-F2 row, breaking a tie in favour of the lowest threshold."""
    if not rows:
        return None
    return min(rows, key=lambda row: (-row["f2"], row["threshold"]))


def score_calibration(
    manifest_path: Path,
    ocr_page: Optional[Path] = None,
    validator: Optional[Callable[[Any], List[str]]] = None,
) -> Dict[str, Any]:
    """Measure the threshold on a committed manifest, then apply it to the spike pages.

    ``validator`` defaults to the fetcher's manifest check; tests pass a narrower one.
    """
    manifest = _read_manifest(manifest_path, validator)
    read_page = _ocr_page_runner(ocr_page)
    scores = [_score_calibration_page(record, read_page) for record in manifest["pages"]]
    wrong, right, total_errors = _pool(scores)
    exact = calibration_table_rows(wrong, right, total_errors, candidate_thresholds(wrong + right))
    chosen = choose_threshold(exact)
    if chosen is None:
        raise BookScoreError(f"{manifest_path} produced no OCR words")
    return {
        "manifest": str(manifest_path),
        "threshold": chosen["threshold"],
        "table": calibration_table_rows(wrong, right, total_errors, reading_thresholds()),
        "calibration": _report(scores, chosen["threshold"]),
        "spike": score_spike_pages(read_page, chosen["threshold"]),
        "removed_lines": [line for score in scores for line in score.removed_lines],
        "review_lines": [line for score in scores for line in score.review_lines],
    }


def score_spike_pages(
    read_page: Callable[[Path], List[OcrWord]], threshold: float
) -> Dict[str, Any]:
    """Score the committed spike pages at an already-chosen threshold.

    The spike pages carry no pinned header and footer text, so no running-head removal is
    attempted: their reference is the whole printed page. Running heads therefore count as
    errors here, which is the stricter reading of the same threshold.
    """
    pages, missing = load_pages(DEFAULT_TRUTH, DEFAULT_CORPUS)
    if missing:
        raise BookScoreError(
            f"{len(missing)} spike page image(s) missing under {DEFAULT_CORPUS}; "
            "rebuild them with the recipe in tests/fixtures/README.md"
        )
    scores = [_score_spike_page(page, read_page) for page in pages]
    return _report(scores, threshold)


def format_calibration_report(result: Dict[str, Any]) -> str:
    """Render a run: the 0.05 table, the chosen cutoff, and per-book sections."""
    head = (
        f"{'threshold':<10}{'wrong flagged':>14}{'errors missed':>15}"
        f"{'right flagged':>14}{'F2':>8}{'catch rate':>12}{'flagged rate':>14}"
    )
    rows = [head, "-" * len(head)]
    for row in result["table"]:
        rows.append(
            f"{row['threshold']:<10.2f}{row['tp']:>14d}{row['fn']:>15d}{row['fp']:>14d}"
            f"{row['f2']:>8.4f}{_cell(row['catch_rate']):>12}{_cell(row['flagged_rate']):>14}"
        )
    rows.append("")
    rows.append(f"Chosen threshold: {result['threshold']:.4f}")
    rows.extend(_format_section("Calibration set", result["calibration"]))
    rows.extend(_format_section("Spike set", result["spike"]))
    rows.extend(_format_lines("Removed running-head lines", result.get("removed_lines", [])))
    rows.extend(
        _format_lines("Ambiguous edge lines kept for review", result.get("review_lines", []))
    )
    return "\n".join(rows)


def _read_json(path: Path) -> Any:
    """Read a JSON document with a size cap, or refuse."""
    try:
        # An operator runs this script and names the path themselves; the app never invokes it,
        # and nothing here reads a network request, so the path is not attacker-controlled.
        raw = path.read_bytes()  # NOSONAR

    except OSError as exc:
        raise MissingCalibrationInput(f"cannot read {path}: {exc}") from exc
    if len(raw) > 1_000_000:
        raise BookScoreError(f"{path} is larger than 1000000 bytes")
    try:
        return json.loads(raw.decode("utf-8"))
    except (UnicodeError, json.JSONDecodeError) as exc:
        raise BookScoreError(f"{path} is not JSON: {exc}") from exc


def _read_manifest(path: Path, validator: Optional[Callable[[Any], List[str]]]) -> Dict[str, Any]:
    """Read and validate a committed manifest, or refuse to score it."""
    if not path.is_file():
        raise MissingCalibrationInput(f"manifest {path} is missing")
    manifest = _read_json(path)
    errors = (validator or validate_manifest)(manifest)
    if errors:
        raise BookScoreError(f"{path} is invalid: {errors[0]}")
    if not isinstance(manifest, dict) or not isinstance(manifest.get("pages"), list):
        raise BookScoreError(f"{path} has no pages")
    return manifest


def _verify(root: Path, name: Any, expected: Any, label: str) -> Path:
    """Return a pinned file's path after checking its name and SHA-256."""
    if not isinstance(name, str) or not name:
        raise BookScoreError(f"{label} file name is missing from the manifest")
    path = root / name
    try:
        data = path.read_bytes()
    except OSError as exc:
        raise MissingCalibrationInput(f"{label} {name} is missing: {exc}") from exc
    digest = hashlib.sha256(data).hexdigest()
    if digest != expected:
        raise BookScoreError(f"{label} {name} does not match its pinned SHA-256")
    return path


def _read_verified(root: Path, name: Any, expected: Any, label: str) -> str:
    """Return a pinned reference text file's contents after checking its SHA-256."""
    path = _verify(root, name, expected, label)
    try:
        return path.read_text(encoding="utf-8")
    except (OSError, UnicodeError) as exc:
        raise BookScoreError(f"cannot read {path}: {exc}") from exc


def _ocr_page_words(command: List[str], image: Path) -> List[OcrWord]:
    """Run one image through `ocr_page` and drop rows `tesseract.rs` drops.

    A row with empty text or confidence -1 carries no usable word, so both are dropped
    before alignment rather than counted as a confidence of zero.
    """
    if is_batch_file(command[0]):
        raise BookScoreError(f"refusing to run a batch file as ocr_page: {command[0]}")
    try:
        proc = (
            subprocess.run(  # nosemgrep: python.lang.security.audit.dangerous-subprocess-use-audit
                [*command, str(image)],
                capture_output=True,
                text=True,
                encoding="utf-8",
                errors="replace",
                env=single_thread_env(),
                cwd=str(REPO),
                timeout=PAGE_TIMEOUT_S,
                check=False,
            )
        )
    except (OSError, subprocess.TimeoutExpired) as exc:
        raise BookScoreError(f"could not run ocr_page on {image}: {exc}") from exc
    if proc.returncode != 0:
        raise BookScoreError(f"ocr_page failed on {image}: {proc.stderr.strip()[:200]}")
    try:
        page = json.loads(proc.stdout)
    except json.JSONDecodeError as exc:
        raise BookScoreError(f"ocr_page output for {image} is not JSON: {exc}") from exc
    words = page.get("words") if isinstance(page, dict) else None
    if not isinstance(words, list):
        raise BookScoreError(f"ocr_page output for {image} has no words")
    return _ocr_word_list(words, image)


def _ocr_word_list(words: Sequence[Any], image: Path) -> List[OcrWord]:
    """Keep the well-formed words from an `ocr_page` response."""
    kept: List[OcrWord] = []
    for word in words:
        if not isinstance(word, dict):
            continue
        text = word.get("text")
        if not isinstance(text, str) or not text.strip():
            continue
        try:
            conf = float(word.get("conf", 0.0))
            line = int(word.get("line", 0))
        except (TypeError, ValueError) as exc:
            raise BookScoreError(f"ocr_page output for {image} has a malformed word") from exc
        if math.isnan(conf) or conf < 0.0:
            continue
        kept.append(OcrWord(text, conf, line))
    return kept


def _ocr_page_runner(ocr_page: Optional[Path]) -> Callable[[Path], List[OcrWord]]:
    """Return a reader that runs one image through the app's own OCR path.

    The default is decision 13's `cargo run` invocation; `--ocr-page` names an already
    built binary instead, which skips the cargo check on every one of the pages.
    """
    if ocr_page is None:
        if which_or_none(OCR_PAGE_CARGO_COMMAND[0]) is None:
            raise BookScoreError(
                f"{OCR_PAGE_CARGO_COMMAND[0]} is not on PATH; build the reader with "
                f"cargo build --manifest-path src-tauri/Cargo.toml --features dev-tools "
                "--bin ocr_page, or pass --ocr-page"
            )
        command: List[str] = list(OCR_PAGE_CARGO_COMMAND)
    else:
        if is_batch_file(str(ocr_page)):
            raise BookScoreError(f"refusing to run a batch file as ocr_page: {ocr_page}")
        if not ocr_page.is_file():
            raise BookScoreError(f"ocr_page binary is missing: {ocr_page}")
        command = [str(ocr_page)]

    def read_page(image: Path) -> List[OcrWord]:
        """Return the words `ocr_page` read on one image."""
        return _ocr_page_words(command, image)

    return read_page


def _pool(scores: Sequence[PageScore]) -> Tuple[List[float], List[float], int]:
    """Return every wrong confidence, every right confidence, and the pooled error count."""
    wrong = [word.conf for score in scores for word in score.wrong]
    right = [word.conf for score in scores for word in score.right]
    return wrong, right, sum(score.errors for score in scores)


def _align(reference_words: Sequence[str], ocr_words: Sequence[OcrWord], book: str) -> PageScore:
    """Split one page's OCR words into wrong and right buckets and count its errors."""
    wrong, omissions = align_words(reference_words, ocr_words)
    flagged = {id(word) for word in wrong}
    right = [word for word in ocr_words if id(word) not in flagged]
    return PageScore(book, wrong, right, len(wrong) + omissions)


def _summary(
    wrong: Sequence[float], right: Sequence[float], total_errors: int, threshold: float
) -> Dict[str, Any]:
    """One measured row: counts, F2, both rates, their intervals, and the denominators."""
    counts = score_confidences(wrong, right, total_errors, threshold)
    ocr_words = len(wrong) + len(right)
    counts["f2"] = f2_score(counts["tp"], counts["fn"], counts["fp"])
    counts["threshold"] = threshold
    counts["total_errors"] = total_errors
    counts["ocr_words"] = ocr_words
    counts["intervals"] = {
        "catch_rate": wilson_interval(counts["tp"], counts["tp"] + counts["fn"]),
        "flagged_rate": wilson_interval(counts["tp"] + counts["fp"], ocr_words),
    }
    return counts


def _report(scores: Sequence[PageScore], threshold: float) -> Dict[str, Any]:
    """Summarise pooled page scores at one threshold, overall and per book."""
    wrong, right, total_errors = _pool(scores)
    grouped: Dict[str, List[PageScore]] = {}
    for score in scores:
        grouped.setdefault(score.book, []).append(score)
    books: List[Dict[str, Any]] = []
    for book, group in sorted(grouped.items()):
        group_wrong, group_right, group_errors = _pool(group)
        row = _summary(group_wrong, group_right, group_errors, threshold)
        row["book"] = book
        books.append(row)
    return {"overall": _summary(wrong, right, total_errors, threshold), "books": books}


def _score_calibration_page(
    record: Dict[str, Any], read_page: Callable[[Path], List[OcrWord]]
) -> PageScore:
    """Verify one pinned page, read it through the app's OCR path, and align it."""
    image = _verify(CALIBRATION_ROOT, record.get("image_file"), record.get("image_sha256"), "image")
    body = normalize(
        _read_verified(
            CALIBRATION_ROOT,
            record.get("body_text_file"),
            record.get("body_text_sha256"),
            "body text",
        )
    )
    header = normalize(
        _read_verified(
            CALIBRATION_ROOT,
            record.get("header_text_file"),
            record.get("header_text_sha256"),
            "header text",
        )
    )
    footer = normalize(
        _read_verified(
            CALIBRATION_ROOT,
            record.get("footer_text_file"),
            record.get("footer_text_sha256"),
            "footer text",
        )
    )
    kept, removed, review = remove_running_heads(ocr_lines(read_page(image)), header, footer, body)
    score = _align(
        body.split(),
        [word for line in kept for word in line],
        str(record.get("book") or image.stem),
    )
    score.removed_lines = removed
    score.review_lines = review
    return score


def _score_spike_page(page: Page, read_page: Callable[[Path], List[OcrWord]]) -> PageScore:
    """Align one committed spike page against its hand-checked ground truth."""
    return _align(normalize(page.truth).split(), read_page(page.image), _spike_book(page.key))


def _spike_book(key: str) -> str:
    """The book a spike page key belongs to, from its `<book>-<NNNN>` form."""
    return key.rsplit("-", 1)[0]


def _cell(value: Optional[float]) -> str:
    """Format a rate for the table, using N/A when its denominator was zero."""
    return "N/A" if value is None else f"{value:.2%}"


def _interval(value: Optional[float], interval: Optional[Tuple[float, float]]) -> str:
    """Format a rate with its interval, using N/A when either is undefined."""
    if value is None or interval is None:
        return "N/A"
    return f"{value:.2%} ({interval[0]:.2%}-{interval[1]:.2%})"


def _format_row(row: Dict[str, Any]) -> str:
    """Render one measured row: counts, denominators, and both interval-bearing rates."""
    catch = _interval(row["catch_rate"], row["intervals"]["catch_rate"])
    flagged = _interval(row["flagged_rate"], row["intervals"]["flagged_rate"])
    return (
        f"  {row.get('book', 'overall')}: TP {row['tp']}, FN {row['fn']}, FP {row['fp']}, "
        f"errors {row['total_errors']}, OCR words {row['ocr_words']}, "
        f"catch {catch}, flagged {flagged}"
    )


def _format_section(title: str, section: Dict[str, Any]) -> List[str]:
    """Render a section's overall row followed by one row per book."""
    rows = ["", title, _format_row(section["overall"])]
    rows.extend(_format_row(book) for book in section["books"])
    return rows


def _format_lines(title: str, lines: Sequence[str]) -> List[str]:
    """List every line in a running-head decision, or say there were none."""
    if not lines:
        return ["", title, "  (none)"]
    return ["", title] + [f"  {line}" for line in lines]
