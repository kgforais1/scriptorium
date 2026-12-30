#!/usr/bin/env python3
"""Tests for the Phase 3 webview memory harness scripts."""

from __future__ import annotations

import hashlib
import http.client
import importlib.util
import json
import os
import sys
import tempfile
import time
import unittest
from pathlib import Path
from types import ModuleType
from unittest import mock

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
gtk_harness = _load_module(
    "webview_memory_webkitgtk_harness", SCRIPTS / "webview_memory_webkitgtk_harness.py"
)


def _http_get(port: int, path: str) -> tuple[int, bytes]:
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=10)
    try:
        conn.request("GET", path)
        response = conn.getresponse()
        return response.status, response.read()
    finally:
        conn.close()


class ExpectedTests(unittest.TestCase):
    def test_indicator_and_spreads(self) -> None:
        self.assertEqual(wm.pages_of_spread(0, 12), [0])
        self.assertEqual(wm.pages_of_spread(2, 12), [3, 4])
        self.assertEqual(wm.pages_of_spread(9, 12), [])
        self.assertEqual(wm.indicator_for(0, 12), "page 1 of 12")
        self.assertEqual(wm.indicator_for(2, 12), "pages 4–5 of 12")
        self.assertEqual(wm.indicator_for(9, 12), "no pages")

    def test_manifest_and_expected_counts(self) -> None:
        manifest = wm.build_manifest()
        self.assertEqual(len(manifest), 16)
        self.assertEqual(wm.expected_for("main-over-jpg", manifest), ("page 1 of 1", 1, False, 0))
        self.assertEqual(wm.expected_for("worker-over-png", manifest), ("page 1 of 2", 2, True, 1))
        self.assertEqual(
            wm.expected_for("prefetch-webp", manifest), ("pages 4–5 of 12", 8, True, 7)
        )
        self.assertEqual(wm.expected_for("exif-jpg", manifest), ("page 1 of 1", 1, False, 0))
        self.assertEqual(len(wm.case_names()), 16)
        self.assertNotIn("lastReadPage", manifest["prefetch-jpg"])
        self.assertEqual(
            wm.expected_worker_urls("worker-over-png", manifest),
            {"/fixtures/worker-over-png/p1.png"},
        )
        self.assertEqual(
            wm.expected_worker_urls("prefetch-webp", manifest),
            {f"/fixtures/prefetch-webp/p{i:02d}.webp" for i in range(1, 8)},
        )
        self.assertEqual(wm.expected_worker_urls("main-over-jpg", manifest), set())
        self.assertEqual(wm.expected_worker_urls("exif-jpg", manifest), set())
        for case in wm.case_names():
            self.assertEqual(
                len(wm.expected_worker_urls(case, manifest)),
                wm.expected_for(case, manifest)[3],
            )

    def test_render_stub_embeds_config(self) -> None:
        stub = wm.render_stub("worker-over-jpg")
        self.assertNotIn("__CFG__", stub)
        self.assertIn('"bookDir": "worker-over-jpg"', stub)
        self.assertIn("window.__phase3Status", stub)
        self.assertIn("ArrowRight", wm.render_stub("prefetch-jpg"))


class FixtureTests(unittest.TestCase):
    def test_insert_exif_orientation(self) -> None:
        jpeg = b"\xff\xd8\xff\xd9"
        tagged = wm.insert_exif_orientation(jpeg, 6)
        self.assertTrue(tagged.startswith(b"\xff\xd8\xff\xe1"))
        self.assertIn(b"Exif\x00\x00", tagged)
        self.assertIn(b"\x12\x01\x03\x00\x01\x00\x00\x00\x06\x00\x00\x00", tagged)
        self.assertTrue(tagged.endswith(b"\xff\xd9"))
        with self.assertRaises(ValueError):
            wm.insert_exif_orientation(b"not jpeg")

    def test_create_fixture_books_links_all_pages(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            sources = root / "sources"
            sources.mkdir()
            for name in (
                "oversized.jpg",
                "oversized.png",
                "oversized.webp",
                "under.jpg",
                "under.png",
                "under.webp",
                "anchor.jpg",
                "anchor.png",
                "anchor.webp",
            ):
                (sources / name).write_bytes(name.encode())
            (sources / "orient6.jpg").write_bytes(b"orientation6")
            fixtures = root / "fixtures"
            manifest = wm.build_manifest()
            wm.create_fixture_books(sources, fixtures, manifest)
            self.assertEqual((fixtures / "main-over-jpg" / "p0.jpg").read_bytes(), b"oversized.jpg")
            self.assertEqual((fixtures / "worker-under-png" / "p0.png").read_bytes(), b"anchor.png")
            self.assertEqual((fixtures / "worker-under-png" / "p1.png").read_bytes(), b"under.png")
            self.assertEqual((fixtures / "exif-jpg" / "p0.jpg").read_bytes(), b"orientation6")
            self.assertEqual(len(list((fixtures / "prefetch-webp").iterdir())), 12)
            self.assertEqual(len(wm.fixture_hashes(fixtures)), 55)

    def test_magick_command_shapes(self) -> None:
        cmd = wm._magick_command((10, 20), "anchor.jpg", Path("a.jpg"), "magick")
        self.assertEqual(cmd[:4], ["magick", "-size", "10x20", "xc:#808080"])
        png = wm._magick_command((10, 20), "under.png", Path("u.png"), "magick")
        self.assertEqual(png[-1], "PNG24:u.png")
        webp = wm._magick_command((10, 20), "oversized.webp", Path("o.webp"), "magick")
        self.assertIn("-quality", webp)


class ServerTests(unittest.TestCase):
    def _make_tree(self, root: Path) -> tuple[Path, Path]:
        dist = root / "dist"
        (dist / "assets").mkdir(parents=True)
        (dist / "index.html").write_text("<html>index</html>", encoding="utf-8")
        (dist / "assets" / "app.js").write_text("app();", encoding="utf-8")
        (dist / "assets" / "decodeWorker-abc.js").write_text("worker();", encoding="utf-8")
        fixtures = root / "fixtures"
        fixtures.mkdir()
        (fixtures / "a.jpg").write_bytes(b"image")
        return dist, fixtures

    def test_serves_spa_assets_fixtures_and_worker_shim(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            dist, fixtures = self._make_tree(root)
            shim = root / "shim.js"
            shim.write_text("shim();", encoding="utf-8")
            with wm.StaticServer(dist, fixtures, shim) as server:
                self.assertEqual(_http_get(server.port, "/"), (200, b"<html>index</html>"))
                self.assertEqual(_http_get(server.port, "/assets/app.js"), (200, b"app();"))
                status, worker = _http_get(server.port, "/assets/decodeWorker-abc.js")
                self.assertEqual(status, 200)
                self.assertTrue(worker.startswith(b"shim();"))
                self.assertTrue(worker.endswith(b"worker();"))
                self.assertEqual(_http_get(server.port, "/fixtures/a.jpg"), (200, b"image"))
                self.assertEqual(
                    wm.fixture_hashes(fixtures)["a.jpg"],
                    hashlib.sha256(b"image").hexdigest(),
                )
                self.assertEqual(_http_get(server.port, "/assets/missing.js")[0], 404)
                self.assertEqual(_http_get(server.port, "/fixtures/../index.html")[0], 404)
                self.assertTrue(any(r["kind"] == "fixture" for r in server.requests))

    def test_fixture_hashes_use_posix_keys(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            nested = root / "fixtures" / "nested"
            nested.mkdir(parents=True)
            (nested / "page.jpg").write_bytes(b"nested")
            hashes = wm.fixture_hashes(root / "fixtures")
            self.assertIn("nested/page.jpg", hashes)
            self.assertNotIn("nested\\page.jpg", hashes)

    def test_reports_hash_mismatch_and_blank(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            dist, fixtures = self._make_tree(root)
            with wm.StaticServer(dist, fixtures, fixtures / "none.js") as server:
                (fixtures / "a.jpg").write_bytes(b"changed")
                self.assertEqual(_http_get(server.port, "/fixtures/a.jpg"), (200, b"changed"))
                self.assertIn("a.jpg", server.mismatches)
                status, body = _http_get(server.port, "/__blank")
                self.assertEqual(status, 200)
                self.assertIn(b"blank", body)


class CliTests(unittest.TestCase):
    def test_selected_cases_and_builds(self) -> None:
        self.assertEqual(len(cli.selected_cases("all")), 16)
        self.assertEqual(
            cli.selected_cases("main-over-jpg, exif-jpg"), ["main-over-jpg", "exif-jpg"]
        )
        with self.assertRaises(SystemExit):
            cli.selected_cases("nope")
        with self.assertRaises(SystemExit):
            cli.selected_cases(",")
        self.assertEqual(cli.selected_builds("baseline"), ["baseline"])
        with self.assertRaises(SystemExit):
            cli.selected_builds("other")
        with self.assertRaises(SystemExit):
            cli.selected_builds(",")

    def test_parse_size_and_parser(self) -> None:
        self.assertEqual(cli.parse_size_number("1.5", "G"), int(1.5 * 1024**3))
        self.assertEqual(cli.parse_size_number("512", "K"), 512 * 1024)
        parser = cli.build_parser()
        args = parser.parse_args(["wkwebview", "--cases", "exif-jpg", "--repeats", "1"])
        self.assertEqual(args.command, "wkwebview")
        self.assertEqual(args.cases, "exif-jpg")
        self.assertEqual(args.repeats, 1)
        prepared = parser.parse_args(["prepare"])
        self.assertEqual(prepared.baseline_ref, "167e454")
        self.assertEqual(prepared.out, str(wm.DEFAULT_OUT))
        cases = (
            (["--out", "top", "prepare"], "top"),
            (["prepare", "--out", "sub"], "sub"),
            (["--out", "top", "wkwebview"], "top"),
            (["wkwebview", "--out", "sub"], "sub"),
            (["webkitgtk", "--out", "sub"], "sub"),
        )
        for argv, expected in cases:
            self.assertEqual(parser.parse_args(argv).out, expected)
        for invalid in ("0", "-1", "abc"):
            with self.assertRaises(SystemExit):
                parser.parse_args(["wkwebview", "--repeats", invalid])

    def test_link_node_modules_and_peak_label(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            src = Path(tmp) / "baseline"
            src.mkdir()
            cli.link_node_modules(src)
            link = src / "node_modules"
            self.assertTrue(link.is_symlink() or (cli._is_windows() and link.is_dir()))
            self.assertEqual(link.resolve(), (ROOT / "node_modules").resolve())
            cli.link_node_modules(src)
            self.assertTrue(link.is_symlink() or (cli._is_windows() and link.is_dir()))
        with (
            tempfile.TemporaryDirectory() as tmp,
            mock.patch.object(cli, "_is_windows", return_value=True),
            mock.patch.object(cli.subprocess, "run") as run,
        ):
            src = Path(tmp) / "A&B"
            src.mkdir()
            cli.link_node_modules(src)
            command = run.call_args.args[0]
            self.assertTrue(command.startswith("cmd /c mklink /J "))
            self.assertIn(f'"{src / "node_modules"}"', command)
            self.assertIn(f'"{ROOT / "node_modules"}"', command)
            self.assertIn("A&B", command)
        with (
            tempfile.TemporaryDirectory() as tmp,
            mock.patch.object(cli, "_is_windows", return_value=True),
            mock.patch.object(cli.subprocess, "run") as run,
        ):
            src = Path(tmp) / "baseline"
            existing = src / "node_modules"
            existing.mkdir(parents=True)
            (existing / "package.json").write_text("{}", encoding="utf-8")
            cli.link_node_modules(src)
            self.assertFalse(existing.exists())
            run.assert_called_once()
        self.assertEqual(
            cli._wk_peak_label({"measure": {"webContent": [{"lifetimeMax": 1024**3}]}}),
            "  peak=1024.0 MiB",
        )
        self.assertEqual(
            cli._wk_peak_label({"measure": {"webContent": []}}),
            "  unavailable WebContent peak (processes=0)",
        )
        self.assertEqual(
            cli._wk_peak_label({"measure": {"webContent": [{"lifetimeMax": 0}]}}),
            "  unavailable WebContent peak",
        )

    def test_windows_reparse_helper(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "dir"
            path.mkdir()
            attrs = mock.Mock(st_file_attributes=0x400)
            with mock.patch.object(cli.os, "lstat", return_value=attrs):
                self.assertTrue(cli._is_windows_reparse_dir(path))
            attrs = mock.Mock(st_file_attributes=0x10)
            with mock.patch.object(cli.os, "lstat", return_value=attrs):
                self.assertFalse(cli._is_windows_reparse_dir(path))
            with mock.patch.object(cli.os, "lstat", side_effect=OSError("missing")):
                self.assertFalse(cli._is_windows_reparse_dir(path))

    def test_gtk_bind_host_prefers_bridge_gateway_and_falls_back(self) -> None:
        ok_run = mock.Mock(stdout="172.17.0.1\n")
        fail_run = mock.Mock(stdout="172.17.0.1\n")
        with (
            mock.patch.object(cli.subprocess, "run", return_value=ok_run),
            mock.patch.object(cli.socket, "socket") as sock,
        ):
            self.assertEqual(cli._gtk_bind_host(), "172.17.0.1")
            sock.return_value.__enter__.return_value.bind.return_value = None
        with (
            mock.patch.object(cli.subprocess, "run", return_value=fail_run),
            mock.patch.object(cli.socket, "socket") as sock,
        ):
            sock.return_value.__enter__.return_value.bind.side_effect = OSError("no route")
            self.assertEqual(cli._gtk_bind_host(), "127.0.0.1")
        with mock.patch.object(cli.subprocess, "run", return_value=mock.Mock(stdout="\n")):
            self.assertEqual(cli._gtk_bind_host(), "127.0.0.1")

    def test_compile_wk_harness_returns_absolute_path(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            old_cwd = os.getcwd()
            os.chdir(tmp)
            try:
                binary = Path("wk-harness-bin")
                binary.write_text("stub", encoding="utf-8")
                future = time.time() + 60
                os.utime(binary, (future, future))
                self.assertEqual(cli.compile_wk_harness(Path(".")), binary.resolve())
            finally:
                os.chdir(old_cwd)

    def test_generate_fixtures_requires_magick(self) -> None:
        with mock.patch.object(wm.shutil, "which", return_value=None):
            with self.assertRaises(RuntimeError):
                wm.generate_fixtures(Path("tmp/never-used"))

    def test_rusage_unavailable_without_libproc(self) -> None:
        with mock.patch.object(cli, "LIBPROC", None):
            self.assertIsNone(cli.rusage_info(1))


class GtkHarnessTests(unittest.TestCase):
    def _args(self, result: Path, timeout: str = "10") -> list[str]:
        return [
            "http://127.0.0.1:1/",
            "stub.js",
            str(result),
            timeout,
            "1280",
            "820",
            "page 1 of 1",
            "1",
            "0",
            "1000",
            "0",
        ]

    def test_write_result_and_timeout(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            result = Path(tmp) / "out.json"
            harness = gtk_harness.Harness(self._args(result), None, None, None)
            self.assertTrue(harness.write_result("first"))
            self.assertTrue(harness.wrote)
            self.assertFalse(harness.write_result("second"))
            self.assertEqual(result.read_text(), "first")
            self.assertEqual(list(Path(tmp).glob(".out.json.*.tmp")), [])
            timeout = gtk_harness.Harness(self._args(Path(tmp) / "t.json"), None, None, None)
            timeout.last_status = '{"ready": "true"}'
            self.assertTrue(timeout.on_timeout())
            self.assertTrue(json.loads((Path(tmp) / "t.json").read_text())["timeout"])

    def test_write_failure_does_not_mark_complete_and_timeout_uses_ms(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            result = Path(tmp) / "out.json"
            harness = gtk_harness.Harness(self._args(result), None, None, None)
            with mock.patch.object(gtk_harness.os, "replace", side_effect=OSError("disk full")):
                self.assertFalse(harness.write_result("first"))
            self.assertFalse(harness.wrote)
            self.assertEqual(list(Path(tmp).glob(".out.json.*.tmp")), [])
            self.assertTrue(harness.write_result("second"))
            self.assertTrue(harness.wrote)
            self.assertEqual(result.read_text(), "second")
            fractional = gtk_harness.Harness(self._args(result, timeout="0.5"), None, None, None)
            self.assertEqual(fractional.timeout_ms(), 500)

    def test_timeout_outcome_survives_publication_failure(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            result = Path(tmp) / "out.json"
            harness = gtk_harness.Harness(self._args(result), None, None, None)
            harness.last_status = '{"ready": "true"}'
            with mock.patch.object(gtk_harness.os, "replace", side_effect=OSError("disk full")):
                self.assertFalse(harness.on_timeout())
            self.assertFalse(harness.wrote)
            self.assertIsNotNone(harness.timeout_payload)
            self.assertEqual(list(Path(tmp).glob(".out.json.*.tmp")), [])
            harness.write_result('{"clean": true}')
            self.assertFalse(result.exists())
            self.assertTrue(harness.on_timeout())
            self.assertTrue(harness.wrote)
            data = json.loads(result.read_text())
            self.assertTrue(data["timeout"])
            self.assertEqual(data["status"], {"ready": "true"})

    def test_handle_status_waits_for_quiet_and_finishes(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            harness = gtk_harness.Harness(self._args(Path(tmp) / "out.json"), None, None, None)
            finished: list[object] = []
            harness.finish = lambda wv: finished.append(wv)
            status = {
                "ready": "true",
                "turning": "false",
                "indicator": "page 1 of 1",
                "loaded": 1,
                "inflight": 0,
                "workerPages": 0,
                "workerReady": False,
                "activity": 1,
            }
            view = object()
            harness.handle_status(view, json.dumps(status))
            self.assertEqual(finished, [])
            harness.quiet_s = 0
            harness.handle_status(view, json.dumps(status))
            self.assertEqual(finished, [view])
            harness.handle_status(view, "not json")
            self.assertEqual(finished, [view])

    def test_main_usage(self) -> None:
        with self.assertRaises(SystemExit) as raised:
            gtk_harness.main([])
        self.assertEqual(raised.exception.code, 2)


def _valid_worker_result() -> dict[str, object]:
    return {
        "runId": "worker-over-jpg-capped-r1",
        "case": "worker-over-jpg",
        "build": "capped",
        "repeat": 1,
        "expected": {
            "indicator": "page 1 of 2",
            "loaded": 2,
            "requireWorker": True,
            "workerPages": 1,
        },
        "js": {
            "indicator": "page 1 of 2",
            "ready": "true",
            "turning": "false",
            "loads": [
                ["/fixtures/worker-over-jpg/p0.jpg", "main"],
                ["/fixtures/worker-over-jpg/p1.jpg", "worker"],
            ],
            "workers": [
                {
                    "requests": [
                        {
                            "msg": {
                                "type": "decode",
                                "id": 1,
                                "url": "/fixtures/worker-over-jpg/p1.jpg",
                            }
                        }
                    ],
                    "replies": [{"type": "ready", "ok": True}, {"type": "page", "id": 1}],
                    "errors": [],
                    "events": [],
                }
            ],
            "jsErrors": [],
        },
        "server": {
            "fixtureRequests": [
                {"path": "/fixtures/worker-over-jpg/p0.jpg", "sha_ok": True},
                {"path": "/fixtures/worker-over-jpg/p1.jpg", "sha_ok": True},
            ],
            "mismatches": [],
        },
        "measure": {"webContent": [{"pid": 1, "lifetimeMax": 1024**3}]},
    }


def _valid_prefetch_result() -> dict[str, object]:
    worker_pages = [f"p{i:02d}.jpg" for i in range(1, 8)]
    return {
        "runId": "prefetch-jpg-capped-r1",
        "case": "prefetch-jpg",
        "build": "capped",
        "repeat": 1,
        "expected": {
            "indicator": "pages 4–5 of 12",
            "loaded": 8,
            "requireWorker": True,
            "workerPages": 7,
        },
        "js": {
            "indicator": "pages 4–5 of 12",
            "ready": "true",
            "turning": "false",
            "loads": [["/fixtures/prefetch-jpg/p00.jpg", "main"]]
            + [[f"/fixtures/prefetch-jpg/{page}", "worker"] for page in worker_pages],
            "workers": [
                {
                    "requests": [
                        {
                            "msg": {
                                "type": "decode",
                                "id": index,
                                "url": f"/fixtures/prefetch-jpg/{page}",
                            }
                        }
                        for index, page in enumerate(worker_pages, start=1)
                    ],
                    "replies": [{"type": "ready", "ok": True}]
                    + [{"type": "page", "id": index} for index in range(1, len(worker_pages) + 1)],
                    "errors": [],
                    "events": [],
                }
            ],
            "jsErrors": [],
        },
        "server": {
            "fixtureRequests": [
                {"path": f"/fixtures/prefetch-jpg/p{i:02d}.jpg", "sha_ok": True} for i in range(8)
            ],
            "mismatches": [],
        },
        "measure": {"webContent": [{"pid": 1, "lifetimeMax": 1024**3}]},
    }


def _mutated_result(mutator) -> dict[str, object]:
    result = _valid_worker_result()
    mutator(result)
    return result


def _mutated_prefetch_result(mutator) -> dict[str, object]:
    result = _valid_prefetch_result()
    mutator(result)
    return result


class ValidationTests(unittest.TestCase):
    def test_valid_result_has_no_errors(self) -> None:
        self.assertEqual(wm.validate_result(_valid_worker_result()), [])
        self.assertEqual(wm.validate_result(_valid_prefetch_result()), [])

    def test_timeout_and_snapshot_failures_are_invalid(self) -> None:
        for field in ("timeout", "snapshot_error", "webprocess_exited", "navigation_error"):
            result = _mutated_result(lambda item, name=field: item["js"].__setitem__(name, True))
            self.assertIn(field, wm.validate_result(result))
        bad_js = _valid_worker_result()
        bad_js["js"] = ["not a dict"]
        self.assertEqual(wm.validate_result(bad_js), ["missing JS snapshot"])

    def test_worker_ready_page_replies_and_fallback_are_validated(self) -> None:
        bad_ready = _mutated_result(
            lambda item: item["js"]["workers"][0]["replies"][0].__setitem__("ok", False)
        )
        self.assertIn("worker not ready", wm.validate_result(bad_ready))
        missing_page = _mutated_result(
            lambda item: item["js"]["workers"][0].__setitem__(
                "replies", [{"type": "ready", "ok": True}]
            )
        )
        self.assertIn("missing worker page replies", wm.validate_result(missing_page))
        error_reply = _mutated_result(
            lambda item: item["js"]["workers"][0]["replies"].append({"type": "error"})
        )
        self.assertIn("worker errors", wm.validate_result(error_reply))
        duplicate = _mutated_prefetch_result(
            lambda item: item["js"]["workers"][0].__setitem__(
                "replies",
                [{"type": "ready", "ok": True}]
                + [{"type": "page", "id": index} for index in (1, 2, 3, 4, 5, 6, 6)],
            )
        )
        self.assertIn("missing worker page replies", wm.validate_result(duplicate))
        wrong_url = _mutated_result(
            lambda item: item["js"]["workers"][0]["requests"][0]["msg"].__setitem__(
                "url", "/fixtures/worker-over-jpg/p0.jpg"
            )
        )
        wrong_errors = wm.validate_result(wrong_url)
        self.assertIn("missing worker page replies", wrong_errors)
        self.assertIn("unexpected worker page replies", wrong_errors)
        zero_expected = _mutated_result(lambda item: item.__setitem__("case", "exif-jpg"))
        self.assertIn("unexpected worker page replies", wm.validate_result(zero_expected))
        unmatched = _mutated_result(
            lambda item: item["js"]["workers"][0]["replies"].append({"type": "page", "id": 9})
        )
        self.assertIn("unmatched worker page reply", wm.validate_result(unmatched))
        fallback = _mutated_result(lambda item: item["js"]["loads"][1].__setitem__(1, "main"))
        self.assertIn("worker fallback to main-thread decode", wm.validate_result(fallback))
        js_error = _mutated_result(lambda item: item["js"].__setitem__("jsErrors", ["boom"]))
        self.assertIn("page JS errors", wm.validate_result(js_error))
        console_error = _mutated_result(
            lambda item: item["js"].__setitem__("consoleErrors", ["AUTO_TURN_ERROR"])
        )
        self.assertIn("page console errors", wm.validate_result(console_error))
        wrong_indicator = _mutated_result(
            lambda item: item["js"].__setitem__("indicator", "page 2 of 2")
        )
        self.assertIn("unexpected indicator", wm.validate_result(wrong_indicator))

    def test_fixture_hash_and_count_errors_are_validated(self) -> None:
        mismatch = _mutated_result(lambda item: item["server"].__setitem__("mismatches", ["a.jpg"]))
        self.assertIn("fixture hash mismatch", wm.validate_result(mismatch))
        bad_sha = _mutated_result(
            lambda item: item["server"]["fixtureRequests"][0].__setitem__("sha_ok", False)
        )
        self.assertIn("fixture sha mismatch", wm.validate_result(bad_sha))
        missing = _mutated_result(lambda item: item["server"].__setitem__("fixtureRequests", []))
        self.assertIn("missing fixture requests", wm.validate_result(missing))

    def test_measurement_must_have_a_usable_peak(self) -> None:
        no_web = _mutated_result(lambda item: item["measure"].__setitem__("webContent", []))
        self.assertEqual(wm.validate_result(no_web), ["no WebContent peak measurement"])
        no_peak = _mutated_result(
            lambda item: item["measure"]["webContent"][0].__setitem__("lifetimeMax", 0)
        )
        self.assertEqual(wm.validate_result(no_peak), ["no usable WebContent peak measurement"])
        two_web = _mutated_result(
            lambda item: item["measure"]["webContent"].append({"pid": 2, "lifetimeMax": 1024**3})
        )
        self.assertEqual(wm.validate_result(two_web), ["expected one WebContent process, found 2"])
        observed_ok = _mutated_result(
            lambda item: item["measure"].__setitem__("webContentObserved", [1])
        )
        self.assertEqual(wm.validate_result(observed_ok), [])
        observed_extra = _mutated_result(
            lambda item: item["measure"].__setitem__("webContentObserved", [1, 2])
        )
        self.assertEqual(
            wm.validate_result(observed_extra),
            ["WebContent process identity ambiguous or exited"],
        )
        observed_exited = _mutated_result(
            lambda item: item["measure"].__setitem__("webContentObserved", [2])
        )
        self.assertEqual(
            wm.validate_result(observed_exited),
            ["WebContent process identity ambiguous or exited"],
        )
        gtk_empty = _mutated_result(
            lambda item: item.__setitem__(
                "measure", {"metric": "VmHWM (peak RSS)", "webKitWebProcess": []}
            )
        )
        self.assertEqual(wm.validate_result(gtk_empty), ["no WebKitWebProcess VmHWM measurement"])
        gtk_bad_hwm = _mutated_result(
            lambda item: item.__setitem__(
                "measure",
                {"metric": "VmHWM (peak RSS)", "webKitWebProcess": [{"Name": "WebKitWebProces"}]},
            )
        )
        self.assertEqual(wm.validate_result(gtk_bad_hwm), ["no usable VmHWM measurement"])
        gtk_ok = _mutated_result(
            lambda item: item.__setitem__(
                "measure",
                {
                    "metric": "VmHWM (peak RSS)",
                    "webKitWebProcess": [{"Name": "WebKitWebProces", "VmHWM": " 1234 kB"}],
                },
            )
        )
        self.assertEqual(wm.validate_result(gtk_ok), [])

    def test_matrix_rejects_invalid_runs_before_aggregation(self) -> None:
        invalid = _mutated_result(lambda item: item["js"].__setitem__("timeout", True))
        invalid["validationErrors"] = wm.validate_result(invalid)
        with (
            tempfile.TemporaryDirectory() as tmp,
            mock.patch.object(cli, "run_wk_once", return_value=invalid),
        ):
            results: list[dict[str, object]] = []
            count = cli._run_wk_jobs([("exif-jpg", 1, "capped")], Path(tmp), 1.0, results)
            self.assertEqual(count, 1)
            self.assertEqual(results, [])
        with (
            tempfile.TemporaryDirectory() as tmp,
            mock.patch.object(cli, "run_gtk_once", return_value=invalid),
        ):
            results = []
            count = cli._run_gtk_jobs([("exif-jpg", 1, "capped")], Path(tmp), 1.0, results)
            self.assertEqual(count, 1)
            self.assertEqual(results, [])

    def test_matrix_records_missing_result_and_continues(self) -> None:
        valid = _valid_worker_result()
        valid["validationErrors"] = wm.validate_result(valid)
        jobs = [("worker-over-jpg", 1, "capped"), ("worker-over-jpg", 2, "capped")]
        with (
            tempfile.TemporaryDirectory() as tmp,
            mock.patch.object(cli, "run_wk_once", side_effect=[RuntimeError("no result"), valid]),
        ):
            results: list[dict[str, object]] = []
            count = cli._run_wk_jobs(jobs, Path(tmp), 1.0, results)
            self.assertEqual(count, 1)
            self.assertEqual(len(results), 1)
        valid_gtk = _mutated_result(
            lambda item: item.__setitem__(
                "measure",
                {
                    "metric": "VmHWM (peak RSS)",
                    "webKitWebProcess": [{"Name": "WebKitWebProces", "VmHWM": " 1234 kB"}],
                },
            )
        )
        valid_gtk["validationErrors"] = wm.validate_result(valid_gtk)
        with (
            tempfile.TemporaryDirectory() as tmp,
            mock.patch.object(
                cli, "run_gtk_once", side_effect=[RuntimeError("no result"), valid_gtk]
            ),
        ):
            results = []
            count = cli._run_gtk_jobs(jobs, Path(tmp), 1.0, results)
            self.assertEqual(count, 1)
            self.assertEqual(len(results), 1)


if __name__ == "__main__":
    unittest.main()
