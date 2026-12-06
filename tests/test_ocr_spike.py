#!/usr/bin/env python3
"""
Unit tests for scripts/ocr_spike.py, the M2a Phase 1 engine comparison.

Real engines are never run. Recognizers are plain functions, so scoring, page loading,
the table, and main() are tested with fakes and temporary directories.

Run:
  python3 -m unittest tests.test_ocr_spike -v
  # or: pytest tests/test_ocr_spike.py -q
"""

from __future__ import annotations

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
from unittest import mock

ROOT = Path(__file__).resolve().parents[1]


def _load_module() -> ModuleType:
    """Load the script as a module for direct calls."""
    path = ROOT / "scripts" / "ocr_spike.py"
    spec = importlib.util.spec_from_file_location("ocr_spike", path)
    assert spec is not None
    assert spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    # dataclasses look the module up in sys.modules while the class is built.
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


spike = _load_module()


def _outside_report_path(name: str) -> Path:
    """A path outside the checkout and temp roots, for report rejection tests."""
    cwd = Path.cwd()
    return Path(cwd.anchor) / f"{cwd.name or 'scriptorium'}-{name}"


def _corpus(root: Path, pages: dict[str, str], with_images: bool = True) -> tuple[Path, Path]:
    """Write truth files (and, optionally, empty page images) under ``root``."""
    truth = root / "truth"
    corpus = root / "corpus"
    truth.mkdir()
    for key, text in pages.items():
        (truth / f"{key}.txt").write_text(text, encoding="utf-8")
        if with_images:
            book, _, num = key.rpartition("-")
            image = corpus / book / "jpg" / f"{num}.jpg"
            image.parent.mkdir(parents=True, exist_ok=True)
            image.write_bytes(b"")
    return truth, corpus


class TextMetrics(unittest.TestCase):
    """Normalisation, edit distance, and error ratios."""

    def test_normalize_collapses_whitespace(self) -> None:
        """Normalize collapses whitespace."""
        self.assertEqual(spike.normalize("  a\n\nb \t c  "), "a b c")

    def test_edit_distance(self) -> None:
        """Edit distance."""
        self.assertEqual(spike.edit_distance("kitten", "sitting"), 3)
        self.assertEqual(spike.edit_distance("", "abc"), 3)
        self.assertEqual(spike.edit_distance("abc", ""), 3)
        self.assertEqual(spike.edit_distance(["a", "b"], ["a", "b"]), 0)

    def test_ratio_handles_zero(self) -> None:
        """Ratio handles zero."""
        self.assertEqual(spike.ratio(1, 4), 0.25)
        self.assertEqual(spike.ratio(3, 0), 0.0)


class Scoring(unittest.TestCase):
    """Scoring an engine over a set of pages."""

    def _pages(self) -> list:
        """Return the pages this test uses."""
        return [
            spike.Page("book-0001", Path("a.jpg"), "the cat sat"),
            spike.Page("book-0002", Path("b.jpg"), ""),
        ]

    def test_perfect_engine(self) -> None:
        """Perfect engine."""

        def recognize(image: Path) -> str:
            """Return the fake engine's text for a page."""
            return "the  cat\nsat" if image.name == "a.jpg" else ""

        res = spike.score_engine("fake", recognize, self._pages(), ["book-0001"])
        self.assertEqual(res.cer, 0.0)
        self.assertEqual(res.wer, 0.0)
        self.assertEqual(res.plain_cer, 0.0)
        self.assertEqual(res.invented, 0)
        self.assertEqual(res.failures, 0)

    def test_errors_and_invented_text(self) -> None:
        """Errors and invented text."""

        def recognize(image: Path) -> str:
            """Return the fake engine's text for a page."""
            return "the bat sat" if image.name == "a.jpg" else "x y"

        res = spike.score_engine("fake", recognize, self._pages(), ["book-0001"])
        # The blank page's invented "x y" counts against the whole-set totals too.
        self.assertAlmostEqual(res.cer, (1 + 3) / 11)
        self.assertAlmostEqual(res.wer, (1 + 2) / 3)
        self.assertAlmostEqual(res.plain_cer, 1 / 11)
        self.assertEqual(res.invented, 2)

    def test_failure_counts_as_empty(self) -> None:
        """Failure counts as empty."""

        def recognize(image: Path) -> str:
            """Return the fake engine's text for a page."""
            raise RuntimeError("exit 1: boom")

        res = spike.score_engine("fake", recognize, self._pages(), [])
        self.assertEqual(res.failures, 2)
        self.assertEqual(res.cer, 1.0)
        self.assertIn("boom", res.pages[0]["error"])
        self.assertIn("2 page(s) failed", spike.format_table([res]))

    def test_no_plain_pages_is_unavailable(self) -> None:
        """No plain pages is unavailable."""
        res = spike.score_engine("fake", lambda image: "", self._pages(), [])
        self.assertIsNone(res.plain_cer)
        self.assertIn("n/a", spike.format_table([res]))

    def test_table_has_one_row_per_engine(self) -> None:
        """Table has one row per engine."""
        rows = spike.format_table([spike.EngineResult("one"), spike.EngineResult("two")])
        self.assertEqual(len(rows.splitlines()), 4)


class Loading(unittest.TestCase):
    """Pairing ground-truth files with page images."""

    def test_pairs_truth_with_images(self) -> None:
        """Pairs truth with images."""
        with tempfile.TemporaryDirectory() as tmp:
            truth, corpus = _corpus(Path(tmp), {"my-book-0007": "hi"})
            pages, missing = spike.load_pages(truth, corpus)
        self.assertEqual(missing, [])
        self.assertEqual(pages[0].key, "my-book-0007")
        self.assertEqual(pages[0].image.parts[-3:], ("my-book", "jpg", "0007.jpg"))

    def test_reports_missing_images(self) -> None:
        """Reports missing images."""
        with tempfile.TemporaryDirectory() as tmp:
            truth, corpus = _corpus(Path(tmp), {"book-0001": "hi"}, with_images=False)
            _, missing = spike.load_pages(truth, corpus)
        self.assertEqual(len(missing), 1)


class Engines(unittest.TestCase):
    """Building the Tesseract and ocrs recognizers."""

    def test_tesseract_needs_binary_and_data(self) -> None:
        """Tesseract needs binary and data."""
        with mock.patch.object(spike, "which_or_none", return_value=None):
            rec, reason = spike.make_tesseract(None, "/nowhere")
        self.assertIsNone(rec)
        self.assertIn("binary", reason)
        with mock.patch.object(spike, "which_or_none", return_value="/bin/tess"):
            rec, reason = spike.make_tesseract(None, "/nowhere")
        self.assertIsNone(rec)
        self.assertIn("traineddata", reason)

    def test_tesseract_command(self) -> None:
        """Tesseract command."""
        with tempfile.TemporaryDirectory() as tmp:
            (Path(tmp) / "eng.traineddata").write_bytes(b"")
            with mock.patch.object(spike, "which_or_none", return_value="/bin/tess"):
                rec, _ = spike.make_tesseract(None, tmp)
            assert rec is not None
            with mock.patch.object(spike, "run_engine", return_value="ok") as run:
                self.assertEqual(rec(Path("p.jpg")), "ok")
        cmd, env = run.call_args.args
        self.assertEqual(cmd[:3], ["/bin/tess", "p.jpg", "stdout"])
        self.assertEqual(cmd[cmd.index("--tessdata-dir") + 1], tmp)
        self.assertEqual(env["OMP_THREAD_LIMIT"], "1")

    def test_ocrs_needs_models(self) -> None:
        """Ocrs needs models."""
        with mock.patch.object(spike, "which_or_none", return_value="/bin/ocrs"):
            rec, reason = spike.make_ocrs(None, None, None)
        self.assertIsNone(rec)
        self.assertIn("models", reason)

    def test_ocrs_command(self) -> None:
        """Ocrs command."""
        with tempfile.TemporaryDirectory() as tmp:
            det, rec_model = Path(tmp) / "d.onnx", Path(tmp) / "r.onnx"
            det.write_bytes(b"")
            rec_model.write_bytes(b"")
            with mock.patch.object(spike, "which_or_none", return_value="/bin/ocrs"):
                rec, _ = spike.make_ocrs(None, str(det), str(rec_model))
            assert rec is not None
            with mock.patch.object(spike, "run_engine", return_value="ok") as run:
                rec(Path("p.jpg"))
        self.assertEqual(run.call_args.args[0][-1], "p.jpg")
        self.assertEqual(run.call_args.args[1]["RTEN_NUM_THREADS"], "1")

    def test_run_engine_raises_on_failure(self) -> None:
        """Run engine raises on failure."""
        with self.assertRaises(RuntimeError):
            spike.run_engine([sys.executable, "-c", "import sys; sys.exit(3)"], dict(os.environ))
        out = spike.run_engine([sys.executable, "-c", "print('hi')"], dict(os.environ))
        self.assertEqual(out.strip(), "hi")

    def test_engines_skip_batch_files(self) -> None:
        """A batch-file engine is skipped once at setup, not failed page by page."""
        with mock.patch.object(spike, "which_or_none", return_value=r"C:\tools\tesseract.CMD"):
            rec, reason = spike.make_tesseract(None, "unused")
            self.assertIsNone(rec)
            self.assertIn("batch file", reason)
            rec, reason = spike.make_ocrs(None, "d", "r")
            self.assertIsNone(rec)
            self.assertIn("batch file", reason)

    def test_run_engine_refuses_batch_files(self) -> None:
        """Run engine refuses batch files."""
        for name in ("engine.bat", "ENGINE.CMD"):
            with mock.patch.object(spike.subprocess, "run") as run:
                with self.assertRaises(RuntimeError):
                    spike.run_engine([name, "page.png"], {})
            run.assert_not_called()


class Inventory(unittest.TestCase):
    """Checking the committed ground-truth set is complete."""

    def _pages(self, keys: set[str]) -> list:
        """Return the pages this test uses."""
        return [spike.Page(k, Path(f"{k}.jpg"), "x") for k in sorted(keys)]

    def test_committed_set_is_complete(self) -> None:
        """Committed set is complete."""
        pages = self._pages(set(spike.EXPECTED_PAGES))
        self.assertEqual(spike.inventory_problems(pages, spike.DEFAULT_TRUTH, []), [])

    def test_default_dir_reports_missing_and_extra(self) -> None:
        """Default dir reports missing and extra."""
        keys = set(spike.EXPECTED_PAGES) - {"dulac-picture-book-0154"} | {"stray-0001"}
        problems = spike.inventory_problems(self._pages(keys), spike.DEFAULT_TRUTH, [])
        self.assertTrue(any("dulac-picture-book-0154" in p for p in problems))
        self.assertTrue(any("stray-0001" in p for p in problems))

    def test_custom_dir_skips_the_set_check(self) -> None:
        """Custom dir skips the set check."""
        pages = self._pages({"book-0001"})
        self.assertEqual(spike.inventory_problems(pages, Path("/elsewhere"), []), [])

    def test_unknown_plain_key(self) -> None:
        """Unknown plain key."""
        pages = self._pages({"book-0001"})
        problems = spike.inventory_problems(pages, Path("/elsewhere"), ["book-0002"])
        self.assertIn("book-0002", problems[0])

    def test_the_committed_files_match(self) -> None:
        """The committed files match."""
        pages, _ = spike.load_pages(spike.DEFAULT_TRUTH, Path("/no-corpus"))
        self.assertEqual({p.key for p in pages}, set(spike.EXPECTED_PAGES))


class Main(unittest.TestCase):
    """The command-line entry point."""

    def _run(self, argv: list[str]) -> tuple[str, str]:
        """Run main and capture its output."""
        out, err = io.StringIO(), io.StringIO()
        with redirect_stdout(out), redirect_stderr(err):
            spike.main(argv)
        return out.getvalue(), err.getvalue()

    def test_no_truth_files(self) -> None:
        """No truth files."""
        with tempfile.TemporaryDirectory() as tmp:
            out, _ = self._run(["--truth", tmp, "--corpus", tmp])
        self.assertIn("No ground-truth files", out)

    def test_empty_default_truth_exits(self) -> None:
        """An empty default ground-truth directory fails the inventory check."""
        with tempfile.TemporaryDirectory() as tmp:
            with mock.patch.object(spike, "DEFAULT_TRUTH", Path(tmp)):
                with self.assertRaises(SystemExit) as stop:
                    self._run(["--truth", tmp, "--corpus", tmp])
        self.assertEqual(stop.exception.code, 2)

    def test_missing_images_prints_notice(self) -> None:
        """Missing images prints notice."""
        with tempfile.TemporaryDirectory() as tmp:
            truth, corpus = _corpus(Path(tmp), {"book-0001": "hi"}, with_images=False)
            out, _ = self._run(
                ["--truth", str(truth), "--corpus", str(corpus), "--plain", "book-0001"]
            )
        self.assertIn("Rebuild them", out)

    def test_invalid_report_path_exits_two(self) -> None:
        """A refused report path is a clean scoring error, not a traceback."""
        with tempfile.TemporaryDirectory() as tmp:
            package, truth = _book_package(Path(tmp), "my-book", [{}], {0: "x"})
            _ocr_page(package, 0, 1, {"ocr": {"text": "x"}})
            outside = _outside_report_path("not-allowed.json")
            with self.assertRaises(SystemExit) as stop:
                self._run(
                    ["--score-book", str(package), "--truth", str(truth), "--json", str(outside)]
                )
            self.assertEqual(stop.exception.code, 2)
            self.assertFalse(outside.exists())

    def test_report_write_error_exits_two(self) -> None:
        """A missing report directory is reported on stderr with exit status 2."""
        with tempfile.TemporaryDirectory() as tmp:
            package, truth = _book_package(Path(tmp), "my-book", [{}], {0: "x"})
            _ocr_page(package, 0, 1, {"ocr": {"text": "x"}})
            report = Path(tmp) / "missing" / "report.json"
            err = io.StringIO()
            with redirect_stdout(io.StringIO()), redirect_stderr(err):
                with self.assertRaises(SystemExit) as stop:
                    spike.main(
                        ["--score-book", str(package), "--truth", str(truth), "--json", str(report)]
                    )
            self.assertEqual(stop.exception.code, 2)
            self.assertIn(str(report.parent), err.getvalue())

    def test_score_book_book_override_from_cli(self) -> None:
        """The --book override flows through main, not just score_book."""
        with tempfile.TemporaryDirectory() as tmp:
            package, truth = _book_package(
                Path(tmp), "package-name", [{}], {0: "x"}, truth_name="fixture-book"
            )
            _ocr_page(package, 0, 1, {"ocr": {"text": "x"}})
            out, _ = self._run(
                [
                    "--score-book",
                    str(package),
                    "--book",
                    "fixture-book",
                    "--truth",
                    str(truth),
                ]
            )
        self.assertIn("fixture-book", out)

    def test_invalid_utf8_book_files_exit_two(self) -> None:
        """Invalid UTF-8 in metadata or a mapped page is a scoring error, not a traceback."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            package, truth = _book_package(root, "my-book", [{}], {0: "x"})
            (package / "meta.json").write_bytes(b"\xff")
            with self.assertRaises(SystemExit) as stop:
                self._run(["--score-book", str(package), "--truth", str(truth)])
            self.assertEqual(stop.exception.code, 2)

            package, truth = _book_package(root / "page-case", "my-book", [{}], {0: "x"})
            _ocr_page(package, 0, 1, {"ocr": {"text": "x"}})
            (package / "ocr" / "0000.json").write_bytes(b"\xff")
            with self.assertRaises(SystemExit) as stop:
                self._run(["--score-book", str(package), "--truth", str(truth)])
            self.assertEqual(stop.exception.code, 2)

            package, truth = _book_package(root / "truth-case", "my-book", [{}], {0: "x"})
            (truth / "my-book-0000.txt").write_bytes(b"\xff")
            with self.assertRaises(SystemExit) as stop:
                self._run(["--score-book", str(package), "--truth", str(truth)])
            self.assertEqual(stop.exception.code, 2)

    def test_bad_metadata_shapes_exit_two(self) -> None:
        """A non-object or page-less meta.json is a scoring error, not a traceback."""
        for meta in ([], {"pages": 1}, {"pages": [{}], "sources": 1}):
            with tempfile.TemporaryDirectory() as tmp:
                package, truth = _book_package(Path(tmp), "my-book", [{}], {0: "x"})
                (package / "meta.json").write_text(json.dumps(meta), encoding="utf-8")
                with self.assertRaises(SystemExit) as stop:
                    self._run(["--score-book", str(package), "--truth", str(truth)])
                self.assertEqual(stop.exception.code, 2)

    def test_bad_plain_key_exits(self) -> None:
        """Bad plain key exits."""
        with tempfile.TemporaryDirectory() as tmp:
            truth, corpus = _corpus(Path(tmp), {"book-0001": "hi"})
            with self.assertRaises(SystemExit) as caught:
                self._run(["--truth", str(truth), "--corpus", str(corpus), "--plain", "nope-0001"])
        self.assertEqual(caught.exception.code, 2)

    def test_scores_and_writes_json(self) -> None:
        """Scores and writes json."""

        def fake(_: object) -> dict[str, tuple[object, str]]:
            """Stand in for score_engine."""
            return {"fake": (lambda image: "hi", ""), "gone": (None, "not installed")}

        with tempfile.TemporaryDirectory() as tmp:
            truth, corpus = _corpus(Path(tmp), {"book-0001": "hi"})
            report = Path(tmp) / "out.json"
            with mock.patch.object(spike, "build_recognizers", side_effect=fake):
                out, err = self._run(
                    [
                        *("--truth", str(truth), "--corpus", str(corpus)),
                        *("--plain", "book-0001", "--json", str(report)),
                    ]
                )
            data = json.loads(report.read_text(encoding="utf-8"))
        self.assertIn("fake", out)
        self.assertIn("skipped gone", err)
        self.assertEqual(data[0]["cer"], 0.0)

    def test_build_recognizers_maps_names(self) -> None:
        """Build recognizers maps names."""
        args = spike.parse_args(["--engines", "tesseract-fast", "tesseract-best", "ocrs"])
        with mock.patch.object(spike, "which_or_none", return_value=None):
            made = spike.build_recognizers(args)
        self.assertEqual(set(made), {"tesseract-fast", "tesseract-best", "ocrs"})


def _book_package(
    root: Path,
    name: str,
    pages: list[dict[str, object]],
    truth: dict[int, str],
    truth_name: str | None = None,
) -> tuple[Path, Path]:
    """Write a minimal book package and its truth files under ``root``."""
    package = root / name
    (package / "ocr").mkdir(parents=True)
    meta = {"pages": pages}
    (package / "meta.json").write_text(json.dumps(meta), encoding="utf-8")
    truth_dir = root / "truth"
    truth_dir.mkdir()
    prefix = truth_name or name
    for leaf, text in truth.items():
        (truth_dir / f"{prefix}-{leaf:04d}.txt").write_text(text, encoding="utf-8")
    return package, truth_dir


def _ocr_page(package: Path, index: int, count: int, layers: dict[str, object]) -> None:
    """Write one page file with the app's page naming."""
    (package / "ocr" / spike.page_filename(index, count)).write_text(
        json.dumps({"schema": 1, "layers": layers}), encoding="utf-8"
    )


class BookScoring(unittest.TestCase):
    """The --score-book mapper and scorer."""

    def test_page_filename_uses_at_least_four_digits(self) -> None:
        """Page names match the app's width rule."""
        self.assertEqual(spike.page_filename(5, 9), "0005.json")
        self.assertEqual(spike.page_filename(5, 10_001), "00005.json")

    def test_published_text_malformed_ocr_or_pdf_errors(self) -> None:
        """A malformed closed layer must not score as empty text."""
        with self.assertRaisesRegex(spike.BookScoreError, "malformed ocr layer"):
            spike.published_text({"layers": {"ocr": {}}})
        with self.assertRaisesRegex(spike.BookScoreError, "malformed pdf layer"):
            spike.published_text({"layers": {"pdf": {"text": 7}}})
        with self.assertRaisesRegex(spike.BookScoreError, "malformed pdf layer"):
            spike.published_text(
                {"layers": {"pdf": {"text": 7}, "ocr": {"text": "ok"}, "curator": {"text": "cur"}}}
            )
        self.assertEqual(
            spike.published_text({"layers": {"ocr": {"text": "ok"}, "curator": {"not": "text"}}}),
            "ok",
        )

    def test_published_text_rejects_non_object_layers_with_legacy_fields(self) -> None:
        """Present, malformed layers must not be scored using legacy fields."""
        for layers in (None, [], "bad", 1, False):
            with self.subTest(layers=layers), self.assertRaises(spike.BookScoreError):
                spike.published_text(
                    {"schema": 1, "layers": layers, "source": "pdf", "text": "old"}
                )

    def test_select_truth_directory_oserror_exits(self) -> None:
        """An unreadable truth directory is a scoring error, not a traceback."""
        with tempfile.TemporaryDirectory() as tmp:
            with mock.patch.object(Path, "iterdir", side_effect=OSError("boom")):
                with self.assertRaisesRegex(spike.BookScoreError, "cannot list"):
                    spike.select_truth(Path(tmp), "my-book", 1)

    def test_select_truth_matches_only_exact_digit_suffixes(self) -> None:
        """Literal enumeration ignores other books and nonnumeric book-prefixed names."""
        with tempfile.TemporaryDirectory() as tmp:
            truth = Path(tmp)
            (truth / "my-book-0000.txt").write_text("x", encoding="utf-8")
            (truth / "my-book-notes.txt").write_text("wrong", encoding="utf-8")
            (truth / "my-book-two-0001.txt").write_text("wrong", encoding="utf-8")
            (truth / "my-book-².txt").write_text("wrong", encoding="utf-8")
            selected = spike.select_truth(truth, "my-book", 1)
        self.assertEqual(
            [(name, index, text) for name, index, text in selected], [("my-book-0000.txt", 0, "x")]
        )

    def test_published_text_precedence(self) -> None:
        """Curator wins over OCR, which wins over PDF."""
        self.assertEqual(
            spike.published_text(
                {
                    "layers": {
                        "pdf": {"text": "pdf"},
                        "ocr": {"text": "ocr"},
                        "curator": {"text": "curator"},
                    }
                }
            ),
            "curator",
        )
        self.assertEqual(
            spike.published_text({"layers": {"pdf": {"text": "pdf"}, "ocr": {"text": "ocr"}}}),
            "ocr",
        )
        self.assertEqual(spike.published_text({"layers": {"pdf": {"text": "pdf"}}}), "pdf")
        self.assertEqual(spike.published_text({"layers": {"ocr": {"text": ""}}}), "")
        self.assertEqual(spike.published_text({"source": "pdf", "text": "old"}), "old")

    def test_scores_only_present_truth_by_page_index(self) -> None:
        """The fixture leaf is the page index; pages without truth are ignored."""
        with tempfile.TemporaryDirectory() as tmp:
            package, truth = _book_package(Path(tmp), "my-book", [{}, {}, {}], {0: "abc", 1: "de"})
            _ocr_page(package, 0, 3, {"curator": {"text": "abc"}})
            _ocr_page(package, 1, 3, {"ocr": {"text": "df"}})
            result = spike.score_book(package, truth, None)
        self.assertEqual(len(result["pages"]), 2)
        self.assertAlmostEqual(result["cer"], 1 / 5)
        self.assertAlmostEqual(result["wer"], 1 / 2)
        self.assertEqual(result["pages"][0]["page"], 0)

    def test_bad_sources_shape_exits_two(self) -> None:
        """A non-list sources value is a scoring error."""
        with tempfile.TemporaryDirectory() as tmp:
            package, truth = _book_package(Path(tmp), "my-book", [{}], {0: "x"})
            meta = {"pages": [{}], "sources": 1}
            (package / "meta.json").write_text(json.dumps(meta), encoding="utf-8")
            with self.assertRaisesRegex(spike.BookScoreError, "sources is not a list"):
                spike.score_book(package, truth, None)

    def test_write_json_report_is_atomic(self) -> None:
        """The report is replaced from a temporary sibling and leaves no temp file."""
        with tempfile.TemporaryDirectory() as tmp:
            report = Path(tmp) / "report.json"
            spike.write_json_report(report, {"ok": True})
            self.assertEqual(json.loads(report.read_text(encoding="utf-8")), {"ok": True})
            self.assertFalse((Path(tmp) / ".report.json.tmp").exists())

    def test_write_json_report_ignores_planted_temp_symlink(self) -> None:
        """A planted temp symlink cannot redirect the report write outside the roots."""
        with tempfile.TemporaryDirectory() as tmp:
            target = Path(tmp) / "report.json"
            outside = _outside_report_path("victim-outside.txt")
            planted = target.with_name(".report.json.tmp")
            planted.symlink_to(outside)
            try:
                spike.write_json_report(target, {"ok": True})
            finally:
                if planted.exists() or planted.is_symlink():
                    planted.unlink()
            self.assertEqual(json.loads(target.read_text(encoding="utf-8")), {"ok": True})
            self.assertFalse(target.is_symlink())
            self.assertFalse(outside.exists())

    def test_write_json_report_refuses_paths_outside_allowed_roots(self) -> None:
        """A traversal outside the current directory or temp is refused before writing."""
        outside = _outside_report_path("not-allowed.json")
        with self.assertRaisesRegex(spike.BookScoreError, "report path"):
            spike.write_json_report(outside, {"ok": True})

    def test_duplicate_page_indices_are_an_error(self) -> None:
        """Two paddings of one page index cannot both be scored."""
        with tempfile.TemporaryDirectory() as tmp:
            package, truth = _book_package(Path(tmp), "my-book", [{}, {}], {1: "a"})
            (truth / "my-book-01.txt").write_text("b", encoding="utf-8")
            with self.assertRaisesRegex(spike.BookScoreError, "duplicate ground-truth page 1"):
                spike.score_book(package, truth, None)

    def test_blank_truth_with_output_is_not_perfect(self) -> None:
        """An empty reference with hallucinated output scores 100%, not 0%."""
        with tempfile.TemporaryDirectory() as tmp:
            package, truth = _book_package(Path(tmp), "my-book", [{}], {0: ""})
            _ocr_page(package, 0, 1, {"ocr": {"text": "invented"}})
            result = spike.score_book(package, truth, None)
        self.assertEqual(result["cer"], 1.0)
        self.assertEqual(result["wer"], 1.0)

    def test_missing_page_file_is_an_error(self) -> None:
        """A mapped truth page needs its OCR page file."""
        with tempfile.TemporaryDirectory() as tmp:
            package, truth = _book_package(Path(tmp), "my-book", [{}], {0: "x"})
            with self.assertRaisesRegex(spike.BookScoreError, "cannot read"):
                spike.score_book(package, truth, None)

    def test_unmapped_truth_and_empty_set_are_errors(self) -> None:
        """A truth file with no page, or no truth at all, fails."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            package, truth = _book_package(root, "my-book", [{}], {2: "x"})
            with self.assertRaisesRegex(spike.BookScoreError, "maps to no page"):
                spike.score_book(package, truth, None)
            empty = root / "empty"
            package2, truth2 = _book_package(empty, "other-book", [{}], {})
            with self.assertRaisesRegex(spike.BookScoreError, "no ground-truth"):
                spike.score_book(package2, truth2, None)

    def test_book_name_override_selects_truth(self) -> None:
        """--book overrides a package directory name that differs from the fixture prefix."""
        with tempfile.TemporaryDirectory() as tmp:
            package, truth = _book_package(
                Path(tmp), "package-name", [{}], {0: "x"}, truth_name="fixture-book"
            )
            _ocr_page(package, 0, 1, {"ocr": {"text": "x"}})
            result = spike.score_book(package, truth, "fixture-book")
        self.assertEqual(result["book"], "fixture-book")
        self.assertEqual(result["cer"], 0.0)


if __name__ == "__main__":
    unittest.main()


class CalibrationCore(unittest.TestCase):
    """Pure alignment, running-head, threshold, F2, and interval helpers."""

    @staticmethod
    def _line(*words: str) -> list[tuple[str, float]]:
        return [(word, 1.0) for word in words]

    def test_align_words_counts_replace_insert_and_delete(self) -> None:
        wrong, omissions = spike.align_words(["a", "b", "c"], [("a", 1.0), ("b", 1.0), ("c", 1.0)])
        self.assertEqual((wrong, omissions), ([], 0))

        wrong, omissions = spike.align_words(
            ["a", "x", "d"], [("a", 1.0), ("b", 1.0), ("c", 1.0), ("d", 1.0)]
        )
        self.assertEqual([word for word, _ in wrong], ["b", "c"])
        self.assertEqual(omissions, 0)

        wrong, omissions = spike.align_words(["a", "b"], [("a", 1.0), ("x", 1.0), ("b", 1.0)])
        self.assertEqual([word for word, _ in wrong], ["x"])
        self.assertEqual(omissions, 0)

        wrong, omissions = spike.align_words(["a", "x", "b"], [("a", 1.0), ("b", 1.0)])
        self.assertEqual(wrong, [])
        self.assertEqual(omissions, 1)

    def test_remove_running_heads_removes_unambiguous_edges(self) -> None:
        lines = [self._line("TITLE"), self._line("body"), self._line("71")]
        kept, removed, review = spike.remove_running_heads(lines, "TITLE", "71", "body", "body")
        self.assertEqual(kept, [self._line("body")])
        self.assertEqual(removed, ["TITLE", "71"])
        self.assertEqual(review, [])

    def test_remove_running_heads_reviews_ambiguous_body_match(self) -> None:
        lines = [self._line("word"), self._line("body")]
        kept, removed, review = spike.remove_running_heads(lines, "word", "end", "word", "body")
        self.assertEqual(kept, lines)
        self.assertEqual(removed, [])
        self.assertEqual(review, ["word"])

    def test_remove_running_heads_keeps_unmatched_number(self) -> None:
        lines = [self._line("72"), self._line("body")]
        kept, removed, review = spike.remove_running_heads(lines, "title", "71", "start", "body")
        self.assertEqual(kept, lines)
        self.assertEqual(removed, [])
        self.assertEqual(review, [])

    def test_candidate_thresholds_include_next_after_highest(self) -> None:
        thresholds = spike.candidate_thresholds([0.2, 0.1, 0.2])
        self.assertEqual(thresholds[:2], [0.1, 0.2])
        self.assertGreater(thresholds[-1], thresholds[-2])

    def test_score_confidences_uses_strictly_below(self) -> None:
        result = spike.score_confidences([0.2, 0.9], [0.1, 0.9], 2, 0.5)
        self.assertEqual(result["tp"], 1)
        self.assertEqual(result["fn"], 1)
        self.assertEqual(result["fp"], 1)
        self.assertEqual(result["catch_rate"], 0.5)
        self.assertEqual(result["flagged_rate"], 0.5)

    def test_f2_score_and_zero_denominator(self) -> None:
        self.assertEqual(spike.f2_score(1, 0, 0), 1.0)
        self.assertEqual(spike.f2_score(0, 0, 0), 0.0)

    def test_wilson_interval_bounds_and_zero_total(self) -> None:
        self.assertIsNone(spike.wilson_interval(0, 0))
        low, high = spike.wilson_interval(1, 1)
        self.assertLess(low, 0.9)
        self.assertLessEqual(high, 1.0)
