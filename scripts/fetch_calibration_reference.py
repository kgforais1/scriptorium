#!/usr/bin/env python3
"""Conservative Wikisource reference-text normalization for the calibration fetcher."""

from __future__ import annotations

import re
from collections.abc import Callable
from pathlib import Path
from typing import Any

from fetch_calibration_common import (
    ALLOWED_TAGS,
    ALLOWED_TEMPLATES,
    CalibrationError,
    HTML_COMMENT_RE,
    LIGATURES,
    NOINCLUDE_RE,
    NOINCLUDE_SECTION_RE,
    REF_BODY_RE,
    REF_PAIR_RE,
    REF_SELF_RE,
    STYLE_PARAMETERS,
    VISIBLE_TEXT_TEMPLATES,
    page_title,
    safe_file_name,
    sha256_bytes,
    write_atomic,
)


def _replace_templates(text: str, replace: Callable[[str, str], str]) -> str:
    """Replace top-level templates without a backtracking regular expression."""
    output: list[str] = []
    cursor = 0
    while True:
        start = text.find("{{", cursor)
        if start < 0:
            output.append(text[cursor:])
            return "".join(output)
        end = text.find("}}", start)
        if end < 0:
            raise CalibrationError("unterminated template")
        output.append(text[cursor:start])
        content = text[start + 2 : end]
        name, _, parameters = content.partition("|")
        output.append(replace(name, parameters))
        cursor = end + 2


def _template_fields(raw_parameters: str) -> tuple[list[str], list[str]]:
    """Split template parameters into positional fields and style names."""
    fields = [field.strip() for field in raw_parameters.split("|")]
    positional = [field for field in fields if field and "=" not in field]
    named = [field.split("=", 1)[0].strip() for field in fields if "=" in field]
    return positional, named


def _visible_template_text(name: str, raw_parameters: str) -> str:
    """Return a supported template's visible parameter or reject the form."""
    positional, named = _template_fields(raw_parameters)
    if any(item not in STYLE_PARAMETERS for item in named):
        raise CalibrationError(f"unsupported template parameter in {{{{{name}}}}}")
    if name == "rh":
        if len(positional) > 3:
            raise CalibrationError("running-head template has too many fields")
        return " ".join(positional)
    if len(positional) > 1:
        raise CalibrationError(f"template {{{{{name}}}}} has unsupported parameters")
    return positional[0] if positional else ""


def _normalise_text(text: str, include_running_heads: bool = False) -> str:
    """Normalise wikitext fragment text with conservative template semantics."""
    text = HTML_COMMENT_RE.sub("", text)
    text = re.sub(r"\[\[([^\[\]]+)\]\]", lambda match: match.group(1).split("|")[-1], text)

    def replace_template(raw_name: str, raw_parameters: str) -> str:
        """Unwrap visible-text templates and drop metadata templates."""
        name = raw_name.strip().lower()
        if name not in ALLOWED_TEMPLATES:
            raise CalibrationError(f"unsupported template: {{{{{name}}}}}")
        if name == "rh":
            return _visible_template_text(name, raw_parameters) if include_running_heads else ""
        if name not in VISIBLE_TEXT_TEMPLATES:
            return ""
        return _visible_template_text(name, raw_parameters)

    text = _replace_templates(text, replace_template)
    if "{{" in text:
        raise CalibrationError("unsupported template remains after normalisation")

    def check_tag(match: re.Match[str]) -> str:
        """Reject unknown tags and keep allowed tags for removal."""
        name = match.group(1).strip().lower()
        if name not in ALLOWED_TAGS:
            raise CalibrationError(f"unsupported tag: <{name}>")
        return ""

    text = re.sub(r"<([a-zA-Z][^>\s/]*)", check_tag, text)
    text = re.sub(r"</?[^>]+>", "", text)
    text = text.replace("&nbsp;", " ")
    text = text.replace("ſ", "s").replace("ẞ", "ss")
    for source, target in LIGATURES.items():
        text = text.replace(source, target)
    text = "".join(
        part if index == 0 else part.lstrip() for index, part in enumerate(text.split("-\n"))
    )
    return " ".join(text.split())


def normalise_reference(text: str, include_running_heads: bool = False) -> str:
    """Normalise wikitext into reference words, or reject unsupported markup.

    Footnotes are removed from the body and appended after the same normalisation, so
    unsupported markup inside a footnote is rejected rather than silently copied.
    """
    text = HTML_COMMENT_RE.sub("", text)
    references = REF_BODY_RE.findall(text)
    text = REF_SELF_RE.sub("", text)
    text = REF_PAIR_RE.sub("", text)
    normalised = _normalise_text(text, include_running_heads)
    bodies = [_normalise_text(body) for body in references]
    for body in bodies:
        if "<ref" in body or "{{" in body:
            raise CalibrationError("unsupported markup inside a footnote")
    return " ".join([normalised, *bodies]).strip()


def split_reference_sections(text: str) -> tuple[str, str, str]:
    """Split Wikisource `Page:` text into raw header, body, and footer sections."""
    text = HTML_COMMENT_RE.sub("", text)
    sections = NOINCLUDE_SECTION_RE.findall(text)
    body = NOINCLUDE_RE.sub("\n", text)
    non_empty = [section for section in sections if section.strip()]
    if len(non_empty) not in {0, 2}:
        raise CalibrationError("page has an unexpected noinclude section count")
    header = non_empty[0] if len(non_empty) == 2 else ""
    footer = non_empty[-1] if len(non_empty) == 2 else ""
    return header, body, footer


def reference_words(text: str) -> list[str]:
    """Return the normalised reference word tokens."""
    return normalise_reference(text).split()


def write_reference_sections(
    texts_dir: Path,
    scan: str,
    page: int,
    raw_reference: str,
) -> dict[str, Any]:
    """Split and write body, header, and footer text; return file identities."""
    header, body, footer = split_reference_sections(raw_reference)
    sections = {
        "body": normalise_reference(body),
        "header": normalise_reference(header, include_running_heads=True),
        "footer": normalise_reference(footer, include_running_heads=True),
    }
    if not sections["body"].strip():
        raise CalibrationError(f"{page_title(scan, page)} body is empty after normalisation")
    record: dict[str, Any] = {}
    base = safe_file_name(scan, page).removesuffix(".img")
    for label, text in sections.items():
        name = f"{base}.{label}.txt"
        data = (text + "\n").encode("utf-8")
        write_atomic(texts_dir / name, data)
        record[f"{label}_text_file"] = name
        record[f"{label}_text_sha256"] = sha256_bytes(data)
    return record
