#!/usr/bin/env python3
"""Tests for the Phase 3 WebView2 driver and validation."""

from __future__ import annotations

import importlib
import json
import os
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

    def test_every_renderer_peak_must_be_usable(self) -> None:
        missing = _mutated_webview2_result(
            lambda item: item["measure"]["webview2"].append(
                {"pid": 101, "ppid": 100, "type": "renderer"}
            )
        )
        self.assertEqual(wm.validate_result(missing), ["no usable WebView2 renderer peak"])
        valid_second = _mutated_webview2_result(
            lambda item: item["measure"]["webview2"].append(
                {"pid": 101, "ppid": 100, "type": "renderer", "peakWorkingSet": 2048}
            )
        )
        self.assertEqual(wm.validate_result(valid_second), [])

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

    def test_process_query_stops_on_errors(self) -> None:
        self.assertIn("$ErrorActionPreference = 'Stop'", w2._PROCESS_SCRIPT)
        self.assertIn("exit 1", w2._PROCESS_SCRIPT)

    def test_stop_run_webview2_processes_kills_only_run_processes(self) -> None:
        udf = "C:\\udf\\run"
        processes = {
            100: {
                "pid": 100,
                "ppid": 1,
                "commandLine": f"msedgewebview2.exe --user-data-dir={udf}",
            },
            101: {
                "pid": 101,
                "ppid": 100,
                "commandLine": "msedgewebview2.exe --type=renderer",
            },
            200: {
                "pid": 200,
                "ppid": 2,
                "commandLine": "msedgewebview2.exe --user-data-dir=C:\\udf\\run-old",
            },
        }
        with (
            mock.patch.object(w2, "webview2_process_table", return_value=processes),
            mock.patch.object(w2.os, "kill") as kill,
        ):
            w2._stop_run_webview2_processes(Path(udf), 999)
        self.assertEqual([call.args[0] for call in kill.call_args_list], [100, 101])
        self.assertTrue(all(call.args[1] == w2.signal.SIGTERM for call in kill.call_args_list))

    def test_run_webview2_once_stops_children_and_closes_server(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            runs = out / "runs"
            runs.mkdir()
            udf = Path(os.path.abspath(out / "udf" / "main-over-jpg-capped-r1"))
            table = {
                501: {
                    "pid": 501,
                    "ppid": 500,
                    "type": "renderer",
                    "peakWorkingSet": 1024,
                    "commandLine": f"msedgewebview2.exe --user-data-dir={udf}",
                }
            }
            server = mock.Mock(port=1234, requests=[], mismatches=[])
            proc = mock.Mock(pid=500)
            proc.poll.return_value = 0

            def fake_popen(cmd: list[str], **_: object) -> mock.Mock:
                Path(cmd[3]).write_text("{}", encoding="utf-8")
                return proc

            build_result = mock.Mock(return_value={"runId": "main-over-jpg-capped-r1"})
            with (
                mock.patch.object(w2, "StaticServer", return_value=server),
                mock.patch.object(w2, "build_webview2_harness", return_value=out / "fake.exe"),
                mock.patch.object(w2, "webview2_process_table", side_effect=[{}, table, table]),
                mock.patch.object(w2, "webview2_process_record", return_value=None),
                mock.patch.object(w2, "build_run_result", build_result),
                mock.patch.object(w2.subprocess, "Popen", side_effect=fake_popen),
                mock.patch.object(w2.os, "kill") as kill,
            ):
                result = w2.run_webview2_once("main-over-jpg", "capped", 1, out, runs, 1.0)
            self.assertEqual(result, {"runId": "main-over-jpg-capped-r1"})
            measure = build_result.call_args.args[5]
            self.assertIsNone(measure["host"]["peakWorkingSet"])
            self.assertEqual(measure["attribution"], "user-data-dir")
            kill.assert_called_once_with(501, w2.signal.SIGTERM)
            server.close.assert_called_once()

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
    def test_webview2_subcommand_defaults_to_three_repeats(self) -> None:
        parser = cli.build_parser()
        args = parser.parse_args(["webview2"])
        self.assertEqual(args.command, "webview2")
        self.assertEqual(args.repeats, 3)
        for invalid in ("0", "-1", "nan", "inf", "abc"):
            with self.assertRaises(SystemExit):
                parser.parse_args(["webview2", "--timeout", invalid])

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


if __name__ == "__main__":
    unittest.main()
