#!/usr/bin/env python3
"""Compare OCR engines on the hand-checked ground-truth pages (M2a Phase 1 spike).

Stdlib-only. Runs each configured engine on the 12 pages whose transcriptions live in
tests/fixtures/ocr/<book>-<NNNN>.txt, and prints one row per engine:

    CER / WER over all pages     total edit distance / total ground-truth chars or words
    plain CER                    CER over the plain-prose pages only
    invented                     non-space characters the engine wrote on textless pages
    s/page                       median wall-clock seconds per page, one thread

Whitespace runs are collapsed to single spaces in both texts before comparing.

Engines:
    tesseract-fast   Tesseract with the tessdata_fast eng.traineddata (--tessdata-dir)
    tesseract-best   Tesseract with the tessdata_best eng.traineddata (--tessdata-dir)
    ocrs             the ocrs CLI with its detection and recognition models

Binaries and data come from flags or environment variables (flag wins):
    --tesseract / TESSERACT_BIN              default: ``tesseract`` on PATH
    --tessdata-fast / TESSDATA_FAST_DIR      directory holding eng.traineddata
    --tessdata-best / TESSDATA_BEST_DIR      directory holding eng.traineddata
    --ocrs / OCRS_BIN                        default: ``ocrs`` on PATH
    --ocrs-detect-model / OCRS_DETECT_MODEL  text-detection model file
    --ocrs-rec-model / OCRS_REC_MODEL        text-recognition model file

An engine whose binary or data is missing is reported as skipped. If the page images are
missing the script says how to rebuild them (tests/fixtures/README.md) and exits 0. If the
default ground-truth set is incomplete or empty, it names the missing files and exits 2.

Usage:
    python3 scripts/ocr_spike.py [--json out.json]
    python3 scripts/ocr_spike.py --score-book <package> [--book NAME] [--json out.json]

The score-book mode reads an existing book package's published OCR text for the ground-truth
pages and prints CER and WER. Run it once per book; the 12 spike pages span two books.

A `--json` report is written atomically and only under the current directory or the system
temporary directory; a path outside those roots exits 2.
"""

from __future__ import annotations

import argparse
import json
import math
import os
import re
import shutil
import tempfile
import statistics
import subprocess
import sys
import time
from dataclasses import dataclass, field
from difflib import SequenceMatcher
from pathlib import Path
from typing import Any, Callable, Dict, Iterable, List, Optional, Sequence, Tuple

REPO = Path(__file__).resolve().parent.parent
DEFAULT_CORPUS = REPO / "tmp" / "fixtures" / "corpus"
DEFAULT_TRUTH = REPO / "tests" / "fixtures" / "ocr"
# Plain prose pages: no display type, drop cap, or plate. The 3% gate uses these.
DEFAULT_PLAIN = ("dulac-picture-book-0109", "princess-and-goblin-0036")
# The committed ground truth. A run on the default directory scores only this complete set.
EXPECTED_PAGES = frozenset(
    {
        "dulac-picture-book-0013",
        "dulac-picture-book-0025",
        "dulac-picture-book-0031",
        "dulac-picture-book-0049",
        "dulac-picture-book-0109",
        "dulac-picture-book-0154",
        "princess-and-goblin-0003",
        "princess-and-goblin-0007",
        "princess-and-goblin-0015",
        "princess-and-goblin-0019",
        "princess-and-goblin-0021",
        "princess-and-goblin-0036",
    }
)
ENGINES = ("tesseract-fast", "tesseract-best", "ocrs")
PAGE_TIMEOUT_S = 300
BATCH_SUFFIXES = (".bat", ".cmd")


@dataclass
class Page:
    """One ground-truth page and the image it transcribes."""

    key: str
    image: Path
    truth: str


@dataclass
class EngineResult:
    """Scores for one engine over all pages."""

    engine: str
    cer: float = 0.0
    wer: float = 0.0
    plain_cer: Optional[float] = None
    invented: int = 0
    median_s: float = 0.0
    failures: int = 0
    pages: List[Dict[str, Any]] = field(default_factory=list)


Recognizer = Callable[[Path], str]


def normalize(text: str) -> str:
    """Collapse whitespace runs to single spaces and trim the ends."""
    return " ".join(text.split())


def edit_distance(a: Sequence[str], b: Sequence[str]) -> int:
    """Levenshtein distance between two sequences (insert, delete, substitute = 1)."""
    if not a:
        return len(b)
    prev = list(range(len(b) + 1))
    for i, x in enumerate(a, 1):
        cur = [i]
        for j, y in enumerate(b, 1):
            cur.append(min(prev[j] + 1, cur[j - 1] + 1, prev[j - 1] + (x != y)))
        prev = cur
    return prev[-1]


def load_pages(truth_dir: Path, corpus: Path) -> Tuple[List[Page], List[Path]]:
    """Read every truth file and pair it with its image; also return missing images."""
    pages: List[Page] = []
    missing: List[Path] = []
    for txt in sorted(truth_dir.glob("*.txt")):
        book, _, num = txt.stem.rpartition("-")
        image = corpus / book / "jpg" / f"{num}.jpg"
        if not image.is_file():
            missing.append(image)
        pages.append(Page(txt.stem, image, txt.read_text(encoding="utf-8")))
    return pages, missing


def run_engine(cmd: List[str], env: Dict[str, str]) -> str:
    """Run one OCR command and return its stdout; raise on a non-zero exit or timeout."""
    # Engine setup already skips batch files; this guards any other caller.
    if is_batch_file(cmd[0]):
        raise RuntimeError(f"refusing to run a batch file as an engine: {cmd[0]}")
    # The argv is a list built from resolved binary paths, and no shell runs it.
    proc = subprocess.run(  # nosemgrep: python.lang.security.audit.dangerous-subprocess-use-audit
        cmd,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        env=env,
        timeout=PAGE_TIMEOUT_S,
        check=False,
    )
    if proc.returncode != 0:
        raise RuntimeError(f"exit {proc.returncode}: {proc.stderr.strip()[:200]}")
    return proc.stdout


def single_thread_env() -> Dict[str, str]:
    """Environment that pins Tesseract (OpenMP) and ocrs (rten) to one thread."""
    env = dict(os.environ)
    env["OMP_THREAD_LIMIT"] = "1"
    env["RTEN_NUM_THREADS"] = "1"
    return env


def which_or_none(name: str) -> Optional[str]:
    """Resolve a binary name or path, or return None when it cannot be found."""
    return shutil.which(name)


def is_batch_file(exe: str) -> bool:
    """True for a Windows .bat or .cmd file, which cmd.exe runs and re-parses."""
    return Path(exe).suffix.lower() in BATCH_SUFFIXES


def make_tesseract(
    binary: Optional[str], tessdata: Optional[str]
) -> Tuple[Optional[Recognizer], str]:
    """Build a Tesseract recognizer, or (None, reason) when it cannot run."""
    exe = which_or_none(binary or "tesseract")
    if exe is None:
        return None, "tesseract binary not found (set --tesseract or TESSERACT_BIN)"
    if is_batch_file(exe):
        return None, f"tesseract is a batch file, which is not run: {exe}"
    if not tessdata or not (Path(tessdata) / "eng.traineddata").is_file():
        return None, "eng.traineddata not found in the tessdata directory"
    env = single_thread_env()

    def recognize(image: Path) -> str:
        """Return Tesseract's plain text for one page image."""
        cmd = [exe, str(image), "stdout", "--tessdata-dir", tessdata, "-l", "eng"]
        return run_engine(cmd, env)

    return recognize, ""


def make_ocrs(
    binary: Optional[str], detect: Optional[str], rec: Optional[str]
) -> Tuple[Optional[Recognizer], str]:
    """Build an ocrs recognizer, or (None, reason) when it cannot run."""
    exe = which_or_none(binary or "ocrs")
    if exe is None:
        return None, "ocrs binary not found (set --ocrs or OCRS_BIN)"
    if is_batch_file(exe):
        return None, f"ocrs is a batch file, which is not run: {exe}"
    if not detect or not rec or not Path(detect).is_file() or not Path(rec).is_file():
        return None, "ocrs models not found (set --ocrs-detect-model and --ocrs-rec-model)"
    env = single_thread_env()

    def recognize(image: Path) -> str:
        """Return ocrs's plain text for one page image."""
        return run_engine([exe, "--detect-model", detect, "--rec-model", rec, str(image)], env)

    return recognize, ""


def score_engine(
    name: str, recognize: Recognizer, pages: List[Page], plain: Sequence[str]
) -> EngineResult:
    """Run one engine on every page and compute the summary metrics."""
    res = EngineResult(name)
    totals = {"c_err": 0, "c_len": 0, "w_err": 0, "w_len": 0, "p_err": 0, "p_len": 0}
    times: List[float] = []
    for page in pages:
        start = time.perf_counter()
        error = ""
        try:
            out = recognize(page.image)
        except (RuntimeError, subprocess.TimeoutExpired, OSError) as exc:
            out, error = "", str(exc)
            res.failures += 1
        times.append(time.perf_counter() - start)
        record = score_page(page, out, error, times[-1], page.key in plain, totals)
        res.invented += int(record["invented"])
        res.pages.append(record)
    res.cer = ratio(totals["c_err"], totals["c_len"])
    res.wer = ratio(totals["w_err"], totals["w_len"])
    # No plain-prose characters means there is nothing to score, not a perfect score.
    res.plain_cer = ratio(totals["p_err"], totals["p_len"]) if totals["p_len"] else None
    res.median_s = statistics.median(times) if times else 0.0
    return res


def score_page(
    page: Page,
    output: str,
    error: str,
    seconds: float,
    is_plain: bool,
    totals: Dict[str, int],
) -> Dict[str, Any]:
    """Score one page, add its edits to ``totals``, and return its per-page record."""
    truth, got = normalize(page.truth), normalize(output)
    c_err = edit_distance(truth, got)
    w_err = edit_distance(truth.split(), got.split())
    totals["c_err"] += c_err
    totals["c_len"] += len(truth)
    totals["w_err"] += w_err
    totals["w_len"] += len(truth.split())
    if is_plain:
        totals["p_err"] += c_err
        totals["p_len"] += len(truth)
    invented = len(got.replace(" ", "")) if not truth else 0
    return {
        "page": page.key,
        "truth_chars": len(truth),
        "char_errors": c_err,
        "word_errors": w_err,
        "invented": invented,
        "seconds": round(seconds, 3),
        "error": error,
    }


def ratio(num: int, den: int) -> float:
    """num/den, or 0.0 when the denominator is zero."""
    return num / den if den else 0.0


def reference_rate(num: int, den: int) -> float:
    """An error rate for scoring: a non-empty output over empty truth is 100%."""
    if den:
        return num / den
    return 0.0 if num == 0 else 1.0


def report_path(path: Path) -> Path:
    """Resolve a report path under the current directory or the system temp directory.

    A report path is a CLI output, so it is allowed only inside those roots; traversal
    outside them is refused before anything is written.
    """
    target = path if path.is_absolute() else Path.cwd() / path
    target = Path(os.path.normpath(target)).resolve(strict=False)
    roots = (Path.cwd().resolve(), Path(tempfile.gettempdir()).resolve())
    if not any(target == root or root in target.parents for root in roots):
        raise BookScoreError(f"report path must be under the current directory or temp: {path}")
    return target


def write_json_report(path: Path, value: Any) -> None:
    """Write JSON atomically, so an interruption cannot truncate an existing report.

    The temporary file is created with ``O_EXCL`` beside the validated target, so a planted
    symlink cannot redirect the write outside the allowed roots.
    """
    target = report_path(path)
    payload = json.dumps(value, indent=2) + "\n"
    descriptor, temp_name = tempfile.mkstemp(
        dir=str(target.parent), prefix=f".{target.name}.", suffix=".tmp"
    )
    temp = Path(temp_name)
    try:
        with os.fdopen(descriptor, "w", encoding="utf-8") as handle:
            handle.write(payload)
            handle.flush()
            os.fsync(handle.fileno())
        os.replace(temp, target)
    finally:
        if temp.exists():
            temp.unlink()


def format_table(results: List[EngineResult]) -> str:
    """Render the results as a fixed-width text table."""
    head = f"{'engine':<16}{'CER':>8}{'WER':>8}{'plain CER':>11}{'invented':>10}{'s/page':>9}"
    rows = [head, "-" * len(head)]
    for r in results:
        plain = "n/a" if r.plain_cer is None else f"{r.plain_cer:.2%}"
        rows.append(
            f"{r.engine:<16}{r.cer:>8.2%}{r.wer:>8.2%}{plain:>11}"
            f"{r.invented:>10d}{r.median_s:>9.2f}"
        )
        if r.failures:
            rows.append(f"  ({r.failures} page(s) failed; counted as empty output)")
    return "\n".join(rows)


def inventory_problems(pages: List[Page], truth_dir: Path, plain: Sequence[str]) -> List[str]:
    """Describe what is wrong with the loaded pages, or return an empty list.

    The committed set is checked only for the default directory, so a custom --truth still works.
    Plain-page keys must name loaded pages in every case.
    """
    keys = {p.key for p in pages}
    problems: List[str] = []
    if truth_dir.resolve() == DEFAULT_TRUTH.resolve():
        missing = sorted(EXPECTED_PAGES - keys)
        extra = sorted(keys - EXPECTED_PAGES)
        if missing:
            problems.append(f"missing ground-truth files: {', '.join(missing)}")
        if extra:
            problems.append(f"unexpected ground-truth files: {', '.join(extra)}")
    unknown = sorted(set(plain) - keys)
    if unknown:
        problems.append(f"--plain names pages with no ground truth: {', '.join(unknown)}")
    return problems


class BookScoreError(Exception):
    """A book package or its ground-truth set cannot be scored."""


META_MAX_BYTES = 1_000_000


def page_filename(index: int, page_count: int) -> str:
    """The app's zero-padded page file name, at least four digits."""
    width = max(4, len(str(page_count - 1)))
    return f"{str(index).zfill(width)}.json"


def curator_text(layer: Any) -> Optional[str]:
    """The curator layer's text, or None; its shape is open, so absence is not malformed."""
    return (
        layer.get("text")
        if isinstance(layer, dict) and isinstance(layer.get("text"), str)
        else None
    )


def closed_layer_text(layers: Dict[str, Any]) -> str:
    """OCR or PDF text; a present but malformed closed layer is an error."""
    for name in ("ocr", "pdf"):
        if name not in layers:
            continue
        layer = layers[name]
        if not isinstance(layer, dict) or not isinstance(layer.get("text"), str):
            raise BookScoreError(f"page file has a malformed {name} layer")
        return layer["text"]
    return ""


def validate_closed_layers(layers: Dict[str, Any]) -> None:
    """Reject a present OCR or PDF layer that is malformed, instead of scoring it empty."""
    for name in ("ocr", "pdf"):
        if name not in layers:
            continue
        layer = layers[name]
        if not isinstance(layer, dict) or not isinstance(layer.get("text"), str):
            raise BookScoreError(f"page file has a malformed {name} layer")


def published_text(page: Dict[str, Any]) -> str:
    """The app's published text: v0 text or curator, then OCR, then PDF."""
    if "layers" not in page:
        if "source" in page and isinstance(page.get("text"), str):
            return page["text"]
        raise BookScoreError("page file has no layers object")
    layers = page["layers"]
    if not isinstance(layers, dict):
        raise BookScoreError("page file layers must be an object")
    validate_closed_layers(layers)
    if "curator" in layers:
        curator = curator_text(layers["curator"])
        if curator is not None:
            return curator
    return closed_layer_text(layers)


def read_book(package: Path) -> List[Any]:
    """Read a book's pages, or raise a scoring error."""
    meta_path = package / "meta.json"
    try:
        raw = meta_path.read_bytes()
        if len(raw) > META_MAX_BYTES:
            raise BookScoreError(f"{meta_path} is larger than {META_MAX_BYTES} bytes")
        meta = json.loads(raw.decode("utf-8"))
    except (OSError, UnicodeError, json.JSONDecodeError) as exc:
        raise BookScoreError(f"cannot read {meta_path}: {exc}") from exc
    if not isinstance(meta, dict):
        raise BookScoreError(f"{meta_path} is not a book object")
    pages = meta.get("pages")
    if not isinstance(pages, list) or not pages:
        raise BookScoreError(f"{meta_path} has no pages")
    sources = meta.get("sources")
    if sources is not None and not isinstance(sources, list):
        raise BookScoreError(f"{meta_path} sources is not a list")
    return pages


def select_truth(truth_dir: Path, name: str, page_count: int) -> List[Tuple[str, int, str]]:
    """Read the truth files for ``name``; each numeric suffix is its page index."""
    prefix = f"{name}-"
    try:
        truth_files = sorted(
            path
            for path in truth_dir.iterdir()
            if path.is_file()
            and path.suffix == ".txt"
            and path.stem.startswith(prefix)
            and (suffix := path.stem[len(prefix) :]).isascii()
            and suffix.isdigit()
        )
    except OSError as exc:
        raise BookScoreError(f"cannot list {truth_dir}: {exc}") from exc
    if not truth_files:
        raise BookScoreError(f"no ground-truth files named {name}-*.txt in {truth_dir}")
    selected: List[Tuple[str, int, str]] = []
    seen: set[int] = set()
    for path in truth_files:
        index = int(path.stem[len(prefix) :])
        if index in seen:
            raise BookScoreError(f"duplicate ground-truth page {index}")
        seen.add(index)
        if index >= page_count:
            raise BookScoreError(f"{path.name} maps to no page (page {index})")
        try:
            text = path.read_text(encoding="utf-8")
        except (OSError, UnicodeError) as exc:
            raise BookScoreError(f"cannot read {path}: {exc}") from exc
        selected.append((path.name, index, text))
    return selected


def read_page_text(package: Path, index: int, count: int) -> str:
    """Read one mapped page's published text."""
    page_path = package / "ocr" / page_filename(index, count)
    try:
        page = json.loads(page_path.read_text(encoding="utf-8"))
    except (OSError, UnicodeError, json.JSONDecodeError) as exc:
        raise BookScoreError(f"cannot read {page_path}: {exc}") from exc
    if not isinstance(page, dict):
        raise BookScoreError(f"{page_path} is not a page object")
    return published_text(page)


def score_selected(
    package: Path, selected: List[Tuple[str, int, str]], count: int
) -> Dict[str, Any]:
    """Score the selected truth pages and return the summary and records."""
    totals = {"c_err": 0, "c_len": 0, "w_err": 0, "w_len": 0}
    records: List[Dict[str, Any]] = []
    for file_name, index, truth in selected:
        got = normalize(read_page_text(package, index, count))
        want = normalize(truth)
        c_err = edit_distance(want, got)
        w_err = edit_distance(want.split(), got.split())
        totals["c_err"] += c_err
        totals["c_len"] += len(want)
        totals["w_err"] += w_err
        totals["w_len"] += len(want.split())
        records.append(
            {
                "truth": file_name,
                "page": index,
                "truth_chars": len(want),
                "char_errors": c_err,
                "word_errors": w_err,
            }
        )
    return {
        "pages": records,
        "cer": reference_rate(totals["c_err"], totals["c_len"]),
        "wer": reference_rate(totals["w_err"], totals["w_len"]),
    }


def score_book(package: Path, truth_dir: Path, book: Optional[str]) -> Dict[str, Any]:
    """Score a package's published text against the matching ground-truth files."""
    name = book or package.name.removesuffix(".book")
    pages = read_book(package)
    selected = select_truth(truth_dir, name, len(pages))
    result = score_selected(package, selected, len(pages))
    result["book"] = name
    return result


def align_words(
    reference_words: List[str], ocr_words: List[Tuple[str, float]]
) -> Tuple[List[Tuple[str, float]], int]:
    """Align OCR words to reference words and count wrong words and omissions.

    Reference words are the left sequence, so `SequenceMatcher` `insert` spans OCR-only
    words and `delete` spans reference-only words. A `replace` block pairs words up to the
    shorter side, counts each pair as wrong, and counts leftovers as wrong OCR words or
    omissions.
    """
    reference_tokens = list(reference_words)
    ocr_tokens = [word for word, _ in ocr_words]
    matcher = SequenceMatcher(None, reference_tokens, ocr_tokens)
    wrong: List[Tuple[str, float]] = []
    omissions = 0
    for kind, i1, i2, j1, j2 in matcher.get_opcodes():
        if kind == "equal":
            continue
        if kind == "replace":
            length = min(i2 - i1, j2 - j1)
            wrong.extend(ocr_words[j1 : j1 + length])
            wrong.extend(ocr_words[j1 + length : j2])
            omissions += (i2 - i1) - length
        elif kind == "insert":
            wrong.extend(ocr_words[j1:j2])
        elif kind == "delete":
            omissions += i2 - i1
    return wrong, omissions


def remove_running_heads(
    ocr_lines: List[List[Tuple[str, float]]],
    header_text: str,
    footer_text: str,
    body_first_text: str,
    body_last_text: str,
) -> Tuple[List[List[Tuple[str, float]]], List[str], List[str]]:
    """Remove candidate running-head/footer lines and list ambiguous candidates.

    A first or last OCR line is removed only when it matches the page's header or footer
    unambiguously, or when it is only a number/roman numeral that equals the header/footer
    page number. Ambiguous matches stay in the body and are listed for review.
    """
    if not ocr_lines:
        return [], [], []
    candidates = [(0, header_text, body_first_text)]
    if len(ocr_lines) > 1:
        candidates.append((len(ocr_lines) - 1, footer_text, body_last_text))
    removed: List[str] = []
    review: List[str] = []
    removed_indexes: set[int] = set()
    for index, section_text, body_text in candidates:
        line = ocr_lines[index]
        candidate = normalize(" ".join(word for word, _ in line))
        decision = _running_head_decision(candidate, section_text, body_text)
        if decision == "remove":
            removed.append(candidate)
            removed_indexes.add(index)
        elif decision == "review":
            review.append(candidate)
    kept = [line for i, line in enumerate(ocr_lines) if i not in removed_indexes]
    return kept, removed, review


def _running_head_decision(candidate: str, section_text: str, body_text: str) -> str:
    """Return `remove`, `review`, or `keep` for one candidate running-head line."""
    if not candidate:
        return "keep"
    section = normalize(section_text)
    body = normalize(body_text)
    if SequenceMatcher(None, section, candidate).ratio() >= 0.8:
        if body and SequenceMatcher(None, body, candidate).ratio() >= 0.8:
            return "review"
        return "remove"
    if _is_number_token(candidate) and _has_number_token(section, candidate):
        return "remove"
    return "keep"


def _is_number_token(text: str) -> bool:
    """Return true for an Arabic number or single-letter Roman numeral token."""
    return bool(re.fullmatch(r"\d+|[ivxlcdm]+", text))


def _has_number_token(section: str, candidate: str) -> bool:
    """Return true when a normalized section contains a page-number token."""
    return candidate in section.split()


def score_confidences(
    wrong_confidences: Iterable[float],
    right_confidences: Iterable[float],
    total_errors: int,
    threshold: float,
) -> Dict[str, Any]:
    """Return TP/FN/FP and catch/flag rates for a confidence threshold.

    A word is flagged if and only if its confidence is strictly below the threshold.
    """
    wrong = list(wrong_confidences)
    right = list(right_confidences)
    tp = sum(1 for conf in wrong if conf < threshold)
    fn = max(total_errors - tp, 0)
    fp = sum(1 for conf in right if conf < threshold)
    catch = reference_rate(tp, total_errors)
    flagged = reference_rate(tp + fp, len(wrong) + len(right))
    return {"tp": tp, "fn": fn, "fp": fp, "catch_rate": catch, "flagged_rate": flagged}


def candidate_thresholds(confidences: Iterable[float]) -> List[float]:
    """Return every distinct observed confidence plus one value above the highest."""
    values = sorted(set(confidences))
    if not values:
        return []
    return values + [math.nextafter(values[-1], math.inf)]


def f2_score(tp: int, fn: int, fp: int) -> float:
    """Return the F2 score, or zero when its denominator is zero."""
    denominator = 5 * tp + 4 * fn + fp
    if denominator == 0:
        return 0.0
    return 5 * tp / denominator


def wilson_interval(
    successes: int, total: int, z: float = 1.959963984540054
) -> Optional[Tuple[float, float]]:
    """Return the 95% Wilson score interval, or None when total is zero."""
    if total == 0:
        return None
    p = successes / total
    z2 = z * z
    denominator = 1 + z2 / total
    center = p + z2 / (2 * total)
    margin = z * math.sqrt((p * (1 - p) + z2 / (4 * total)) / total)
    return ((center - margin) / denominator, (center + margin) / denominator)


def emit_json_report(path: Path, value: Any) -> None:
    """Write a report, or print the error and exit 2."""
    try:
        write_json_report(path, value)
    except (BookScoreError, OSError) as exc:
        print(str(exc), file=sys.stderr)
        sys.exit(2)


def format_book_score(result: Dict[str, Any]) -> str:
    """Render a book score as a one-row table."""
    head = f"{'book':<28}{'pages':>7}{'CER':>8}{'WER':>8}"
    row = (
        f"{result['book']:<28}{len(result['pages']):>7d}{result['cer']:>8.2%}{result['wer']:>8.2%}"
    )
    return "\n".join([head, "-" * len(head), row])


def parse_args(argv: Optional[Sequence[str]] = None) -> argparse.Namespace:
    """Parse command-line flags; environment variables supply the defaults."""
    env = os.environ.get
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawTextHelpFormatter)
    p.add_argument("--corpus", type=Path, default=DEFAULT_CORPUS, help="corpus root (tmp/...)")
    p.add_argument("--truth", type=Path, default=DEFAULT_TRUTH, help="ground-truth directory")
    p.add_argument("--engines", nargs="+", choices=ENGINES, default=list(ENGINES))
    p.add_argument("--plain", nargs="+", default=list(DEFAULT_PLAIN), help="plain-prose page keys")
    p.add_argument("--tesseract", default=env("TESSERACT_BIN"))
    p.add_argument("--tessdata-fast", default=env("TESSDATA_FAST_DIR"))
    p.add_argument("--tessdata-best", default=env("TESSDATA_BEST_DIR"))
    p.add_argument("--ocrs", default=env("OCRS_BIN"))
    p.add_argument("--ocrs-detect-model", default=env("OCRS_DETECT_MODEL"))
    p.add_argument("--ocrs-rec-model", default=env("OCRS_REC_MODEL"))
    p.add_argument(
        "--score-book",
        type=Path,
        help="score an existing book package's published OCR text instead of running engines",
    )
    p.add_argument("--book", help="book name prefix for --score-book (default: package name)")
    p.add_argument("--json", type=Path, help="also write the full results to this file")
    return p.parse_args(argv)


def build_recognizers(args: argparse.Namespace) -> Dict[str, Tuple[Optional[Recognizer], str]]:
    """Construct each requested engine, keeping the reason when one cannot run."""
    made: Dict[str, Tuple[Optional[Recognizer], str]] = {}
    for name in args.engines:
        if name == "tesseract-fast":
            made[name] = make_tesseract(args.tesseract, args.tessdata_fast)
        elif name == "tesseract-best":
            made[name] = make_tesseract(args.tesseract, args.tessdata_best)
        else:
            made[name] = make_ocrs(args.ocrs, args.ocrs_detect_model, args.ocrs_rec_model)
    return made


def main(argv: Optional[Sequence[str]] = None) -> None:
    """Entry point: score each available engine and print (and optionally save) the table."""
    args = parse_args(argv)
    if args.score_book is not None:
        try:
            result = score_book(args.score_book, args.truth, args.book)
        except BookScoreError as exc:
            print(str(exc), file=sys.stderr)
            sys.exit(2)
        print(format_book_score(result))
        if args.json:
            emit_json_report(args.json, result)
        return
    pages, missing = load_pages(args.truth, args.corpus)
    # An empty custom directory is a notice; the default set must be complete, so it falls
    # through to the inventory check and fails there.
    if not pages and args.truth.resolve() != DEFAULT_TRUTH.resolve():
        print(f"No ground-truth files in {args.truth}.")
        return
    problems = inventory_problems(pages, args.truth, args.plain)
    if problems:
        for problem in problems:
            print(problem, file=sys.stderr)
        sys.exit(2)
    if missing:
        print(
            f"{len(missing)} page image(s) missing under {args.corpus} "
            "(they are gitignored and never committed).\n"
            "Rebuild them with the recipe in tests/fixtures/README.md "
            '("OCR ground-truth pages"), then rerun this script.'
        )
        return
    results: List[EngineResult] = []
    for name, (recognize, reason) in build_recognizers(args).items():
        if recognize is None:
            print(f"skipped {name}: {reason}", file=sys.stderr)
            continue
        print(f"running {name} on {len(pages)} pages ...", file=sys.stderr)
        results.append(score_engine(name, recognize, pages, args.plain))
    print(format_table(results))
    if args.json:
        emit_json_report(args.json, [r.__dict__ for r in results])


if __name__ == "__main__":
    main()
