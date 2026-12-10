#!/usr/bin/env python3
"""Shared constants, errors, and small helpers for the calibration fetcher."""

from __future__ import annotations

import hashlib
import json
import os
import re
import tempfile
import time
import urllib.parse
from collections.abc import Callable
from datetime import datetime
from pathlib import Path
from typing import Any

WIKISOURCE_API = "https://en.wikisource.org/w/api.php"
COMMONS_API = "https://commons.wikimedia.org/w/api.php"
# `thumb.wikimedia.org` is the same Wikimedia CDN as `upload.wikimedia.org`; the API
# returns links on either, depending on how a file's thumbnails are served.
ALLOWED_HOSTS = frozenset(
    {"en.wikisource.org", "commons.wikimedia.org", "upload.wikimedia.org", "thumb.wikimedia.org"}
)
USER_AGENT = "scriptorium-calibration/0.2 (test fixtures; contact maintainer)"
MAX_JSON_BYTES = 32 * 2**20
MAX_IMAGE_BYTES = 200 * 2**20
IMAGE_WIDTH = 2000
RETRIES = 5
# A Wikimedia limit lasts about a minute, so the backoff has to reach that far; a client
# that gives up sooner just has to re-fetch every page it had already finished.
BACKOFF_S = 5.0
TIMEOUT_S = 60
# Wikimedia throttles bursts, so each transfer takes its turn rather than racing the limit.
REQUEST_PAUSE_S = 1.0
SCHEMA_SHA256 = re.compile(r"^[0-9a-f]{64}$")
SCHEMA_SHA1 = re.compile(r"^[0-9a-f]{40}$")
RFC3339_UTC = re.compile(r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?Z$")
WIKISOURCE_URL_PREFIX = "https://en.wikisource.org/wiki/Page:"
UPLOAD_URL_PREFIX = "https://upload.wikimedia.org/"
# Wikimedia serves rendered thumbnails from either host; the API returns both.
THUMB_URL_PREFIXES = ("https://upload.wikimedia.org/", "https://thumb.wikimedia.org/")
COMMONS_URL_PREFIX = "https://commons.wikimedia.org/wiki/File:"
# Wikitext templates that render no visible text: page furniture, running heads, rules, and
# block delimiters. Everything else a page uses has to be unwrapped, because silently
# deleting visible text would invent omissions the OCR did not make.
ALLOWED_TEMPLATES = frozenset(
    {
        "rh",
        "rvh",
        "runningheader",
        "running header",
        "c",
        "sc",
        "small-caps",
        "smallcaps",
        "uc",
        "asc",
        "center",
        "xx-larger",
        "xxx-larger",
        "xxxx-larger",
        "x-larger",
        "m-larger",
        "larger",
        "smaller",
        "x-smaller",
        "xx-smaller",
        "pagequality",
        "rule",
        "c/s",
        "c/e",
        "nop",
        "nopt",
        "italic block/s",
        "italic block/e",
        "anchor",
        "right",
        "ts",
        "dhr",
        "em",
        "bl",
        "l",
        "sp",
        "fine",
        "hi",
        "sq",
        "blackletter",
        "sm",
        "di",
        "dropinitial",
        "fs",
        "smaller block",
        "lsp",
        "hws",
        "hyphenated word start",
        "hyphenated word end",
        "block center",
        "block center/s",
        "block center/e",
        "fis",
        "gap",
        "ls",
        "bar",
        "border",
        "border/s",
        "border/e",
        "hwe",
        "brace2",
        "smallrefs",
        "sic",
        "center/s",
        "longdash",
        "the macmillan company logo",
        "djvu page link",
        "!",
        "dotted toc page listing",
        "multicol",
        "reflist",
        "refbegin",
        "refend",
        "refs",
        "multicol-break",
        "multicol-end",
        "multicol-start",
    }
)
NO_TEXT_TEMPLATES = frozenset(
    {
        "pagequality",
        "rule",
        "c/s",
        "c/e",
        "nop",
        "nopt",
        "italic block/s",
        "italic block/e",
        "anchor",
        "ts",
        "dhr",
        "em",
        "block center/s",
        "block center/e",
        "fis",
        "bar",
        "border",
        "brace2",
        "smallrefs",
        "center/s",
        "border/s",
        "border/e",
        "the macmillan company logo",
        "djvu page link",
        "!",
        "dotted toc page listing",
        "multicol",
        "multicol-break",
        "multicol-end",
        "multicol-start",
        "reflist",
        "refbegin",
        "refend",
        "refs",
    }
)
VISIBLE_TEXT_TEMPLATES = frozenset(
    {
        "c",
        "sc",
        "small-caps",
        "smallcaps",
        "uc",
        "asc",
        "center",
        "xx-larger",
        "xxx-larger",
        "xxxx-larger",
        "x-larger",
        "m-larger",
        "larger",
        "smaller",
        "smaller block",
        "x-smaller",
        "xx-smaller",
        "bl",
        "l",
        "sp",
        "fine",
        "hi",
        "sq",
        "blackletter",
        "sm",
        "di",
        "dropinitial",
        "fs",
        "lsp",
        "gap",
        "longdash",
        "sic",
        "ls",
        "hws",
        "hyphenated word start",
        "hwe",
        "hyphenated word end",
        "block center",
        "right",
    }
)
# A tag's name, at the start of a tag body: an optional closing slash, then the name.
TAG_NAME_RE = re.compile(r"/?([a-zA-Z][a-zA-Z0-9_-]*)")
# Templates that render a running head: visible in the header and footer sections, and
# dropped from the body, where a running head is furniture rather than reference text.
RUNNING_HEAD_TEMPLATES = frozenset({"rh", "rvh", "runningheader", "running header"})
# Templates whose first positional parameter is a size and whose text comes after it.
SIZE_FIRST_TEMPLATES = frozenset({"fs", "lsp"})
# Templates that print a word: `{{SIC|tho|though}}` prints `tho`, `{{ls}}` prints a long s,
# and `{{hws|sleep|sleeping}}` prints the start of a word broken across a line.
SIC_TEMPLATES = frozenset({"sic"})
LONG_S_TEMPLATES = frozenset({"ls"})
HYPHEN_START_TEMPLATES = frozenset({"hws", "hyphenated word start"})
HYPHEN_END_TEMPLATES = frozenset({"hwe", "hyphenated word end"})
# Templates that print a visual space between two words, which is still a word break.
SPACING_TEMPLATES = frozenset({"gap"})
# Templates that print a dash: `{{longdash}}` prints an em dash.
DASH_TEMPLATES = frozenset({"longdash"})
LONG_DASH = "\u2014"
# The long s these templates print, which the folding rules then map to `s`.
LONG_S = "\u017f"
# Templates whose only positional field is a size or a length, never text:
# `{{gap|1em}}`, `{{bar|2}}`, `{{brace2|2|r}}`, `{{longdash}}`.
# Templates whose positional fields are declared metadata rather than text: a quality
# and a reviewer, an anchor name, a direction, a block delimiter. Anything else in the
# no-text set is either a size or a refusal.
METADATA_TEMPLATES = frozenset(
    {
        "!",
        "anchor",
        "block center/e",
        "block center/s",
        "c/e",
        "c/s",
        "center/s",
        "dhr",
        "djvu page link",
        "dotted toc page listing",
        "em",
        "fis",
        "italic block/e",
        "italic block/s",
        "multicol",
        "multicol-break",
        "multicol-end",
        "multicol-start",
        "nop",
        "nopt",
        "pagequality",
        "refbegin",
        "refend",
        "reflist",
        "refs",
        "rh",
        "rule",
        "rvh",
        "runningheader",
        "running header",
        "smallrefs",
        "the macmillan company logo",
        "ts",
        "border/e",
        "border/s",
    }
)
SIZE_ONLY_TEMPLATES = frozenset({"bar", "brace2"})
# Templates whose text comes first and whose second positional field is a size, as in
# `{{right|5|2em}}`.
TRAILING_SIZE_TEMPLATES = frozenset({"right"})

SIZE_RE = re.compile(r"^\d+(?:\.\d+)?(?:em|px|ex|ch|%)?$")
# A `<nowiki>` span prints its contents literally, markup included.
NOWIKI_RE = re.compile(r"(?is)<nowiki>(.*?)</nowiki>")
# An HTML entity stands for a printed character, so it is decoded rather than treated as
# text. The pattern covers a named, decimal, or hexadecimal reference; anything the
# standard library cannot resolve is refused instead of guessed at.
ENTITY_RE = re.compile(r"&(?:#\d+|#[xX][0-9a-fA-F]+|[a-zA-Z][a-zA-Z0-9]*);")
# Wiki emphasis. A run of two, three, or five apostrophes opens or closes italic and
# bold and prints nothing; four print one apostrophe, and a longer run prints the excess
# over five. This is what MediaWiki renders, so the run length decides the replacement.
EMPHASIS_RE = re.compile(r"'{2,}")

# A drop initial is followed by its size, as in `{{di|K|4.5em}}` or `{{dropinitial|A|4em}}`.
DROP_INITIAL_TEMPLATES = frozenset({"di", "dropinitial"})
DROP_INITIAL_SIZE_RE = re.compile(r"^\d+(?:\.\d+)?(?:em|px|ex|ch|%)?$")
# A template parameter name is an identifier; text carrying an HTML attribute is not.
PARAMETER_NAME_RE = re.compile(r"[a-zA-Z][a-zA-Z0-9_-]*")
# Named template parameters that carry layout rather than text. The list is explicit and
# closed: an unnamed name could carry text, so it refuses the page instead of being
# dropped, and adding a name here is a one-line, reviewable act.
STYLE_PARAMETERS = frozenset(
    {
        "style",
        "width",
        "max-width",
        "align",
        "align-last",
        "fontsize",
        "font-size",
        "float",
        "margin",
        "padding",
        "upright",
        "alt",
        "bstyle",
        "bthickness",
        "background",
        "border",
    }
)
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
        "i",
        "section",
        "pagequality",
        "references",
    }
)
# A link to a file, image, or category shows no text, so it contributes no reference words.
NON_TEXT_NAMESPACES = ("File:", "Image:", "Category:")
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
# A section count of one means the page puts its whole running-head block in a single
# noinclude, which is what Wikisource emits today; two is the older header-and-footer pair.
ALLOWED_SECTION_COUNTS = (0, 1, 2)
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


def api_url(api: str, params: dict[str, Any]) -> str:
    """Build an API URL with query parameters."""
    return f"{api}?{urllib.parse.urlencode(params)}"


def retry_transport(action: Callable[[], Any], name: str) -> Any:
    """Run a transfer with exponential backoff after transient errors."""
    for attempt in range(RETRIES):
        try:
            return action()
        except TransferError as exc:
            if attempt == RETRIES - 1:
                raise CalibrationError(f"{name} failed after {RETRIES} attempts: {exc}") from exc
            time.sleep(BACKOFF_S * 2**attempt)
    raise AssertionError("unreachable")


def _check_api_response(response: Any, url: str) -> Any:
    """Turn a MediaWiki error payload into a retry or a report."""
    if not isinstance(response, dict):
        return response
    error = response.get("error")
    if not isinstance(error, dict):
        return response
    code = str(error.get("code", ""))
    info = str(error.get("info", ""))
    if code == "maxlag" or code.startswith("ratelimit"):
        raise ApiLimitError(f"{url}: {code}: {info}")
    raise CalibrationError(f"{url} returned error {code}: {info}")


def query_api(client: Any, api: str, params: dict[str, Any], name: str) -> Any:
    """Query a MediaWiki API with retry and API-error handling."""
    url = api_url(api, params)

    def load() -> Any:
        """Fetch a response and translate API limit errors for backoff."""
        return _check_api_response(client.get_json(url), url)

    return retry_transport(load, name)


def query_page_batch(session: Any, titles: list[str]) -> dict[str, Any]:
    """Fetch proofread quality and latest revision for one batch of pages."""
    return query_api(
        session,
        WIKISOURCE_API,
        {
            "action": "query",
            "format": "json",
            "formatversion": "2",
            "prop": "revisions|proofread",
            "rvprop": "ids|timestamp",
            "rvslots": "main",
            "maxlag": 5,
            "titles": "|".join(titles),
        },
        "Wikisource page query",
    )


def query_commons(session: Any, file_title: str, page: int) -> dict[str, Any]:
    """Fetch one Commons page's upload metadata and rendered thumbnail URL."""
    response = query_api(
        session,
        COMMONS_API,
        {
            "action": "query",
            "format": "json",
            "formatversion": "2",
            "prop": "imageinfo",
            "titles": file_title,
            "iiprop": "url|timestamp|sha1|mime",
            "iiurlwidth": IMAGE_WIDTH,
            "iiurlparam": f"page{page}-{IMAGE_WIDTH}px",
            "maxlag": 5,
        },
        "Commons image query",
    )
    pages = response.get("query", {}).get("pages", [])
    infos = pages[0].get("imageinfo", []) if pages else []
    if len(infos) != 1:
        raise CalibrationError(f"{file_title} page {page} did not resolve to one Commons image")
    return dict(infos[0])


def query_reference(session: Any, page_title_value: str, revision_id: int) -> str:
    """Fetch the pinned revision body for a `Page:` title."""
    response = query_api(
        session,
        WIKISOURCE_API,
        {
            "action": "query",
            "format": "json",
            "formatversion": "2",
            "prop": "revisions",
            "revids": revision_id,
            "rvprop": "ids|content",
            "rvslots": "main",
            "maxlag": 5,
        },
        "Wikisource reference query",
    )
    pages = response.get("query", {}).get("pages", [])
    if len(pages) != 1:
        raise CalibrationError(f"{page_title_value}: pinned revision {revision_id} did not resolve")
    page = pages[0]
    revisions = page.get("revisions") or []
    if (
        page.get("title") != page_title_value
        or len(revisions) != 1
        or revisions[0].get("revid") != revision_id
    ):
        raise CalibrationError(
            f"{page_title_value}: pinned revision {revision_id} was not returned"
        )
    return str(revisions[0].get("slots", {}).get("main", {}).get("content", ""))


def read_json(path: Path) -> Any:
    """Read a JSON document with a size cap."""
    raw = path.read_bytes()
    if len(raw) > MAX_JSON_BYTES:
        raise CalibrationError(f"{path} is larger than {MAX_JSON_BYTES} bytes")
    try:
        return json.loads(raw.decode("utf-8"))
    except (UnicodeError, json.JSONDecodeError) as exc:
        raise CalibrationError(f"{path} is not JSON: {exc}") from exc
