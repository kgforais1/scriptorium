#!/usr/bin/env python3
"""Manifest validation and atomic commit for the calibration fetcher."""

from __future__ import annotations

from pathlib import Path
from typing import Any

from fetch_calibration_common import (
    COMMONS_URL_PREFIX,
    CONTENT_TAGS,
    IMAGE_WIDTH,
    PAGE_FIELDS,
    SCHEMA_SHA1,
    SCHEMA_SHA256,
    THUMB_URL_PREFIXES,
    WIKISOURCE_URL_PREFIX,
    YEAR_RANGES,
    is_nonnegative_int,
    is_positive_int,
    is_rfc3339,
    safe_file_name,
    write_json,
)


def _require_fields(record: Any, fields: tuple[str, ...], label: str, errors: list[str]) -> None:
    """Append one error per missing manifest field."""
    for field in fields:
        if field not in record:
            errors.append(f"{label} is missing {field}")


def _validate_book_licence(licence: Any, name: Any, errors: list[str]) -> None:
    """Validate a book's US public-domain licence evidence."""
    if not isinstance(licence, dict):
        errors.append(f"book {name} licence must be an object")
    elif not (
        licence.get("us_public_domain") is True
        and isinstance(licence.get("template"), str)
        and licence.get("template")
        and isinstance(licence.get("url"), str)
        and licence.get("url")
    ):
        errors.append(f"book {name} is missing US public-domain licence evidence")


def _validate_book_tags(tags: Any, name: Any, errors: list[str]) -> None:
    """Validate a book's content tags."""
    if not isinstance(tags, list) or not tags:
        errors.append(f"book {name} content tags must be a non-empty array")
        return
    for tag in tags:
        if not isinstance(tag, str) or tag not in CONTENT_TAGS:
            errors.append(f"book {name} has unknown content tag {tag}")


def _validate_book(book: Any, errors: list[str]) -> None:
    """Validate one book record."""
    if not isinstance(book, dict):
        errors.append("manifest book must be an object")
        return
    name = book.get("scan")
    for field in (
        "scan",
        "title",
        "publication_year",
        "language",
        "commons_file",
        "description_url",
        "licence",
        "content_tags",
    ):
        if field not in book:
            errors.append(f"book {name} is missing {field}")
    if not isinstance(book.get("scan"), str) or not book.get("scan"):
        errors.append("book scan must be a non-empty string")
    if not isinstance(book.get("title"), str) or not book.get("title"):
        errors.append(f"book {name} title must be a non-empty string")
    if book.get("language") != "en":
        errors.append(f"book {name} language is not en")
    year = book.get("publication_year")
    is_year = isinstance(year, int) and not isinstance(year, bool) and 1750 <= year <= 1920
    if not is_year:
        errors.append(f"book {name} publication year is outside 1750-1920")
    if not isinstance(book.get("commons_file"), str) or not book.get("commons_file"):
        errors.append(f"book {name} commons file must be a non-empty string")
    if not str(book.get("description_url", "")).startswith(COMMONS_URL_PREFIX):
        errors.append(f"book {name} description URL must be a Commons File URL")
    _validate_book_licence(book.get("licence"), name, errors)
    _validate_book_tags(book.get("content_tags"), name, errors)


def _validate_year_spread(books: list[Any], errors: list[str]) -> None:
    """Require at least one book in each publication-year range."""
    for low, high in YEAR_RANGES:
        found = any(
            isinstance(book, dict)
            and isinstance(book.get("publication_year"), int)
            and low <= book["publication_year"] <= high
            for book in books
        )
        if not found:
            errors.append(f"no book is in {low}-{high}")


def _page_key(book: Any, page: Any) -> tuple[str, Any]:
    """Return a hashable page key even for malformed page numbers."""
    safe_page = page if is_nonnegative_int(page) else repr(page)
    return (str(book), safe_page)


def _validate_page_fields(page: Any, key: tuple[Any, Any], errors: list[str]) -> None:
    """Validate one page record's scalar fields, URLs, timestamps, and hashes."""
    _require_fields(page, PAGE_FIELDS, f"page {key}", errors)
    if not is_nonnegative_int(page.get("page")):
        errors.append(f"page {key} page number must be a non-negative integer")
    if not is_positive_int(page.get("revision_id")):
        errors.append(f"page {key} revision id must be a positive integer")
    quality = page.get("proofread_quality")
    if not (isinstance(quality, int) and not isinstance(quality, bool) and quality == 4):
        errors.append(f"page {key} proofread quality is not 4")
    if not str(page.get("wikisource_url", "")).startswith(WIKISOURCE_URL_PREFIX):
        errors.append(f"page {key} Wikisource URL is invalid")
    thumb_url = str(page.get("thumb_url", ""))
    if not thumb_url.startswith(THUMB_URL_PREFIXES):
        errors.append(f"page {key} thumbnail URL is invalid")
    width = page.get("requested_width")
    if not (isinstance(width, int) and not isinstance(width, bool) and width == IMAGE_WIDTH):
        errors.append(f"page {key} width is not {IMAGE_WIDTH}")
    if not is_rfc3339(page.get("upload_timestamp")):
        errors.append(f"page {key} upload timestamp is not RFC 3339")
    if not SCHEMA_SHA1.match(str(page.get("scan_sha1", ""))):
        errors.append(f"page {key} scan sha1 is invalid")
    if not SCHEMA_SHA256.match(str(page.get("image_sha256", ""))):
        errors.append(f"page {key} image hash is invalid")
    if "running_head_lines" in page:
        _validate_running_head_marks(page, key, errors)
    _validate_file_names(page, key, errors)
    for label in ("body", "header", "footer"):
        if not SCHEMA_SHA256.match(str(page.get(f"{label}_text_sha256", ""))):
            errors.append(f"page {key} {label} text hash is invalid")


def _validate_running_head_marks(page: Any, key: tuple[Any, Any], errors: list[str]) -> None:
    """Require reviewer marks to be single-line strings, since each names one OCR line."""
    marks = page.get("running_head_lines")
    if not isinstance(marks, list):
        errors.append(f"page {key} running-head marks must be a list")
        return
    if any(not isinstance(mark, str) or not mark.strip() or "\n" in mark for mark in marks):
        errors.append(f"page {key} running-head marks must be single-line non-empty strings")
        return
    if len(set(marks)) != len(marks):
        errors.append(f"page {key} running-head marks repeat a line")


def _validate_file_names(page: Any, key: tuple[Any, Any], errors: list[str]) -> None:
    """Require deterministic basenames for images and reference text files."""
    book = page.get("book")
    page_number = page.get("page")
    if not isinstance(book, str) or not book or not is_nonnegative_int(page_number):
        return
    base = safe_file_name(book, page_number).removesuffix(".img")
    expected = {
        "image_file": safe_file_name(book, page_number),
        "body_text_file": f"{base}.body.txt",
        "header_text_file": f"{base}.header.txt",
        "footer_text_file": f"{base}.footer.txt",
    }
    for field, name in expected.items():
        if page.get(field) != name:
            errors.append(f"page {key} {field} must be the pinned basename {name}")


def _validate_page_tags(page: Any, key: tuple[Any, Any], errors: list[str]) -> list[str]:
    """Validate and return a page record's content tags."""
    tags = page.get("content_tags", [])
    if not isinstance(tags, list) or not tags:
        errors.append(f"page {key} tags must be a non-empty array")
        return []
    for tag in tags:
        if not isinstance(tag, str) or tag not in CONTENT_TAGS:
            errors.append(f"page {key} has unknown content tag {tag}")
    return [tag for tag in tags if isinstance(tag, str)]


def _validate_pages(
    pages: list[Any], book_scans: set[str], errors: list[str]
) -> tuple[set[str], dict[str, int]]:
    """Validate page records and return seen content tags and per-book counts."""
    tags: set[str] = set()
    per_book: dict[str, int] = {}
    seen_images: set[str] = set()
    seen_pages: set[tuple[str, Any]] = set()
    for page in pages:
        if not isinstance(page, dict):
            errors.append("manifest page must be an object")
            continue
        book_name = page.get("book")
        if not isinstance(book_name, str) or not book_name:
            errors.append("page book must be a non-empty string")
            book_name = "?"
        if book_name not in book_scans:
            errors.append(f"page {book_name} references an undeclared book")
        page_number = page.get("page")
        key = _page_key(book_name, page_number)
        if key in seen_pages:
            errors.append(f"duplicate page entry {key}")
        seen_pages.add(key)
        _validate_page_fields(page, key, errors)
        tags.update(_validate_page_tags(page, key, errors))
        image_hash = str(page.get("image_sha256", ""))
        if image_hash in seen_images:
            errors.append(f"page {key} repeats an image hash")
        seen_images.add(image_hash)
        per_book[book_name] = per_book.get(book_name, 0) + 1
    return tags, per_book


def _validate_book_links(books: list[Any], errors: list[str]) -> set[str]:
    """Return unique declared book scans or record duplicate/missing scans."""
    scans: set[str] = set()
    for book in books:
        if not isinstance(book, dict):
            continue
        scan = book.get("scan")
        if not isinstance(scan, str) or not scan:
            continue
        if scan in scans:
            errors.append(f"duplicate declared book {scan}")
        scans.add(scan)
    return scans


def validate_manifest(manifest: Any) -> list[str]:
    """Return a list of manifest validation errors; empty means valid."""
    if not isinstance(manifest, dict):
        return ["manifest must be an object"]
    errors: list[str] = []
    if manifest.get("schema") != 1:
        errors.append("manifest schema must be 1")
    books = manifest.get("books")
    pages = manifest.get("pages")
    if not isinstance(books, list) or not isinstance(pages, list):
        errors.append("manifest books and pages must be arrays")
        return errors
    if len(pages) < 120:
        errors.append(f"manifest has {len(pages)} pages; at least 120 are required")
    if len(books) < 12:
        errors.append(f"manifest has {len(books)} books; at least 12 are required")
    for book in books:
        _validate_book(book, errors)
    _validate_year_spread(books, errors)
    book_scans = _validate_book_links(books, errors)
    tags, per_book = _validate_pages(pages, book_scans, errors)
    for book, count in per_book.items():
        if count < 5:
            errors.append(f"book {book} has {count} pages; at least 5 are required")
    for scan in book_scans:
        if scan not in per_book:
            errors.append(f"book {scan} has no pages")
    missing = sorted(CONTENT_TAGS - tags)
    if missing:
        errors.append(f"manifest is missing content tags: {', '.join(missing)}")
    return errors


def commit_manifest(manifest: Any, path: Path) -> list[str]:
    """Validate a manifest and write it only when it is valid."""
    errors = validate_manifest(manifest)
    if errors:
        return errors
    path.parent.mkdir(parents=True, exist_ok=True)
    write_json(path, manifest)
    return []
