#!/usr/bin/env python3
"""Unit tests for scripts/fetch_calibration_set.py, using a fake Wikimedia session."""

from __future__ import annotations

import importlib.util
import sys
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
# The rebuild module is imported by the fetcher, so it is already in sys.modules; patch its
# names through its own module object, not through the fetcher's.
rebuild_module = sys.modules["fetch_calibration_rebuild"]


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


class ReferenceNormalisation(unittest.TestCase):
    """Conservative wikitext normalisation."""

    def test_links_and_allowlisted_templates_unwrap(self) -> None:
        self.assertEqual(
            cal.normalise_reference("[[Princess|The]] {{sc|Princess}} {{c|and}} goblin"),
            "The Princess and goblin",
        )

    def test_unsupported_template_is_rejected(self) -> None:
        with self.assertRaisesRegex(cal.CalibrationError, "unsupported template"):
            cal.normalise_reference("{{unknown|oops}}")

    def test_footnotes_move_to_the_end_once(self) -> None:
        self.assertEqual(
            cal.normalise_reference("Body<ref>footnote</ref> tail"),
            "Body tail footnote",
        )

    def test_long_s_ligatures_and_line_ending_hyphens(self) -> None:
        self.assertEqual(
            cal.normalise_reference("loſt ﬁne\nwonder-\nful"),
            "lost fine wonderful",
        )

    def test_unsupported_tag_is_rejected(self) -> None:
        with self.assertRaisesRegex(cal.CalibrationError, "unsupported tag"):
            cal.normalise_reference("<math>x</math>")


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

        with mock.patch.object(cal, "BACKOFF_S", 0):
            response = cal.query_api(LagSession(), cal.WIKISOURCE_API, {"action": "query"}, "test")
        self.assertIn("query", response)

    def test_exhausted_maxlag_is_reported(self) -> None:
        class LagSession(FakeSession):
            def get_json(self, url: str) -> Any:
                return {"error": {"code": "maxlag", "info": "wait"}}

        session = LagSession()
        with mock.patch.object(cal, "BACKOFF_S", 0):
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


class ModernWikisourceMarkup(unittest.TestCase):
    """The markup Wikisource actually emits today, which the allowlist must cover."""

    def test_one_noinclude_section_is_furniture_at_either_edge(self) -> None:
        """A single merged noinline section carries the page's running-head furniture."""
        text = (
            '<noinclude><pagequality level="4" user="N" />'
            "{{RunningHeader|10|CHAPTER I. CONDITION-OF-ENGLAND QUESTION.|10}}</noinclude>Body\n"
        )
        header, body, footer = cal.split_reference_sections(text)
        self.assertEqual(cal.normalise_reference(body), "Body")
        # The running head sits in the body's only noinline section, so it can be printed
        # at either edge and is used as both the header and the footer.
        self.assertEqual(
            cal.normalise_reference(header, include_running_heads=True),
            "10 CHAPTER I. CONDITION-OF-ENGLAND QUESTION. 10",
        )
        self.assertEqual(
            cal.normalise_reference(footer, include_running_heads=True),
            "10 CHAPTER I. CONDITION-OF-ENGLAND QUESTION. 10",
        )

    def test_three_noinline_sections_are_still_refused(self) -> None:
        with self.assertRaisesRegex(cal.CalibrationError, "unexpected noinclude"):
            cal.split_reference_sections(
                "<noinclude>a</noinclude>b<noinclude>c</noinclude>d<noinclude>e</noinclude>"
            )

    def test_nested_templates_are_normalized_innermost_first(self) -> None:
        self.assertEqual(cal.normalise_reference("{{c|{{smaller|THE}}}}"), "THE")
        self.assertEqual(
            cal.normalise_reference(
                "{{block center/s}}{{c|{{xx-larger|{{bl|Black Man's Lament;}}}}}}{{block center/e}}"
            ),
            "Black Man's Lament;",
        )

    def test_size_first_templates_keep_the_text_they_carry(self) -> None:
        self.assertEqual(cal.normalise_reference("{{fs|180%|AN INDEX}}"), "AN INDEX")
        self.assertEqual(
            cal.normalise_reference("{{lsp|.2em|DUNCAN AND MALCOLM}}"), "DUNCAN AND MALCOLM"
        )

    def test_drop_initial_keeps_the_letter_and_ignores_its_size(self) -> None:
        self.assertEqual(
            cal.normalise_reference("{{dropinitial|A|4em}}NCE upon a time."), "ANCE upon a time."
        )

    def test_modern_style_wrappers_keep_visible_text(self) -> None:
        self.assertEqual(
            cal.normalise_reference("{{asc|OR THE}} {{l|ARTICLE II.}} {{sm|OF}} {{uc|o}}"),
            "OR THE ARTICLE II. OF o",
        )
        self.assertEqual(
            cal.normalise_reference("{{smaller block|LONDON:{{smaller|PRINTED BY}}}}"),
            "LONDON:PRINTED BY",
        )

    def test_furniture_templates_carrying_only_metadata_have_no_text(self) -> None:
        """Furniture whose parameters are a size, a direction, or a reviewer name."""
        for template in (
            "{{gap}}",
            "{{bar|2}}",
            "{{center/s}}",
            "{{sic}}",
            "{{smallrefs}}",
            "{{ts|ARTICLE II.}}",
            "{{dhr}}",
            "{{nopt}}",
            "{{pagequality|4|Reviewer}}",
            "{{anchor|cross-reference-name}}",
            "{{the macmillan company logo}}",
            "{{!}}",
        ):
            self.assertEqual(cal.normalise_reference(template), "", template)

    def test_templates_that_print_a_word_keep_it(self) -> None:
        """Each of these prints real text, so dropping it would delete printed words."""
        self.assertEqual(cal.normalise_reference("{{SIC|tho|though}}"), "tho")
        # The long s a page prints folds to plain `s`, like the rest of the corpus.
        self.assertEqual(cal.normalise_reference("{{ls}}ame"), "same")
        self.assertEqual(cal.normalise_reference("{{hws|sleep|sleeping}}"), "sleep-")
        self.assertEqual(cal.normalise_reference("{{hwe|ing|sleeping}}"), "ing")

    def test_a_parameter_name_is_only_an_identifier(self) -> None:
        """`1=` carries text, a style name does not, and a tag attribute is text."""
        self.assertEqual(cal.normalise_reference("{{c|1=text}}"), "text")
        self.assertEqual(cal.normalise_reference("{{c|text|style=x}}"), "text")
        self.assertEqual(
            cal.normalise_reference(
                '{{block center|width=350px|<poem style="font-size:x">y</poem>}}'
            ),
            "y",
        )
        self.assertEqual(cal.normalise_reference("{{block center|width=350px|words}}"), "words")

    def test_a_long_dash_prints_itself(self) -> None:
        """`{{longdash}}` prints an em dash, so the words either side stay separate."""
        self.assertEqual(cal.normalise_reference("one{{longdash}}two"), "one\u2014two")

    def test_a_gap_separates_the_words_either_side(self) -> None:
        """`{{gap}}` prints blank space, so it is a word break, not nothing."""
        self.assertEqual(cal.normalise_reference("got{{gap}}That"), "got That")
        self.assertEqual(cal.normalise_reference("got{{gap|3em}}That"), "got That")
        self.assertEqual(cal.normalise_reference("be.{{gap|3em}}Shaks"), "be. Shaks")

    def test_text_bearing_templates_keep_their_words(self) -> None:
        """A block or a right-aligned wrapper prints the words it wraps."""
        self.assertEqual(
            cal.normalise_reference("{{block center|<poem>line one</poem>}}"), "line one"
        )
        self.assertEqual(cal.normalise_reference("{{right|5|2em}}"), "5")
        self.assertEqual(cal.normalise_reference("{{right|8}}"), "8")

    def test_a_furniture_template_carrying_text_is_refused(self) -> None:
        """A bordered block prints its contents, so deleting them would be wrong."""
        with self.assertRaisesRegex(cal.CalibrationError, "carries text"):
            cal.normalise_reference("{{border|{{smaller|THE WORDS}}}}")

    def test_running_head_templates_have_no_body_text(self) -> None:
        for template in (
            "{{RunningHeader|4|TITLE|4}}",
            "{{rvh|8|{{asc|ASTRONOMICAL DISCOVERIES.}}}}",
            "{{em}}",
        ):
            self.assertEqual(cal.normalise_reference(template), "", template)

    def test_a_file_link_contributes_no_text_or_display_parameter(self) -> None:
        self.assertEqual(
            cal.normalise_reference(
                "[[File:Some image.jpg|center|300px]] and [[Author:X|X]] wrote"
            ),
            "and X wrote",
        )

    def test_smaller_and_running_head_blocks_are_refused_when_ambiguous(self) -> None:
        """A float box or a two-line divider carries text this reader cannot place."""
        for template in ("{{float right|Page 1}}", "{{dual line|'''OF'''|'''THE'''|style=x:1}}"):
            with self.assertRaisesRegex(cal.CalibrationError, "unsupported", msg=template):
                cal.normalise_reference(template)

    def test_an_unterminated_template_is_reported_not_swallowed(self) -> None:
        with self.assertRaisesRegex(cal.CalibrationError, "unterminated template"):
            cal.normalise_reference("{{c|text")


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


class PrintedTextForms(unittest.TestCase):
    """Markup that stands for printed text, not metadata about the page."""

    def test_emphasis_markers_decode_to_the_words_they_wrap(self) -> None:
        """Two, three, and five apostrophes wrap words; the markers are not words."""
        self.assertEqual(cal.normalise_reference("''italic'' plain"), "italic plain")
        self.assertEqual(cal.normalise_reference("'''bold''' plain"), "bold plain")
        self.assertEqual(cal.normalise_reference("'''''both''''' plain"), "both plain")

    def test_a_single_apostrophe_is_printed_text(self) -> None:
        """One apostrophe prints, so it stays; two or more never do, so they go."""
        self.assertEqual(cal.normalise_reference("don't and O'Brien"), "don't and O'Brien")
        self.assertEqual(cal.normalise_reference("it's a dog's life"), "it's a dog's life")

    def test_emphasis_around_punctuation_and_line_breaks(self) -> None:
        """The markers are markup wherever they sit, so no apostrophe pair survives."""
        self.assertEqual(cal.normalise_reference("''i. e.'', 1777"), "i. e., 1777")
        self.assertEqual(
            cal.normalise_reference("|''January 8th, 1790'' |"), "|January 8th, 1790 |"
        )
        self.assertEqual(cal.normalise_reference("''''four''''"), "'four'")
        self.assertEqual(cal.normalise_reference("''''''six''''''"), "'six'")

    def test_nowiki_prints_its_contents_literally(self) -> None:
        """Nowiki suppresses markup, so its contents reach the reference untouched."""
        self.assertEqual(cal.normalise_reference("<nowiki>''literal''</nowiki>"), "''literal''")

    def test_supported_entities_decode(self) -> None:
        """An entity stands for the printed character the page shows, so it is decoded.

        The decode is faithful rather than a rewriting: `&hellip;` becomes the ellipsis
        character a reader sees, not three full stops, because inventing a different form
        would be guessing at the print.
        """
        self.assertEqual(cal.normalise_reference("Fish & Chips"), "Fish & Chips")
        self.assertEqual(cal.normalise_reference("&hellip;and more"), "…and more")
        self.assertEqual(cal.normalise_reference("caf&eacute;"), "café")
        self.assertEqual(cal.normalise_reference("&#8212;dash"), "—dash")

    def test_an_unsupported_entity_is_refused(self) -> None:
        """An entity this reader does not know cannot be guessed at."""
        with self.assertRaisesRegex(cal.CalibrationError, "unsupported entity"):
            cal.normalise_reference("&faketext;")

    def test_a_line_break_separates_words(self) -> None:
        """<br> ends a line, so the words either side of it stay separate."""
        self.assertEqual(cal.normalise_reference("one<br/>two"), "one two")
        self.assertEqual(cal.normalise_reference("one<br />two"), "one two")


if __name__ == "__main__":
    unittest.main()
