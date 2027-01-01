#!/usr/bin/env python3
"""Tests for the Phase 3 WebView2 driver and validation."""

from __future__ import annotations

import importlib
import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[1]
SCRIPTS = ROOT / "scripts"
if str(SCRIPTS) not in sys.path:
    sys.path.insert(0, str(SCRIPTS))


wm = importlib.import_module("webview_memory")
cli = importlib.import_module("measure-webview-memory")
w2 = importlib.import_module("webview_memory_webview2")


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

    def test_boolean_peak_is_invalid(self) -> None:
        result = _mutated_webview2_result(
            lambda item: item["measure"]["webview2"][0].__setitem__("peakWorkingSet", True)
        )
        self.assertEqual(wm.validate_result(result), ["no usable WebView2 renderer peak"])

    def test_non_integer_peak_is_invalid(self) -> None:
        result = _mutated_webview2_result(
            lambda item: item["measure"]["webview2"][0].__setitem__("peakWorkingSet", "big")
        )
        self.assertEqual(wm.validate_result(result), ["no usable WebView2 renderer peak"])

    def test_ambiguous_attribution_is_invalid(self) -> None:
        for value in ("ambiguous", "", None, "unknown"):
            with self.subTest(value=value):
                result = _mutated_webview2_result(
                    lambda item, v=value: item["measure"].__setitem__("attribution", v)
                )
                self.assertEqual(
                    wm.validate_result(result), ["WebView2 process attribution ambiguous"]
                )

    def test_parent_pid_attribution_is_valid(self) -> None:
        result = _mutated_webview2_result(
            lambda item: item["measure"].__setitem__("attribution", "parent-pid")
        )
        self.assertEqual(wm.validate_result(result), [])

    def test_malformed_process_records_are_rejected(self) -> None:
        for value in ([1], [None], "bad", None):
            with self.subTest(value=value):
                result = _mutated_webview2_result(
                    lambda item, v=value: item["measure"].__setitem__("webview2", v)
                )
                self.assertEqual(wm.validate_result(result), ["malformed WebView2 process records"])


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
                "commandLine": "webview2.exe --user-data-dir=C:\\udf\\run",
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
                "commandLine": "webview2.exe --user-data-dir=C:\\udf\\run",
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

    def test_process_table_keys_records_by_pid(self) -> None:
        items = [
            {
                "pid": 7,
                "ppid": 3,
                "peakWorkingSet": 9,
                "workingSet": 8,
                "privateMemorySize": 5,
                "commandLine": "msedgewebview2.exe --type=renderer",
            }
        ]
        with mock.patch.object(w2, "_run_powershell", return_value=json.dumps(items)) as run:
            table = w2.webview2_process_table()
            self.assertEqual(table, {7: {**items[0], "type": "renderer"}})
            self.assertEqual(w2.webview2_process_record(7), table[7])
            self.assertIn("ProcessId=7", run.call_args.args[0])

    def test_process_record_is_none_when_process_is_gone(self) -> None:
        with mock.patch.object(w2, "_run_powershell", return_value="[]\n"):
            self.assertIsNone(w2.webview2_process_record(7))

    def test_failed_process_query_rejects_only_the_run(self) -> None:
        failed = mock.Mock(returncode=1, stdout="", stderr="access denied")
        with mock.patch.object(w2.subprocess, "run", return_value=failed):
            with self.assertRaisesRegex(RuntimeError, "access denied"):
                w2.webview2_process_table()

    def test_stalled_or_malformed_process_query_rejects_only_the_run(self) -> None:
        stalled = w2.subprocess.TimeoutExpired("powershell", 30)
        with mock.patch.object(w2.subprocess, "run", side_effect=stalled) as run:
            with self.assertRaisesRegex(RuntimeError, "timed out"):
                w2.webview2_process_table()
            self.assertIn("-NoProfile", run.call_args.args[0])
            self.assertEqual(run.call_args.kwargs["timeout"], w2.POWERSHELL_TIMEOUT_S)
        for output in ("Welcome!\n[]", "null", '{"pid": 1}', "[1]", '[{"pid": 1}]'):
            with self.subTest(output=output):
                with mock.patch.object(w2, "_run_powershell", return_value=output):
                    with self.assertRaisesRegex(RuntimeError, "unexpected output"):
                        w2.webview2_process_table()

    def test_attribute_processes_excludes_unrelated_processes(self) -> None:
        processes = [
            {"pid": 100, "ppid": 1, "commandLine": "--user-data-dir=C:\\udf\\run"},
            {"pid": 101, "ppid": 100, "commandLine": "--type=renderer"},
            {"pid": 200, "ppid": 2, "commandLine": "--user-data-dir=C:\\other"},
            {"pid": 201, "ppid": 200, "commandLine": "--type=renderer"},
        ]
        records, attribution = w2.attribute_processes(processes, "C:\\udf\\run", 999)
        self.assertEqual(attribution, "user-data-dir")
        self.assertEqual([r["pid"] for r in records], [100, 101])

    def test_user_data_dir_matches_whole_path_only(self) -> None:
        run = "C:\\my udf\\case-r1"
        for value in (
            run,
            f'"{run}"',
            f'"{run}\\EBWebView" --x',
            f"{run}\\EBWebView /p",
            run.lower(),
        ):
            with self.subTest(value=value):
                self.assertTrue(w2._uses_user_data_dir(f"x.exe --user-data-dir={value}", run))
        for line in (
            f'x.exe --user-data-dir="{run}0\\EBWebView"',
            f"x.exe --user-data-dir={run}-old",
            f'x.exe --user-data-dir="{run} old\\EBWebView"',
            f'x.exe --user-data-dir="D:\\backup\\{run}"',
            f"x.exe --database={run}",
        ):
            with self.subTest(line=line):
                self.assertFalse(w2._uses_user_data_dir(line, run))

    def test_harness_build_is_cached_per_architecture(self) -> None:
        def publish(command: list[str], **_: object) -> None:
            (Path(command[command.index("-o") + 1]) / w2.WEBVIEW2_EXE_NAME).write_bytes(b"exe")

        with tempfile.TemporaryDirectory() as tmp:
            with mock.patch.object(w2.subprocess, "run", side_effect=publish) as run:
                built = []
                for machine in ("ARM64", "ARM64", "AMD64"):
                    with mock.patch.object(w2.platform, "machine", return_value=machine):
                        built.append(w2.build_webview2_harness(Path(tmp)))
            self.assertEqual(built[0], built[1])
            self.assertNotEqual(built[0], built[2])
            self.assertEqual(run.call_count, 2)

    def test_failed_harness_build_stops_and_drops_partial_exe(self) -> None:
        failures = (
            w2.subprocess.TimeoutExpired("dotnet", 600),
            w2.subprocess.CalledProcessError(1, "dotnet"),
            FileNotFoundError("dotnet"),
        )
        for failure in failures:
            with self.subTest(failure=failure), tempfile.TemporaryDirectory() as tmp:

                def publish(command: list[str], **_: object) -> None:
                    out = Path(command[command.index("-o") + 1])
                    (out / w2.WEBVIEW2_EXE_NAME).write_bytes(b"partial")
                    raise failure

                with mock.patch.object(w2.subprocess, "run", side_effect=publish) as run:
                    with self.assertRaisesRegex(SystemExit, "build failed"):
                        w2.build_webview2_harness(Path(tmp))
                self.assertEqual(run.call_args.kwargs["timeout"], w2.PUBLISH_TIMEOUT_S)
                self.assertEqual(list(Path(tmp).rglob("*.exe")), [])


class Webview2CliTests(unittest.TestCase):
    def test_interrupted_matrix_leaves_no_old_aggregate(self) -> None:
        runners = {"webview2": "webview2", "wkwebview": "wk", "webkitgtk": "gtk"}
        for command, short in runners.items():
            with self.subTest(command=command), tempfile.TemporaryDirectory() as tmp:
                aggregate = Path(tmp) / f"runs-{command}-all.json"
                aggregate.write_text("[]", encoding="utf-8")
                args = cli.build_parser().parse_args([command, "--out", tmp])
                handler = getattr(cli, f"run_{command}")
                with (
                    mock.patch.object(cli, "ensure_docker_image"),
                    mock.patch.object(cli, f"_run_{short}_jobs", side_effect=KeyboardInterrupt),
                ):
                    with self.assertRaises(KeyboardInterrupt):
                        handler(args)
                self.assertFalse(aggregate.exists())

    def test_webview2_subcommand_defaults_to_three_repeats(self) -> None:
        parser = cli.build_parser()
        args = parser.parse_args(["webview2"])
        self.assertEqual(args.command, "webview2")
        self.assertEqual(args.repeats, 3)
        for invalid in ("0", "-1", "nan", "inf", "abc"):
            with self.assertRaises(SystemExit):
                parser.parse_args(["webview2", "--timeout", invalid])

    def test_incomplete_matrix_does_not_publish_aggregate(self) -> None:
        runners = {"webview2": "webview2", "wkwebview": "wk", "webkitgtk": "gtk"}
        for command, short in runners.items():
            with self.subTest(command=command), tempfile.TemporaryDirectory() as tmp:
                aggregate = Path(tmp) / f"runs-{command}-all.json"
                args = cli.build_parser().parse_args([command, "--out", tmp])
                handler = getattr(cli, f"run_{command}")
                with (
                    mock.patch.object(cli, "ensure_docker_image"),
                    mock.patch.object(cli, f"_run_{short}_jobs", return_value=1),
                ):
                    with self.assertRaisesRegex(SystemExit, "aggregate not written"):
                        handler(args)
                self.assertFalse(aggregate.exists())

    def test_webview2_runner_clears_stale_runs_and_locks_output(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            runs = out / "runs"
            runs.mkdir()
            old_full = runs / "old-case-capped-r1.webview2-full.json"
            old_full.write_text("{}", encoding="utf-8")
            old_other = runs / "old-case-capped-r1.full.json"
            old_other.write_text("{}", encoding="utf-8")
            args = cli.build_parser().parse_args(["webview2", "--out", tmp])
            with mock.patch.object(cli, "_run_webview2_jobs", return_value=0) as jobs:
                cli.run_webview2(args)
            self.assertFalse(old_full.exists())
            self.assertTrue(old_other.exists())
            jobs.assert_called_once()
            aggregate = out / "runs-webview2-all.json"
            self.assertTrue(aggregate.exists())
            self.assertEqual(json.loads(aggregate.read_text(encoding="utf-8")), [])

    def test_output_lock_rejects_overlap(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            with cli.output_lock(out):
                with self.assertRaisesRegex(SystemExit, "another measurement run"):
                    with cli.output_lock(out):
                        pass

    def test_webview2_subcommand_accepts_out(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            parser = cli.build_parser()
            args = parser.parse_args(["webview2", "--out", tmp])
            self.assertEqual(args.command, "webview2")
            self.assertEqual(Path(args.out), Path(tmp))

    def test_duplicate_cli_selections_are_rejected(self) -> None:
        with self.assertRaisesRegex(SystemExit, "duplicates"):
            cli.selected_cases("main-over-jpg,main-over-jpg")
        with self.assertRaisesRegex(SystemExit, "duplicates"):
            cli.selected_builds("capped,capped")

    def test_write_json_is_atomic(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "aggregate.json"
            cli.write_json(path, [{"ok": True}])
            self.assertEqual(json.loads(path.read_text(encoding="utf-8")), [{"ok": True}])
            self.assertEqual(list(Path(tmp).glob(".*.tmp")), [])
            with mock.patch.object(cli.os, "replace", side_effect=OSError("disk full")):
                with self.assertRaises(OSError):
                    cli.write_json(path, [{"ok": False}])
            self.assertEqual(json.loads(path.read_text(encoding="utf-8")), [{"ok": True}])
            self.assertEqual(list(Path(tmp).glob(".*.tmp")), [])

    def test_failed_retry_removes_stale_webview2_record(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            record = out / "runs" / "main-over-jpg-capped-r1.webview2-full.json"
            record.parent.mkdir()
            record.write_text("stale", encoding="utf-8")
            results: list[dict[str, object]] = []
            with mock.patch.object(cli, "run_webview2_once", side_effect=RuntimeError("no result")):
                invalid = cli._run_webview2_jobs(
                    [("main-over-jpg", 1, "capped")], out, 1.0, results
                )
            self.assertEqual(invalid, 1)
            self.assertEqual(results, [])
            self.assertFalse(record.exists())


if __name__ == "__main__":
    unittest.main()
