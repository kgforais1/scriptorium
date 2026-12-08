#!/usr/bin/env python3
"""Fetch and pin a public-domain OCR calibration set from Wikisource and Commons.

The script writes a durable manifest and gitignored page images under `tmp/`. The
manifest is the only intended committed output: images and texts stay out of git and
are rebuilt from the pinned revisions and hashes.

A curated sources file names the candidate public-domain scans and says which
validated pages to keep, because page selection and content tags are curation work,
not something the API can infer safely.

Examples:
    python3 scripts/fetch_calibration_set.py --sources tmp/calibration-sources.json
    python3 scripts/fetch_calibration_set.py --manifest tests/fixtures/ocr-calibration/manifest.json
    python3 scripts/fetch_calibration_set.py --pack-images tmp/ocr-calibration-v1.tar.gz
"""

from __future__ import annotations

import argparse
import json
import sys
import time
import urllib.error
import urllib.parse
import urllib.request
from collections.abc import Callable
from pathlib import Path
from typing import Any

from fetch_calibration_common import (
    ALLOWED_HOSTS,
    ApiLimitError,
    BACKOFF_S,
    CalibrationError,
    COMMONS_API,
    COMMONS_URL_PREFIX,
    CONTENT_TAGS,
    DJVU_PDF_MIME,
    IMAGE_WIDTH,
    MAX_IMAGE_BYTES,
    MAX_JSON_BYTES,
    REQUEST_PAUSE_S,
    RETRIES,
    SCHEMA_SHA1,
    TIMEOUT_S,
    TransferError,
    UPLOAD_URL_PREFIX,
    USER_AGENT,
    WIKISOURCE_API,
    check_url,
    write_atomic,
    page_title,
    read_json,
    require_int,
    require_str,
    safe_file_name,
    sha256_bytes,
    source_url,
    write_json,
)
from fetch_calibration_manifest import commit_manifest, validate_manifest
from fetch_calibration_reference import (
    normalise_reference,
    reference_words,
    split_reference_sections,
    write_reference_sections,
)

__all__ = [
    "ALLOWED_HOSTS",
    "ApiLimitError",
    "BACKOFF_S",
    "CalibrationError",
    "COMMONS_API",
    "COMMONS_URL_PREFIX",
    "CONTENT_TAGS",
    "DEFAULT_IMAGES",
    "DEFAULT_MANIFEST",
    "DEFAULT_SOURCES",
    "DJVU_PDF_MIME",
    "FakeSession",
    "HttpClient",
    "IMAGE_WIDTH",
    "MAX_IMAGE_BYTES",
    "MAX_JSON_BYTES",
    "RETRIES",
    "SCHEMA_SHA1",
    "TIMEOUT_S",
    "TransferError",
    "USER_AGENT",
    "UPLOAD_URL_PREFIX",
    "WIKISOURCE_API",
    "check_url",
    "collect_book",
    "collect_manifest",
    "commit_manifest",
    "main",
    "normalise_reference",
    "page_title",
    "read_json",
    "reference_words",
    "safe_file_name",
    "sha256_bytes",
    "source_url",
    "split_reference_sections",
    "validate_manifest",
    "validate_sources",
    "write_atomic",
    "write_json",
    "write_reference_sections",
]

REPO_ROOT = Path(__file__).resolve().parent.parent
DEFAULT_MANIFEST = REPO_ROOT / "tests" / "fixtures" / "ocr-calibration" / "manifest.json"
DEFAULT_IMAGES = REPO_ROOT / "tmp" / "ocr-calibration"
DEFAULT_SOURCES = REPO_ROOT / "tmp" / "calibration-sources.json"


class _AllowedRedirectHandler(urllib.request.HTTPRedirectHandler):
    """A redirect handler that also enforces the Wikimedia host allowlist."""

    def redirect_request(
        self, req: Any, fp: Any, code: int, msg: str, headers: Any, newurl: str
    ) -> Any:
        """Validate a redirect target before following it."""
        check_url(newurl)
        return super().redirect_request(req, fp, code, msg, headers, newurl)


class HttpClient:
    """A Wikimedia-only HTTP client with size caps and a descriptive User-Agent."""

    def __init__(self) -> None:
        self._opener = urllib.request.build_opener(_AllowedRedirectHandler)

    def get_bytes(self, url: str, limit: int) -> bytes:
        """Read a byte response, rejecting oversized or off-host responses."""
        check_url(url)
        # One request at a time, with a pause between them: a burst is what gets a client
        # refused, and a refused page stops the run and has to be fetched again.
        time.sleep(REQUEST_PAUSE_S)
        request = urllib.request.Request(url, headers={"User-Agent": USER_AGENT})
        try:
            with self._opener.open(request, timeout=TIMEOUT_S) as response:
                check_url(response.geturl())
                data = response.read(limit + 1)
        except (urllib.error.HTTPError, urllib.error.URLError, TimeoutError) as exc:
            raise TransferError(f"{url}: {exc}") from exc
        if len(data) > limit:
            raise CalibrationError(f"{url} is larger than {limit} bytes")
        return data

    def get_json(self, url: str) -> Any:
        """Read and decode a JSON API response."""
        raw = self.get_bytes(url, MAX_JSON_BYTES)
        try:
            return json.loads(raw.decode("utf-8"))
        except (UnicodeError, json.JSONDecodeError) as exc:
            raise CalibrationError(f"{url} is not JSON: {exc}") from exc


class FakeSession:
    """A test double that replays URL-keyed responses and records calls."""

    def __init__(self, responses: dict[str, Any], bytes_responses: dict[str, bytes]) -> None:
        self.responses = responses
        self.bytes_responses = bytes_responses
        self.calls: list[str] = []

    def get_json(self, url: str) -> Any:
        """Return the fake JSON payload for `url`."""
        self.calls.append(url)
        if url not in self.responses:
            raise CalibrationError(f"unexpected request: {url}")
        return self.responses[url]

    def get_bytes(self, url: str, limit: int) -> bytes:
        """Return fake bytes for `url` or raise if absent."""
        self.calls.append(url)
        if url not in self.bytes_responses:
            raise CalibrationError(f"unexpected download: {url}")
        data = self.bytes_responses[url]
        if len(data) > limit:
            raise CalibrationError(f"{url} is larger than {limit} bytes")
        return data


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


def _validate_source_book(book: Any) -> None:
    """Validate one curated source book."""
    for field in (
        "scan",
        "title",
        "publication_year",
        "language",
        "commons_file",
        "description_url",
        "licence",
        "content_tags",
        "pages",
    ):
        if field not in book:
            raise CalibrationError(f"sources book is missing {field}")
    require_str(book["scan"], "scan")
    require_str(book["title"], "title")
    require_int(book["publication_year"], "publication year")
    if book.get("language") != "en":
        raise CalibrationError("sources book language is not en")
    require_str(book["commons_file"], "commons file")
    require_str(book["description_url"], "source description URL")
    if not str(book.get("description_url", "")).startswith(COMMONS_URL_PREFIX):
        raise CalibrationError("sources description URL must be a Commons File URL")
    if not isinstance(book["pages"], list) or not book["pages"]:
        raise CalibrationError("sources book has no pages")
    for page in book["pages"]:
        require_int(page, "page number")
    for tag in book["content_tags"]:
        if not isinstance(tag, str) or tag not in CONTENT_TAGS:
            raise CalibrationError(f"unknown content tag: {tag}")
    licence = book["licence"]
    if not isinstance(licence, dict) or not licence.get("us_public_domain"):
        raise CalibrationError("sources book must be US public domain")


def validate_sources(data: Any) -> list[dict[str, Any]]:
    """Validate the curated sources list and return its books."""
    if not isinstance(data, dict):
        raise CalibrationError("sources file must be a JSON object")
    books = data.get("books")
    if not isinstance(books, list) or not books:
        raise CalibrationError("sources file has no books")
    for book in books:
        if not isinstance(book, dict):
            raise CalibrationError("sources book must be an object")
        _validate_source_book(book)
    return list(books)


def collect_book(
    session: Any,
    book: dict[str, Any],
    images_dir: Path,
    image_reader: Callable[[str], bytes] | None = None,
    texts_dir: Path | None = None,
) -> tuple[dict[str, Any], list[dict[str, Any]]]:
    """Collect one source book's validated pages and pinned hashes."""
    scan = require_str(book["scan"], "scan")
    commons_file = require_str(book["commons_file"], "commons file")
    titles = [page_title(scan, page) for page in book["pages"]]
    revisions = {
        row["title"]: row
        for row in query_page_batch(session, titles).get("query", {}).get("pages", [])
    }
    read_image = image_reader or (lambda url: session.get_bytes(url, MAX_IMAGE_BYTES))
    pages: list[dict[str, Any]] = []
    for page in book["pages"]:
        title = page_title(scan, page)
        row = revisions.get(title)
        if row is None:
            raise CalibrationError(f"{title} did not resolve")
        if row.get("proofread", {}).get("quality") != 4:
            raise CalibrationError(f"{title} is not proofread quality 4")
        revision = (row.get("revisions") or [{}])[0]
        revision_id = revision.get("revid")
        if not isinstance(revision_id, int):
            raise CalibrationError(f"{title} has no revision id")
        commons = query_commons(session, commons_file, page)
        mime = require_str(commons.get("mime"), f"{title} scan mime")
        if mime not in DJVU_PDF_MIME:
            raise CalibrationError(f"{title} scan is not a DjVu or PDF")
        thumb_url = require_str(commons.get("thumburl"), f"{title} thumbnail URL")
        upload_timestamp = require_str(commons.get("timestamp"), f"{title} upload timestamp")
        scan_sha1 = require_str(commons.get("sha1"), f"{title} scan sha1")
        if not SCHEMA_SHA1.match(scan_sha1):
            raise CalibrationError(f"{title} scan sha1 is invalid")
        reference_record = write_reference_sections(
            texts_dir or images_dir, scan, page, query_reference(session, title, revision_id)
        )
        image_bytes = retry_transport(
            lambda url=thumb_url: read_image(url), f"{title} image download"
        )
        target = images_dir / safe_file_name(scan, page)
        write_atomic(target, image_bytes)
        pages.append(
            {
                "book": scan,
                "page": page,
                "revision_id": revision_id,
                "proofread_quality": row.get("proofread", {}).get("quality"),
                "wikisource_url": source_url(book, page),
                "thumb_url": thumb_url,
                "requested_width": IMAGE_WIDTH,
                "upload_timestamp": upload_timestamp,
                "scan_sha1": scan_sha1,
                "image_sha256": sha256_bytes(image_bytes),
                "image_file": target.name,
                **reference_record,
                "content_tags": list(book["content_tags"]),
                "running_head_lines": [],
            }
        )
    book_record = {
        "scan": scan,
        "title": require_str(book["title"], "title"),
        "publication_year": require_int(book["publication_year"], "publication year"),
        "language": require_str(book["language"], "language"),
        "commons_file": commons_file,
        "description_url": require_str(book["description_url"], "description URL"),
        "licence": book["licence"],
        "content_tags": list(book["content_tags"]),
    }
    return book_record, pages


def collect_manifest(
    sources: list[dict[str, Any]],
    session: Any,
    images_dir: Path,
    image_reader: Callable[[str], bytes] | None = None,
    texts_dir: Path | None = None,
) -> dict[str, Any]:
    """Collect a complete manifest from curated sources."""
    books: list[dict[str, Any]] = []
    pages: list[dict[str, Any]] = []
    for book in sources:
        book_record, book_pages = collect_book(session, book, images_dir, image_reader, texts_dir)
        books.append(book_record)
        pages.extend(book_pages)
    return {"schema": 1, "books": books, "pages": pages}


def main(argv: list[str] | None = None) -> int:
    """Entry point for manifest collection."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--sources", type=Path, default=DEFAULT_SOURCES)
    parser.add_argument("--manifest", type=Path, default=DEFAULT_MANIFEST)
    parser.add_argument("--images", type=Path, default=DEFAULT_IMAGES)
    parser.add_argument("--texts", type=Path, default=DEFAULT_IMAGES)
    parser.add_argument("--check", action="store_true", help="validate the existing manifest only")
    args = parser.parse_args(argv)

    try:
        if args.check or not args.sources.exists():
            manifest = read_json(args.manifest)
            errors = validate_manifest(manifest)
        else:
            sources = validate_sources(read_json(args.sources))
            manifest = collect_manifest(sources, HttpClient(), args.images, texts_dir=args.texts)
            errors = commit_manifest(manifest, args.manifest)
    except (CalibrationError, OSError) as exc:
        print(str(exc), file=sys.stderr)
        return 2

    if errors:
        for error in errors:
            print(error, file=sys.stderr)
        return 2

    if args.check:
        print(f"Validated {len(manifest['pages'])} pages from {args.manifest}")
    else:
        print(f"Wrote {len(manifest['pages'])} pages to {args.manifest}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
