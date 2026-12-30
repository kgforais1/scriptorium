#!/usr/bin/env python3
"""Minimal WebKit2GTK host for the Phase 3 webview memory measurement.

Run inside the Ubuntu/Xvfb container with:
  python3 webview_memory_webkitgtk_harness.py <url> <stub-js> <result-json> <timeout>
    <width> <height> <expected-indicator> <expected-loaded> <require-worker:1|0>
    <quiet-ms> <expected-worker-pages>
"""

from __future__ import annotations

import json
import os
import sys
import time
from pathlib import Path
from typing import Any


class Harness:
    """Hosts one page in a WebKit2GTK view and records the settled snapshot."""

    def __init__(self, args: list[str], gtk: Any, webkit2: Any, glib: Any) -> None:
        self.gtk = gtk
        self.webkit2 = webkit2
        self.glib = glib
        self.url, self.stub_path, self.result_path = args[0], args[1], args[2]
        self.timeout_s = float(args[3])
        self.width, self.height = int(args[4]), int(args[5])
        self.expected_indicator = args[6]
        self.expected_loaded = int(args[7])
        self.require_worker = args[8] == "1"
        self.quiet_s = float(args[9]) / 1000.0
        self.expected_worker_pages = int(args[10])
        self.wrote = False
        self.timeout_payload: str | None = None
        self.polling = False
        self.last_activity: object = None
        self.stable_since: float | None = None
        self.last_status = ""
        self.view: Any = None
        self.window: Any = None

    def start(self) -> None:
        """Create the WebKit2GTK view, inject the stub, and start polling."""
        ucm = self.webkit2.UserContentManager()
        script = self.webkit2.UserScript.new(
            Path(self.stub_path).read_text(encoding="utf-8"),
            self.webkit2.UserContentInjectedFrames.TOP_FRAME,
            self.webkit2.UserScriptInjectionTime.START,
            None,
            None,
        )
        ucm.add_script(script)
        self.view = self.webkit2.WebView.new_with_user_content_manager(ucm)
        try:
            settings = self.view.get_settings()
            settings.set_property("enable-write-console-messages-to-stdout", True)
        except Exception as exc:  # pragma: no cover - environment dependent
            print("settings error", exc, flush=True)
        self.view.connect(
            "load-failed",
            lambda _v, _ev, _uri, err: print("LOAD_FAILED", err, flush=True) or False,
        )
        self.window = self.gtk.Window()
        self.window.set_default_size(self.width, self.height)
        self.window.add(self.view)
        self.window.show_all()
        self.view.load_uri(self.url)
        self.glib.timeout_add(100, self.poll)
        self.glib.timeout_add(self.timeout_ms(), self.on_timeout)

    def timeout_ms(self) -> int:
        """Return the timeout in whole milliseconds for GLib."""
        return max(1, int(self.timeout_s * 1000))

    def run(self) -> None:
        """Enter the GTK main loop."""
        self.start()
        self.gtk.main()

    def _publish(self, text: str) -> bool:
        """Publish one result atomically; return True once the result is written."""
        if self.wrote:
            return True
        target = Path(self.result_path)
        temp = target.with_name(f".{target.name}.{os.getpid()}.tmp")
        try:
            temp.write_text(text, encoding="utf-8")
            os.replace(temp, target)
        except OSError as exc:
            print("RESULT_WRITE_ERROR", exc, flush=True)
            temp.unlink(missing_ok=True)
            return False
        self.wrote = True
        return True

    def write_result(self, text: str) -> bool:
        """Write a snapshot result unless a timeout has already been latched."""
        if self.wrote or self.timeout_payload is not None:
            return False
        return self._publish(text)

    def poll(self) -> bool:
        """Ask the page for its status; returns True so GLib repeats."""
        if self.wrote:
            return False
        if self.timeout_payload is not None:
            self._publish(self.timeout_payload)
            return not self.wrote
        if self.polling:
            return True

        def status_cb(wv: Any, result: Any, _data: object) -> None:
            self.polling = False
            if self.wrote:
                return
            if self.timeout_payload is not None:
                self._publish(self.timeout_payload)
                return
            try:
                text = wv.evaluate_javascript_finish(result).to_string()
            except Exception:
                return
            if not text:
                return
            self.last_status = text
            self.handle_status(wv, text)

        self.polling = True
        self.view.evaluate_javascript(
            "window.__phase3Status ? window.__phase3Status() : ''",
            -1,
            None,
            None,
            None,
            status_cb,
            None,
        )
        return True

    def handle_status(self, webview: Any, text: str) -> None:
        """Check one status snapshot against the settle conditions."""
        if self.wrote or self.timeout_payload is not None:
            return
        try:
            obj = json.loads(text)
        except json.JSONDecodeError:
            return
        ok = (
            obj.get("ready") == "true"
            and obj.get("turning") == "false"
            and obj.get("indicator") == self.expected_indicator
            and int(obj.get("loaded") or 0) >= self.expected_loaded
            and int(obj.get("inflight") or 0) == 0
            and int(obj.get("workerPages") or 0) >= self.expected_worker_pages
            and (not self.require_worker or bool(obj.get("workerReady")))
        )
        activity = obj.get("activity")
        if ok:
            if self.last_activity != activity or self.stable_since is None:
                self.last_activity = activity
                self.stable_since = time.time()
            elif time.time() - self.stable_since >= self.quiet_s:
                self.finish(webview)
        else:
            self.last_activity = activity
            self.stable_since = None

    def finish(self, webview: Any) -> None:
        """Evaluate and write the settled page snapshot."""
        if self.wrote or self.timeout_payload is not None:
            return

        def snap_cb(wv: Any, result: Any, _data: object) -> None:
            if self.wrote or self.timeout_payload is not None:
                return
            try:
                text = wv.evaluate_javascript_finish(result).to_string()
            except Exception:
                text = ""
            if text:
                if self.write_result(text):
                    print("PHASE3_DONE", flush=True)
            else:
                self.write_result(json.dumps({"snapshot_error": True}))
                print("PHASE3_SNAPSHOT_ERROR", flush=True)

        webview.evaluate_javascript(
            "window.__phase3Snapshot ? window.__phase3Snapshot() : ''",
            -1,
            None,
            None,
            None,
            snap_cb,
            None,
        )

    def on_timeout(self) -> bool:
        """Latch a timeout outcome with the last status and publish it."""
        if self.wrote:
            return False
        if self.timeout_payload is None:
            try:
                status: object = json.loads(self.last_status) if self.last_status else None
            except json.JSONDecodeError:
                status = self.last_status
            self.timeout_payload = json.dumps({"timeout": True, "status": status})
        self._publish(self.timeout_payload)
        print("PHASE3_TIMEOUT", flush=True)
        return self.wrote


def main(argv: list[str] | None = None) -> None:
    """Parse arguments, load GTK/WebKit2, and run the harness."""
    args = sys.argv[1:] if argv is None else argv
    if len(args) < 11:
        print(
            "usage: webview_memory_webkitgtk_harness.py <url> <stub-js> <result-json> "
            "<timeout> <width> <height> <expected-indicator> <expected-loaded> "
            "<require-worker:1|0> <quiet-ms> <expected-worker-pages>",
            flush=True,
        )
        raise SystemExit(2)
    import gi  # type: ignore[import-not-found]  # pragma: no cover - Linux container only

    gi.require_version("Gtk", "3.0")
    gi.require_version("WebKit2", "4.1")
    gi.require_version("JavaScriptCore", "4.1")
    from gi.repository import GLib, Gtk, WebKit2  # type: ignore[import-not-found]

    Harness(args, Gtk, WebKit2, GLib).run()


if __name__ == "__main__":
    main()
