#!/usr/bin/env python3
"""Tests for the matrix runner shared by the Phase 3 webview drivers."""

from __future__ import annotations

import importlib
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from typing import Any
from unittest import mock

ROOT = Path(__file__).resolve().parents[1]
SCRIPTS = ROOT / "scripts"
if str(SCRIPTS) not in sys.path:
    sys.path.insert(0, str(SCRIPTS))

cli = importlib.import_module("measure-webview-memory")
run = importlib.import_module("webview_memory_run")

MODES = {
    "webview2": ("run_webview2_once", {"webview2": []}),
    "wkwebview": ("run_wk_once", {"webContent": []}),
    "webkitgtk": ("run_gtk_once", {"webKitWebProcess": []}),
}


def _result(measure: dict[str, Any], build: str, errors: list[str]) -> dict[str, Any]:
    run_id = f"main-over-jpg-{build}-r1"
    return {"runId": run_id, "js": {}, "measure": measure, "validationErrors": errors}


def _run_cli(mode: str, out: str, outcomes: list[Any]) -> mock.Mock:
    """Run one capped/baseline pair through the CLI with faked measurements."""
    name = MODES[mode][0]
    argv = [mode, "--out", out, "--cases", "main-over-jpg", "--repeats", "1"]
    with (
        mock.patch.object(cli, "ensure_docker_image"),
        mock.patch.object(cli, name, side_effect=outcomes) as once,
    ):
        cli.main(argv)
    return once


def _combined(out: str, mode: str) -> list[tuple[Path, dict[str, Any]]]:
    paths = sorted(Path(out).glob(f"results/{mode}-*/runs-{mode}-all.json"))
    return [(path, json.loads(path.read_text(encoding="utf-8"))) for path in paths]


class MatrixTests(unittest.TestCase):
    def test_each_matrix_gets_its_own_folder(self) -> None:
        for mode, (_, measure) in MODES.items():
            with self.subTest(mode=mode), tempfile.TemporaryDirectory() as tmp:
                good = [_result(measure, build, []) for build in ("capped", "baseline")]
                once = _run_cli(mode, tmp, good)
                [(first, combined)] = _combined(tmp, mode)
                self.assertEqual((combined["complete"], combined["planned"]), (True, 2))
                self.assertEqual((combined["runs"], combined["invalid"]), (good, []))
                runs_dir = first.parent / "runs"
                self.assertEqual(once.call_args.args[3:5], (Path(tmp), runs_dir))
                saved = {p.name: p.read_bytes() for p in first.parent.rglob("*") if p.is_file()}
                self.assertEqual(len(saved), 3)
                _run_cli(mode, tmp, good)
                self.assertEqual(len(_combined(tmp, mode)), 2)
                after = {p.name: p.read_bytes() for p in first.parent.rglob("*") if p.is_file()}
                self.assertEqual(after, saved)

    def test_invalid_runs_are_listed_and_the_valid_ones_kept(self) -> None:
        for mode, (_, measure) in MODES.items():
            good = _result(measure, "baseline", [])
            rejected = _result(measure, "capped", ["timed out"])
            outcomes = [
                (RuntimeError("no result"), "RuntimeError: no result"),
                (PermissionError("file in use"), "PermissionError: file in use"),
                (
                    json.JSONDecodeError("cut off", "{", 1),
                    "JSONDecodeError: cut off: line 1 column 2",
                ),
                (subprocess.TimeoutExpired("host", 5), "TimeoutExpired: "),
                (rejected, "timed out"),
            ]
            for outcome, error in outcomes:
                with self.subTest(mode=mode, error=error), tempfile.TemporaryDirectory() as tmp:
                    with self.assertRaisesRegex(SystemExit, "marked incomplete"):
                        _run_cli(mode, tmp, [outcome, good])
                    [(_, combined)] = _combined(tmp, mode)
                    self.assertFalse(combined["complete"])
                    self.assertEqual(combined["runs"], [good])
                    [entry] = combined["invalid"]
                    self.assertEqual(entry["runId"], "main-over-jpg-capped-r1")
                    self.assertEqual(len(entry["errors"]), 1)
                    self.assertTrue(entry["errors"][0].startswith(error), entry)

    def test_interrupted_matrix_keeps_finished_runs_marked_incomplete(self) -> None:
        for mode, (_, measure) in MODES.items():
            with self.subTest(mode=mode), tempfile.TemporaryDirectory() as tmp:
                good = _result(measure, "capped", [])
                with self.assertRaises(KeyboardInterrupt):
                    _run_cli(mode, tmp, [good, KeyboardInterrupt])
                [(_, combined)] = _combined(tmp, mode)
                self.assertFalse(combined["complete"])
                self.assertEqual((combined["runs"], combined["invalid"]), ([good], []))

    def test_results_folders_made_in_the_same_second_differ(self) -> None:
        with tempfile.TemporaryDirectory() as tmp, mock.patch.object(run, "datetime") as clock:
            clock.now.return_value = importlib.import_module("datetime").datetime(2027, 1, 1)
            paths = [run.new_results_dir(Path(tmp), "webview2").name for _ in range(3)]
        stem = "webview2-2027-01-01T000000"
        self.assertEqual(paths, [stem, f"{stem}-2", f"{stem}-3"])

    def test_output_lock_rejects_overlap(self) -> None:
        with tempfile.TemporaryDirectory() as tmp, run.output_lock(Path(tmp)):
            with self.assertRaisesRegex(SystemExit, "another measurement run"):
                with run.output_lock(Path(tmp)):
                    pass

    def test_write_json_is_atomic(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "aggregate.json"
            run.write_json(path, [{"ok": True}])
            with mock.patch.object(run.os, "replace", side_effect=OSError("disk full")):
                with self.assertRaises(OSError):
                    run.write_json(path, [{"ok": False}])
            self.assertEqual(json.loads(path.read_text(encoding="utf-8")), [{"ok": True}])
            self.assertEqual(list(Path(tmp).glob(".*.tmp")), [])


class RunnerCleanupTests(unittest.TestCase):
    def test_stub_write_failure_closes_server(self) -> None:
        for runner, extra in (
            ("run_wk_once", {}),
            (
                "run_gtk_once",
                {
                    "_gtk_bind_host": mock.patch.object(
                        cli, "_gtk_bind_host", return_value="127.0.0.1"
                    )
                },
            ),
        ):
            with self.subTest(runner=runner), tempfile.TemporaryDirectory() as tmp:
                out = Path(tmp)
                missing_runs = out / "missing-runs"
                server = mock.Mock(port=1234)
                patches = [
                    mock.patch.object(cli, "StaticServer", return_value=server),
                    *extra.values(),
                ]
                handler = getattr(cli, runner)
                for patch in patches:
                    patch.start()
                try:
                    with self.assertRaises(OSError):
                        handler("main-over-jpg", "capped", 1, out, missing_runs, 1.0)
                finally:
                    for patch in reversed(patches):
                        patch.stop()
                server.close.assert_called_once()

    def test_stop_process_failure_still_closes_server(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            runs = out / "runs"
            runs.mkdir()
            server = mock.Mock(port=1234)
            proc = mock.Mock(pid=500)
            proc.poll.return_value = 0
            with (
                mock.patch.object(cli, "StaticServer", return_value=server),
                mock.patch.object(cli, "render_stub", return_value="stub"),
                mock.patch.object(cli, "compile_wk_harness", return_value=out / "wk-harness"),
                mock.patch.object(cli, "process_table", return_value={}),
                mock.patch.object(cli.subprocess, "Popen", return_value=proc),
                mock.patch.object(cli, "stop_process", side_effect=OSError("stop failed")),
            ):
                with self.assertRaises(OSError):
                    cli.run_wk_once("main-over-jpg", "capped", 1, out, runs, 1.0)
            server.close.assert_called_once()

    def test_prepare_takes_output_lock(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            args = cli.build_parser().parse_args(["prepare", "--out", tmp])
            with mock.patch.object(cli, "output_lock", side_effect=SystemExit("locked")):
                with self.assertRaises(SystemExit):
                    cli.prepare(args)

    def test_host_launch_failure_still_closes_server(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            runs = out / "runs"
            runs.mkdir()
            server = mock.Mock(port=1234)
            with (
                mock.patch.object(cli, "StaticServer", return_value=server),
                mock.patch.object(cli, "render_stub", return_value="stub"),
                mock.patch.object(cli, "compile_wk_harness", return_value=out / "wk-harness"),
                mock.patch.object(cli, "process_table", return_value={}),
                mock.patch.object(cli.subprocess, "Popen", side_effect=OSError("launch failed")),
            ):
                with self.assertRaises(OSError):
                    cli.run_wk_once("main-over-jpg", "capped", 1, out, runs, 1.0)
            server.close.assert_called_once()


if __name__ == "__main__":
    unittest.main()
