#!/usr/bin/env python3
"""Unit tests for the committed calibration manifest, at corpus scale.

The fetcher's own tests build a three-page manifest to check shapes. These tests build the
full corpus the plan requires — at least 120 pages, at least 12 books, at least 5 pages per
book, and a publication year in each of the four bands — and check the corpus-scale rules
that only exist at that size: the minimums, the year spread, the aggregated content tags, the
per-book minimum, and the uniqueness of image hashes and page numbers.

No images and no network are needed: only the manifest's JSON is read, because the images
and reference texts are gitignored and rebuilt from it.

Run:
  python3 -m unittest tests.test_ocr_calibration_manifest -v
  # or: pytest tests/test_ocr_calibration_manifest.py -q
"""

from __future__ import annotations

import importlib.util
import json
import sys
import unittest
from pathlib import Path
from types import ModuleType
from typing import Any, Sequence, Union

ROOT = Path(__file__).resolve().parents[1]


def _load_fetcher() -> ModuleType:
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


cal = _load_fetcher()

COMMITTED_MANIFEST = ROOT / "tests" / "fixtures" / "ocr-calibration" / "manifest.json"
# One book in each band the plan requires, then eight more to reach twelve.
YEAR_SPREAD = [1750, 1801, 1851, 1901, 1805, 1855, 1905, 1760, 1860, 1910, 1880, 1899]


def _page(scan: str, index: int, serial: int) -> dict[str, Any]:
    """One pinned page record, with hashes that differ from every other page."""
    digest = f"{serial + 1:064x}"
    base = cal.safe_file_name(scan, index).removesuffix(".img")
    return {
        "book": scan,
        "page": index,
        "revision_id": 1,
        "proofread_quality": 4,
        "wikisource_url": f"https://en.wikisource.org/wiki/Page:{scan}/{index}",
        "thumb_url": "https://upload.wikimedia.org/1.jpg",
        "requested_width": 2000,
        "upload_timestamp": "2024-02-03T04:05:06Z",
        "scan_sha1": "a" * 40,
        "image_sha256": digest,
        "image_file": cal.safe_file_name(scan, index),
        "body_text_file": f"{base}.body.txt",
        "body_text_sha256": digest,
        "header_text_file": f"{base}.header.txt",
        "header_text_sha256": f"{index + 100:064x}",
        "footer_text_file": f"{base}.footer.txt",
        "footer_text_sha256": f"{index + 100:064x}",
        "content_tags": list(cal.CONTENT_TAGS),
        "running_head_lines": [],
    }


def _book(scan: str, year: int, pages: int) -> dict[str, Any]:
    """One book record with the licence evidence the plan requires."""
    return {
        "scan": scan,
        "title": f"Title {scan}",
        "publication_year": year,
        "language": "en",
        "commons_file": f"File:{scan}.pdf",
        "description_url": f"https://commons.wikimedia.org/wiki/File:{scan}.pdf",
        "licence": {
            "template": "PD-old-100",
            "url": "https://example/PD",
            "us_public_domain": True,
        },
        "content_tags": list(cal.CONTENT_TAGS),
    }


def manifest(books: int = 12, pages_per_book: Union[int, Sequence[int]] = 10) -> dict[str, Any]:
    """A corpus-scale manifest that satisfies every rule the plan states.

    ``pages_per_book`` is either one count for every book or one count per book, so a single
    short book can be built inside a set that still meets the 120-page minimum.
    """
    counts = pages_per_book if isinstance(pages_per_book, Sequence) else [pages_per_book] * books
    pages: list[dict[str, Any]] = []
    serial = 0
    for book_index, count in enumerate(counts[:books]):
        pages.extend(
            _page(f"scan-{book_index}", page_index, serial + page_index)
            for page_index in range(count)
        )
        serial += count
    return {
        "schema": 1,
        "books": [
            _book(f"scan-{index}", YEAR_SPREAD[index % len(YEAR_SPREAD)], count)
            for index, count in enumerate(counts[:books])
        ],
        "pages": pages,
    }


class CorpusScale(unittest.TestCase):
    """The minimums the plan puts on the set as a whole."""

    def test_full_corpus_has_no_errors(self) -> None:
        """120 pages, 12 books, 10 pages per book, and every tag covered validates."""
        self.assertEqual(cal.validate_manifest(manifest()), [])

    def test_fewer_than_120_pages_is_reported(self) -> None:
        """The corpus minimum is a count, not a warning."""
        errors = "\n".join(cal.validate_manifest(manifest(pages_per_book=9)))
        self.assertIn("at least 120 are required", errors)

    def test_fewer_than_12_books_is_reported(self) -> None:
        """Twelve books is the minimum, whatever the page count."""
        errors = "\n".join(cal.validate_manifest(manifest(books=11)))
        self.assertIn("at least 12 are required", errors)

    def test_fewer_than_five_pages_per_book_is_reported(self) -> None:
        """A single short book is a corpus rule violation, not a page-level one."""
        full = manifest(books=12, pages_per_book=[11] * 11 + [4])
        self.assertEqual(len(full["pages"]), 125)
        self.assertIn("at least 5 are required", "\n".join(cal.validate_manifest(full)))


class YearSpread(unittest.TestCase):
    """Every publication-year band must be represented."""

    def test_each_band_is_covered(self) -> None:
        """The default corpus has one book in each of 1750-1799 through 1900-1920."""
        self.assertEqual(cal.validate_manifest(manifest()), [])

    def test_a_missing_band_is_reported(self) -> None:
        """Books only from one band leave the others empty."""
        set_books = manifest()
        for book in set_books["books"]:
            book["publication_year"] = 1750
        errors = "\n".join(cal.validate_manifest(set_books))
        for low, high in ((1750, 1799), (1800, 1849), (1850, 1899), (1900, 1920)):
            if low == 1750:
                continue
            self.assertIn(f"no book is in {low}-{high}", errors)

    def test_year_outside_the_range_is_reported(self) -> None:
        """A book from before 1750 is outside the set's span."""
        set_books = manifest()
        set_books["books"][0]["publication_year"] = 1700
        self.assertIn("publication year", "\n".join(cal.validate_manifest(set_books)))


class ContentMix(unittest.TestCase):
    """Aggregated page content tags must cover the plan's list, per book and overall."""

    def test_union_of_page_tags_covers_every_tag(self) -> None:
        """No tag is dropped when pages are aggregated across books."""
        self.assertEqual(cal.validate_manifest(manifest()), [])

    def test_a_missing_aggregate_tag_is_reported(self) -> None:
        """Dropping one tag from every page is reported as a corpus-level gap."""
        set_books = manifest()
        dropped = sorted(cal.CONTENT_TAGS)[0]
        for page in set_books["pages"]:
            page["content_tags"] = [tag for tag in page["content_tags"] if tag != dropped]
        self.assertIn(dropped, "\n".join(cal.validate_manifest(set_books)))

    def test_an_empty_page_tag_list_is_reported(self) -> None:
        """A page with no tags is not treated as a page with all of them."""
        set_books = manifest()
        set_books["pages"][0]["content_tags"] = []
        self.assertIn("tags must be a non-empty array", "\n".join(cal.validate_manifest(set_books)))


class Uniqueness(unittest.TestCase):
    """A repeated image or page entry cannot be verified twice against one pin."""

    def test_duplicate_image_hash_is_reported(self) -> None:
        """Two pages pinned to the same bytes cannot both be admitted."""
        set_books = manifest()
        set_books["pages"][1]["image_sha256"] = set_books["pages"][0]["image_sha256"]
        self.assertIn("repeats an image hash", "\n".join(cal.validate_manifest(set_books)))

    def test_duplicate_page_number_in_one_book_is_reported(self) -> None:
        """Page numbers repeat inside a scan only when they are not unique per book."""
        set_books = manifest()
        set_books["pages"][11]["page"] = 0
        self.assertIn("duplicate page entry", "\n".join(cal.validate_manifest(set_books)))

    def test_page_from_an_undeclared_book_is_reported(self) -> None:
        """A page cannot name a book the manifest does not declare."""
        set_books = manifest()
        set_books["pages"][0]["book"] = "scan-unknown"
        self.assertIn("undeclared book", "\n".join(cal.validate_manifest(set_books)))


class CommittedManifest(unittest.TestCase):
    """The committed file the fetcher writes, checked without images or network."""

    def test_committed_manifest_is_valid_when_present(self) -> None:
        """The durable record validates on its own, or the fetch has not run yet."""
        if not COMMITTED_MANIFEST.is_file():
            self.skipTest(
                "no committed manifest yet; the fetcher's live run creates it "
                "from a curated sources file"
            )
        manifest = json.loads(COMMITTED_MANIFEST.read_text(encoding="utf-8"))
        self.assertEqual(cal.validate_manifest(manifest), [])


if __name__ == "__main__":
    unittest.main()
