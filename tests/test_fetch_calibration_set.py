#!/usr/bin/env python3
"""Unit tests for scripts/fetch_calibration_set.py, using a fake Wikimedia session."""

from __future__ import annotations

import importlib.util
import json
import sys
import tarfile
import tempfile
from pathlib import Path
from types import ModuleType
from typing import Any
import unittest
from unittest import mock
from urllib.parse import urlparse, parse_qs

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
# Modules the fetcher imports are already in sys.modules; patch their names through their own
# module objects, not through the fetcher's, or the patch changes nothing.
rebuild_module = sys.modules["fetch_calibration_rebuild"]
common_module = sys.modules["fetch_calibration_common"]


class FakeSession:
    """A fake MediaWiki client shaped like the live API."""

    def __init__(self) -> None:
        self.json_urls: list[str] = []
        self.byte_urls: list[str] = []
        self.titles_by_revision = {1001: "Page:book/1", 1002: "Page:book/2"}

    def get_json(self, url: str) -> Any:
        self.json_urls.append(url)
        params = parse_qs(urlparse(url).query)
        prop = params.get("prop", [""])[0]
        if prop == "imageinfo":
            page = int(params["iiurlparam"][0].split("-")[0].removeprefix("page"))
            return {
                "query": {
                    "pages": [
                        {
                            "imageinfo": [
                                {
                                    "thumburl": f"https://upload.wikimedia.org/{page}.jpg",
                                    "timestamp": "2024-02-03T04:05:06Z",
                                    "sha1": "a" * 40,
                                    "mime": "application/pdf",
                                }
                            ]
                        }
                    ]
                }
            }
        if prop == "revisions|proofread":
            pages = []
            for title in params.get("titles", [""])[0].split("|"):
                number = int(title.rsplit("/", 1)[1])
                pages.append(
                    {
                        "title": title,
                        "proofread": {"quality": 4, "quality_text": "Without text"},
                        "revisions": [{"revid": 1000 + number, "timestamp": "now"}],
                    }
                )
            return {"query": {"pages": pages}}
        if prop == "revisions":
            revision = int(params.get("revids", ["0"])[0])
            return {
                "query": {
                    "pages": [
                        {
                            "title": self.titles_by_revision[revision],
                            "revisions": [
                                {
                                    "revid": revision,
                                    "slots": {"main": {"content": "Hello world"}},
                                }
                            ],
                        }
                    ]
                }
            }
        raise AssertionError(f"unexpected query: {url}")

    def get_bytes(self, url: str, limit: int) -> bytes:
        self.byte_urls.append(url)
        data = f"image:{url}".encode("utf-8")
        assert len(data) <= limit
        return data


def _source_book(scan: str, pages: list[int]) -> dict[str, Any]:
    return {
        "scan": scan,
        "title": f"Title {scan}",
        "publication_year": 1800,
        "language": "en",
        "commons_file": f"File:{scan}.pdf",
        "description_url": f"https://commons.wikimedia.org/wiki/File:{scan}.pdf",
        "licence": {
            "template": "PD-old-100",
            "url": "https://example/PD",
            "us_public_domain": True,
        },
        "content_tags": ["roman", "footnotes"],
        "pages": pages,
    }


def _manifest_page(book: str, index: int) -> dict[str, Any]:
    hash1 = f"{index + 1:064x}"
    hash2 = f"{index + 100:064x}"
    base = cal.safe_file_name(book, index).removesuffix(".img")
    return {
        "book": book,
        "page": index,
        "revision_id": 1,
        "proofread_quality": 4,
        "wikisource_url": f"https://en.wikisource.org/wiki/Page:{book}/{index}",
        "thumb_url": "https://upload.wikimedia.org/1.jpg",
        "requested_width": 2000,
        "upload_timestamp": "2024-02-03T04:05:06Z",
        "scan_sha1": "a" * 40,
        "image_sha256": hash1,
        "image_file": cal.safe_file_name(book, index),
        "body_text_file": f"{base}.body.txt",
        "body_text_sha256": hash1,
        "header_text_file": f"{base}.header.txt",
        "header_text_sha256": hash2,
        "footer_text_file": f"{base}.footer.txt",
        "footer_text_sha256": hash2,
        "content_tags": list(cal.CONTENT_TAGS),
        "running_head_lines": [],
    }


def _valid_manifest() -> dict[str, Any]:
    books = []
    pages = []
    years = [1750, 1801, 1851, 1901, 1805, 1855, 1905, 1760, 1860, 1910, 1880, 1899]
    for index in range(12):
        scan = f"scan-{index}"
        books.append(
            {
                "scan": scan,
                "title": f"Book {index}",
                "publication_year": years[index],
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
        )
        pages.extend(_manifest_page(scan, index * 10 + page) for page in range(10))
    return {"schema": 1, "books": books, "pages": pages}


class SourceValidation(unittest.TestCase):
    """Source curation validation."""

    def test_valid_sources_pass(self) -> None:
        sources = {"books": [_source_book("scan", [1, 2])]}
        self.assertEqual(cal.validate_sources(sources), [_source_book("scan", [1, 2])])

    def test_unknown_content_tag_is_rejected(self) -> None:
        book = _source_book("scan", [1])
        book["content_tags"] = ["not-a-tag"]
        with self.assertRaises(cal.CalibrationError):
            cal.validate_sources({"books": [book]})

    def test_non_public_domain_is_rejected(self) -> None:
        book = _source_book("scan", [1])
        book["licence"]["us_public_domain"] = False
        with self.assertRaises(cal.CalibrationError):
            cal.validate_sources({"books": [book]})


class ManifestValidation(unittest.TestCase):
    """Committed manifest validation."""

    def test_valid_manifest_reports_no_errors(self) -> None:
        self.assertEqual(cal.validate_manifest(_valid_manifest()), [])

    def test_missing_content_tag_is_reported(self) -> None:
        manifest = _valid_manifest()
        for page in manifest["pages"]:
            page["content_tags"] = ["roman"]
        errors = "\\n".join(cal.validate_manifest(manifest))
        self.assertIn("italic", errors)

    def test_wrong_width_is_reported(self) -> None:
        manifest = _valid_manifest()
        manifest["pages"][0]["requested_width"] = 1000
        errors = "\\n".join(cal.validate_manifest(manifest))
        self.assertIn("width is not 2000", errors)


class Collection(unittest.TestCase):
    """Collecting one book with no network."""

    def test_collect_manifest_pins_hashes_and_revisions(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            session = FakeSession()
            manifest = cal.collect_manifest([_source_book("book", [1, 2])], session, Path(tmp))
        page = manifest["pages"][0]
        self.assertEqual(page["page"], 1)
        self.assertEqual(page["revision_id"], 1001)
        hashes = [page["image_sha256"] for page in manifest["pages"]]
        self.assertEqual(len(set(hashes)), len(hashes))
        self.assertTrue(page["body_text_file"].endswith("0001.body.txt"))
        self.assertEqual(
            page["body_text_sha256"], cal.sha256_bytes(("Hello world" + "\n").encode())
        )
        self.assertTrue(page["image_file"].endswith("0001.img"))
        self.assertTrue(any("revids=1001" in url for url in session.json_urls))
        self.assertTrue(any("maxlag=5" in url for url in session.json_urls))

    def test_unvalidated_page_is_rejected(self) -> None:
        class Unvalidated(FakeSession):
            def get_json(self, url: str) -> Any:
                params = parse_qs(urlparse(url).query)
                response = super().get_json(url)
                if params.get("prop", [""])[0] == "revisions|proofread":
                    response["query"]["pages"][0]["proofread"]["quality"] = 3
                return response

        source = _source_book("book", [1])
        session = Unvalidated()
        with tempfile.TemporaryDirectory() as tmp:
            with self.assertRaisesRegex(cal.CalibrationError, "proofread quality 4"):
                cal.collect_manifest([source], session, Path(tmp))


class PinnedReferences(unittest.TestCase):
    """Pinned revision and scan metadata checks."""

    def test_title_mismatch_is_rejected(self) -> None:
        session = FakeSession()
        session.titles_by_revision[1001] = "Page:other/9"
        with self.assertRaisesRegex(cal.CalibrationError, "pinned revision 1001 was not returned"):
            cal.query_reference(session, "Page:book/1", 1001)

    def test_non_djvu_pdf_scan_is_rejected(self) -> None:
        class JpegScan(FakeSession):
            def get_json(self, url: str) -> Any:
                response = super().get_json(url)
                if "prop=imageinfo" in url:
                    response["query"]["pages"][0]["imageinfo"][0]["mime"] = "image/jpeg"
                return response

        book = _source_book("book", [1])
        session = JpegScan()
        with tempfile.TemporaryDirectory() as tmp:
            with self.assertRaisesRegex(cal.CalibrationError, "not a DjVu or PDF"):
                cal.collect_manifest([book], session, Path(tmp))


class ManifestIntegrity(unittest.TestCase):
    """Strict manifest linkage and scalar validation."""

    def test_orphan_page_is_rejected(self) -> None:
        manifest = _valid_manifest()
        manifest["pages"][0]["book"] = "missing-book"
        self.assertIn(
            "page missing-book references an undeclared book",
            "\n".join(cal.validate_manifest(manifest)),
        )

    def test_declared_book_needs_pages(self) -> None:
        manifest = _valid_manifest()
        manifest["pages"] = [page for page in manifest["pages"] if page["book"] != "scan-0"]
        self.assertIn(
            "book scan-0 has no pages",
            "\n".join(cal.validate_manifest(manifest)),
        )

    def test_page_quality_must_be_four(self) -> None:
        manifest = _valid_manifest()
        manifest["pages"][0]["proofread_quality"] = 3
        self.assertIn(
            "proofread quality is not 4",
            "\n".join(cal.validate_manifest(manifest)),
        )

    def test_bad_urls_and_timestamp_are_rejected(self) -> None:
        manifest = _valid_manifest()
        manifest["pages"][0]["wikisource_url"] = "https://example.com/x"
        manifest["pages"][0]["thumb_url"] = "https://example.com/x.jpg"
        manifest["pages"][0]["upload_timestamp"] = "not-a-timestamp"
        errors = "\n".join(cal.validate_manifest(manifest))
        self.assertIn("Wikisource URL is invalid", errors)
        self.assertIn("thumbnail URL is invalid", errors)
        self.assertIn("upload timestamp is not RFC 3339", errors)

    def test_duplicate_declared_book_is_rejected(self) -> None:
        manifest = _valid_manifest()
        manifest["books"].append(dict(manifest["books"][0]))
        self.assertIn("duplicate declared book scan-0", "\n".join(cal.validate_manifest(manifest)))


class ReferenceSections(unittest.TestCase):
    """Header/footer separation and visible template semantics."""

    def test_header_body_footer_are_separated(self) -> None:
        header, body, footer = cal.split_reference_sections(
            "<noinclude>{{pagequality|4|User}}{{center|TITLE}}</noinclude>Body\n"
            "<noinclude>{{Center|71}}</noinclude>"
        )
        self.assertIn("TITLE", cal.normalise_reference(header))
        self.assertEqual(cal.normalise_reference(body), "Body")
        self.assertEqual(cal.normalise_reference(footer), "71")

    def test_metadata_templates_have_no_visible_text(self) -> None:
        self.assertEqual(cal.normalise_reference("{{pagequality|4|User}}"), "")
        self.assertEqual(cal.normalise_reference("X {{rule|80}} Y"), "X Y")

    def test_formatting_templates_keep_visible_text(self) -> None:
        self.assertEqual(cal.normalise_reference("{{larger|Big}} {{smaller|small}}"), "Big small")

    def test_footnote_markup_is_rejected(self) -> None:
        with self.assertRaisesRegex(cal.CalibrationError, "unsupported template"):
            cal.normalise_reference("Body<ref>{{unknown|oops}}</ref>")
        self.assertEqual(cal.normalise_reference("Body<ref>fooſ</ref>"), "Body foos")


class ApiLimits(unittest.TestCase):
    """MediaWiki HTTP 200 limit payloads use bounded backoff."""

    def test_transient_maxlag_then_success(self) -> None:
        class LagSession(FakeSession):
            def __init__(self) -> None:
                super().__init__()
                self.calls = 0

            def get_json(self, url: str) -> Any:
                self.calls += 1
                if self.calls == 1:
                    return {"error": {"code": "maxlag", "info": "wait"}}
                return {"query": {"ok": True}}

        with mock.patch.object(common_module, "BACKOFF_S", 0):
            response = cal.query_api(LagSession(), cal.WIKISOURCE_API, {"action": "query"}, "test")
        self.assertIn("query", response)

    def test_exhausted_maxlag_is_reported(self) -> None:
        class LagSession(FakeSession):
            def get_json(self, url: str) -> Any:
                return {"error": {"code": "maxlag", "info": "wait"}}

        session = LagSession()
        with mock.patch.object(common_module, "BACKOFF_S", 0):
            with self.assertRaisesRegex(cal.CalibrationError, "failed after 5 attempts"):
                cal.query_api(session, cal.WIKISOURCE_API, {"action": "query"}, "test")


class ManifestCommit(unittest.TestCase):
    """A manifest is written only after validation."""

    def test_invalid_manifest_is_not_written(self) -> None:
        manifest = _valid_manifest()
        manifest["schema"] = 2
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "manifest.json"
            path.write_text('{"old":true}', encoding="utf-8")
            errors = cal.commit_manifest(manifest, path)
            self.assertTrue(errors)
            self.assertEqual(path.read_text(encoding="utf-8"), '{"old":true}')


class CheckMode(unittest.TestCase):
    """Checking a manifest is a local, read-only operation."""

    def test_check_validates_pins_without_restoring_files(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            path = root / "manifest.json"
            original = json.dumps(_valid_manifest()).encode("utf-8")
            path.write_bytes(original)
            with mock.patch.object(cal, "HttpClient") as client:
                code = cal.main(
                    [
                        "--check",
                        "--manifest", str(path),
                        "--images", str(root / "images"),
                        "--texts", str(root / "texts"),
                    ]
                )
            self.assertEqual(code, 0)
            client.assert_not_called()
            self.assertEqual(path.read_bytes(), original)
            self.assertEqual(list(root.iterdir()), [path])


class StrictValidation(unittest.TestCase):
    """Malformed manifest values produce errors, not exceptions."""

    def test_non_scalar_page_number_is_reported(self) -> None:
        manifest = _valid_manifest()
        manifest["pages"][0]["page"] = []
        errors = "\n".join(cal.validate_manifest(manifest))
        self.assertIn("page number must be a non-negative integer", errors)

    def test_non_string_content_tag_is_reported(self) -> None:
        manifest = _valid_manifest()
        manifest["pages"][0]["content_tags"] = [{}]
        errors = "\n".join(cal.validate_manifest(manifest))
        self.assertIn("unknown content tag", errors)

    def test_malformed_running_head_marks_are_reported(self) -> None:
        """A mark names one OCR line, so a multi-line or empty mark is refused."""
        manifest = _valid_manifest()
        manifest["pages"][0]["running_head_lines"] = ["two\nlines"]
        errors = "\n".join(cal.validate_manifest(manifest))
        self.assertIn("running-head marks must be single-line non-empty strings", errors)

    def test_a_repeated_running_head_mark_is_reported(self) -> None:
        """A mark that names the same line twice would remove it twice over."""
        manifest = _valid_manifest()
        manifest["pages"][0]["running_head_lines"] = ["THE BOOK", "THE BOOK"]
        errors = "\n".join(cal.validate_manifest(manifest))
        self.assertIn("running-head marks repeat a line", errors)

    def test_marks_that_are_not_a_list_are_reported(self) -> None:
        """The field is a list of lines, so a bare string is refused."""
        manifest = _valid_manifest()
        manifest["pages"][0]["running_head_lines"] = "THE BOOK"
        errors = "\n".join(cal.validate_manifest(manifest))
        self.assertIn("running-head marks must be a list", errors)

    def test_fractional_quality_and_width_are_rejected(self) -> None:
        manifest = _valid_manifest()
        manifest["pages"][0]["proofread_quality"] = 4.0
        manifest["pages"][0]["requested_width"] = 2000.0
        errors = "\n".join(cal.validate_manifest(manifest))
        self.assertIn("proofread quality is not 4", errors)
        self.assertIn("width is not 2000", errors)


class ManifestFileNames(unittest.TestCase):
    """Committed file identities must be deterministic basenames."""

    def test_absolute_and_traversal_paths_are_rejected(self) -> None:
        manifest = _valid_manifest()
        manifest["pages"][0]["image_file"] = "/etc/passwd"
        manifest["pages"][0]["body_text_file"] = "../escape.txt"
        errors = "\n".join(cal.validate_manifest(manifest))
        self.assertIn("image_file must be the pinned basename", errors)
        self.assertIn("body_text_file must be the pinned basename", errors)


class TemplateSections(unittest.TestCase):
    """Header running heads and template parameter safety."""

    def test_running_head_is_visible_in_header_only(self) -> None:
        text = "<noinclude>{{pagequality|4|User}}{{rh|2|CHAPTER|3}}</noinclude>Body<noinclude>{{Center|71}}</noinclude>"
        header, body, footer = cal.split_reference_sections(text)
        self.assertEqual(cal.normalise_reference(header, include_running_heads=True), "2 CHAPTER 3")
        self.assertEqual(cal.normalise_reference(body), "Body")
        self.assertEqual(cal.normalise_reference(footer, include_running_heads=True), "71")

    def test_style_parameters_are_ignored(self) -> None:
        self.assertEqual(cal.normalise_reference("{{center|TITLE|style=fontsize:14pt}}"), "TITLE")

    def test_unsupported_extra_positional_parameter_is_rejected(self) -> None:
        with self.assertRaisesRegex(cal.CalibrationError, "unsupported parameters"):
            cal.normalise_reference("{{center|TITLE|EXTRA}}")


class ImagePacking(unittest.TestCase):
    """The packer copies a verified corpus, deterministically, and publishes nothing."""

    @staticmethod
    def _corpus(root: Path) -> dict[str, Any]:
        """A two-image manifest whose bytes are already on disk, given out of order."""
        pages = []
        for name, data in (("b-2.img", b"second"), ("b-1.img", b"first")):
            (root / name).write_bytes(data)
            pages.append({"image_file": name, "image_sha256": cal.sha256_bytes(data)})
        return {"schema": 1, "pages": pages}

    @staticmethod
    def _single_page_manifest(root: Path) -> dict[str, Any]:
        """A validating one-page manifest whose image is on disk under ``root``."""
        manifest = _valid_manifest()
        page = manifest["pages"][0]
        data = b"image-bytes"
        (root / page["image_file"]).write_bytes(data)
        page["image_sha256"] = cal.sha256_bytes(data)
        books = [book for book in manifest["books"] if book["scan"] == page["book"]]
        return {"schema": 1, "books": books, "pages": [page]}

    def test_the_cli_accepts_pack_images(self) -> None:
        """Finding 7 was that the flag was advertised and absent, so the parser must take it."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = root / "manifest.json"
            manifest.write_text(json.dumps(self._single_page_manifest(root)), encoding="utf-8")
            archive = root / "corpus.tar.gz"
            # The corpus-level minimums (120 pages, 12 books) are not what this test is about;
            # it is about the flag being registered and routed to the packer.
            with mock.patch.object(cal, "validate_manifest", return_value=[]):
                code = cal.main(
                    [
                        "--manifest",
                        str(manifest),
                        "--images",
                        str(root),
                        "--pack-images",
                        str(archive),
                    ]
                )
            self.assertEqual(code, 0)
            self.assertTrue(archive.is_file())

    def test_the_archive_holds_every_image_in_name_order(self) -> None:
        """Sorted names and fixed metadata make the archive a stable artifact."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = self._corpus(root)
            archive = root / "corpus.tar.gz"
            self.assertEqual(cal.pack_images(manifest, root, archive), 2)
            with tarfile.open(archive) as bundle:
                members = bundle.getmembers()
            self.assertEqual([member.name for member in members], ["b-1.img", "b-2.img"])
            self.assertTrue(all(member.mtime == 0 for member in members))
            self.assertTrue(all(member.uid == 0 and member.gid == 0 for member in members))

    def test_a_failed_pack_leaves_no_archive(self) -> None:
        """A refusal must not leave a truncated archive behind for someone to ship."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = self._corpus(root)
            (root / "b-1.img").write_bytes(b"tampered")
            archive = root / "corpus.tar.gz"
            with self.assertRaises(cal.CalibrationError):
                cal.pack_images(manifest, root, archive)
            self.assertFalse(archive.exists())
            self.assertEqual(list(root.glob(".corpus.tar.gz.*.tmp")), [])

    def test_missing_later_image_keeps_previous_archive(self) -> None:
        """A partial pack must leave the last good archive intact."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = self._corpus(root)
            archive = root / "corpus.tar.gz"
            cal.pack_images(manifest, root, archive)
            previous = archive.read_bytes()
            (root / "b-2.img").unlink()

            with self.assertRaisesRegex(cal.CalibrationError, r"b-2\.img is missing"):
                cal.pack_images(manifest, root, archive)

            self.assertEqual(archive.read_bytes(), previous)
            self.assertEqual(list(root.glob(".corpus.tar.gz.*.tmp")), [])

    def test_packing_twice_produces_identical_bytes(self) -> None:
        """A timestamp in the gzip header would change the bytes on every run."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = self._corpus(root)
            cal.pack_images(manifest, root, root / "one.tar.gz")
            cal.pack_images(manifest, root, root / "two.tar.gz")
            self.assertEqual((root / "one.tar.gz").read_bytes(), (root / "two.tar.gz").read_bytes())

    def test_the_gzip_header_carries_no_timestamp(self) -> None:
        """A clock in the gzip header would change the bytes on every run, so read it directly.

        Two packs in the same second compare equal even when the header holds a timestamp, so
        the header bytes are the only reliable check.
        """
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = self._corpus(root)
            archive = root / "corpus.tar.gz"
            cal.pack_images(manifest, root, archive)
            self.assertEqual(archive.read_bytes()[4:8], b"\x00\x00\x00\x00")

    def test_a_tampered_image_is_refused_before_it_is_packed(self) -> None:
        """The archive must be a copy of the verified corpus, not of what is on disk."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = self._corpus(root)
            (root / "b-1.img").write_bytes(b"tampered")
            with self.assertRaisesRegex(cal.CalibrationError, "does not match its pinned"):
                cal.pack_images(manifest, root, root / "corpus.tar.gz")


if __name__ == "__main__":
    unittest.main()
