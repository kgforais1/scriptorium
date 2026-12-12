#!/usr/bin/env python3
"""Rebuild a pinned calibration corpus from its committed manifest.

The manifest is the durable record and `tmp/` is disposable, so restoring the corpus means
re-reading what the manifest pins — the exact revision of each page's reference text and the
image that hashes to its pin — and nothing else. This module never rewrites the manifest and
never collects a current revision: a page whose source has moved is reported and stops the
run, rather than being silently re-pinned.

Rebuilding also re-normalises the reference text. When the normaliser has changed, the text
on disk no longer hashes to what the manifest pins, and the scorer refuses those pages. That
drift is real and expected, so the rebuild writes a *receipt* describing it, and a separate
`--repin` step accepts the receipt and moves only the three text-hash fields. Nothing is
re-pinned without a receipt, and a receipt only ever describes one complete pass over the
whole corpus.
"""

from __future__ import annotations

import json
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any

from fetch_calibration_common import (
    CalibrationError,
    MAX_IMAGE_BYTES,
    page_title,
    query_commons,
    query_reference,
    require_str,
    safe_file_name,
    retry_transport,
    sha256_bytes,
    write_atomic,
    write_json,
)
from fetch_calibration_reference import write_reference_sections

# The three files whose change alters every reference text: the wikitext rules, the constants
# they read, and the printed-text fold both the reference and the scorer use. A receipt is bound
# to their combined hash, so an old receipt can never re-pin another normaliser's output.
NORMALISER_SOURCES = (
    "fetch_calibration_reference.py",
    "fetch_calibration_common.py",
    "ocr_text.py",
)
RECEIPT_NAME = "repin-expected.json"
# The manifest's three text-hash fields, in the order a receipt lists a page's sections.
TEXT_FIELDS = (
    ("body", "body_text_file", "body_text_sha256"),
    ("header", "header_text_file", "header_text_sha256"),
    ("footer", "footer_text_file", "footer_text_sha256"),
)


@dataclass
class RebuildResult:
    """What one rebuild pass found: how many pages it read and where the text drifted."""

    pages: int = 0
    entries: list[dict[str, Any]] = field(default_factory=list)

    @property
    def drift(self) -> list[dict[str, Any]]:
        """The entries whose re-normalised text no longer matches the manifest."""
        return [entry for entry in self.entries if entry["new"] != entry["old"]]


def normaliser_sources() -> list[Path]:
    """The files whose change alters every reference text this fetcher writes."""
    return [Path(__file__).resolve().parent / name for name in NORMALISER_SOURCES]


def normaliser_digest() -> str:
    """A hash of the normaliser source, bound into every receipt."""
    sources = normaliser_sources()
    return sha256_bytes(b"".join(path.read_bytes() for path in sources))


def manifest_digest(manifest: Any) -> str:
    """A whole-file digest, so an added or removed page is a different manifest."""
    return sha256_bytes(json.dumps(manifest, sort_keys=True).encode("utf-8"))


def receipt_path(texts_dir: Path) -> Path:
    """Where the rebuild leaves the receipt a `--repin` requires."""
    return texts_dir / RECEIPT_NAME


def _read_image(
    record: dict[str, Any], commons: dict[str, Any], images_dir: Path, session: Any
) -> None:
    """Restore one page's image, keeping it when it already matches the pin.

    A mismatch is repaired by fetching the pinned thumbnail again, and the new bytes are
    checked against the pin before they replace the mismatched file, so a verified-good file
    is never overwritten by unverified bytes.
    """
    target = images_dir / record["image_file"]
    if target.is_file() and sha256_bytes(target.read_bytes()) == record["image_sha256"]:
        return
    thumb_url = require_str(
        commons.get("thumburl"), f"{page_title(record['book'], record['page'])} thumbnail URL"
    )
    data = retry_transport(
        lambda url=thumb_url: session.get_bytes(url, MAX_IMAGE_BYTES),
        f"{page_title(record['book'], record['page'])} image download",
    )
    if sha256_bytes(data) != record["image_sha256"]:
        raise CalibrationError(
            f"{page_title(record['book'], record['page'])} image does not match its pinned SHA-256"
        )
    write_atomic(target, data)


def _check_source(record: dict[str, Any], commons: dict[str, Any]) -> None:
    """Stop and name a page whose Commons upload has moved since it was pinned."""
    timestamp = commons.get("timestamp")
    sha1 = commons.get("sha1")
    if timestamp != record["upload_timestamp"] or sha1 != record["scan_sha1"]:
        raise CalibrationError(
            f"{page_title(record['book'], record['page'])} no longer matches its pinned "
            f"upload (timestamp {timestamp}, sha1 {sha1})"
        )


# The fields a rebuild reads before it can trust a page, as opposed to the corpus rules
# `validate_manifest` applies to a whole set.
PIN_STR_FIELDS = (
    "book",
    "upload_timestamp",
    "scan_sha1",
    "image_file",
    *(field for fields in TEXT_FIELDS for field in fields[1:]),
)
PIN_INT_FIELDS = ("page", "revision_id")
PIN_HASH_FIELDS = ("image_sha256", *(fields[2] for fields in TEXT_FIELDS))
PIN_FIELDS = PIN_STR_FIELDS + PIN_INT_FIELDS + PIN_HASH_FIELDS
PIN_NAME_FIELDS = ("image_file", *(fields[1] for fields in TEXT_FIELDS))


def _encodable(value: str) -> bool:
    """True for a string that can be encoded to UTF-8, which a file name and a URL need.

    A lone surrogate is a Python `str` that no UTF-8 encoder accepts, and it only fails
    later, inside `hashlib` or `urlencode`, where nothing catches it.
    """
    try:
        value.encode("utf-8")
    except UnicodeEncodeError:
        return False
    return True


def _pinned_names(record: dict[str, Any]) -> dict[str, str]:
    """The names the fetcher would have written for this page, the only safe ones.

    A manifest is data, so a name that escapes the texts or images directory must be
    refused before anything is written through it.
    """
    scan = record["book"]
    page = record["page"]
    base = safe_file_name(scan, page).removesuffix(".img")
    return {
        "image_file": safe_file_name(scan, page),
        "body_text_file": f"{base}.body.txt",
        "header_text_file": f"{base}.header.txt",
        "footer_text_file": f"{base}.footer.txt",
    }


def _declared_books(manifest: Any) -> dict[str, dict[str, Any]]:
    """Index the declared books by scan, refusing a manifest that cannot be rebuilt."""
    if not isinstance(manifest, dict):
        raise CalibrationError("the manifest is not an object")
    declared = manifest.get("books")
    pages = manifest.get("pages")
    if not isinstance(declared, list) or not isinstance(pages, list) or not pages:
        raise CalibrationError("the manifest has no books or no pages to rebuild")
    books: dict[str, dict[str, Any]] = {}
    for book in declared:
        if not isinstance(book, dict):
            continue
        for needed in ("scan", "commons_file"):
            if not isinstance(book.get(needed), str) or not book[needed]:
                raise CalibrationError(f"declared book is missing {needed}")
            if not _encodable(book[needed]):
                raise CalibrationError(f"declared book {needed} is not encodable UTF-8")
        books[book["scan"]] = book
    return books


def _refuse(record: dict[str, Any], reason: str) -> None:
    """Refuse one page for one reason, naming the page."""
    raise CalibrationError(f"Page:{record.get('book')}/{record.get('page')} {reason}")


def _require_types(record: dict[str, Any]) -> None:
    """Refuse a page whose pin fields are the wrong type or cannot be encoded."""
    for needed in PIN_STR_FIELDS:
        if not isinstance(record[needed], str) or not record[needed]:
            _refuse(record, f"field {needed} is not a non-empty string")
        if not _encodable(record[needed]):
            _refuse(record, f"field {needed} is not encodable UTF-8")
    for needed in PIN_INT_FIELDS:
        if isinstance(record[needed], bool) or not isinstance(record[needed], int):
            _refuse(record, f"field {needed} is not an integer")
    for needed in PIN_HASH_FIELDS:
        if not isinstance(record[needed], str) or not record[needed]:
            _refuse(record, f"field {needed} is not a hash")


def _require_pins(record: Any) -> None:
    """Refuse a page record that cannot be rebuilt, naming it rather than a bare key.

    Presence alone is not enough: `pages: [123]` would blow up inside `str.format` and a
    string hash would blow up inside `hashlib`, and neither is a `CalibrationError`, so
    `main` would not catch it and the operator would get a traceback instead of a refusal.
    """
    if not isinstance(record, dict):
        raise CalibrationError(f"manifest page must be an object, not {type(record).__name__}")
    missing = sorted({field for field in PIN_FIELDS if field not in record})
    if missing:
        _refuse(record, f"cannot be rebuilt: missing {', '.join(missing)}")
    _require_types(record)
    pinned = _pinned_names(record)
    for needed in PIN_NAME_FIELDS:
        if record[needed] != pinned[needed]:
            _refuse(record, f"field {needed} is not the pinned basename {pinned[needed]}")


def _rebuild_page(
    session: Any, record: dict[str, Any], book: dict[str, Any], images_dir: Path, texts_dir: Path
) -> list[dict[str, Any]]:
    """Rebuild one page's text and image and return the receipt entries it contributes."""
    title = page_title(record["book"], record["page"])
    reference = query_reference(session, title, record["revision_id"])
    commons = query_commons(session, book["commons_file"], record["page"])
    _check_source(record, commons)
    written = write_reference_sections(texts_dir, record["book"], record["page"], reference)
    _read_image(record, commons, images_dir, session)
    return [
        {
            "book": record["book"],
            "page": record["page"],
            "section": label,
            "file": record[file_field],
            "old": record[hash_field],
            "new": written[hash_field],
        }
        for label, file_field, hash_field in TEXT_FIELDS
    ]


def rebuild_manifest(
    session: Any,
    manifest: dict[str, Any],
    images_dir: Path,
    texts_dir: Path,
) -> RebuildResult:
    """Rebuild the corpus from the manifest's pins without touching the manifest.

    Every page is read, so a complete pass is what makes its receipt usable. A page that
    cannot be re-read raises, which leaves no receipt: the caller exits non-zero.
    """
    books = _declared_books(manifest)
    result = RebuildResult()
    for record in manifest["pages"]:
        # The record's own shape is checked before any field is read, so a truncated
        # manifest is a named refusal rather than a bare KeyError.
        _require_pins(record)
        book = books.get(record["book"])
        if book is None:
            raise CalibrationError(f"{record['book']} is not a declared book")
        result.entries.extend(_rebuild_page(session, record, book, images_dir, texts_dir))
        result.pages += 1
    return result


def emit_receipt(manifest: dict[str, Any], result: RebuildResult, texts_dir: Path) -> Path:
    """Write the receipt that authorises re-pinning exactly this drift, and nothing else.

    The receipt describes every page and section the manifest pins, and every ``new`` is the
    hash the rebuild itself got back from `write_reference_sections`, never a hash of a file
    read off disk. A receipt is only emitted for a pass that read every page, so a partial
    pass, which cannot be recounted, leaves no receipt at all.
    """
    described = {(entry["book"], entry["page"], entry["section"]) for entry in result.entries}
    if described != _manifest_entries(manifest):
        raise CalibrationError("a receipt needs one entry per page and section of this manifest")
    body = {
        "texts_root": str(texts_dir.resolve()),
        "manifest_sha256": manifest_digest(manifest),
        "normaliser_sha256": normaliser_digest(),
        "complete_pass": True,
        "entries": result.entries,
    }
    target = receipt_path(texts_dir)
    write_json(target, body)
    return target


def discard_receipt(texts_dir: Path) -> None:
    """Remove any receipt, so a partial or failed pass cannot authorise a re-pin."""
    target = receipt_path(texts_dir)
    if target.exists():
        target.unlink()


def _manifest_entries(manifest: dict[str, Any]) -> set[tuple[str, Any, str]]:
    """Every page and section the manifest pins, as the keys a receipt must match exactly."""
    keys = set()
    for record in manifest["pages"]:
        for label, _file_field, _hash_field in TEXT_FIELDS:
            keys.add((record["book"], record["page"], label))
    return keys


def _receipt_entries(receipt: dict[str, Any]) -> set[tuple[str, Any, str]]:
    """Every page and section a receipt describes."""
    return {(entry["book"], entry["page"], entry["section"]) for entry in receipt["entries"]}


def apply_receipt(
    manifest: dict[str, Any], receipt: dict[str, Any], texts_dir: Path
) -> dict[str, Any]:
    """Return the manifest a receipt authorises, or refuse it.

    The receipt must describe exactly the corpus the manifest pins, come from this texts root,
    be bound to the manifest as it stands and to the normaliser that is running now, and the
    bytes on disk must be what it says they are.
    """
    # The receipt is data too, so its shape is checked here as well as in read_receipt,
    # because a caller can hand one straight to this function.
    _require_receipt(receipt, receipt_path(texts_dir))
    # The manifest is data too, so its top-level shape is checked before anything is
    # indexed and then each page before its fields are read.
    _declared_books(manifest)
    for manifest_page in manifest["pages"]:
        _require_pins(manifest_page)
    if receipt.get("complete_pass") is not True:
        raise CalibrationError("the receipt is not marked as a complete pass")
    if receipt.get("texts_root") != str(texts_dir.resolve()):
        raise CalibrationError("the receipt's texts root is not this one")
    if receipt.get("normaliser_sha256") != normaliser_digest():
        raise CalibrationError("the receipt was written by a different normaliser")
    if receipt.get("manifest_sha256") != manifest_digest(manifest):
        raise CalibrationError("the receipt's manifest is not the one on disk")
    expected = _manifest_entries(manifest)
    described = _receipt_entries(receipt)
    if expected != described:
        raise CalibrationError("the receipt does not describe exactly this manifest")
    by_key = {
        (entry["book"], entry["page"], entry["section"]): entry for entry in receipt["entries"]
    }
    if len(by_key) != len(receipt["entries"]):
        raise CalibrationError("the receipt repeats a page or section")
    records = {(record["book"], record["page"]): record for record in manifest["pages"]}
    for entry in receipt["entries"]:
        # The entry must name the manifest's own file for this section, so a receipt cannot
        # move one section's hash onto another section's file.
        record = records[(entry["book"], entry["page"])]
        expected_file = next(
            record[file_field]
            for label, file_field, _hash in TEXT_FIELDS
            if label == entry["section"]
        )
        if entry["file"] != expected_file:
            raise CalibrationError(f"{entry['file']} is not the manifest's {entry['section']} text")
        if sha256_bytes((texts_dir / entry["file"]).read_bytes()) != entry["new"]:
            raise CalibrationError(f"{entry['file']} does not match the receipt")
    return _move_hashes(manifest, by_key)


def _move_hashes(
    manifest: dict[str, Any], by_key: dict[tuple[str, Any, str], dict[str, Any]]
) -> dict[str, Any]:
    """Return the manifest with each authorised text hash moved to its entry's new value."""
    repinned = json.loads(json.dumps(manifest))
    by_page = {(record["book"], record["page"]): record for record in repinned["pages"]}
    for (book, number, label), entry in by_key.items():
        record = by_page[(book, number)]
        for field_label, _file_field, hash_field in TEXT_FIELDS:
            if field_label != label:
                continue
            if record[hash_field] != entry["old"]:
                raise CalibrationError(f"{entry['file']} has already been re-pinned")
            record[hash_field] = entry["new"]
    return repinned


# A receipt's own shape, checked before any of it is indexed.
RECEIPT_FIELDS = (
    "texts_root",
    "manifest_sha256",
    "normaliser_sha256",
    "complete_pass",
    "entries",
)
RECEIPT_ENTRY_FIELDS = ("book", "page", "section", "file", "old", "new")
RECEIPT_ENTRY_STR_FIELDS = ("book", "section", "file", "old", "new")


def read_receipt(texts_dir: Path) -> dict[str, Any]:
    """Read the receipt, refusing when there is none."""
    target = receipt_path(texts_dir)
    if not target.is_file():
        raise CalibrationError(
            f"no receipt at {target}; run the rebuild first, because a re-pin is only "
            "authorised by a complete pass's own drift"
        )
    try:
        receipt = json.loads(target.read_text(encoding="utf-8"))
    except (OSError, UnicodeError, json.JSONDecodeError) as exc:
        raise CalibrationError(f"{target} is not readable JSON: {exc}") from exc
    if not isinstance(receipt, dict):
        raise CalibrationError(f"{target} is not a receipt")
    _require_receipt(receipt, target)
    return receipt


def _require_entry(entry: Any, target: Path) -> None:
    """Refuse a receipt entry whose shape would let an index or a hash blow up uncaught."""
    if not isinstance(entry, dict):
        raise CalibrationError(f"{target} has a page entry that is not an object")
    absent = [field for field in RECEIPT_ENTRY_FIELDS if field not in entry]
    if absent:
        raise CalibrationError(f"{target} has a page entry missing {', '.join(absent)}")
    for needed in RECEIPT_ENTRY_STR_FIELDS:
        if not isinstance(entry[needed], str) or not entry[needed]:
            raise CalibrationError(f"{target} has a page entry whose {needed} is not a string")
    if isinstance(entry["page"], bool) or not isinstance(entry["page"], int):
        raise CalibrationError(f"{target} has a page entry whose page is not an integer")


def _require_receipt(receipt: dict[str, Any], target: Path) -> None:
    """Refuse a receipt whose shape would let an index or hash blow up uncaught."""
    missing = [field for field in RECEIPT_FIELDS if field not in receipt]
    if missing:
        raise CalibrationError(f"{target} is missing {', '.join(missing)}")
    entries = receipt["entries"]
    if not isinstance(entries, list) or not entries:
        raise CalibrationError(f"{target} describes no pages")
    for entry in entries:
        _require_entry(entry, target)


def _pinned_files(
    record: dict[str, Any], images_dir: Path, texts_dir: Path
) -> list[tuple[Path, str, bool]]:
    """Every file one page pins, with its hash and whether it is a text file."""
    files = [(images_dir / record["image_file"], record["image_sha256"], False)]
    files += [
        (texts_dir / record[file_field], record[hash_field], True)
        for _label, file_field, hash_field in TEXT_FIELDS
    ]
    return files


def _check_file(path: Path, expected: str, is_text: bool) -> list[str]:
    """Return what is wrong with one pinned file, in the order a reader wants to fix it.

    An empty text file is reported as empty *and* as a hash mismatch, because both are true
    and the second is the one the manifest pins.
    """
    if not path.is_file():
        return [f"{path.name} is missing"]
    problems: list[str] = []
    if is_text and path.stat().st_size == 0:
        problems.append(f"{path.name} is empty")
    if sha256_bytes(path.read_bytes()) != expected:
        problems.append(f"{path.name} does not match its pinned SHA-256")
    return problems


def verify_restore(manifest: dict[str, Any], images_dir: Path, texts_dir: Path) -> list[str]:
    """Check the corpus on disk is what the manifest pins, file by file.

    A manifest that validates on its own says nothing about the bytes on disk, so restoring
    the corpus is only complete when every image and text it names is present, the text files
    are not empty, and each file hashes to its pin.
    """
    problems: list[str] = []
    for record in manifest["pages"]:
        for path, expected, is_text in _pinned_files(record, images_dir, texts_dir):
            problems.extend(_check_file(path, expected, is_text))
    return problems
