#!/usr/bin/env python3
"""Tests for the Phase 3 WebView2 driver and validation."""

from __future__ import annotations

import importlib.util
import sys
import unittest
from pathlib import Path
from types import ModuleType

ROOT = Path(__file__).resolve().parents[1]
SCRIPTS = ROOT / "scripts"
if str(SCRIPTS) not in sys.path:
    sys.path.insert(0, str(SCRIPTS))


def _load_module(name: str, path: Path) -> ModuleType:
    spec = importlib.util.spec_from_file_location(name, path)
    if spec is None or spec.loader is None:
        raise RuntimeError(f"cannot load {path}")
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module
    spec.loader.exec_module(module)
    return module


wm = _load_module("webview_memory", SCRIPTS / "webview_memory.py")
cli = _load_module("measure_webview_memory", SCRIPTS / "measure-webview-memory.py")
w2 = _load_module("webview_memory_webview2", SCRIPTS / "webview_memory_webview2.py")


def _valid_webview2_result() -> dict[str, object]:
    return {
        "runId": "main-over-jpg-capped-r1",
        "case": "main-over-jpg",
        "mode": "webview2",
        "build": "capped",
        "repeat": 1,
        "expected": {
            "indicator": "page 1 of 1",
            "loaded": 1,
            "requireWorker": False,
            "workerPages": 0,
        },
        "js": {
            "indicator": "page 1 of 1",
            "ready": "true",
            "turning": "false",
            "loads": [["/fixtures/main-over-jpg/oversized.jpg", "main"]],
            "jsErrors": [],
        },
        "server": {
            "fixtureRequests": [{"path": "/fixtures/main-over-jpg/oversized.jpg", "sha_ok": True}],
            "mismatches": [],
        },
        "measure": {
            "metric": "PeakWorkingSet64 (peak working set)",
            "userDataDir": "udf/main-over-jpg-capped-r1",
            "attribution": "user-data-dir",
            "webview2": [
                {
                    "pid": 100,
                    "ppid": 90,
                    "type": "renderer",
                    "peakWorkingSet": 1024**3,
                    "workingSet": 512 * 1024**2,
                    "privateMemorySize": 256 * 1024**2,
                    "commandLine": "C:\\runtime\\msedgewebview2.exe --type=renderer",
                }
            ],
            "host": {"pid": 1, "peakWorkingSet": 128 * 1024**2},
        },
    }


def _mutated_webview2_result(mutator) -> dict[str, object]:
    result = _valid_webview2_result()
    mutator(result)
    return result


class Webview2ValidationTests(unittest.TestCase):
    def test_valid_result_has_no_errors(self) -> None:
        self.assertEqual(wm.validate_result(_valid_webview2_result()), [])

    def test_empty_webview2_list_is_invalid(self) -> None:
        result = _mutated_webview2_result(lambda item: item["measure"].__setitem__("webview2", []))
        self.assertEqual(wm.validate_result(result), ["no WebView2 renderer peak measurement"])

    def test_non_renderer_processes_are_invalid(self) -> None:
        result = _mutated_webview2_result(
            lambda item: item["measure"]["webview2"][0].__setitem__("type", "gpu-process")
        )
        self.assertEqual(wm.validate_result(result), ["no WebView2 renderer peak measurement"])

    def test_zero_peak_is_invalid(self) -> None:
        result = _mutated_webview2_result(
            lambda item: item["measure"]["webview2"][0].__setitem__("peakWorkingSet", 0)
        )
        self.assertEqual(wm.validate_result(result), ["no usable WebView2 renderer peak"])

    def test_non_integer_peak_is_invalid(self) -> None:
        result = _mutated_webview2_result(
            lambda item: item["measure"]["webview2"][0].__setitem__("peakWorkingSet", "big")
        )
        self.assertEqual(wm.validate_result(result), ["no usable WebView2 renderer peak"])

    def test_ambiguous_attribution_is_invalid(self) -> None:
        result = _mutated_webview2_result(
            lambda item: item["measure"].__setitem__("attribution", "ambiguous")
        )
        self.assertIn("WebView2 process attribution ambiguous", wm.validate_result(result))


class Webview2DriverHelperTests(unittest.TestCase):
    def test_parse_process_type_from_flags(self) -> None:
        self.assertEqual(
            w2.parse_process_type("C:\\r\\msedgewebview2.exe --type=renderer"),
            "renderer",
        )
        self.assertEqual(
            w2.parse_process_type("C:\\r\\msedgewebview2.exe --type=gpu-process"),
            "gpu-process",
        )
        self.assertEqual(
            w2.parse_process_type("C:\\r\\msedgewebview2.exe --type=utility"),
            "utility",
        )
        self.assertEqual(
            w2.parse_process_type("C:\\r\\msedgewebview2.exe --type=crashpad-handler"),
            "crashpad",
        )

    def test_parse_process_type_defaults(self) -> None:
        self.assertEqual(
            w2.parse_process_type("C:\\r\\msedgewebview2.exe"),
            "browser",
        )
        self.assertEqual(
            w2.parse_process_type("C:\\r\\msedgewebview2.exe --type=other"),
            "other",
        )

    def test_attribute_processes_matches_user_data_dir(self) -> None:
        processes = [
            {
                "pid": 1,
                "ppid": 0,
                "type": "browser",
                "commandLine": "webview2.exe --user-data-dir C:\\udf\\run",
            }
        ]
        records, attribution = w2.attribute_processes(processes, "C:\\udf\\run", 999)
        self.assertEqual(attribution, "user-data-dir")
        self.assertEqual([r["pid"] for r in records], [1])

    def test_attribute_processes_parent_pid_chain(self) -> None:
        processes = [
            {
                "pid": 10,
                "ppid": 5,
                "type": "renderer",
                "commandLine": "renderer.exe",
            },
            {
                "pid": 5,
                "ppid": 1,
                "type": "browser",
                "commandLine": "browser.exe",
            },
        ]
        records, attribution = w2.attribute_processes(processes, "not-in-cmdline", 1)
        self.assertEqual(attribution, "parent-pid")
        self.assertEqual([r["pid"] for r in records], [10, 5])

    def test_attribute_processes_unions_descendants(self) -> None:
        processes = [
            {
                "pid": 100,
                "ppid": 1,
                "type": "browser",
                "commandLine": "webview2.exe --user-data-dir C:\\udf\\run",
            },
            {
                "pid": 101,
                "ppid": 100,
                "type": "renderer",
                "commandLine": "renderer.exe",
            },
        ]
        records, attribution = w2.attribute_processes(processes, "C:\\udf\\run", 999)
        self.assertEqual(attribution, "user-data-dir")
        self.assertEqual([r["pid"] for r in records], [100, 101])

    def test_attribute_processes_ambiguous_when_unreachable(self) -> None:
        processes = [
            {
                "pid": 10,
                "ppid": 999,
                "type": "renderer",
                "commandLine": "renderer.exe",
            }
        ]
        records, attribution = w2.attribute_processes(processes, "not-in-cmdline", 1)
        self.assertEqual(attribution, "ambiguous")
        self.assertEqual(records, [])


class Webview2CliTests(unittest.TestCase):
    def test_webview2_subcommand_defaults_to_three_repeats(self) -> None:
        parser = cli.build_parser()
        args = parser.parse_args(["webview2"])
        self.assertEqual(args.command, "webview2")
        self.assertEqual(args.repeats, 3)

    def test_webview2_subcommand_accepts_out(self) -> None:
        import tempfile

        with tempfile.TemporaryDirectory() as tmp:
            parser = cli.build_parser()
            args = parser.parse_args(["webview2", "--out", tmp])
            self.assertEqual(args.command, "webview2")
            self.assertEqual(Path(args.out), Path(tmp))


if __name__ == "__main__":
    unittest.main()
