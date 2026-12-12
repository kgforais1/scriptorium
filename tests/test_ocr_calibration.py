#!/usr/bin/env python3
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

    def test_cli_reports_spike_pages_at_the_calibration_cutoff(self) -> None:
        """The spike set uses the learned cutoff and counts an omission as a miss."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = self._manifest(root, "the cot sat", 0.9)
            report = root / "report.json"
            truth = root / "truth"
            truth.mkdir()
            (truth / "spike-book-0001.txt").write_text("the cat slept", encoding="utf-8")
            images = root / "images"
            spike_image = images / "spike-book" / "jpg" / "0001.jpg"
            spike_image.parent.mkdir(parents=True)
            spike_image.touch()

            words_by_image = {
                root / "scan-1.img": [_word("the", 0.9), _word("cot", 0.2), _word("sat", 0.9)],
                spike_image: [_word("the", 0.1), _word("cot", 0.9)],
            }
            reader = mock.Mock(side_effect=words_by_image.__getitem__)
            load_pages = cal.load_pages
            out = io.StringIO()
            with (
                _calibration(root, reader, validator=[]),
                mock.patch.object(cal, "load_pages", load_pages),
                mock.patch.object(cal, "DEFAULT_TRUTH", truth),
                mock.patch.object(cal, "DEFAULT_CORPUS", images),
                redirect_stdout(out),
            ):
                spike.main(
                    [
                        "--calibration", str(manifest),
                        "--json", str(report),
                        "--truth", str(root / "unused-truth"),
                        "--corpus", str(root / "unused-images"),
                    ]
                )

            self.assertEqual(
                reader.call_args_list, [mock.call(root / "scan-1.img"), mock.call(spike_image)]
            )
            result = json.loads(report.read_text(encoding="utf-8"))
            self.assertEqual(result["threshold"], 0.9)
            row = result["spike"]["overall"]
            self.assertEqual((row["tp"], row["fn"], row["fp"]), (0, 2, 1))
            self.assertEqual((row["catch_rate"], row["flagged_rate"]), (0.0, 0.5))
            self.assertEqual(result["spike"]["books"][0]["book"], "spike-book")
            self.assertIn("Chosen threshold: 0.9000", out.getvalue())

    def test_missing_spike_image_is_reported_before_any_spike_ocr(self) -> None:
        """A partial spike inventory must not yield a comparison report."""
        reader = mock.Mock()
        with mock.patch.object(cal, "load_pages", return_value=([], [Path("missing.jpg")])):
            with self.assertRaisesRegex(spike.BookScoreError, r"1 spike page image\(s\) missing"):
                cal.score_spike_pages(reader, 0.9)
        reader.assert_not_called()

    def test_empty_ocr_set_cannot_choose_a_cutoff(self) -> None:
        """With only omissions there are no observed confidences to compare."""
        with self.assertRaisesRegex(spike.BookScoreError, "produced no OCR words"):
            self._run([], [])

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

    def test_score_calibration_rejects_malformed_ocr_words(self) -> None:
        """Invalid confidence or line values must fail with the affected image named."""
        for field in ("conf", "line"):
            with self.subTest(field=field), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                manifest = self._manifest(root, "the cat sat", 0.9)
                words = _line(("the", 0.9), ("cat", 0.9), ("sat", 0.9))
                words[-1][field] = "invalid"
                script = _fake_ocr_page(root, _dev_page(words))
                with _calibration(root):
                    with self.assertRaisesRegex(
                        spike.BookScoreError, r"scan-1\.img has a malformed word"
                    ):
                        cal.score_calibration(manifest, ocr_page=script, validator=lambda _: [])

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
