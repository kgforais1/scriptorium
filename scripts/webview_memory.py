#!/usr/bin/env python3
"""Shared definitions for the Phase 3 webview memory measurement harness.

The harness measures huge-scan decoding in the real reader frontend under a system
webview. This module holds the fixture layout, expected settle conditions, stub renderer,
fixture generator, and the static server used by the host drivers.
"""

from __future__ import annotations

import hashlib
import http.server
import json
import os
import shutil
import subprocess
import threading
import time
from pathlib import Path
from typing import Any

ROOT = Path(__file__).resolve().parents[1]
DEFAULT_OUT = ROOT / "tmp" / "phase3-measure"
STUB_TEMPLATE = Path(__file__).with_name("webview_memory_stub.js")
WORKER_SHIM = Path(__file__).with_name("webview_memory_worker_shim.js")

OVER_SIZE = (10000, 14000)
UNDER_SIZE = (4000, 5600)
ANCHOR_SIZE = (1000, 1400)
FORMATS = ("jpg", "png", "webp")
HTML_TYPE = "text/html; charset=utf-8"
GRADIENT = "gradient:#203040-#e8dcc8"


def pages_of_spread(spread: int, page_count: int) -> list[int]:
    """Return the zero-based page indexes shown in a spread."""
    return [p for p in (2 * spread - 1, 2 * spread) if 0 <= p < page_count]


def indicator_for(spread: int, page_count: int) -> str:
    """Return the reader header indicator text for a spread."""
    pages = pages_of_spread(spread, page_count)
    if not pages:
        return "no pages"
    rng = str(pages[0] + 1) if len(pages) == 1 else f"{pages[0] + 1}–{pages[-1] + 1}"
    noun = "pages" if len(pages) > 1 else "page"
    return f"{noun} {rng} of {page_count}"


def build_manifest() -> dict[str, dict[str, Any]]:
    """Return the fixture book definitions keyed by case name."""
    manifest: dict[str, dict[str, Any]] = {}
    for fmt in FORMATS:
        manifest[f"main-over-{fmt}"] = {
            "pages": [{"file": f"p0.{fmt}", "width": OVER_SIZE[0], "height": OVER_SIZE[1]}],
            "mode": "main",
            "kind": "over",
        }
        manifest[f"main-under-{fmt}"] = {
            "pages": [{"file": f"p0.{fmt}", "width": UNDER_SIZE[0], "height": UNDER_SIZE[1]}],
            "mode": "main",
            "kind": "under",
        }
        manifest[f"worker-over-{fmt}"] = {
            "pages": [
                {"file": f"p0.{fmt}", "width": ANCHOR_SIZE[0], "height": ANCHOR_SIZE[1]},
                {"file": f"p1.{fmt}", "width": OVER_SIZE[0], "height": OVER_SIZE[1]},
            ],
            "mode": "worker",
            "kind": "over",
        }
        manifest[f"worker-under-{fmt}"] = {
            "pages": [
                {"file": f"p0.{fmt}", "width": ANCHOR_SIZE[0], "height": ANCHOR_SIZE[1]},
                {"file": f"p1.{fmt}", "width": UNDER_SIZE[0], "height": UNDER_SIZE[1]},
            ],
            "mode": "worker",
            "kind": "under",
        }
        manifest[f"prefetch-{fmt}"] = {
            "pages": [
                {"file": f"p{i:02d}.{fmt}", "width": OVER_SIZE[0], "height": OVER_SIZE[1]}
                for i in range(12)
            ],
            "mode": "prefetch",
            "kind": "over",
        }
    manifest["exif-jpg"] = {
        "pages": [{"file": "p0.jpg", "width": OVER_SIZE[0], "height": OVER_SIZE[1]}],
        "mode": "exif",
        "kind": "exif",
    }
    return manifest


def expected_for(
    case: str, manifest: dict[str, dict[str, Any]] | None = None
) -> tuple[str, int, bool, int]:
    """Return expected (indicator, page loads, worker required, worker page replies)."""
    books = manifest if manifest is not None else build_manifest()
    cfg = books[case]
    mode = cfg["mode"]
    page_count = len(cfg["pages"])
    if mode == "prefetch":
        return indicator_for(2, page_count), 8, True, 7
    spread = (cfg.get("lastReadPage", 0) + 1) // 2
    indicator = indicator_for(spread, page_count)
    if mode == "worker":
        return indicator, 2, True, 1
    return indicator, 1, False, 0


def expected_worker_urls(case: str, manifest: dict[str, dict[str, Any]] | None = None) -> set[str]:
    """Return the exact fixture URLs the worker must decode for a case."""
    books = manifest if manifest is not None else build_manifest()
    cfg = books.get(case)
    if cfg is None:
        return set()
    if cfg["mode"] == "worker":
        targets = cfg["pages"][1:2]
    elif cfg["mode"] == "prefetch":
        targets = cfg["pages"][1:8]
    else:
        targets = []
    return {f"/fixtures/{case}/{target['file']}" for target in targets}


def _worker_decode_urls(worker: dict[str, Any]) -> dict[object, str]:
    urls: dict[object, str] = {}
    for request in worker.get("requests", []):
        message = request.get("msg") or {}
        ident = message.get("id")
        if message.get("type") == "decode" and isinstance(ident, int):
            urls[ident] = str(message.get("url") or "").split("?", 1)[0]
    return urls


def _worker_replies(worker: dict[str, Any], page_urls: set[str]) -> tuple[int, int, bool]:
    decode_urls = _worker_decode_urls(worker)
    unmatched = 0
    errors = len(worker.get("errors", []))
    ready = False
    for reply in worker.get("replies", []):
        kind = reply.get("type")
        if kind == "page":
            url = decode_urls.get(reply.get("id"))
            if url and url.startswith("/fixtures/"):
                page_urls.add(url)
            else:
                unmatched += 1
        elif kind == "error":
            errors += 1
        elif kind == "ready" and reply.get("ok") is True:
            ready = True
    return unmatched, errors, ready


def _worker_stats(js: dict[str, Any]) -> tuple[set[str], int, int, bool, int]:
    page_urls: set[str] = set()
    unmatched = 0
    errors = 0
    ready = False
    for worker in js.get("workers") or []:
        worker_unmatched, worker_errors, worker_ready = _worker_replies(worker, page_urls)
        unmatched += worker_unmatched
        errors += worker_errors
        ready = ready or worker_ready
    main_loads = sum(1 for _url, path in (js.get("loads") or []) if path == "main")
    return page_urls, unmatched, errors, ready, main_loads


def _snapshot_errors(js: dict[str, Any], expected: dict[str, Any]) -> list[str]:
    errors = [
        key
        for key in (
            "timeout",
            "webprocess_exited",
            "snapshot_error",
            "navigation_error",
            "provisional_navigation_error",
        )
        if js.get(key)
    ]
    if js.get("indicator") != expected.get("indicator"):
        errors.append("unexpected indicator")
    if js.get("ready") != "true":
        errors.append("reader not ready")
    if js.get("turning") != "false":
        errors.append("still turning")
    loads = js.get("loads") or []
    if len({url for url, _path in loads}) < int(expected.get("loaded", 0)):
        errors.append("incomplete fixture page loads")
    if js.get("jsErrors"):
        errors.append("page JS errors")
    if js.get("consoleErrors"):
        errors.append("page console errors")
    return errors


def _worker_errors(js: dict[str, Any], expected: dict[str, Any], case: object) -> list[str]:
    page_urls, unmatched, worker_errors, worker_ready, main_loads = _worker_stats(js)
    expected_urls = expected_worker_urls(str(case or ""))
    errors: list[str] = []
    if expected_urls - page_urls:
        errors.append("missing worker page replies")
    if page_urls - expected_urls:
        errors.append("unexpected worker page replies")
    if unmatched:
        errors.append("unmatched worker page reply")
    if worker_errors:
        errors.append("worker errors")
    if expected.get("requireWorker"):
        if not worker_ready:
            errors.append("worker not ready")
        if main_loads > 1:
            errors.append("worker fallback to main-thread decode")
    return errors


def _server_errors(server: dict[str, Any], expected: dict[str, Any]) -> list[str]:
    errors: list[str] = []
    if server.get("mismatches"):
        errors.append("fixture hash mismatch")
    fixtures = server.get("fixtureRequests") or []
    if any(not item.get("sha_ok", False) for item in fixtures):
        errors.append("fixture sha mismatch")
    if len({item.get("path") for item in fixtures}) < int(expected.get("loaded", 0)):
        errors.append("missing fixture requests")
    return errors


def _webkitgtk_measure_errors(processes: list[dict[str, Any]]) -> list[str]:
    if not processes:
        return ["no WebKitWebProcess VmHWM measurement"]
    for process in processes:
        hwm = str(process.get("VmHWM", ""))
        if hwm.endswith("kB") and hwm.split()[0].isdigit() and int(hwm.split()[0]) > 0:
            return []
    return ["no usable VmHWM measurement"]


def _wkwebview_measure_errors(web: list[dict[str, Any]]) -> list[str]:
    if not web:
        return ["no WebContent peak measurement"]
    if len(web) != 1:
        return [f"expected one WebContent process, found {len(web)}"]
    peak = web[0].get("lifetimeMax")
    if isinstance(peak, int) and peak > 0:
        return []
    return ["no usable WebContent peak measurement"]


def _webcontent_identity_errors(measure: dict[str, Any], web: list[dict[str, Any]]) -> list[str]:
    observed = measure.get("webContentObserved")
    if observed is None:
        return []
    if len(observed) != 1 or [process.get("pid") for process in web] != observed:
        return ["WebContent process identity ambiguous or exited"]
    return []


def _webview2_measure_errors(processes: object) -> list[str]:
    """Return measurement errors for the WebView2 process records."""
    if not isinstance(processes, list) or any(
        not isinstance(process, dict) for process in processes
    ):
        return ["malformed WebView2 process records"]
    renderers = [process for process in processes if process.get("type") == "renderer"]
    if not renderers:
        return ["no WebView2 renderer peak measurement"]
    if any(
        type(process.get("peakWorkingSet")) is not int or process["peakWorkingSet"] <= 0
        for process in renderers
    ):
        return ["no usable WebView2 renderer peak"]
    return []


def _webview2_attribution_errors(measure: dict[str, Any]) -> list[str]:
    """Return attribution errors for a WebView2 measure block."""
    if measure.get("attribution") not in ("user-data-dir", "parent-pid"):
        return ["WebView2 process attribution ambiguous"]
    return []


def _measurement_errors(measure: dict[str, Any]) -> list[str]:
    if "webview2" in measure:
        errors = _webview2_measure_errors(measure.get("webview2"))
        errors.extend(_webview2_attribution_errors(measure))
        return errors
    if "webKitWebProcess" in measure:
        return _webkitgtk_measure_errors(measure.get("webKitWebProcess") or [])
    web = measure.get("webContent") or []
    errors = _wkwebview_measure_errors(web)
    errors.extend(_webcontent_identity_errors(measure, web))
    return errors


def validate_result(result: dict[str, Any]) -> list[str]:
    """Return validation errors for one measurement run; empty means usable."""
    js = result.get("js")
    if not isinstance(js, dict):
        return ["missing JS snapshot"]
    expected = result.get("expected") or {}
    errors = _snapshot_errors(js, expected)
    errors.extend(_worker_errors(js, expected, result.get("case")))
    errors.extend(_server_errors(result.get("server") or {}, expected))
    errors.extend(_measurement_errors(result.get("measure") or {}))
    return errors


def case_names() -> list[str]:
    """Return the case run order used by the measurement CLI."""
    order: list[str] = []
    for fmt in FORMATS:
        for prefix in ("main-over", "main-under", "worker-over", "worker-under", "prefetch"):
            order.append(f"{prefix}-{fmt}")
    order.append("exif-jpg")
    return order


def render_stub(case: str, manifest: dict[str, dict[str, Any]] | None = None) -> str:
    """Return the injected page script for one case."""
    books = manifest if manifest is not None else build_manifest()
    cfg = dict(books[case])
    cfg["bookDir"] = case
    cfg["quietMs"] = 1000
    cfg["timeoutMs"] = 90000
    template = STUB_TEMPLATE.read_text(encoding="utf-8")
    return template.replace("__CFG__", json.dumps(cfg))


def insert_exif_orientation(jpeg: bytes, orientation: int = 6) -> bytes:
    """Return JPEG bytes with a minimal EXIF APP1 orientation tag after SOI."""
    if not jpeg.startswith(b"\xff\xd8"):
        raise ValueError("not a JPEG")
    tiff = bytes(
        [
            0x49,
            0x49,
            0x2A,
            0x00,
            0x08,
            0x00,
            0x00,
            0x00,
            0x01,
            0x00,
            0x12,
            0x01,
            0x03,
            0x00,
            0x01,
            0x00,
            0x00,
            0x00,
            orientation & 0xFF,
            0x00,
            0x00,
            0x00,
            0x00,
            0x00,
            0x00,
            0x00,
        ]
    )
    payload = b"Exif\x00\x00" + tiff
    length = len(payload) + 2
    app1 = b"\xff\xe1" + length.to_bytes(2, "big") + payload
    return jpeg[:2] + app1 + jpeg[2:]


def _link_or_copy(source: Path, target: Path) -> None:
    target.parent.mkdir(parents=True, exist_ok=True)
    try:
        os.link(source, target)
    except OSError:
        shutil.copyfile(source, target)


def _fixture_source_name(case: str, kind: str, fmt: str) -> str:
    if case == "exif-jpg":
        return "orient6.jpg"
    return f"{'oversized' if kind == 'over' else 'under'}.{fmt}"


def create_fixture_books(
    sources: Path, fixtures: Path, manifest: dict[str, dict[str, Any]]
) -> None:
    """Create hard-linked fixture page files for every manifest book."""
    if fixtures.exists():
        shutil.rmtree(fixtures)
    fixtures.mkdir(parents=True)
    for case, cfg in manifest.items():
        kind = cfg["kind"]
        fmt = cfg["pages"][0]["file"].rsplit(".", 1)[-1]
        for index, page in enumerate(cfg["pages"]):
            if case.startswith("worker-") and index == 0:
                source_name = f"anchor.{fmt}"
            elif case.startswith("worker-"):
                source_name = f"{'oversized' if kind == 'over' else 'under'}.{fmt}"
            else:
                source_name = _fixture_source_name(case, kind, fmt)
            _link_or_copy(sources / source_name, fixtures / case / page["file"])


def _magick_command(size: tuple[int, int], target: str, out: Path, magick: str) -> list[str]:
    cmd = [magick, "-size", f"{size[0]}x{size[1]}"]
    if target.startswith("anchor"):
        cmd += ["xc:#808080"]
    else:
        cmd += [GRADIENT]
    if target == "anchor.png" or target == "oversized.png" or target == "under.png":
        cmd += [f"PNG24:{out}"]
    else:
        quality = "70" if target.startswith(("anchor", "under")) else "75"
        cmd += ["-quality", quality, str(out)]
    return cmd


def generate_fixtures(
    out_dir: Path = DEFAULT_OUT, magick: str = "magick"
) -> dict[str, dict[str, Any]]:
    """Generate fixture images and books under out_dir; return the manifest."""
    if shutil.which(magick) is None:
        raise RuntimeError(
            f"{magick} (ImageMagick) is required to generate oversized JPEG/PNG/WebP fixtures"
        )
    out_dir.mkdir(parents=True, exist_ok=True)
    sources = out_dir / "sources"
    sources.mkdir(parents=True, exist_ok=True)
    jobs = [
        ("oversized.jpg", OVER_SIZE),
        ("oversized.png", OVER_SIZE),
        ("oversized.webp", OVER_SIZE),
        ("under.jpg", UNDER_SIZE),
        ("under.png", UNDER_SIZE),
        ("under.webp", UNDER_SIZE),
        ("anchor.jpg", ANCHOR_SIZE),
        ("anchor.png", ANCHOR_SIZE),
        ("anchor.webp", ANCHOR_SIZE),
    ]
    for name, size in jobs:
        subprocess.run(_magick_command(size, name, sources / name, magick), check=True)
    (sources / "orient6.jpg").write_bytes(
        insert_exif_orientation((sources / "oversized.jpg").read_bytes())
    )
    manifest = build_manifest()
    create_fixture_books(sources, out_dir / "fixtures", manifest)
    (out_dir / "manifest.json").write_text(json.dumps(manifest, indent=2), encoding="utf-8")
    return manifest


def sha256_file(path: Path) -> str:
    """Return the hex SHA-256 of a file."""
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        while chunk := handle.read(1024 * 1024):
            digest.update(chunk)
    return digest.hexdigest()


def fixture_hashes(fixtures: Path) -> dict[str, str]:
    """Hash every generated fixture file relative to fixtures."""
    return {
        path.relative_to(fixtures).as_posix(): sha256_file(path)
        for path in fixtures.rglob("*")
        if path.is_file()
    }


def _build_routes(dist: Path, fixtures: Path) -> dict[str, tuple[Path, str, str]]:
    routes: dict[str, tuple[Path, str, str]] = {}
    for root, prefix, kind in ((dist, "/", "asset"), (fixtures, "/fixtures/", "fixture")):
        if not root.is_dir():
            continue
        for file in sorted(root.rglob("*")):
            if file.is_file():
                rel = file.relative_to(root).as_posix()
                routes[prefix + rel] = (file, kind, rel)
    return routes


class StaticServer:
    """Local static server for a production frontend and fixture pages."""

    def __init__(
        self,
        dist: Path,
        fixtures: Path,
        worker_shim: Path = WORKER_SHIM,
        host: str = "127.0.0.1",
        port: int = 0,
    ) -> None:
        self.dist = dist
        self.fixtures = fixtures
        self.worker_shim = worker_shim
        self.index = dist / "index.html"
        self.routes = _build_routes(dist, fixtures)
        self.hashes = fixture_hashes(fixtures)
        self.requests: list[dict[str, Any]] = []
        self.mismatches: list[str] = []
        self.httpd = self._make_server(host, port)
        self.port = self.httpd.server_address[1]
        self.thread = threading.Thread(target=self.httpd.serve_forever, daemon=True)
        self.thread.start()

    def _make_server(self, host: str, port: int) -> http.server.ThreadingHTTPServer:
        server = _OwnerHTTPServer((host, port), _StaticHandler)
        server.owner = self
        return server

    def close(self) -> None:
        """Stop the server and join its thread."""
        self.httpd.shutdown()
        self.httpd.server_close()
        self.thread.join(timeout=2)

    def __enter__(self) -> StaticServer:
        return self

    def __exit__(self, *_exc: object) -> None:
        self.close()


class _OwnerHTTPServer(http.server.ThreadingHTTPServer):
    owner: StaticServer


class _StaticHandler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *_args: object) -> None:
        return

    def do_GET(self) -> None:
        path = self.path.split("?", 1)[0]
        try:
            self._serve(path)
        except BrokenPipeError:
            pass

    def _owner(self) -> StaticServer:
        server: _OwnerHTTPServer = self.server  # type: ignore[assignment]
        return server.owner

    def _serve(self, path: str) -> None:
        owner = self._owner()
        if path == "/__blank":
            owner.requests.append({"t": time.time(), "path": path, "kind": "blank"})
            self._send(
                200,
                b"<!doctype html><meta charset=utf-8><title>blank</title>",
                HTML_TYPE,
            )
            return
        entry = owner.routes.get(path)
        kind = ""
        if entry is None:
            clean = path.lstrip("/")
            if (
                not clean.startswith(("assets/", "fixtures/"))
                and "/" not in clean
                and not Path(clean).suffix
                and owner.index.is_file()
            ):
                entry = (owner.index, "asset", "index.html")
                kind = "spa"
        if entry is None:
            self._not_found(path)
            return
        file, route_kind, rel = entry
        if route_kind == "fixture":
            self._serve_fixture(file, rel, path)
        else:
            self._serve_asset(file, path, kind or "asset")

    def _serve_fixture(self, file: Path, rel: str, request_path: str) -> None:
        owner = self._owner()
        data = file.read_bytes()
        ok = owner.hashes.get(rel) == hashlib.sha256(data).hexdigest()
        if not ok:
            owner.mismatches.append(rel)
        owner.requests.append(
            {"t": time.time(), "path": request_path, "kind": "fixture", "sha_ok": ok}
        )
        self._send(200, data, _image_type(file), no_store=True)

    def _serve_asset(self, file: Path, request_path: str, kind: str) -> None:
        owner = self._owner()
        data = file.read_bytes()
        if file.name.startswith("decodeWorker-") and file.suffix == ".js":
            data = owner.worker_shim.read_bytes() + b"\n" + data
        owner.requests.append({"t": time.time(), "path": request_path, "kind": kind})
        self._send(200, data, _asset_type(file), no_store=False)

    def _not_found(self, path: str) -> None:
        self._owner().requests.append({"t": time.time(), "path": path, "kind": "404"})
        self._send(404, b"not found", "text/plain; charset=utf-8")

    def _send(self, code: int, data: bytes, ctype: str, no_store: bool = True) -> None:
        self.send_response(code)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(data)))
        self.send_header("X-Content-Type-Options", "nosniff")
        if no_store:
            self.send_header("Cache-Control", "no-store")
        self.end_headers()
        # Route-table allowlist: request path is never used as a filesystem path.
        self.wfile.write(data)  # NOSONAR


def _image_type(file: Path) -> str:
    return {".jpg": "image/jpeg", ".png": "image/png", ".webp": "image/webp"}.get(
        file.suffix, "application/octet-stream"
    )


def _asset_type(file: Path) -> str:
    return {
        ".html": HTML_TYPE,
        ".js": "application/javascript; charset=utf-8",
        ".css": "text/css; charset=utf-8",
    }.get(file.suffix, "application/octet-stream")
