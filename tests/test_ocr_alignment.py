#!/usr/bin/env python3
"""Unit tests for the calibration scorer's alignment, running-head, and threshold rules.

No engine, network, or committed manifest is needed: the rules run on words built in the test.
"""

from __future__ import annotations

import importlib.util
import os
import sys
import tempfile
import unittest
from pathlib import Path
from types import ModuleType
from typing import Any, Tuple
from unittest import mock

ROOT = Path(__file__).resolve().parents[1]


def _load_scripts() -> Tuple[ModuleType, Any]:
    """Load ocr_spike and the calibration module it imports, by their runtime names."""
    scripts = str(ROOT / "scripts")
    if scripts not in sys.path:
        sys.path.insert(0, scripts)
    spec = importlib.util.spec_from_file_location("ocr_spike", ROOT / "scripts" / "ocr_spike.py")
    assert spec is not None
    assert spec.loader is not None
    spike = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = spike
    spec.loader.exec_module(spike)
    return spike, sys.modules["ocr_calibration"]


spike, cal = _load_scripts()


def _word(text: str, conf: float = 1.0, line: int = 0):
    """Build one calibration `OcrWord`; its type lives in the loaded script."""
    return cal.OcrWord(text, conf, line)


class CalibrationCore(unittest.TestCase):
    """Alignment, running-head removal, thresholds, F2, and intervals."""

    def test_align_words_counts_equal_reference_as_right(self) -> None:
        """Words the alignment matches are wrong-free and cost no omissions."""
        wrong, omissions = cal.align_words(["a", "b", "c"], [_word("a"), _word("b"), _word("c")])
        self.assertEqual((wrong, omissions), ([], 0))

    def test_align_words_counts_replace_block_leftovers(self) -> None:
        """An equal-length replace block pairs every word, so nothing is omitted."""
        wrong, omissions = cal.align_words(
            ["a", "x", "y", "z"], [_word("a"), _word("b"), _word("c"), _word("d")]
        )
        self.assertEqual([word.text for word in wrong], ["b", "c", "d"])
        self.assertEqual(omissions, 0)

    def test_align_words_counts_unequal_replace_leftovers_as_omissions(self) -> None:
        """A shorter OCR block leaves the extra reference words as omissions."""
        wrong, omissions = cal.align_words(["a", "x", "y"], [_word("a"), _word("b")])
        self.assertEqual([word.text for word in wrong], ["b"])
        self.assertEqual(omissions, 1)

    def test_align_words_counts_insertions_as_wrong(self) -> None:
        """An insert block is OCR-only words, all of them wrong."""
        wrong, omissions = cal.align_words(["a", "b"], [_word("a"), _word("x"), _word("b")])
        self.assertEqual([word.text for word in wrong], ["x"])
        self.assertEqual(omissions, 0)

    def test_align_words_counts_deletions_as_omissions(self) -> None:
        """A delete block is reference-only words, all of them omissions."""
        wrong, omissions = cal.align_words(["a", "x", "b"], [_word("a"), _word("b")])
        self.assertEqual(wrong, [])
        self.assertEqual(omissions, 1)

    def test_a_word_split_at_a_line_end_is_one_word_again(self) -> None:
        """`wonder-` at one line and `ful` at the next is the word the page prints."""
        words = cal.fold_ocr_words([[_word("wonder-", 0.9, 0)], [_word("ful", 0.6, 1)]])
        self.assertEqual([word.text for word in words], ["wonderful"])

    def test_a_joined_word_keeps_the_lower_confidence(self) -> None:
        """A joined word is only as trustworthy as its weakest half."""
        words = cal.fold_ocr_words([[_word("wonder-", 0.9, 0)], [_word("ful", 0.6, 1)]])
        self.assertEqual(words[0].conf, 0.6)

    def test_a_hyphen_inside_a_line_is_punctuation(self) -> None:
        """Only a hyphen at a line ending continues a word; the page's own hyphen stays."""
        words = cal.fold_ocr_words([[_word("well-", 0.9, 0), _word("known", 0.9, 0)]])
        self.assertEqual([word.text for word in words], ["well-", "known"])

    def test_the_ocr_side_folds_printed_letters_too(self) -> None:
        """The reference folds a long s and a ligature, so the OCR side has to as well."""
        ligature = chr(0xFB01)
        long_s = chr(0x17F)
        self.assertEqual(
            [word.text for word in cal.fold_ocr_words([[_word(ligature + "nd", 1.0, 0)]])],
            ["find"],
        )
        self.assertEqual(
            [word.text for word in cal.fold_ocr_words([[_word("lo" + long_s + "t", 1.0, 0)]])],
            ["lost"],
        )

    def test_a_removed_running_head_does_not_join_the_body_to_it(self) -> None:
        """Furniture is removed before folding, so a head's hyphen cannot glue onto the body."""
        lines = [
            [_word("CHAPTER-", 0.9, 0)],
            [_word("Con-", 0.9, 1)],
            [_word("tents", 0.9, 2)],
        ]
        kept, removed, _review = cal.remove_running_heads(lines, "CHAPTER-", "1", "start end")
        self.assertEqual(removed, ["CHAPTER-"])
        # If folding ran first the head would swallow the body's first word, giving
        # `CHAPTERContents`; removing first leaves only the body's own break to rejoin.
        self.assertEqual([word.text for word in cal.fold_ocr_words(kept)], ["Contents"])

    def test_a_bare_hyphen_does_not_glue_two_words(self) -> None:
        """A `-` alone on a line has no stem to attach, so it must not join the next word."""
        words = cal.fold_ocr_words(
            [[_word("wonder", 0.9, 0), _word("-", 0.9, 0)], [_word("ful", 0.9, 1)]]
        )
        self.assertEqual([word.text for word in words], ["wonder", "-", "ful"])

    def test_a_split_word_is_not_an_error_against_the_reference(self) -> None:
        """The bug this fixes: correct OCR counted as two wrong words."""
        words = cal.fold_ocr_words([[_word("wonder-", 0.9, 0)], [_word("ful", 0.9, 1)]])
        wrong, omissions = cal.align_words(["wonderful"], words)
        self.assertEqual((wrong, omissions), ([], 0))

    def test_ocr_lines_group_by_reported_line(self) -> None:
        """Words keep the line the engine reported, in ascending order."""
        words = [_word("b", line=1), _word("a", line=0), _word("c", line=1)]
        self.assertEqual(
            [[word.text for word in line] for line in cal.ocr_lines(words)], [["a"], ["b", "c"]]
        )

    def test_remove_running_heads_removes_unambiguous_edges(self) -> None:
        """A header and footer candidate that match only their own section are removed."""
        lines = [
            [_word("TITLE")],
            [_word("body"), _word("words")],
            [_word("72")],
        ]
        kept, removed, review = cal.remove_running_heads(lines, "TITLE", "PAGE 72", "body words")
        self.assertEqual([[word.text for word in line] for line in kept], [["body", "words"]])
        self.assertEqual(removed, ["TITLE", "72"])
        self.assertEqual(review, [])

    def test_remove_running_heads_reviews_an_ambiguous_candidate(self) -> None:
        """A candidate that also matches the body's own edge is kept and listed."""
        lines = [[_word("chapter")], [_word("body")]]
        kept, removed, review = cal.remove_running_heads(lines, "chapter", "end", "chapter body")
        self.assertEqual([[word.text for word in line] for line in kept], [["chapter"], ["body"]])
        self.assertEqual(removed, [])
        self.assertEqual(review, ["chapter"])

    def test_remove_running_heads_keeps_a_number_outside_the_page_number(self) -> None:
        """A number is only furniture when it is the header or footer's own page number."""
        lines = [[_word("12")], [_word("body")]]
        kept, removed, review = cal.remove_running_heads(lines, "PAGE 72", "end", "body start")
        self.assertEqual([[word.text for word in line] for line in kept], [["12"], ["body"]])
        self.assertEqual(removed, [])
        self.assertEqual(review, [])

    def test_remove_running_heads_removes_the_page_number_from_a_bound_section(self) -> None:
        """The page number is a token inside the section, not the whole section."""
        kept, removed, review = cal.remove_running_heads(
            [[_word("72")], [_word("body")]], "PAGE 72", "end", "body start"
        )
        self.assertEqual([[word.text for word in line] for line in kept], [["body"]])
        self.assertEqual(removed, ["72"])
        self.assertEqual(review, [])

    def test_a_number_is_not_removed_by_a_longer_section_number(self) -> None:
        """`123` must not stand in for a header that says `1234`, or body text is deleted."""
        kept, removed, review = cal.remove_running_heads(
            [[_word("123")], [_word("body")]], "1234", "end", "body start"
        )
        self.assertEqual([[word.text for word in line] for line in kept], [["123"], ["body"]])
        self.assertEqual(removed, [])
        self.assertEqual(review, [])

    def test_a_hyphen_after_punctuation_does_not_join(self) -> None:
        """A price mark ending a line is punctuation, so the next line is a separate word."""
        words = cal.fold_ocr_words([[_word("1/-", 0.9, 0)], [_word("The", 0.9, 1)]])
        self.assertEqual([word.text for word in words], ["1/-", "The"])

    def test_a_joined_word_keeps_the_line_of_its_last_part(self) -> None:
        """A hyphen mid-line does not continue onto a word sitting on the same line."""
        words = cal.fold_ocr_words(
            [[_word("a-", 0.9, 0)], [_word("b-", 0.9, 1), _word("c", 0.9, 1)]]
        )
        self.assertEqual([(word.text, word.line) for word in words], [("ab-", 1), ("c", 1)])

    def test_repeated_words_still_align(self) -> None:
        """autojunk would drop `the` from a long page's match and invent hundreds of errors."""
        reference = ["the"] * 150 + ["alpha"] + ["the"] * 150
        words = [cal.OcrWord("the", 0.9, 0)] * 150
        words += [cal.OcrWord("beta", 0.9, 1)]
        words += [cal.OcrWord("the", 0.9, 2)] * 150
        wrong, omissions = cal.align_words(reference, words)
        self.assertEqual(([word.text for word in wrong], omissions), (["beta"], 0))

    def test_the_recovery_command_quotes_the_manifest_path(self) -> None:
        """A path with a space must reach the fetcher as one argument."""
        with tempfile.TemporaryDirectory() as tmp:
            manifest = Path(tmp) / "a book" / "manifest.json"
            command = cal.calibration_rebuild_command(manifest)
        self.assertIn(f"'{manifest}'", command)

    def test_a_relative_ocr_page_path_is_resolved(self) -> None:
        """The reader runs with the repository as its cwd, so `./ocr_page` must be made absolute."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            binary = root / "ocr_page"
            binary.write_text("#!/bin/sh\nexit 0\n", encoding="utf-8")
            binary.chmod(0o500)
            previous = Path.cwd()
            os.chdir(root)
            try:
                with mock.patch.object(cal, "_ocr_page_words", return_value=[]) as words:
                    cal._ocr_page_runner(Path("./ocr_page"))(Path("image.png"))
            finally:
                os.chdir(previous)
            self.assertEqual(words.call_args.args[0], [str(binary.resolve())])

    def test_a_page_number_the_body_also_starts_with_is_left_for_review(self) -> None:
        """A number that is also the body's own first word could be body text, so it stays."""
        kept, removed, review = cal.remove_running_heads(
            [[_word("12")], [_word("12"), _word("the"), _word("rest")]], "12", "end", "12 the rest"
        )
        self.assertEqual(len(kept), 2)
        self.assertEqual(removed, [])
        self.assertEqual(review, ["12"])

    def test_a_punctuated_page_number_is_still_the_page_number(self) -> None:
        """A header prints `IV.` or `[235]`, so surrounding punctuation is not part of it."""
        for header, candidate in (("IV.", "IV"), ("[235]", "235"), ("12.", "12")):
            kept, removed, _review = cal.remove_running_heads(
                [[_word(candidate)], [_word("body")]], header, "end", "body start"
            )
            self.assertEqual(len(kept), 1, header)
            self.assertEqual(removed, [candidate], header)

    def test_a_roman_shaped_word_is_not_a_page_number(self) -> None:
        """`mix` and `did` are valid roman numerals as well as words, so shape decides nothing."""
        for word in ("mix", "did"):
            kept, removed, _review = cal.remove_running_heads(
                [[_word(word)], [_word("body")]], "CHAPTER ONE", "end", "mix did body"
            )
            self.assertEqual([[w.text for w in line] for line in kept], [[word], ["body"]], word)
            self.assertEqual(removed, [], word)

    def test_reviewer_marks_remove_a_line_and_list_it(self) -> None:
        """A line a reviewer approved for removal is removed and named in the result."""
        kept, removed, stale = cal.apply_reviewer_marks(
            [[_word("THE BOOK")], [_word("body")]], ["THE BOOK"]
        )
        self.assertEqual([[word.text for word in line] for line in kept], [["body"]])
        self.assertEqual(removed, ["THE BOOK"])
        self.assertEqual(stale, [])

    def test_a_stale_reviewer_mark_is_reported(self) -> None:
        """A mark that matches no line is named, not ignored: the page moved under it."""
        kept, removed, stale = cal.apply_reviewer_marks([[_word("body")]], ["GONE"])
        self.assertEqual(len(kept), 1)
        self.assertEqual(removed, [])
        self.assertEqual(stale, ["GONE"])

    def test_remove_running_hands_off_an_empty_page(self) -> None:
        """An empty page removes nothing rather than raising."""
        self.assertEqual(cal.remove_running_heads([], "h", "f", "b"), ([], [], []))

    def test_candidate_thresholds_include_one_above_the_highest(self) -> None:
        """Every distinct confidence is tried, plus the one cut that flags nothing."""
        thresholds = cal.candidate_thresholds([0.2, 0.1, 0.2])
        self.assertEqual(thresholds[:2], [0.1, 0.2])
        self.assertGreater(thresholds[-1], thresholds[-2])
        self.assertEqual(cal.candidate_thresholds([]), [])

    def test_score_confidences_flags_only_strictly_below_the_threshold(self) -> None:
        """A confidence equal to the threshold is never flagged."""
        result = cal.score_confidences([0.2, 0.5], [0.5, 0.9], 2, 0.5)
        self.assertEqual(result["tp"], 1)
        self.assertEqual(result["fn"], 1)
        self.assertEqual(result["fp"], 0)

    def test_score_confidences_omissions_are_errors_no_threshold_catches(self) -> None:
        """An omission stays an FN, so it never becomes a false positive."""
        result = cal.score_confidences([0.1], [0.1], 3, 0.5)
        self.assertEqual(result["tp"], 1)
        self.assertEqual(result["fn"], 2)
        self.assertEqual(result["fp"], 1)

    def test_zero_denominators_report_none_not_zero(self) -> None:
        """No errors and no OCR words are not a 0% or 100% score."""
        result = cal.score_confidences([], [], 0, 0.5)
        self.assertIsNone(result["catch_rate"])
        self.assertIsNone(result["flagged_rate"])
        self.assertIsNone(cal.wilson_interval(0, 0))
        self.assertIsNone(cal.share_rate(0, 0))

    def test_share_rate_counts_a_real_share(self) -> None:
        """A non-zero denominator is a plain share."""
        self.assertEqual(cal.share_rate(1, 4), 0.25)

    def test_f2_score_and_zero_denominator(self) -> None:
        """F2 weights recall twice as hard as precision, and a zero denominator is zero."""
        self.assertEqual(cal.f2_score(1, 0, 0), 1.0)
        self.assertEqual(cal.f2_score(0, 0, 0), 0.0)
        self.assertAlmostEqual(cal.f2_score(2, 1, 1), 10 / 15)

    def test_choose_threshold_breaks_f2_ties_to_the_lowest(self) -> None:
        """Two cuts with the same F2 pick the lower one."""
        rows = [
            {"threshold": 0.5, "f2": 0.5},
            {"threshold": 0.2, "f2": 0.5},
            {"threshold": 0.8, "f2": 0.9},
        ]
        self.assertEqual(cal.choose_threshold(rows)["threshold"], 0.8)
        self.assertEqual(cal.choose_threshold(rows[:2])["threshold"], 0.2)
        self.assertIsNone(cal.choose_threshold([]))

    def test_reading_thresholds_step_by_zero_point_zero_five(self) -> None:
        """The printed table reads in 0.05 steps from 0 to 1."""
        thresholds = cal.reading_thresholds()
        self.assertEqual(thresholds[0], 0.0)
        self.assertEqual(thresholds[-1], 1.0)
        self.assertEqual(len(thresholds), 21)
        self.assertAlmostEqual(thresholds[1] - thresholds[0], 0.05)

    def test_wilson_interval_bounds_and_zero_total(self) -> None:
        """The interval of a perfect run is narrower than a half-and-half one."""
        self.assertIsNone(cal.wilson_interval(0, 0))
        low, high = cal.wilson_interval(1, 1)
        self.assertLess(low, 0.9)
        self.assertLessEqual(high, 1.0)
        narrow = cal.wilson_interval(5, 10)
        self.assertLess(narrow[0], 0.5)
        self.assertGreater(narrow[1], 0.5)


if __name__ == "__main__":
    unittest.main()
