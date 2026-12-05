#!/usr/bin/env python3
"""Shared constants, errors, and small helpers for the calibration fetcher."""

from __future__ import annotations

import hashlib
import json
import os
import re
import tempfile
import urllib.parse
from datetime import datetime
from pathlib import Path
from typing import Any

WIKISOURCE_API = "https://en.wikisource.org/w/api.php"
COMMONS_API = "https://commons.wikimedia.org/w/api.php"
ALLOWED_HOSTS = frozenset({"en.wikisource.org", "commons.wikimedia.org", "upload.wikimedia.org"})
USER_AGENT = "scriptorium-calibration/0.2 (test fixtures; contact maintainer)"
MAX_JSON_BYTES = 32 * 2**20
MAX_IMAGE_BYTES = 200 * 2**20
IMAGE_WIDTH = 2000
RETRIES = 5
BACKOFF_S = 0.5
TIMEOUT_S = 60
SCHEMA_SHA256 = re.compile(r"^[0-9a-f]{64}$")
SCHEMA_SHA1 = re.compile(r"^[0-9a-f]{40}$")
RFC3339_UTC = re.compile(r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?Z$")
WIKISOURCE_URL_PREFIX = "https://en.wikisource.org/wiki/Page:"
UPLOAD_URL_PREFIX = "https://upload.wikimedia.org/"
COMMONS_URL_PREFIX = "https://commons.wikimedia.org/wiki/File:"
ALLOWED_TEMPLATES = frozenset(
    {
        "rh",
        "c",
        "sc",
        "small-caps",
        "center",
        "xx-larger",
        "larger",
        "smaller",
        "pagequality",
        "rule",
        "c/s",
        "c/e",
        "nop",
    }
)
NO_TEXT_TEMPLATES = frozenset({"pagequality", "rule", "c/s", "c/e", "rh", "nop"})
VISIBLE_TEXT_TEMPLATES = frozenset(
    {"c", "sc", "small-caps", "center", "xx-larger", "larger", "smaller"}
)
STYLE_PARAMETERS = frozenset({"style", "width", "align", "fontsize", "font-size"})
ALLOWED_TAGS = frozenset(
    {
        "poem",
        "br",
        "nowiki",
        "small",
        "big",
        "u",
        "s",
        "sub",
        "sup",
        "span",
        "div",
        "noinclude",
        "includeonly",
        "onlyinclude",
        "font",
    }
)
DJVU_PDF_MIME = frozenset({"application/pdf", "image/vnd.djvu"})
LIGATURES = {
    "ﬀ": "ff",
    "ﬁ": "fi",
    "ﬂ": "fl",
    "ﬃ": "ffi",
    "ﬄ": "ffl",
    "æ": "ae",
    "œ": "oe",
}
HTML_COMMENT_RE = re.compile(r"<!--.*?-->", re.DOTALL)
NOINCLUDE_SECTION_RE = re.compile(r"(?is)<noinclude>(.*?)</noinclude>")
NOINCLUDE_RE = re.compile(r"(?is)<noinclude>.*?</noinclude>")
REF_BODY_RE = re.compile(r"(?is)<ref\b[^>]*>(.*?)</ref>")
REF_SELF_RE = re.compile(r"(?is)<ref\b[^>]*/>")
REF_PAIR_RE = re.compile(r"(?is)<ref\b[^>]*>.*?</ref>")
PAGE_FIELDS = (
    "book",
    "page",
    "revision_id",
    "proofread_quality",
    "wikisource_url",
    "thumb_url",
    "requested_width",
    "upload_timestamp",
    "scan_sha1",
    "image_sha256",
    "image_file",
    "body_text_file",
    "body_text_sha256",
    "header_text_file",
    "header_text_sha256",
    "footer_text_file",
    "footer_text_sha256",
    "content_tags",
    "running_head_lines",
)
YEAR_RANGES = ((1750, 1799), (1800, 1849), (1850, 1899), (1900, 1920))
CONTENT_TAGS = frozenset(
    {
        "roman",
        "italic",
        "verse",
        "small_caps",
        "footnotes",
        "two_column",
        "captions",
        "worn_or_show_through",
    }
)


class CalibrationError(Exception):
    """A manifest, source list, or pinned fetch that must be reported."""


class TransferError(Exception):
    """A transient transport failure that backoff can retry."""


class ApiLimitError(TransferError):
    """A MediaWiki 200-response limit that backoff can retry."""


def sha256_bytes(data: bytes) -> str:
    """Return lowercase SHA-256 hex for bytes."""
    return hashlib.sha256(data).hexdigest()


def check_url(url: str) -> str:
    """Allow only https URLs on an allowlisted Wikimedia host."""
    parsed = urllib.parse.urlparse(url)
    if parsed.scheme != "https" or parsed.hostname not in ALLOWED_HOSTS:
        raise CalibrationError(f"refusing non-Wikimedia URL: {url}")
    return url


def require_int(value: Any, name: str) -> int:
    """Require an integer."""
    if isinstance(value, bool) or not isinstance(value, int):
        raise CalibrationError(f"{name} must be an integer")
    return value


def require_str(value: Any, name: str) -> str:
    """Require a string."""
    if not isinstance(value, str) or not value:
        raise CalibrationError(f"{name} must be a non-empty string")
    return value


def is_positive_int(value: Any) -> bool:
    """Return true for an integer greater than zero."""
    return isinstance(value, int) and not isinstance(value, bool) and value > 0


def is_nonnegative_int(value: Any) -> bool:
    """Return true for an integer of zero or more."""
    return isinstance(value, int) and not isinstance(value, bool) and value >= 0


def is_rfc3339(value: Any) -> bool:
    """Return true for an RFC 3339 UTC timestamp."""
    if not isinstance(value, str) or not RFC3339_UTC.match(value):
        return False
    try:
        datetime.fromisoformat(value.replace("Z", "+00:00"))
    except ValueError:
        return False
    return True


def page_title(scan: str, page: int) -> str:
    """The Wikisource `Page:` title for one scan page."""
    return f"Page:{scan}/{page}"


def source_url(book: dict[str, Any], page: int) -> str:
    """Build the human-visible Wikisource URL for a page."""
    return f"https://en.wikisource.org/wiki/Page:{book['scan']}/{page}"


def safe_file_name(book: str, page: int) -> str:
    """A stable filesystem name for one pinned page image or text base."""
    return f"{hashlib.sha256(book.encode('utf-8')).hexdigest()[:16]}-{page:04}.img"


def write_atomic(path: Path, data: bytes) -> None:
    """Write pinned bytes atomically under an output directory."""
    path.parent.mkdir(parents=True, exist_ok=True)
    descriptor, temp_name = tempfile.mkstemp(prefix=f".{path.name}.", dir=str(path.parent))
    temp = Path(temp_name)
    try:
        with os.fdopen(descriptor, "wb") as handle:
            handle.write(data)
            handle.flush()
            os.fsync(handle.fileno())
        os.replace(temp, path)
    finally:
        if temp.exists():
            temp.unlink()


def write_json(path: Path, value: Any) -> None:
    """Write a JSON document atomically."""
    data = (json.dumps(value, indent=2, sort_keys=True) + "\n").encode("utf-8")
    descriptor, temp_name = tempfile.mkstemp(prefix=f".{path.name}.", dir=str(path.parent))
    temp = Path(temp_name)
    try:
        with os.fdopen(descriptor, "wb") as handle:
            handle.write(data)
            handle.flush()
            os.fsync(handle.fileno())
        os.replace(temp, path)
    finally:
        if temp.exists():
            temp.unlink()


def read_json(path: Path) -> Any:
    """Read a JSON document with a size cap."""
    raw = path.read_bytes()
    if len(raw) > MAX_JSON_BYTES:
        raise CalibrationError(f"{path} is larger than {MAX_JSON_BYTES} bytes")
    try:
        return json.loads(raw.decode("utf-8"))
    except (UnicodeError, json.JSONDecodeError) as exc:
        raise CalibrationError(f"{path} is not JSON: {exc}") from exc
