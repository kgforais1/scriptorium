#!/usr/bin/env python3
# policy:file-size allow=700 reason=one module's test surface: the scorer, its running-head
# rules, and the report it feeds are one flow, and the helpers are shared by every case
"""Unit tests for scripts/ocr_calibration.py, the M2a Phase 4 threshold measurement.

No engine, network, or committed calibration manifest is needed. `ocr_page` and the
fetcher's manifest check are replaced by injected stand-ins, so the alignment rules, the
running-head decisions, the threshold choice, and the report are tested on fixtures that
fit in a temporary directory.

Run:
  python3 -m unittest tests.test_ocr_calibration -v
  # or: pytest tests/test_ocr_calibration.py -q
"""

from __future__ import annotations

import contextlib
import importlib.util
import io
import json
import os
import sys
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from types import ModuleType
from typing import Any, Dict, List, Optional, Tuple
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
    # dataclasses look the module up in sys.modules while the class is built.
    sys.modules[spec.name] = spike
    spec.loader.exec_module(spike)
    cal = sys.modules["ocr_calibration"]
    return spike, cal


spike, cal = _load_scripts()


def _word(text: str, conf: float = 1.0, line: int = 0):
    """Build one calibration `OcrWord`; its type lives in the loaded script."""
    return cal.OcrWord(text, conf, line)


def _fake_ocr_page(root: Path, payload: str, code: int = 0) -> Path:
    """Write an executable that prints ``payload``, standing in for ``ocr_page``."""
    script = root / "ocr-page-fake"
    script.write_text(
        "#!/usr/bin/env python3\n"
        "import sys\n"
        f"sys.stdout.write({payload!r})\n"
        f"raise SystemExit({code})\n",
        encoding="utf-8",
    )
    # The stub stands in for the ocr_page binary, so it has to carry the executable bit.
    # 0o500 is read and execute for the owner alone: 0o644 would strip the bit and break
    # the test, and nothing wider is needed because only this process runs the stub.
    os.chmod(script, 0o500)
    return script


def _dev_page(words: list[dict[str, object]]) -> str:
    """Serialize an `ocr_page` response with the words it holds."""
    return json.dumps({"width": 1000, "height": 1500, "words": words})


def _line(*words: tuple[str, float]) -> list[dict[str, object]]:
    """Render words as one `ocr_page` output line."""
    return [
        {"text": text, "conf": conf, "line": 0, "paragraph": 0, "bbox": [0, 0, 1, 1]}
        for text, conf in words
    ]


@contextlib.contextmanager
def _calibration(root: Path, reader: Any = None, validator: Optional[List[str]] = None):
    """Point the scorer at one temporary calibration root, with no live engines.

    ``reader`` stands in for `ocr_page` and ``validator`` for the fetcher's manifest check,
    so a page-sized fixture is scored without the committed manifest or a built binary.
    """
    with contextlib.ExitStack() as stack:
        stack.enter_context(mock.patch.object(cal, "CALIBRATION_ROOT", root))
        stack.enter_context(mock.patch.object(cal, "load_pages", return_value=([], [])))
        if reader is not None:
            stack.enter_context(mock.patch.object(cal, "_ocr_page_runner", return_value=reader))
        if validator is not None:
            stack.enter_context(mock.patch.object(cal, "validate_manifest", return_value=validator))
        yield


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
        command = cal.calibration_rebuild_command(Path("/tmp/a b/manifest.json"))
        self.assertIn("'/tmp/a b/manifest.json'", command)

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


class CalibrationRun(unittest.TestCase):
    """The calibration scorer's manifest handling, reporting, and CLI dispatch."""

    @staticmethod
    def _manifest(
        root: Path,
        words: str,
        conf: float,
        body: str = "the cat sat",
        header: str = "CHAPTER ONE",
        footer: str = "1",
    ) -> Path:
        """Write a one-page manifest with its pinned files under ``root``."""
        import hashlib

        root.mkdir(parents=True, exist_ok=True)
        (root / "scan-1.img").write_bytes(b"image-bytes")
        (root / "scan-1.body.txt").write_text(body + "\n", encoding="utf-8")
        (root / "scan-1.header.txt").write_text(header + "\n", encoding="utf-8")
        (root / "scan-1.footer.txt").write_text(footer + "\n", encoding="utf-8")

        def sha(name: str) -> str:
            return hashlib.sha256((root / name).read_bytes()).hexdigest()

        manifest = {
            "schema": 1,
            "pages": [
                {
                    "book": "scan",
                    "page": 1,
                    "image_file": "scan-1.img",
                    "image_sha256": sha("scan-1.img"),
                    "body_text_file": "scan-1.body.txt",
                    "body_text_sha256": sha("scan-1.body.txt"),
                    "header_text_file": "scan-1.header.txt",
                    "header_text_sha256": sha("scan-1.header.txt"),
                    "footer_text_file": "scan-1.footer.txt",
                    "footer_text_sha256": sha("scan-1.footer.txt"),
                }
            ],
        }
        path = root / "manifest.json"
        path.write_text(json.dumps(manifest), encoding="utf-8")
        (root / "words.txt").write_text(words, encoding="utf-8")
        (root / "conf.txt").write_text(str(conf), encoding="utf-8")
        return path

    def _run(self, words: List[str], confs: List[float]) -> Dict[str, Any]:
        """Score a one-page calibration set whose OCR output is one line."""
        return self._run_entries([(word, conf, 0) for word, conf in zip(words, confs)])

    def _run_entries(
        self,
        entries: List[Tuple[str, float, int]],
        marks: Optional[List[str]] = None,
        **sections: str,
    ) -> Dict[str, Any]:
        """Score a one-page calibration set with known OCR lines and reference text."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = self._manifest(
                root, " ".join(word for word, _, _ in entries), 0.9, **sections
            )
            if marks is not None:
                payload = json.loads(manifest.read_text(encoding="utf-8"))
                payload["pages"][0]["running_head_lines"] = marks
                manifest.write_text(json.dumps(payload), encoding="utf-8")
            reader = lambda image: [  # noqa: E731
                _word(word, conf, line) for word, conf, line in entries
            ]
            with _calibration(root, reader):
                result = cal.score_calibration(manifest, validator=lambda manifest: [])
        return result

    def test_score_calibration_reports_the_chosen_threshold_and_books(self) -> None:
        """The chosen cut catches every error without flagging anything right."""
        result = self._run(["the", "cot", "sat"], [0.9, 0.2, 0.9])
        self.assertEqual(result["threshold"], 0.9)
        overall = result["calibration"]["overall"]
        self.assertEqual(overall["tp"], 1)
        self.assertEqual(overall["fn"], 0)
        self.assertEqual(overall["fp"], 0)
        self.assertEqual(overall["total_errors"], 1)
        self.assertEqual(overall["ocr_words"], 3)
        self.assertEqual(overall["catch_rate"], 1.0)
        self.assertEqual(result["calibration"]["books"][0]["book"], "scan")
        self.assertEqual(len(result["table"]), 21)
        self.assertIn("Chosen threshold", cal.format_calibration_report(result))

    def test_score_calibration_with_no_spike_pages_reports_na_not_zero(self) -> None:
        """An empty spike set reports N/A rather than claiming a 0% catch rate."""
        result = self._run(["the", "cot", "sat"], [0.9, 0.2, 0.9])
        self.assertEqual(result["spike"]["books"], [])
        self.assertIsNone(result["spike"]["overall"]["catch_rate"])
        self.assertIsNone(result["spike"]["overall"]["flagged_rate"])
        self.assertIn("N/A", cal.format_calibration_report(result))

    def test_running_head_text_is_not_scored_as_a_body_error(self) -> None:
        """A footer page number on its own OCR line is furniture, not a body omission."""
        overall = self._run_entries(
            [("the", 0.9, 0), ("cat", 0.9, 0), ("sat", 0.9, 0), ("1", 0.9, 1)]
        )["calibration"]["overall"]
        self.assertEqual(overall["total_errors"], 0)
        self.assertEqual(overall["tp"], 0)
        self.assertEqual(overall["fp"], 0)
        self.assertEqual(overall["ocr_words"], 3)

    def test_removed_running_head_lines_are_listed(self) -> None:
        """Every line removed as furniture is listed, in the JSON and on stdout."""
        result = self._run_entries(
            [("the", 0.9, 0), ("cat", 0.9, 0), ("sat", 0.9, 0), ("1", 0.9, 1)]
        )
        self.assertEqual(result["removed_lines"], ["1"])
        self.assertEqual(result["review_lines"], [])
        report = cal.format_calibration_report(result)
        self.assertIn("Removed running-head lines", report)
        self.assertIn("\n  1\n", report)

    def test_a_marked_line_is_removed_before_alignment(self) -> None:
        """A reviewer mark takes a line out of the body, so it is not scored as an error."""
        result = self._run_entries(
            [("THE BOOK", 0.9, 0), ("the", 0.9, 1), ("cat", 0.9, 1), ("sat", 0.9, 1)],
            marks=["THE BOOK"],
        )
        # Without the mark the furniture is wrong OCR words above the cutoff, so they count as
        # false positives; removed, only the three body words remain.
        overall = result["calibration"]["overall"]
        self.assertEqual((overall["fp"], overall["ocr_words"]), (0, 3))
        self.assertEqual(result["marked_lines"], ["THE BOOK"])
        self.assertEqual(result["stale_marks"], [])
        self.assertIn("Reviewer-approved removals", cal.format_calibration_report(result))

    def test_a_stale_mark_is_reported_by_the_scorer(self) -> None:
        """A mark naming a line the page no longer has is surfaced in the run."""
        result = self._run_entries(
            [("the", 0.9, 0), ("cat", 0.9, 0), ("sat", 0.9, 0)], marks=["GONE"]
        )
        self.assertEqual(result["marked_lines"], [])
        self.assertEqual(result["stale_marks"], ["GONE"])
        self.assertIn("Reviewer marks that matched no line", cal.format_calibration_report(result))

    def test_the_report_links_each_removal_to_its_page(self) -> None:
        """A durable report must say which page lost a line, not only how many were lost."""
        result = self._run_entries(
            [("the", 0.9, 0), ("cat", 0.9, 0), ("sat", 0.9, 0), ("1", 0.9, 1)]
        )
        self.assertEqual(
            result["audit"],
            [
                {
                    "book": "scan",
                    "page": 1,
                    "removed": ["1"],
                    "review": [],
                    "marked": [],
                    "stale_marks": [],
                }
            ],
        )

    def test_a_mark_and_a_stale_mark_reach_the_same_page_record(self) -> None:
        """An approved removal and a dead mark are both traceable to their page."""
        result = self._run_entries(
            [("THE BOOK", 0.9, 0), ("the", 0.9, 1), ("cat", 0.9, 1), ("sat", 0.9, 1)],
            marks=["THE BOOK", "GONE"],
        )
        record = result["audit"][0]
        self.assertEqual((record["book"], record["page"]), ("scan", 1))
        self.assertEqual(record["marked"], ["THE BOOK"])
        self.assertEqual(record["stale_marks"], ["GONE"])

    def test_ambiguous_edge_lines_are_listed_for_review(self) -> None:
        """A candidate kept as ambiguous is listed rather than dropped silently."""
        result = self._run_entries(
            [("the", 0.9, 0), ("cat", 0.9, 1), ("sat", 0.9, 1)], header="the"
        )
        self.assertEqual(result["review_lines"], ["the"])
        self.assertEqual(result["removed_lines"], [])
        report = cal.format_calibration_report(result)
        self.assertIn("Ambiguous edge lines kept for review", report)

    def test_report_says_when_no_lines_were_removed(self) -> None:
        """A set with no furniture says so, rather than printing an empty section."""
        report = cal.format_calibration_report(self._run(["the", "cot", "sat"], [0.9, 0.2, 0.9]))
        self.assertIn("  (none)", report)

    def test_format_calibration_report_shows_the_zero_five_table_columns(self) -> None:
        """The printed table carries the seven contract columns."""
        head = cal.format_calibration_report(
            self._run(["the", "cot", "sat"], [0.9, 0.2, 0.9])
        ).splitlines()[0]
        for column in (
            "threshold",
            "wrong flagged",
            "errors missed",
            "right flagged",
            "F2",
            "catch rate",
            "flagged rate",
        ):
            self.assertIn(column, head)

    def test_missing_manifest_prints_the_rebuild_command(self) -> None:
        """A missing manifest prints the fetcher rebuild command and exits 2."""
        with tempfile.TemporaryDirectory() as tmp:
            manifest = Path(tmp) / "manifest.json"
            out, err = io.StringIO(), io.StringIO()
            with redirect_stdout(out), redirect_stderr(err):
                with self.assertRaises(SystemExit) as stop:
                    spike.main(["--calibration", str(manifest)])
            self.assertEqual(stop.exception.code, 2)
            self.assertEqual(
                out.getvalue(),
                "python3 scripts/fetch_calibration_set.py --manifest "
                f"{manifest} --images tmp/ocr-calibration --texts tmp/ocr-calibration\n",
            )

    def test_missing_pinned_image_prints_the_rebuild_command(self) -> None:
        """A pinned image that is absent stops with the same rebuild command."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = self._manifest(root, "the cat sat", 0.9)
            (root / "scan-1.img").unlink()
            out, err = io.StringIO(), io.StringIO()
            with redirect_stdout(out), redirect_stderr(err):
                with _calibration(root, lambda _: [], validator=[]):
                    with self.assertRaises(SystemExit) as stop:
                        spike.main(["--calibration", str(manifest), "--ocr-page", "/bin/true"])
            self.assertEqual(stop.exception.code, 2)
            self.assertIn(
                "python3 scripts/fetch_calibration_set.py --manifest "
                f"{manifest} --images tmp/ocr-calibration --texts tmp/ocr-calibration\n",
                out.getvalue(),
            )

    def test_score_calibration_reads_words_through_ocr_page(self) -> None:
        """Pinned images are read through `ocr_page`, and empty or -1 rows are dropped."""
        payload = _dev_page(
            _line(("the", 0.9), ("", 0.4), ("cat", 0.95), ("sat", 0.8)) + _line(("dropped", -1.0))
        )
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = self._manifest(root, "the cat sat", 0.9)
            script = _fake_ocr_page(root, payload)
            with _calibration(root):
                result = cal.score_calibration(
                    manifest, ocr_page=script, validator=lambda manifest: []
                )
        overall = result["calibration"]["overall"]
        self.assertEqual(overall["ocr_words"], 3)
        self.assertEqual(overall["total_errors"], 0)

    def test_score_calibration_reports_ocr_page_failures(self) -> None:
        """A non-zero exit from `ocr_page` is an error, never a silently empty page."""
        payload = _dev_page(_line(("the", 0.9)))
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = self._manifest(root, "the cat sat", 0.9)
            script = _fake_ocr_page(root, payload, 3)
            with _calibration(root):
                with self.assertRaisesRegex(spike.BookScoreError, "ocr_page failed"):
                    cal.score_calibration(manifest, ocr_page=script, validator=lambda manifest: [])

    def test_score_calibration_rejects_unreadable_ocr_page_output(self) -> None:
        """Output that is not the expected JSON is an error, not a page with no words."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = self._manifest(root, "the cat sat", 0.9)
            script = _fake_ocr_page(root, "not json")
            with _calibration(root):
                with self.assertRaisesRegex(spike.BookScoreError, "not JSON"):
                    cal.score_calibration(manifest, ocr_page=script, validator=lambda manifest: [])

    def test_missing_ocr_page_binary_is_a_clear_error(self) -> None:
        """Naming an `ocr_page` that does not exist stops before the first page."""
        with tempfile.TemporaryDirectory() as tmp:
            manifest = self._manifest(Path(tmp), "the cat sat", 0.9)
            with self.assertRaisesRegex(spike.BookScoreError, "ocr_page binary is missing"):
                cal.score_calibration(
                    manifest, ocr_page=Path(tmp) / "absent", validator=lambda manifest: []
                )

    def test_hash_mismatch_is_refused(self) -> None:
        """Pinned bytes that do not match their SHA-256 are never scored."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = self._manifest(root, "the cat sat", 0.9)
            (root / "scan-1.body.txt").write_text("a different body\n", encoding="utf-8")
            with _calibration(root, lambda _: []):
                with self.assertRaisesRegex(spike.BookScoreError, "SHA-256"):
                    cal.score_calibration(manifest, validator=lambda manifest: [])


if __name__ == "__main__":
    unittest.main()
