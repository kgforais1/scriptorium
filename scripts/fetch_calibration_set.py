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
import gzip
import io
import json
import os
import sys
import tempfile
import tarfile
import time
import urllib.error
import urllib.parse
import urllib.request
from collections.abc import Callable
from pathlib import Path
from typing import Any

from fetch_calibration_common import (
    ALLOWED_HOSTS,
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
    api_url,
    check_url,
    page_title,
    query_api,
    query_commons,
    query_page_batch,
    query_reference,
    read_json,
    require_int,
    require_str,
    retry_transport,
    safe_file_name,
    sha256_bytes,
    source_url,
    write_atomic,
    write_json,
)
from fetch_calibration_manifest import commit_manifest, validate_manifest
from fetch_calibration_rebuild import (
    RebuildResult,
    TEXT_FIELDS,
    apply_receipt,
    discard_receipt,
    emit_receipt,
    read_receipt,
    rebuild_manifest,
    receipt_path,
    verify_restore,
)
from fetch_calibration_reference import (
    normalise_reference,
    reference_words,
    split_reference_sections,
    write_reference_sections,
)

__all__ = [
    "ALLOWED_HOSTS",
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
    # The MediaWiki query layer moved to fetch_calibration_common, where the rebuild module
    # can share it; these stay reachable from this script for its tests and callers.
    "api_url",
    "query_api",
    "query_commons",
    "query_page_batch",
    "query_reference",
    # The rebuild module's surface, re-exported so callers and tests reach it here.
    "RebuildResult",
    "apply_receipt",
    "discard_receipt",
    "emit_receipt",
    "read_receipt",
    "rebuild_manifest",
    "receipt_path",
    "verify_restore",
    "retry_transport",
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
        # A transport failure is already an OSError, and retry_transport retries those, so
        # it propagates unchanged rather than being wrapped in a class of our own.
        with self._opener.open(request, timeout=TIMEOUT_S) as response:
            check_url(response.geturl())
            data = response.read(limit + 1)
            # The size check comes first: an oversized body also leaves bytes unread, and
            # reporting it as truncation would retry five times instead of saying why.
            if len(data) > limit:
                raise CalibrationError(f"{url} is larger than {limit} bytes")
            # A response with a declared length that ended early leaves bytes owed. Without
            # this the short body would look complete and a truncated image would fail its
            # hash later instead of being retried now. A chunked response has no declared
            # length, so there is nothing to compare.
            owed = getattr(response, "length", None)
            if owed:
                raise TransferError(f"{url}: response ended with {owed} bytes owed")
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


def _print_repin_diff(before: dict[str, Any], after: dict[str, Any]) -> None:
    """Print every text hash a re-pin moved, so the change is reviewable."""
    for old_page, new_page in zip(before["pages"], after["pages"]):
        for label, _file, hash_field in TEXT_FIELDS:
            if old_page[hash_field] != new_page[hash_field]:
                print(
                    f"  re-pinned {page_title(old_page['book'], old_page['page'])} "
                    f"{label}_text_sha256 {old_page[hash_field][:12]}.. "
                    f"-> {new_page[hash_field][:12]}.."
                )


def _rebuild_or_repin(args: argparse.Namespace) -> tuple[dict[str, Any], list[str], int]:
    """Restore the corpus from its pins, or accept a receipt's drift as the new pins.

    A committed manifest is the durable record, so once one exists the fetcher rebuilds from
    it and ignores `--sources` entirely: `--sources` is only read to create a manifest that
    is not there yet. Rebuilt text that no longer matches the manifest's pins is drift the
    normaliser change caused, and only `--repin`, driven by the rebuild's own receipt, moves
    the three text-hash fields.
    """
    manifest = read_json(args.manifest)
    if args.repin:
        receipt = read_receipt(args.texts)
        repinned = apply_receipt(manifest, receipt, args.texts)
        errors = commit_manifest(repinned, args.manifest)
        if not errors:
            _print_repin_diff(manifest, repinned)
        return repinned, errors, 0
    discard_receipt(args.texts)
    try:
        result = rebuild_manifest(HttpClient(), manifest, args.images, args.texts)
    finally:
        # A partial or failed pass must never leave a receipt behind.
        discard_receipt(args.texts)
    drift = result.drift
    if drift:
        emit_receipt(manifest, result, args.texts)
        print(
            f"{len(drift)} of {len(result.entries)} text hashes drifted from the manifest; "
            f"re-pin with --repin to accept them, or {args.manifest} stays as it is.",
            file=sys.stderr,
        )
        return manifest, [], 1
    errors = verify_restore(manifest, args.images, args.texts)
    return manifest, errors, 0


def pack_images(manifest: dict[str, Any], images_dir: Path, archive: Path) -> int:
    """Pack the pinned images into a deterministic archive, verifying each one first.

    Every image is hashed against its manifest pin before it is added, so the archive is a
    copy of a verified corpus rather than of whatever is on disk. Names are sorted and every
    entry's timestamp, owner, and mode are fixed, and the gzip header carries no time, so the
    same corpus always produces the same bytes.

    This is local only: nothing is uploaded or published. Decision 14 gates the
    `ocr-calibration-v1` release asset, so packing is a step an operator takes by hand.
    """
    records = sorted(manifest["pages"], key=lambda record: record["image_file"])
    descriptor, temp_name = tempfile.mkstemp(
        dir=str(archive.parent), prefix=f".{archive.name}.", suffix=".tmp"
    )
    os.close(descriptor)
    temp = Path(temp_name)
    try:
        with temp.open("wb") as raw:
            with gzip.GzipFile(filename="", mode="wb", fileobj=raw, mtime=0) as compressed:
                with tarfile.open(fileobj=compressed, mode="w") as bundle:
                    for record in records:
                        path = images_dir / record["image_file"]
                        if not path.is_file():
                            raise CalibrationError(
                                f"{path.name} is missing; rebuild the corpus first"
                            )
                        data = path.read_bytes()
                        if sha256_bytes(data) != record["image_sha256"]:
                            raise CalibrationError(f"{path.name} does not match its pinned SHA-256")
                        info = tarfile.TarInfo(record["image_file"])
                        info.size = len(data)
                        info.mtime = 0
                        info.uid = 0
                        info.gid = 0
                        info.uname = ""
                        info.gname = ""
                        info.mode = 0o644
                        bundle.addfile(info, io.BytesIO(data))
        # An operator runs this script and names the archive themselves; the app never
        # invokes it, and nothing here reads a network request.
        os.replace(temp, archive)  # NOSONAR
    finally:
        if temp.exists():
            temp.unlink()
    return len(records)


def _load_manifest(args: argparse.Namespace) -> tuple[dict[str, Any], list[str], int, int]:
    """Run the mode the arguments select and return what it produced.

    Every mode is reached here, so ``main`` only reports: the manifest, its validation
    errors, a non-zero drift code, and how many images were packed.
    """
    if args.repin and not args.manifest.exists():
        raise CalibrationError(f"no manifest at {args.manifest}; a re-pin needs one to re-pin")
    if args.pack_images is not None:
        if not args.manifest.exists():
            raise CalibrationError(f"no manifest at {args.manifest}; packing needs its pins")
        manifest = read_json(args.manifest)
        errors = validate_manifest(manifest)
        packed = 0 if errors else pack_images(manifest, args.images, args.pack_images)
        return manifest, errors, 0, packed
    if args.manifest.exists() and not args.check:
        manifest, errors, drift_code = _rebuild_or_repin(args)
        return manifest, errors, drift_code, 0
    if args.check:
        manifest = read_json(args.manifest)
        return manifest, validate_manifest(manifest), 0, 0
    sources = validate_sources(read_json(args.sources))
    manifest = collect_manifest(sources, HttpClient(), args.images, texts_dir=args.texts)
    return manifest, commit_manifest(manifest, args.manifest), 0, 0


def _status_line(args: argparse.Namespace, manifest: dict[str, Any], packed: int) -> str:
    """The one line a successful run prints."""
    if args.pack_images is not None:
        return f"Packed {packed} images into {args.pack_images}"
    if args.check:
        return f"Validated {len(manifest['pages'])} pages from {args.manifest}"
    if args.repin:
        return f"Re-pinned {len(manifest['pages'])} pages into {args.manifest}"
    return f"Restored {len(manifest['pages'])} pages from {args.manifest}"


def main(argv: list[str] | None = None) -> int:
    """Entry point for manifest collection and rebuild."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--sources", type=Path, default=DEFAULT_SOURCES)
    parser.add_argument("--manifest", type=Path, default=DEFAULT_MANIFEST)
    parser.add_argument("--images", type=Path, default=DEFAULT_IMAGES)
    parser.add_argument("--texts", type=Path, default=DEFAULT_IMAGES)
    # A re-pin changes the manifest, so it cannot be combined with validating it in place.
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--check", action="store_true", help="validate the existing manifest only")
    mode.add_argument(
        "--repin",
        action="store_true",
        help="accept a rebuild's receipt and move only the text-hash fields",
    )
    mode.add_argument(
        "--pack-images",
        type=Path,
        metavar="ARCHIVE",
        help="pack the pinned images into a deterministic archive, verifying each first",
    )
    args = parser.parse_args(argv)

    try:
        manifest, errors, drift_code, packed = _load_manifest(args)
    except (CalibrationError, OSError) as exc:
        print(str(exc), file=sys.stderr)
        return 2
    if errors:
        for error in errors:
            print(error, file=sys.stderr)
        return 2
    if drift_code:
        return drift_code
    print(_status_line(args, manifest, packed))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
