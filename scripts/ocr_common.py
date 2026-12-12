#!/usr/bin/env python3
"""Pieces shared by scripts/ocr_spike.py and scripts/ocr_calibration.py.

Both scorers align text against the same committed ground-truth pages, so the page loader,
the whitespace normalisation rule, the edit-distance metric, the shared error type, and the
process guards live here once instead of drifting apart between the two scorers.

Stdlib-only. Imported by the two scripts, which are both run directly from the repo root.
"""

from __future__ import annotations

import os
import shutil
from dataclasses import dataclass
from pathlib import Path
from typing import Dict, List, Optional, Sequence, Tuple

REPO = Path(__file__).resolve().parent.parent
DEFAULT_CORPUS = REPO / "tmp" / "fixtures" / "corpus"
DEFAULT_TRUTH = REPO / "tests" / "fixtures" / "ocr"
# One OCR child process gets this long for one page, in both scorers.
PAGE_TIMEOUT_S = 300
# Windows launchers, which cmd.exe re-parses and which must never be run directly.
BATCH_SUFFIXES = (".bat", ".cmd")

__all__ = [
    "BATCH_SUFFIXES",
    "BookScoreError",
    "DEFAULT_CORPUS",
    "DEFAULT_TRUTH",
    "PAGE_TIMEOUT_S",
    "Page",
    "REPO",
    "edit_distance",
    "is_batch_file",
    "load_pages",
    "normalize",
    "ratio",
    "single_thread_env",
    "which_or_none",
]


@dataclass
class Page:
    """One ground-truth page and the image it transcribes."""

    key: str
    image: Path
    truth: str


class BookScoreError(Exception):
    """A scoring input cannot be read, so it cannot be scored."""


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


def ratio(num: int, den: int) -> float:
    """num/den, or 0.0 when the denominator is zero."""
    return num / den if den else 0.0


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


def which_or_none(name: str) -> Optional[str]:
    """Resolve a binary name or path, or return None when it cannot be found."""
    return shutil.which(name)


def is_batch_file(exe: str) -> bool:
    """True for a Windows .bat or .cmd file, which cmd.exe runs and re-parses."""
    return Path(exe).suffix.lower() in BATCH_SUFFIXES


def single_thread_env() -> Dict[str, str]:
    """Environment that pins Tesseract (OpenMP) and ocrs (rten) to one thread."""
    env = dict(os.environ)
    env["OMP_THREAD_LIMIT"] = "1"
    env["RTEN_NUM_THREADS"] = "1"
    return env
