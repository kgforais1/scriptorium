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

from fetch_calibration_common import LIGATURES, LONG_S

__all__ = ["fold_printed_letters", "fold_printed_text", "join_broken_words"]


def fold_printed_letters(text: str) -> str:
    """Map long s and the ligatures to the plain letters a reader sees."""
    text = text.replace(LONG_S, "s").replace("\u1e9e", "ss")
    for source, target in LIGATURES.items():
        text = text.replace(source, target)
    return text


def join_broken_words(text: str) -> str:
    """Rejoin a word split by a hyphen at a line ending."""
    return "".join(
        part if index == 0 else part.lstrip() for index, part in enumerate(text.split("-\n"))
    )


def fold_printed_text(text: str) -> str:
    """Fold printed letters, then rejoin the words a line ending split."""
    return join_broken_words(fold_printed_letters(text))
