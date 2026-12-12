#!/usr/bin/env python3
"""Printed-text folding shared by the reference normaliser and the OCR scorer.

The scorer compares two texts word by word, so both sides have to be folded the same way: a
long s and a ligature have to become the plain letters a reader sees, and a word split by a
hyphen at a line ending has to be one word again. If only the reference is folded, correct OCR
counts as an error, which is exactly the bug this module exists to prevent.

Wikitext rules do not belong here. Emphasis, templates, and entities are markup, and the OCR
output never contains them.
"""

from __future__ import annotations

import re

from fetch_calibration_common import LIGATURES, LONG_S

__all__ = ["fold_printed_letters", "fold_printed_text", "join_broken_words"]

# A hyphen ending a line continues a word only when a letter stands before it: `wonder-`
# and `Con-` are stems, while `wonder -`, `1/-`, and `--` are punctuation the page printed.
# Whitespace after the break is consumed because a line break can carry a `<br>` and a
# `{{gap}}` (two newlines and a space) between the halves.
BROKEN_WORD_RE = re.compile(r"(?<=[^\W\d_])-\n\s*(?=[^\W\d_])")


def fold_printed_letters(text: str) -> str:
    """Map long s and the ligatures to the plain letters a reader sees."""
    text = text.replace(LONG_S, "s").replace("\u1e9e", "ss")
    for source, target in LIGATURES.items():
        text = text.replace(source, target)
    return text


def join_broken_words(text: str) -> str:
    """Rejoin a word split by a hyphen at a line ending.

    Only a hyphen between two stems continues a word: `wonder-\nful` is `wonderful`. A
    hyphen standing on its own, as in `wonder -\nful`, is a dash the page printed, so it
    stays; joining it would delete punctuation and glue two words together.
    """
    return BROKEN_WORD_RE.sub("", text)


def fold_printed_text(text: str) -> str:
    """Fold printed letters, then rejoin the words a line ending split."""
    return join_broken_words(fold_printed_letters(text))
