#!/usr/bin/env python3
"""Unit tests for the calibration fetcher's HTTP client: hosts, caps, and truncation."""

from __future__ import annotations

import importlib.util
import sys
import unittest
from pathlib import Path
from types import ModuleType
from typing import Any
from unittest import mock

ROOT = Path(__file__).resolve().parents[1]


def _load_module() -> ModuleType:
    """Load the fetcher as a module for direct calls."""
    scripts = str(ROOT / "scripts")
    if scripts not in sys.path:
        sys.path.insert(0, scripts)
    path = ROOT / "scripts" / "fetch_calibration_set.py"
    spec = importlib.util.spec_from_file_location("fetch_calibration_set", path)
    assert spec is not None
    assert spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


cal = _load_module()


class HttpClientTruncation(unittest.TestCase):
    """A body that ends before its declared length is retried, not returned."""

    class _ShortResponse:
        """A response that declares more bytes than it delivers."""

        length = 10

        def geturl(self) -> str:
            """The final URL, which the client re-checks against the allowlist."""
            return "https://upload.wikimedia.org/wikipedia/commons/a/b/x.jpg"

        def read(self, _count: int) -> bytes:
            """Return a truncated body and leave bytes owed."""
            self.length = 10
            return b"abc"

        def __enter__(self) -> "HttpClientTruncation._ShortResponse":
            return self

        def __exit__(self, *_exc: Any) -> bool:
            return False

    def test_a_truncated_response_is_refused_not_returned(self) -> None:
        """A short body would hash-check later as a corrupt image instead of being retried."""
        client = cal.HttpClient()
        with mock.patch.object(client, "_opener") as opener:
            opener.open.return_value = self._ShortResponse()
            with mock.patch.object(cal.time, "sleep"):
                with self.assertRaisesRegex(cal.TransferError, "bytes owed"):
                    client.get_bytes(
                        "https://upload.wikimedia.org/wikipedia/commons/a/b/x.jpg", 100
                    )


class UrlHandling(unittest.TestCase):
    """The image and API transfers stay on allowlisted Wikimedia hosts."""

    def test_thumbnail_host_is_allowlisted(self) -> None:
        """Commons serves thumbnails from thumb.wikimedia.org as often as upload."""
        for host in (
            "https://upload.wikimedia.org/wikipedia/commons/a.jpg",
            "https://thumb.wikimedia.org/wikipedia/commons/thumb/a.jpg",
        ):
            self.assertEqual(cal.check_url(host), host)

    def test_non_wikimedia_host_is_refused(self) -> None:
        with self.assertRaisesRegex(cal.CalibrationError, "refusing non-Wikimedia URL"):
            cal.check_url("https://example.com/a.jpg")

    def test_insecure_url_is_refused(self) -> None:
        with self.assertRaises(cal.CalibrationError):
            cal.check_url("http://upload.wikimedia.org/a.jpg")


if __name__ == "__main__":
    unittest.main()
