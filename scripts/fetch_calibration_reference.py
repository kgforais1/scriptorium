#!/usr/bin/env python3
"""Conservative Wikisource reference-text normalization for the calibration fetcher."""

from __future__ import annotations

import re
from collections.abc import Callable
from pathlib import Path
from typing import Any

from fetch_calibration_common import (
    ALLOWED_SECTION_COUNTS,
    ALLOWED_TAGS,
    ALLOWED_TEMPLATES,
    CalibrationError,
    DROP_INITIAL_SIZE_RE,
    DROP_INITIAL_TEMPLATES,
    HTML_COMMENT_RE,
    LIGATURES,
    NOINCLUDE_RE,
    NOINCLUDE_SECTION_RE,
    NON_TEXT_NAMESPACES,
    REF_BODY_RE,
    REF_PAIR_RE,
    REF_SELF_RE,
    RUNNING_HEAD_TEMPLATES,
    SIZE_FIRST_TEMPLATES,
    STYLE_PARAMETERS,
    TAG_NAME_RE,
    VISIBLE_TEXT_TEMPLATES,
    page_title,
    safe_file_name,
    sha256_bytes,
    write_atomic,
)


def _template_end(text: str, start: int) -> int:
    """Return the index just past the `}}` that closes the template opening at ``start``.

    Wikisource pages nest templates freely, so the closing `}}` is the one that brings the
    brace depth back to zero rather than the first `}}` in the text.
    """
    depth = 0
    cursor = start
    while True:
        opening = text.find("{{", cursor)
        closing = text.find("}}", cursor)
        if closing < 0:
            raise CalibrationError("unterminated template")
        if opening >= 0 and opening < closing:
            depth += 1
            cursor = opening + 2
            continue
        depth -= 1
        cursor = closing + 2
        if depth == 0:
            return cursor


def _replace_templates(text: str, replace: Callable[[str, str], str]) -> str:
    """Replace every template, outermost first, without a backtracking pattern."""
    output: list[str] = []
    cursor = 0
    while True:
        start = text.find("{{", cursor)
        if start < 0:
            output.append(text[cursor:])
            return "".join(output)
        end = _template_end(text, start)
        output.append(text[cursor:start])
        content = text[start + 2 : end - 2]
        # A nested template is part of the outer one's parameters, so it is normalised
        # first and then read as a positional field of the template that holds it.
        content = _replace_templates(content, replace)
        name, _, parameters = content.partition("|")
        output.append(replace(name, parameters))
        cursor = end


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
    if name in SIZE_FIRST_TEMPLATES:
        # `{{fs|180%|AN INDEX}}` and `{{lsp|.2em|DUNCAN AND MALCOLM}}` size the text they
        # carry, so the text comes last.
        if len(positional) > 2:
            raise CalibrationError(f"template {{{{{name}}}}} has unsupported parameters")
        return positional[-1] if positional else ""
    if name in RUNNING_HEAD_TEMPLATES:
        if len(positional) > 3:
            raise CalibrationError("running-head template has too many fields")
        return " ".join(positional)
    if (
        name in DROP_INITIAL_TEMPLATES
        and len(positional) == 2
        and DROP_INITIAL_SIZE_RE.match(positional[1])
    ):
        # `{{di|K|4.5em}}`: the letter is the text, the second field is its size.
        return positional[0]
    if len(positional) > 1:
        raise CalibrationError(f"template {{{{{name}}}}} has unsupported parameters")
    return positional[0] if positional else ""


def _link_target(target: str) -> str:
    """A link's displayed text, or "" when the link shows no text at all.

    A file, image, or category link renders as a picture or nothing, so only its link text,
    never a display parameter, becomes a reference word.
    """
    if target.startswith(NON_TEXT_NAMESPACES):
        return ""
    return target.split("|")[-1]


def _replace_tags(text: str, check: Callable[[str], str]) -> str:
    """Remove every ``<...>`` tag, keeping the text around it.

    Scanning for the next angle bracket is linear, unlike a regular expression that would
    have to consider every way of matching a long attribute list.
    """
    output: list[str] = []
    cursor = 0
    while True:
        start = text.find("<", cursor)
        if start < 0:
            output.append(text[cursor:])
            return "".join(output)
        end = text.find(">", start)
        if end < 0:
            output.append(text[cursor:])
            return "".join(output)
        output.append(text[cursor:start])
        output.append(check(text[start + 1 : end]))
        cursor = end + 1


def _normalise_text(text: str, include_running_heads: bool = False) -> str:
    """Normalise wikitext fragment text with conservative template semantics."""
    text = HTML_COMMENT_RE.sub("", text)
    text = re.sub(r"\[\[([^\[\]]+)\]\]", lambda match: _link_target(match.group(1)), text)

    def replace_template(raw_name: str, raw_parameters: str) -> str:
        """Unwrap visible-text templates and drop metadata templates."""
        name = raw_name.strip().lower()
        if name not in ALLOWED_TEMPLATES:
            raise CalibrationError(f"unsupported template: {{{{{name}}}}}")
        if name in RUNNING_HEAD_TEMPLATES:
            # A running head is furniture in the body and the page's own edge text in the
            # header and footer sections.
            return _visible_template_text(name, raw_parameters) if include_running_heads else ""
        if name not in VISIBLE_TEXT_TEMPLATES:
            return ""
        return _visible_template_text(name, raw_parameters)

    text = _replace_templates(text, replace_template)
    if "{{" in text:
        raise CalibrationError("unsupported template remains after normalisation")

    def check_tag(body: str) -> str:
        """Reject unknown tags and remove allowed tags whole, attributes included."""
        name = TAG_NAME_RE.match(body.strip())
        if name is None or name.group(1).lower() not in ALLOWED_TAGS:
            raise CalibrationError(f"unsupported tag: <{body.strip()}>")
        return ""

    # A self-closing tag such as `<pagequality level="4" user="N" />` is removed whole, so
    # its attributes never leak into the reference words.
    text = _replace_tags(text, check_tag)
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
    """Split Wikisource `Page:` text into raw header, body, and footer sections.

    Two noinclude sections are the older header-and-footer pair. One section is what
    Wikisource emits now: the page quality and the running head live together in a single
    noinclude, and that running head can be printed at either edge, so the one section is
    used as both the header and the footer. Three or more sections are not a shape this
    normaliser can read, so the page is refused rather than guessed at.
    """
    text = HTML_COMMENT_RE.sub("", text)
    sections = NOINCLUDE_SECTION_RE.findall(text)
    body = NOINCLUDE_RE.sub("\n", text)
    non_empty = [section for section in sections if section.strip()]
    if len(non_empty) not in ALLOWED_SECTION_COUNTS:
        raise CalibrationError("page has an unexpected noinclude section count")
    if len(non_empty) == 0:
        return "", body, ""
    header = non_empty[0]
    footer = non_empty[-1] if len(non_empty) == 2 else header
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
