#!/usr/bin/env python3
# policy:file-size allow=700 reason=one module's contract: rebuild, receipt, apply, and
# verify are one flow, and splitting the tests would scatter a single invariant
"""Unit tests for the calibration rebuild path, which restores tmp/ from its manifest.

The manifest is the durable record and the images and texts are disposable, so these tests
use a fake MediaWiki session that replays pinned revisions and an unchanged Commons upload.
No network is used and nothing is written outside a temporary directory.
"""

from __future__ import annotations

import io
import json
import sys
import tempfile
import unittest
from pathlib import Path
from typing import Any
from contextlib import redirect_stdout
from unittest import mock

ROOT = Path(__file__).resolve().parents[1]


def _load_module() -> Any:
    """Load the fetcher and the rebuild module it imports, by their runtime names."""
    scripts = str(ROOT / "scripts")
    if scripts not in sys.path:
        sys.path.insert(0, scripts)
    import importlib.util

    path = ROOT / "scripts" / "fetch_calibration_set.py"
    spec = importlib.util.spec_from_file_location("fetch_calibration_set", path)
    assert spec is not None
    assert spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    rebuild = sys.modules["fetch_calibration_rebuild"]
    return module, rebuild


cal, rebuild_module = _load_module()


IMAGE_BYTES = b"image-bytes"


def _source_book_list() -> list[dict[str, Any]]:
    """Two one-page books, enough for a rebuild fixture."""
    books = []
    for number in (1, 2):
        scan = f"book-{number}"
        books.append(
            {
                "scan": scan,
                "title": f"Title {scan}",
                "publication_year": 1900,
                "language": "en",
                "commons_file": f"File:{scan}.pdf",
                "description_url": f"https://commons.wikimedia.org/wiki/File:{scan}.pdf",
                "licence": {
                    "template": "PD-US",
                    "url": "https://example/PD",
                    "us_public_domain": True,
                },
                "content_tags": list(cal.CONTENT_TAGS),
                "pages": [number],
            }
        )
    return books


class _PinSession(cal.FakeSession):
    """Replays one pinned revision and an unchanged Commons upload per page."""

    def __init__(self, manifest: dict[str, Any]) -> None:
        super().__init__({}, {})
        self.by_revision = {
            page["revision_id"]: page for page in manifest["pages"] if isinstance(page, dict)
        }

    def get_json(self, url: str) -> Any:
        if "revisions" in url:
            revision = int(url.split("revids=")[1].split("&")[0])
            page = self.by_revision[revision]
            return {
                "query": {
                    "pages": [
                        {
                            "title": f"Page:{page['book']}/{page['page']}",
                            "revisions": [
                                {
                                    "revid": revision,
                                    "slots": {
                                        "main": {
                                            "content": (
                                                "<noinclude>header</noinclude>body"
                                                "<noinclude>footer</noinclude>"
                                            )
                                        }
                                    },
                                }
                            ],
                        }
                    ]
                }
            }
        return {
            "query": {
                "pages": [
                    {
                        "imageinfo": [
                            {
                                "url": "https://upload.wikimedia.org/1.jpg",
                                "timestamp": "2024-02-03T04:05:06Z",
                                "sha1": "a" * 40,
                                "thumburl": "https://thumb.wikimedia.org/1.jpg",
                                "mime": "application/pdf",
                            }
                        ]
                    }
                ]
            }
        }

    def get_bytes(self, url: str, limit: int) -> bytes:
        return IMAGE_BYTES


class RebuildFromPins(unittest.TestCase):
    """A committed manifest is the durable record; tmp/ is rebuilt from it."""

    def _page(self, number: int, root: Path, body: str) -> dict[str, Any]:
        """One page record with its pinned files written under ``root``."""
        scan = f"book-{number}"
        base = cal.safe_file_name(scan, number).removesuffix(".img")
        fields: dict[str, Any] = {}
        for label, text in (("body", body), ("header", "header"), ("footer", "footer")):
            name = f"{base}.{label}.txt"
            data = (text + "\n").encode("utf-8")
            (root / name).write_bytes(data)
            fields[f"{label}_text_file"] = name
            fields[f"{label}_text_sha256"] = cal.sha256_bytes(data)
        image_name = cal.safe_file_name(scan, number)
        (root / image_name).write_bytes(IMAGE_BYTES)
        return {
            "book": scan,
            "page": number,
            "revision_id": 1000 + number,
            "proofread_quality": 4,
            "wikisource_url": f"https://en.wikisource.org/wiki/Page:{scan}/{number}",
            "thumb_url": "https://upload.wikimedia.org/1.jpg",
            "requested_width": 2000,
            "upload_timestamp": "2024-02-03T04:05:06Z",
            "scan_sha1": "a" * 40,
            "image_sha256": cal.sha256_bytes(IMAGE_BYTES),
            "image_file": image_name,
            "content_tags": list(cal.CONTENT_TAGS),
            "running_head_lines": [],
            **fields,
        }

    def _manifest(self, root: Path, body: str = "body") -> dict[str, Any]:
        """A two-page manifest whose pinned files are already on disk."""
        root.mkdir(parents=True, exist_ok=True)
        pages = [self._page(number, root, body) for number in (1, 2)]
        return {"schema": 1, "books": _source_book_list(), "pages": pages}

    def _rebuild(self, manifest: dict[str, Any], tmp: str, session: Any = None) -> Any:
        """Run one rebuild pass against a session that replays the pinned revisions."""
        return cal.rebuild_manifest(
            session or _PinSession(manifest), manifest, Path(tmp), Path(tmp)
        )

    def test_rebuild_leaves_matching_pins_alone(self) -> None:
        """Text that already matches its pins restores with no drift."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = self._manifest(root, body="body")
            result = self._rebuild(manifest, tmp)
            self.assertEqual(result.drift, [])
            self.assertEqual(len(result.entries), 6)

    def test_rebuild_records_drift_and_a_receipt_is_required(self) -> None:
        """Re-normalised text that no longer matches is drift, and only a receipt re-pins."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = self._manifest(root, body="pinned body")
            result = self._rebuild(manifest, tmp)
            self.assertTrue(result.drift)
            self.assertEqual(len(result.entries), 6)
            self.assertFalse(cal.receipt_path(root).exists())
            with self.assertRaisesRegex(cal.CalibrationError, "no receipt"):
                cal.read_receipt(root)

    def test_a_receipt_is_refused_by_a_different_normaliser(self) -> None:
        """A receipt is bound to the normaliser, so it cannot re-pin another version's output."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = self._manifest(root, body="pinned body")
            result = self._rebuild(manifest, tmp)
            receipt = cal.emit_receipt(manifest, result, root)
            forged = json.loads(receipt.read_text(encoding="utf-8"))
            forged["normaliser_sha256"] = "0" * 64
            with self.assertRaisesRegex(cal.CalibrationError, "different normaliser"):
                cal.apply_receipt(manifest, forged, root)

    def test_the_fold_helper_is_part_of_the_normaliser_digest(self) -> None:
        """A change to the shared fold changes every reference text, so it must be digested."""
        names = [path.name for path in rebuild_module.normaliser_sources()]
        self.assertIn("ocr_text.py", names)

    def test_a_change_to_the_fold_helper_invalidates_a_receipt(self) -> None:
        """Editing only the fold helper must still make an old receipt unusable."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            fold = root / "ocr_text.py"
            fold.write_text("# original fold\n", encoding="utf-8")
            manifest = self._manifest(root, body="pinned body")
            with mock.patch.object(rebuild_module, "normaliser_sources", return_value=[fold]):
                result = self._rebuild(manifest, tmp)
                receipt = cal.emit_receipt(manifest, result, root)
                parsed = json.loads(receipt.read_text(encoding="utf-8"))
                fold.write_text("# changed fold\n", encoding="utf-8")
                with self.assertRaisesRegex(cal.CalibrationError, "different normaliser"):
                    cal.apply_receipt(manifest, parsed, root)

    def test_a_rebuild_leaves_no_receipt_after_a_source_refusal(self) -> None:
        """A page whose Commons upload has moved stops the run and leaves nothing to re-pin."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            # The pinned body differs from what the pinned revision normalises to, so this
            # page really drifts, so the run has drift to record when it is refused.
            manifest = self._manifest(root, body="pinned body")
            drifted = {
                "timestamp": "2030-01-01T00:00:00Z",
                "sha1": "b" * 40,
                "thumburl": "https://thumb.wikimedia.org/1.jpg",
                "mime": "application/pdf",
                "url": "https://upload.wikimedia.org/1.jpg",
            }
            # A stale receipt from an earlier pass must not survive a failed rebuild,
            # because a re-pin is only ever authorised by the pass that just ran.
            planted = cal.receipt_path(root)
            planted.write_text(json.dumps({"entries": [], "complete_pass": True}), encoding="utf-8")
            with mock.patch.object(rebuild_module, "query_commons", return_value=drifted):
                with mock.patch.object(cal, "HttpClient", return_value=_PinSession(manifest)):
                    code = self._main(manifest, root)
            self.assertEqual(code, 2)
            self.assertFalse(planted.exists())

    def _main(self, manifest: dict[str, Any], root: Path) -> int:
        """Run the CLI over one manifest, with its pinned session and texts root."""
        manifest_path = root / "manifest.json"
        cal.write_json(manifest_path, manifest)
        return cal.main(
            ["--manifest", str(manifest_path), "--images", str(root), "--texts", str(root)]
        )

    def test_a_receipt_re_pins_only_the_three_text_hashes(self) -> None:
        """A successful re-pin moves the three text hashes and nothing else."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = self._manifest(root, body="pinned body")
            result = self._rebuild(manifest, tmp)
            cal.emit_receipt(manifest, result, root)
            parsed = self._parsed(root)
            repinned = cal.apply_receipt(manifest, parsed, root)
            changed = [
                (before[hash_field], after[hash_field])
                for before, after in zip(manifest["pages"], repinned["pages"])
                for _label, _file, hash_field in rebuild_module.TEXT_FIELDS
            ]
            self.assertTrue(any(before != after for before, after in changed))
            self.assertEqual(manifest["books"], repinned["books"])
            self.assertEqual(manifest["books"], repinned["books"])
            self.assertEqual(
                [page["image_sha256"] for page in manifest["pages"]],
                [page["image_sha256"] for page in repinned["pages"]],
            )

    def test_an_altered_text_is_refused(self) -> None:
        """A file that no longer hashes to the receipt's new hash is refused."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = self._manifest(root, body="pinned body")
            result = self._rebuild(manifest, tmp)
            cal.emit_receipt(manifest, result, root)
            (root / result.entries[0]["file"]).write_text("tampered\n", encoding="utf-8")
            parsed = self._parsed(root)
            with self.assertRaisesRegex(cal.CalibrationError, "does not match the receipt"):
                cal.apply_receipt(manifest, parsed, root)

    def test_a_receipt_cannot_move_a_hash_onto_another_file(self) -> None:
        """An entry must name the manifest's own file for its section."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = self._manifest(root, body="pinned body")
            result = self._rebuild(manifest, tmp)
            receipt = cal.emit_receipt(manifest, result, root)
            forged = json.loads(receipt.read_text(encoding="utf-8"))
            forged["entries"][0]["file"] = result.entries[1]["file"]
            with self.assertRaisesRegex(cal.CalibrationError, "is not the manifest's"):
                cal.apply_receipt(manifest, forged, root)

    def test_a_stale_manifest_is_refused(self) -> None:
        """A receipt bound to a different manifest cannot re-pin this one."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = self._manifest(root, body="pinned body")
            result = self._rebuild(manifest, tmp)
            cal.emit_receipt(manifest, result, root)
            # A different manifest with the same pages: its digest no longer matches.
            other = self._manifest(root, body="pinned body")
            other["books"][0]["publication_year"] = 1750
            parsed = self._parsed(root)
            with self.assertRaisesRegex(cal.CalibrationError, "manifest is not the one on disk"):
                cal.apply_receipt(other, parsed, root)

    def test_a_receipt_must_describe_every_page_and_section(self) -> None:
        """An entry too few is as much a refusal as an entry too many."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = self._manifest(root, body="pinned body")
            result = self._rebuild(manifest, tmp)
            receipt = cal.emit_receipt(manifest, result, root)
            forged = json.loads(receipt.read_text(encoding="utf-8"))
            forged["entries"] = forged["entries"][:-1]
            with self.assertRaisesRegex(cal.CalibrationError, "does not describe exactly"):
                cal.apply_receipt(manifest, forged, root)
            forged = json.loads(receipt.read_text(encoding="utf-8"))
            forged["entries"] = forged["entries"] + [dict(forged["entries"][0])]
            with self.assertRaisesRegex(cal.CalibrationError, "repeats a page or section"):
                cal.apply_receipt(manifest, forged, root)

    def test_a_drift_before_a_later_failure_leaves_no_receipt(self) -> None:
        """Drift in an early page followed by a later refusal cannot authorise a re-pin."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            # The pinned body differs from what the pinned revision normalises to, so the
            # first page really drifts, and the second page refusing must still leave no
            # receipt: a re-pin is only ever authorised by a pass that read every page.
            manifest = self._manifest(root, body="pinned body")
            drifted = {
                "timestamp": "2030-01-01T00:00:00Z",
                "sha1": "b" * 40,
                "thumburl": "https://thumb.wikimedia.org/1.jpg",
                "mime": "application/pdf",
                "url": "https://upload.wikimedia.org/1.jpg",
            }
            real_query = rebuild_module.query_commons

            def second_book_drifts(session: Any, commons_file: str, page: int, *args: Any) -> Any:
                if "book-2" in commons_file:
                    return drifted
                return real_query(session, commons_file, page, *args)

            with mock.patch.object(rebuild_module, "query_commons", side_effect=second_book_drifts):
                with mock.patch.object(cal, "HttpClient", return_value=_PinSession(manifest)):
                    code = self._main(manifest, root)
            self.assertEqual(code, 2)
            self.assertFalse(cal.receipt_path(root).exists())

    def test_restore_acceptance_checks_the_bytes_on_disk(self) -> None:
        """A manifest validating on its own proves nothing about the bytes on disk."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = self._manifest(root, body="body")
            self._rebuild(manifest, tmp)
            self.assertEqual(cal.verify_restore(manifest, root, root), [])
            victim = manifest["pages"][0]["body_text_file"]
            (root / victim).write_bytes(b"")
            self.assertIn(f"{victim} is empty", cal.verify_restore(manifest, root, root))
            (root / victim).write_bytes(b"wrong\n")
            self.assertTrue(
                any(
                    f"{victim} does not match" in problem
                    for problem in cal.verify_restore(manifest, root, root)
                )
            )

    def test_a_manifest_with_a_pinned_page_rebuilds_rather_than_collects(self) -> None:
        """Once a manifest exists the rebuild path runs and `--sources` is ignored."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = self._manifest(root, body="body")
            manifest_path = root / "manifest.json"
            cal.write_json(manifest_path, manifest)
            stale_sources = root / "sources.json"
            stale_sources.write_text(json.dumps({"books": []}), encoding="utf-8")
            with mock.patch.object(cal, "HttpClient", return_value=_PinSession(manifest)):
                with mock.patch.object(
                    cal, "validate_sources", side_effect=AssertionError("--sources was read")
                ):
                    code = cal.main(
                        [
                            "--manifest",
                            str(manifest_path),
                            "--images",
                            str(root),
                            "--texts",
                            str(root),
                            "--sources",
                            str(stale_sources),
                        ]
                    )
            self.assertEqual(code, 0)

    def test_a_receipt_from_another_texts_root_is_refused(self) -> None:
        """A receipt bound to a different texts root cannot re-pin this one."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = self._manifest(root, body="pinned body")
            result = self._rebuild(manifest, tmp)
            receipt = cal.emit_receipt(manifest, result, root)
            forged = json.loads(receipt.read_text(encoding="utf-8"))
            forged["texts_root"] = str(root.parent)
            with self.assertRaisesRegex(cal.CalibrationError, "texts root"):
                cal.apply_receipt(manifest, forged, root)

    def test_a_receipt_that_is_not_from_a_complete_pass_is_refused(self) -> None:
        """An incomplete pass must not be dressed up as a complete one."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = self._manifest(root, body="pinned body")
            result = self._rebuild(manifest, tmp)
            receipt = cal.emit_receipt(manifest, result, root)
            forged = json.loads(receipt.read_text(encoding="utf-8"))
            forged["complete_pass"] = "yes"
            with self.assertRaisesRegex(cal.CalibrationError, "complete pass"):
                cal.apply_receipt(manifest, forged, root)

    def test_a_receipt_cannot_re_pin_twice(self) -> None:
        """A receipt is good for exactly one re-pin."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = self._manifest(root, body="pinned body")
            result = self._rebuild(manifest, tmp)
            cal.emit_receipt(manifest, result, root)
            parsed = self._parsed(root)
            repinned = cal.apply_receipt(manifest, parsed, root)
            # Feeding the already re-pinned manifest back in must refuse, because its
            # whole-file digest no longer matches the receipt's — a receipt is good for
            # exactly one re-pin.
            with self.assertRaisesRegex(cal.CalibrationError, "manifest is not the one on disk"):
                cal.apply_receipt(repinned, parsed, root)

    def test_a_receipt_with_an_extra_key_is_refused(self) -> None:
        """A page the manifest does not pin cannot be smuggled in on a receipt."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = self._manifest(root, body="pinned body")
            result = self._rebuild(manifest, tmp)
            receipt = cal.emit_receipt(manifest, result, root)
            forged = json.loads(receipt.read_text(encoding="utf-8"))
            extra = dict(forged["entries"][0])
            extra["page"] = 99
            forged["entries"].append(extra)
            with self.assertRaisesRegex(cal.CalibrationError, "does not describe exactly"):
                cal.apply_receipt(manifest, forged, root)

    def test_a_re_pin_without_a_manifest_is_refused(self) -> None:
        """There is nothing to re-pin without a manifest to re-pin."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            code = cal.main(
                [
                    "--manifest",
                    str(root / "absent.json"),
                    "--images",
                    str(root),
                    "--texts",
                    str(root),
                    "--repin",
                ]
            )
            self.assertEqual(code, 2)

    def test_a_repin_through_the_cli_moves_only_the_text_hashes(self) -> None:
        """A successful re-pin through the CLI moves the three text hashes and lists them."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = self._manifest(root, body="pinned body")
            result = self._rebuild(manifest, tmp)
            cal.emit_receipt(manifest, result, root)
            manifest_path = root / "manifest.json"
            cal.write_json(manifest_path, manifest)
            out = io.StringIO()
            with redirect_stdout(out):
                with mock.patch.object(cal, "HttpClient", return_value=_PinSession(manifest)):

                    def commit(it: dict[str, Any], path: Path) -> list[str]:
                        # commit_manifest validates the whole corpus, which a two-page
                        # fixture cannot satisfy; this isolates the routing and the diff.
                        cal.write_json(path, it)
                        return []

                    with mock.patch.object(cal, "commit_manifest", side_effect=commit):
                        code = cal.main(
                            [
                                "--manifest",
                                str(manifest_path),
                                "--images",
                                str(root),
                                "--texts",
                                str(root),
                                "--repin",
                            ]
                        )
            written = json.loads(manifest_path.read_text(encoding="utf-8"))
            self.assertEqual(code, 0)
            self.assertTrue(any(w["page"] == 1 for w in result.drift))
            self.assertNotEqual(
                manifest["pages"][0]["body_text_sha256"], written["pages"][0]["body_text_sha256"]
            )
            self.assertIn("re-pinned Page:book-1/1 body_text_sha256", out.getvalue())

    def test_a_page_that_is_not_an_object_is_refused(self) -> None:
        """A truncated manifest is a named refusal, not a traceback out of main()."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = self._manifest(root, body="body")
            manifest["pages"][1] = 123
            with self.assertRaisesRegex(cal.CalibrationError, "must be an object"):
                self._rebuild(manifest, tmp)

    def test_a_manifest_with_no_pages_is_refused(self) -> None:
        """A manifest with nothing in it must not report a successful restore."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = self._manifest(root, body="body")
            manifest["pages"] = []
            with self.assertRaisesRegex(cal.CalibrationError, "no books or no pages"):
                self._rebuild(manifest, tmp)

    @staticmethod
    def _parsed(root: Path) -> dict[str, Any]:
        """The receipt on disk, parsed, so a test's assertRaises block holds one call."""
        return json.loads(cal.receipt_path(root).read_text(encoding="utf-8"))

    def _complete_receipt(
        self, root: Path, manifest: dict[str, Any]
    ) -> tuple[dict[str, Any], dict[str, Any]]:
        """A receipt that is complete except for whatever a test removes from it."""
        result = self._rebuild(manifest, str(root))
        cal.emit_receipt(manifest, result, root)
        return manifest, json.loads(cal.receipt_path(root).read_text(encoding="utf-8"))

    def test_a_receipt_without_entries_is_refused(self) -> None:
        """A hand-edited receipt missing its entries is a refusal, not a KeyError."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest, receipt = self._complete_receipt(
                root, self._manifest(root, body="pinned body")
            )
            del receipt["entries"]
            cal.receipt_path(root).write_text(json.dumps(receipt), encoding="utf-8")
            with self.assertRaisesRegex(cal.CalibrationError, "missing entries"):
                cal.read_receipt(root)

    def test_a_receipt_that_describes_no_pages_is_refused(self) -> None:
        """An empty entries list is not a complete pass over the corpus."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest, receipt = self._complete_receipt(
                root, self._manifest(root, body="pinned body")
            )
            receipt["entries"] = []
            with self.assertRaisesRegex(cal.CalibrationError, "describes no pages"):
                cal.apply_receipt(manifest, receipt, root)

    def test_a_page_with_an_escaping_name_is_refused(self) -> None:
        """A manifest is data, so a name that escapes the texts tree is refused."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = self._manifest(root, body="body")
            manifest["pages"][0]["body_text_file"] = "../escape.txt"
            with self.assertRaisesRegex(cal.CalibrationError, "pinned basename"):
                self._rebuild(manifest, tmp)

    def test_a_field_with_the_wrong_type_is_refused(self) -> None:
        """A mistyped pin is a named refusal, not a traceback out of main()."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = self._manifest(root, body="body")
            manifest["pages"][0]["image_file"] = 123
            with self.assertRaisesRegex(cal.CalibrationError, "non-empty string"):
                self._rebuild(manifest, tmp)
            manifest = self._manifest(root, body="body")
            manifest["pages"][0]["page"] = "1"
            with self.assertRaisesRegex(cal.CalibrationError, "is not an integer"):
                self._rebuild(manifest, tmp)

    def test_a_pin_that_cannot_be_encoded_is_refused(self) -> None:
        """A lone surrogate is a str that no encoder accepts, so it must not reach one."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = self._manifest(root, body="body")
            manifest["pages"][0]["book"] = "\ud800"
            with self.assertRaisesRegex(cal.CalibrationError, "encodable UTF-8"):
                self._rebuild(manifest, tmp)

    def test_a_declared_book_that_cannot_be_encoded_is_refused(self) -> None:
        """A book record fails the same way, before its name reaches a URL."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = self._manifest(root, body="body")
            manifest["books"][0]["commons_file"] = "File:\ud800.pdf"
            with self.assertRaisesRegex(cal.CalibrationError, "encodable UTF-8"):
                self._rebuild(manifest, tmp)

    def test_a_receipt_with_an_unhashable_entry_is_refused(self) -> None:
        """An entry value that cannot be hashed is a refusal, not a TypeError."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = self._manifest(root, body="pinned body")
            result = self._rebuild(manifest, tmp)
            receipt = cal.emit_receipt(manifest, result, root)
            forged = json.loads(receipt.read_text(encoding="utf-8"))
            forged["entries"][0]["book"] = {"unhashable": True}
            receipt.write_text(json.dumps(forged), encoding="utf-8")
            with self.assertRaisesRegex(cal.CalibrationError, "is not a string"):
                cal.read_receipt(root)

    def test_a_repin_of_a_malformed_manifest_is_refused(self) -> None:
        """The re-pin path checks the manifest's pages before indexing them."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = self._manifest(root, body="pinned body")
            result = self._rebuild(manifest, tmp)
            receipt = cal.emit_receipt(manifest, result, root)
            forged = json.loads(receipt.read_text(encoding="utf-8"))
            forged["manifest_sha256"] = rebuild_module.manifest_digest(
                {"books": manifest["books"], "pages": [123]}
            )
            receipt.write_text(json.dumps(forged), encoding="utf-8")
            with self.assertRaisesRegex(cal.CalibrationError, "must be an object"):
                cal.apply_receipt({"books": manifest["books"], "pages": [123]}, forged, root)

    def test_either_changed_upload_field_refuses_the_page_before_writing(self) -> None:
        """A timestamp or SHA-1 mismatch invalidates the pin even with a cached image."""
        for key, value in (("timestamp", "2030-01-01T00:00:00Z"), ("sha1", "b" * 40)):
            with self.subTest(key=key), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                manifest = self._manifest(root, body="original pinned body")
                record = manifest["pages"][0]
                body = root / record["body_text_file"]
                commons = {
                    "timestamp": record["upload_timestamp"],
                    "sha1": record["scan_sha1"],
                    "thumburl": record["thumb_url"],
                    key: value,
                }
                with mock.patch.object(rebuild_module, "query_commons", return_value=commons):
                    with self.assertRaisesRegex(cal.CalibrationError, "Page:book-1/1.*pinned upload"):
                        self._rebuild(manifest, tmp)
                self.assertEqual(body.read_text(encoding="utf-8"), "original pinned body\n")

    def test_a_good_image_is_kept_and_never_re_downloaded(self) -> None:
        """An image that already hashes to its pin is kept, so nothing is fetched again."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = self._manifest(root, body="body")
            image_name = manifest["pages"][0]["image_file"]
            pinned = (root / image_name).read_bytes()

            def refuse_bytes(*args: Any, **kwargs: Any) -> bytes:
                raise AssertionError("an image was re-downloaded when its hash matched")

            result = self._rebuild(
                manifest, tmp, self._session(manifest, bytes_reader=refuse_bytes)
            )
            self.assertEqual((root / image_name).read_bytes(), pinned)
            self.assertEqual(result.pages, 2)

    def test_mismatched_bytes_are_checked_before_they_overwrite_a_good_file(self) -> None:
        """A re-download whose bytes do not hash to the pin must not replace the file."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = self._manifest(root, body="body")
            image_name = manifest["pages"][0]["image_file"]
            (root / image_name).write_bytes(b"corrupted")
            drifted = {
                "timestamp": "2024-02-03T04:05:06Z",
                "sha1": "a" * 40,
                "thumburl": "https://thumb.wikimedia.org/1.jpg",
                "mime": "application/pdf",
                "url": "https://upload.wikimedia.org/1.jpg",
            }

            def bad_bytes(*args: Any, **kwargs: Any) -> bytes:
                return b"not the pinned image"

            pinned = self._session(manifest, bytes_reader=bad_bytes)
            with mock.patch.object(rebuild_module, "query_commons", return_value=drifted):
                with self.assertRaisesRegex(cal.CalibrationError, "does not match its pinned"):
                    self._rebuild(manifest, tmp, pinned)
            # The mismatched file is left as it was found; good bytes are never lost.
            self.assertEqual((root / image_name).read_bytes(), b"corrupted")

    @staticmethod
    def _session(manifest: dict[str, Any], bytes_reader: Any = None) -> Any:
        """A pinned session whose image bytes can be redirected for one test."""

        class Redirected(_PinSession):
            def get_bytes(self, url: str, limit: int) -> bytes:
                return bytes_reader(url, limit)

        session = Redirected(manifest)
        if bytes_reader is None:
            session.get_bytes = lambda url, limit: IMAGE_BYTES  # type: ignore[method-assign]
        return session


if __name__ == "__main__":
    unittest.main()
