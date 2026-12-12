#!/usr/bin/env python3
# policy:file-size allow=650 reason=the normaliser keeps the markup rules, the two scanners,
# and the section writer together so one page reads top to bottom; the tests are separate
"""Conservative Wikisource reference-text normalization for the calibration fetcher."""

from __future__ import annotations

import html
import re
from collections.abc import Callable
from pathlib import Path
from typing import Any

from ocr_text import fold_printed_text

from fetch_calibration_common import (
    ALLOWED_SECTION_COUNTS,
    ALLOWED_TAGS,
    ALLOWED_TEMPLATES,
    EMPHASIS_RE,
    ENTITY_RE,
    CalibrationError,
    DASH_TEMPLATES,
    DROP_INITIAL_SIZE_RE,
    DROP_INITIAL_TEMPLATES,
    LONG_DASH,
    NOWIKI_END_RE,
    NOWIKI_START_RE,
    SPACING_TEMPLATES,
    SIC_TEMPLATES,
    LONG_S_TEMPLATES,
    LONG_S,
    HYPHEN_START_TEMPLATES,
    HYPHEN_END_TEMPLATES,
    NOINCLUDE_RE,
    NOINCLUDE_SECTION_RE,
    NON_TEXT_NAMESPACES,
    PARAMETER_NAME_RE,
    REF_BODY_RE,
    REF_PAIR_RE,
    REF_SELF_RE,
    RUNNING_HEAD_TEMPLATES,
    SIZE_FIRST_TEMPLATES,
    SIZE_RE,
    STYLE_PARAMETERS,
    TAG_NAME_RE,
    TRAILING_SIZE_TEMPLATES,
    VISIBLE_TEXT_TEMPLATES,
    page_title,
    safe_file_name,
    sha256_bytes,
    write_atomic,
)


# Tags whose contents stand on their own line: two adjacent blocks print with a break
# between them, so removing the tag has to leave one.
BLOCK_TAGS = frozenset(
    {
        "div",
        "poem",
        "section",
        "references",
        "pagequality",
        "noinclude",
        "includeonly",
    }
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


def _replace_templates(text: str, replace: Callable[[str, str | None], str]) -> str:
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
        name, separator, parameters = content.partition("|")
        output.append(replace(name, parameters if separator else None))
        cursor = end


def _parameter_number(name: str) -> int | None:
    """The positional number a field's name states, or None when it is not one.

    MediaWiki numbers positional parameters from 1, so `1=` and `2=` are positions while `0=`
    is a name. The number is bounded because fetched text decides it: a field named
    `999999999=` would otherwise allocate a list that long before anything looked at it.
    """
    if not (name.isascii() and name.isdigit()):
        return None
    if len(name) > len(str(MAX_TEMPLATE_POSITION)) or int(name) > MAX_TEMPLATE_POSITION:
        raise CalibrationError(f"template parameter number {name} is out of range")
    return int(name) if int(name) > 0 else None


def _template_fields(raw_parameters: str | None) -> tuple[list[str], list[str]]:
    """Split template parameters into positional fields and style names.

    `1=` is the first positional parameter spelled out, so `{{c|1=text}}` carries text just
    as `{{c|text}}` does. Every other named parameter on these wrapper templates is layout:
    a width, an alignment, an alt text, and so on.

    A bare field is numbered by its own count, as MediaWiki does, so an explicit `2=` does
    not push a later bare field to position three. A bare field that is empty keeps its
    position: `{{fs|180%||replacement}}` has three fields, not two.
    """
    if raw_parameters is None:
        # `{{c}}` has no parameters; `{{c|}}` has one, and it is empty.
        return [], []
    fields = [field.strip() for field in raw_parameters.split("|")]
    slots: dict[int, str] = {}
    named = []
    next_plain = 1
    for field in fields:
        name, sep, value = field.partition("=")
        if not sep:
            slots[next_plain] = field
            next_plain += 1
            continue
        number = _parameter_number(name.strip())
        if number is not None:
            slots[number] = value.strip()
        elif PARAMETER_NAME_RE.fullmatch(name.strip()) or name.strip().isdigit():
            # `0=` is a name rather than a position, and a wrapper that does not take it
            # refuses the page instead of printing `0=value` as though the page said so.
            named.append(name.strip())
        else:
            # Text carrying an attribute, such as `<poem style="font-size:smaller">`, is a
            # bare field rather than a parameter name.
            slots[next_plain] = field
            next_plain += 1
    if not slots:
        return [], named
    return [slots.get(index, "") for index in range(1, max(slots) + 1)], named


def _printed_word(name: str, positional: list[str]) -> str | None:
    """Return what a template that prints one of its words prints, or None if it is not one.

    `{{SIC|tho|though}}` prints the reading the page carries, `{{ls}}` prints a long s, and
    the hyphenated-word pair print the two halves of a word broken across a line. These all
    print text, so dropping them would delete printed words from the reference.
    """
    if name in SIC_TEMPLATES:
        # A bare `{{sic}}` marks the preceding word and prints nothing of its own.
        return positional[0] if positional else ""
    if name in LONG_S_TEMPLATES:
        return LONG_S
    if name in HYPHEN_START_TEMPLATES:
        if not positional:
            raise CalibrationError("hyphenated word start has no word")
        # The break prints a hyphen, which the dehyphenation rule then rejoins.
        return positional[0] + "-"
    if name in HYPHEN_END_TEMPLATES:
        if not positional:
            raise CalibrationError("hyphenated word end has no word")
        return positional[0]
    if name in SPACING_TEMPLATES:
        # Blank space separates the words either side of it.
        return " "
    if name in DASH_TEMPLATES:
        # `{{longdash}}` prints an em dash, which the page shows as punctuation.
        return LONG_DASH
    return None


def _without_trailing_empty(fields: list[str]) -> list[str]:
    """Drop the empty fields a trailing pipe leaves; they carry no text."""
    trimmed = fields[:]
    while trimmed and not trimmed[-1]:
        trimmed.pop()
    return trimmed


def _filled_count(fields: list[str]) -> int:
    """The number of fields that carry text."""
    return len([item for item in fields if item])


def _sized_template_text(name: str, positional: list[str]) -> str:
    """Return the text a sized wrapper prints, whose text sits first or last."""
    if name in SIZE_FIRST_TEMPLATES:
        # `{{fs|180%|AN INDEX}}` sizes the second field; with only a size there is no text.
        # A trailing pipe is an empty last field, so it does not add a parameter.
        trimmed = _without_trailing_empty(positional)
        if len(trimmed) > 2:
            raise CalibrationError(f"template {{{{{name}}}}} has unsupported parameters")
        return trimmed[1] if len(trimmed) > 1 else ""
    if name in RUNNING_HEAD_TEMPLATES:
        # A trailing pipe is an empty third field, not a fourth parameter, so the limit
        # counts the fields that carry something.
        if _filled_count(positional) > 3:
            raise CalibrationError("running-head template has too many fields")
        return " ".join(positional)
    if (
        name in DROP_INITIAL_TEMPLATES
        and len(positional) == 2
        and DROP_INITIAL_SIZE_RE.match(positional[1])
    ):
        # `{{di|K|4.5em}}`: the letter is the text, the second field is its size.
        return positional[0]
    if name in TRAILING_SIZE_TEMPLATES and len(positional) == 2 and SIZE_RE.match(positional[1]):
        # `{{right|5|2em}}`: the text is first, the second field is its size.
        return positional[0]
    # A field the page left empty carries no text, so only a second *filled* field is
    # something this wrapper would have to guess at.
    if _filled_count(positional) > 1:
        raise CalibrationError(f"template {{{{{name}}}}} has unsupported parameters")
    return positional[0] if positional else ""


def _visible_template_text(name: str, raw_parameters: str | None) -> str:
    """Return a supported template's visible text or reject the form."""
    positional, named = _template_fields(raw_parameters)
    if any(item not in STYLE_PARAMETERS for item in named):
        raise CalibrationError(f"unsupported template parameter in {{{{{name}}}}}")
    printed = _printed_word(name, positional)
    if printed is not None:
        return printed
    return _sized_template_text(name, positional)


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


def _decode_entities(text: str) -> str:
    """Decode every HTML entity MediaWiki recognises, or refuse an unresolvable one.

    An entity stands for a printed character, so decoding it reproduces the page rather
    than guessing at it. The standard library's HTML5 table is the authority; a reference
    it cannot resolve is refused instead of being left as literal text, because literal
    `&eacute;` is not what the page prints.
    """

    def replace(match: re.Match[str]) -> str:
        """Return the character an entity stands for."""
        token = match.group(0)
        decoded = html.unescape(token)
        if decoded == token:
            raise CalibrationError(f"unsupported entity: {token}")
        return decoded

    return ENTITY_RE.sub(replace, text)


def _decode_emphasis(text: str) -> str:
    """Replace a run of apostrophes with what MediaWiki prints for it.

    Two, three, and five apostrophes open or close italic and bold and print nothing; four
    print one apostrophe, and a longer run prints the excess over five. Getting this wrong
    silently deletes printed text, so the run length decides the replacement.
    """

    def printed(match: re.Match[str]) -> str:
        """Return the apostrophes a run of this length leaves on the page."""
        length = len(match.group(0))
        if length in (2, 3, 5):
            return ""
        return "'" if length == 4 else "'" * (length - 5)

    return EMPHASIS_RE.sub(printed, text)


def _replace_links(text: str) -> str:
    """Replace every wiki link by the text it displays."""
    return re.sub(r"\[\[([^\[\]]+)\]\]", lambda match: _link_target(match.group(1)), text)


# The highest numbered template field this reader will place. Wikisource wrappers use a
# handful; anything past this is not a template shape a page really has.
MAX_TEMPLATE_POSITION = 100


# The private-use code range the scan uses to stand in for shielded spans.
PLACEHOLDER_BASE = 0xE000


def _require_no_reserved_entities(text: str, start: int, count: int) -> None:
    """Refuse an entity that decodes to a character the placeholders are using.

    Decoding runs after the scan, so `&#xE000;` would put a second copy of a placeholder into
    the text and the restore would then write a span there. The check is repeated after the
    markup rules, because a template can bring an entity into the text that was not there
    when the scan looked.
    """
    if not count:
        return
    for match in ENTITY_RE.finditer(text):
        decoded = html.unescape(match.group(0))
        if (
            len(decoded) == 1
            and PLACEHOLDER_BASE + start <= ord(decoded) < PLACEHOLDER_BASE + start + count
        ):
            raise CalibrationError(
                "page uses an entity for a private-use character the normaliser reserves"
            )


def _require_placeholder_room(text: str, start: int, count: int) -> None:
    """Refuse a page that already carries a character a new placeholder would occupy.

    A placeholder must stand for its span and nothing else. A page that prints one of the
    reserved private-use characters itself cannot be shielded without the two meanings
    colliding, and restoring would then copy a span into text that never held it. Numbering
    begins at ``start``, so a caller's own placeholders are expected rather than refused.
    """
    for index in range(start, start + count):
        if chr(PLACEHOLDER_BASE + index) in text:
            raise CalibrationError(
                "page carries a private-use character the normaliser reserves for spans"
            )
    _require_no_reserved_entities(text, start, count)


def _opener_first(opener: re.Match[str] | None, comment: int) -> re.Match[str] | None:
    """Return the opener when it starts before the next comment marker, else None."""
    if opener is None or (comment != -1 and comment < opener.start()):
        return None
    return opener


def _strip_comments(text: str) -> str:
    """Remove HTML comments, leaving a comment written inside a `<nowiki>` span alone.

    The splitter runs before sectioning, so it needs the same encounter-order rule the
    normaliser uses: a comment is markup unless a span prints it, and a `<nowiki>` opener
    inside a comment is not an opener. Nothing is shielded here; the span is left in place
    for the normaliser to print.
    """
    out: list[str] = []
    cursor = 0
    while cursor < len(text):
        comment = text.find("<!--", cursor)
        nowiki = _opener_first(NOWIKI_START_RE.search(text, cursor), comment)
        if nowiki is not None:
            closing = NOWIKI_END_RE.search(text, nowiki.end())
            if closing is None:
                # An unclosed opener is text; keep scanning, or a comment after it survives.
                out.append(text[cursor : nowiki.end()])
                cursor = nowiki.end()
                continue
            out.append(text[cursor : closing.end()])
            cursor = closing.end()
        elif comment != -1:
            out.append(text[cursor:comment])
            closing = text.find("-->", comment + 2)
            if closing == -1:
                return "".join(out)
            cursor = closing + len("-->")
        else:
            out.append(text[cursor:])
            break
    return "".join(out)


def _shield_literal(text: str, start: int = 0, keep_markup: bool = False) -> tuple[str, list[str]]:
    """Set nowiki spans aside and drop comments, in the order the page writes them.

    The two constructs decide each other. A `<nowiki>` opener inside a comment is not an
    opener, and a comment inside a `<nowiki>` span is printed literally. One left-to-right
    scan is the only way to get both: removing comments first would eat one that `nowiki`
    prints, and shielding first would let a comment's `<nowiki>` swallow the text after it.

    ``start`` continues the placeholder numbering past spans a caller already holds, so two
    sets cannot collide. ``keep_markup`` holds the whole span, tags included, for a caller that
    will hand the text on to be normalised again; otherwise only the printed contents are held.
    An unclosed comment runs to the end, as it does in HTML; an unclosed nowiki is left as
    text, where the tag rules print nothing for it.
    """
    _require_placeholder_room(text, start, len(NOWIKI_START_RE.findall(text)))
    literal: list[str] = []
    out: list[str] = []
    cursor = 0
    while cursor < len(text):
        comment = text.find("<!--", cursor)
        nowiki = _opener_first(NOWIKI_START_RE.search(text, cursor), comment)
        if nowiki is not None:
            out.append(text[cursor : nowiki.start()])
            closing = NOWIKI_END_RE.search(text, nowiki.end())
            if closing is None:
                # The opener never closes, so it is text. Emit it and keep scanning; stopping
                # here would leave every comment after it in the page.
                out.append(text[nowiki.start() : nowiki.end()])
                cursor = nowiki.end()
                continue
            literal.append(
                text[nowiki.start() : closing.end()]
                if keep_markup
                else text[nowiki.end() : closing.start()]
            )
            out.append(chr(PLACEHOLDER_BASE + start + len(literal) - 1))
            cursor = closing.end()
        elif comment != -1:
            out.append(text[cursor:comment])
            # HTML closes `<!-->` and `<!--->` at once, so the search starts two characters
            # in; starting after the full opener would swallow the rest of the page.
            closing = text.find("-->", comment + 2)
            if closing == -1:
                return "".join(out), literal
            cursor = closing + len("-->")
        else:
            out.append(text[cursor:])
            break
    return "".join(out), literal


def _template_replacer(include_running_heads: bool) -> Callable[[str, str | None], str]:
    """Return the rule that decides what one template contributes."""

    def replace_template(raw_name: str, raw_parameters: str | None) -> str:
        """Unwrap visible-text templates and drop the ones that print nothing."""
        name = raw_name.strip().lower()
        if name not in ALLOWED_TEMPLATES:
            raise CalibrationError(f"unsupported template: {{{{{name}}}}}")
        if name in RUNNING_HEAD_TEMPLATES:
            # A running head is furniture in the body and the page's own edge text in the
            # header and footer sections.
            return _visible_template_text(name, raw_parameters) if include_running_heads else ""
        if name not in VISIBLE_TEXT_TEMPLATES:
            # The allowlist is the union of the classification sets, so an accepted name
            # that is not visible prints nothing: a metadata field, a size, a delimiter, or
            # a rule. A name can be in two sets, and the visible branch decides first.
            return ""
        return _visible_template_text(name, raw_parameters)

    return replace_template


def _replace_tag(body: str) -> str:
    """Reject an unknown tag, or return what the tag contributes.

    A block tag ends a line, so two adjacent blocks would otherwise run together as
    `onetwo`. An inline tag prints nothing and its text stays part of the word around it.
    """
    name = TAG_NAME_RE.match(body.strip())
    if name is None or name.group(1).lower() not in ALLOWED_TAGS:
        raise CalibrationError(f"unsupported tag: <{body.strip()}>")
    tag = name.group(1).lower()
    # `<br>` is a line break on the printed page. Keeping it as one separates two words
    # that were on separate lines, and lets dehyphenation rejoin a word broken across that
    # break, which a space would leave as `build- ers` instead of `builders`.
    if tag == "br":
        return "\n"
    if body.strip().endswith("/") or tag not in BLOCK_TAGS:
        # An inline tag, or a self-closing marker such as `<section begin=x />`, prints nothing.
        return ""
    return " "


# A wikitext table opens with `{|`, and a horizontal rule is a line of four or more hyphens.
TABLE_START_RE = re.compile(r"\{\|")
EXTERNAL_LINK_RE = re.compile(r"\[(?:(?:(?:https?|ftp):)?//|mailto:)", re.IGNORECASE)
MAGIC_WORD_RE = re.compile(r"__[A-Z]+__")
HORIZONTAL_RULE_RE = re.compile(r"(?m)^-{4,}[ \t]*$")


def _restore_literal(text: str, literal: list[str]) -> str:
    """Put shielded spans back in place of the placeholders a scan left behind."""
    for index, original in enumerate(literal):
        text = text.replace(chr(PLACEHOLDER_BASE + index), original)
    return text


def _refuse_unplaceable(text: str) -> None:
    """Refuse markup whose printed text this normaliser cannot place.

    A table's cells print text, but its grammar spans lines and, on some pages, sections, so
    converting it would mean guessing where one cell ends. An external link prints its label,
    and a magic word prints a table this reader cannot rebuild; both are refused with their
    page rather than left as markup or guessed at.
    """
    if TABLE_START_RE.search(text):
        raise CalibrationError("page uses a table this normaliser cannot place")
    if EXTERNAL_LINK_RE.search(text):
        raise CalibrationError("page uses an external link this normaliser cannot place")
    if MAGIC_WORD_RE.search(text):
        raise CalibrationError("page uses a magic word this normaliser cannot place")


def _normalise_text(
    text: str, include_running_heads: bool = False, literal: list[str] | None = None
) -> str:
    """Normalise wikitext fragment text with conservative template semantics.

    ``literal`` carries spans a caller has already shielded, so they are restored here after
    the markup rules have run rather than being folded twice.
    """
    text, shielded = _shield_literal(text, len(literal or []))
    literal = list(literal or []) + shielded
    text = _decode_emphasis(text)
    text = _replace_links(text)
    text = _replace_templates(text, _template_replacer(include_running_heads))
    if "{{" in text:
        raise CalibrationError("unsupported template remains after normalisation")
    text = _replace_tags(text, _replace_tag)
    _refuse_unplaceable(text)
    text = HORIZONTAL_RULE_RE.sub("\n", text)
    # A template can carry an entity the scan never saw, so the collision is checked again
    # on the transformed text, just before decoding would turn it into a placeholder.
    _require_no_reserved_entities(text, 0, len(literal))
    text = _decode_entities(text)
    text = _restore_literal(text, literal)
    text = fold_printed_text(text)
    return " ".join(text.split())


def normalise_reference(text: str, include_running_heads: bool = False) -> str:
    """Normalise wikitext into reference words, or reject unsupported markup.

    Footnotes are removed from the body and appended after the same normalisation, so
    unsupported markup inside a footnote is rejected rather than silently copied. Comments and
    `<nowiki>` spans are handled in the order the page writes them: a span prints its contents
    literally, so a comment marker or a `<ref>` inside one is text, while a `<nowiki>` opener
    inside a comment is not an opener.
    """
    text, literal = _shield_literal(text)
    references = REF_BODY_RE.findall(text)
    text = REF_SELF_RE.sub("", text)
    text = REF_PAIR_RE.sub("", text)
    normalised = _normalise_text(text, include_running_heads, literal)
    # A footnote body can carry a span that was shielded in the page text, so it gets the
    # same list: without it the placeholder would survive as a control character.
    bodies = [_normalise_text(body, literal=literal) for body in references]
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
    normaliser can read, so the page is refused rather than guessed at. A `<noinclude>`
    written inside a `<nowiki>` span is text the page prints, not a section marker, so spans
    are set aside before the sections are found and put back into the piece that holds them.
    """
    text = _strip_comments(text)
    text, literal = _shield_literal(text, keep_markup=True)
    sections = [
        _restore_literal(section, literal) for section in NOINCLUDE_SECTION_RE.findall(text)
    ]
    body = _restore_literal(NOINCLUDE_RE.sub("\n", text), literal)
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
