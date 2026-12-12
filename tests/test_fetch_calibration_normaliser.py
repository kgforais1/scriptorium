#!/usr/bin/env python3
"""Unit tests for the reference normaliser shared by the fetcher and the scorer."""

from __future__ import annotations

import importlib.util
import sys
import tempfile
from pathlib import Path
from types import ModuleType
import unittest

ROOT = Path(__file__).resolve().parents[1]


def _load_module() -> ModuleType:
    """Load the reference normaliser as a module for direct calls."""
    scripts = str(ROOT / "scripts")
    if scripts not in sys.path:
        sys.path.insert(0, scripts)
    path = ROOT / "scripts" / "fetch_calibration_reference.py"
    spec = importlib.util.spec_from_file_location("fetch_calibration_reference", path)
    assert spec is not None
    assert spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


cal = _load_module()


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

    def test_a_table_is_refused(self) -> None:
        """Table grammar spans lines and sections, so guessing would invent or lose words."""
        for text in ("{| class=wikitable\n|a\n|}", "x {| y", "a\n{|-\nb"):
            with self.assertRaisesRegex(cal.CalibrationError, "table"):
                cal.normalise_reference(text)

    def test_an_external_link_is_refused(self) -> None:
        """An external link prints its label, which this reader cannot place."""
        with self.assertRaisesRegex(cal.CalibrationError, "external link"):
            cal.normalise_reference("see [https://example.com the site]")

    def test_a_magic_word_is_refused(self) -> None:
        """A behaviour switch such as `__TOC__` prints a table the reader cannot build."""
        with self.assertRaisesRegex(cal.CalibrationError, "magic word"):
            cal.normalise_reference("text __TOC__")

    def test_a_horizontal_rule_prints_no_words(self) -> None:
        """A rule is a line, not text, so it separates the words around it."""
        self.assertEqual(cal.normalise_reference("one\n----\ntwo"), "one two")

    def test_a_reordered_numbered_parameter_keeps_its_position(self) -> None:
        """`2=` is the second field wherever it is written, so `fs` still prints its text."""
        self.assertEqual(cal.normalise_reference("{{fs|2=AN INDEX|1=180%}}"), "AN INDEX")
        self.assertEqual(cal.normalise_reference("{{fs|1=180%|2=AN INDEX}}"), "AN INDEX")

    def test_a_reserved_private_use_character_is_refused(self) -> None:
        """A page that prints a placeholder character cannot be shielded without ambiguity."""
        with self.assertRaisesRegex(cal.CalibrationError, "private-use"):
            cal.split_reference_sections("<noinclude><nowiki>head</nowiki></noinclude>body\ue000")

    def test_an_entity_assembled_by_a_markup_rule_is_refused(self) -> None:
        """The check runs again after the rules, because a tag can join the entity's halves."""
        with self.assertRaisesRegex(cal.CalibrationError, "entity"):
            cal.normalise_reference("&#xE0<span></span>00;<nowiki>a</nowiki>")
        # An entity the scan already saw is refused before it can be decoded.
        with self.assertRaisesRegex(cal.CalibrationError, "entity"):
            cal.normalise_reference("{{c|&#xE000;}}<nowiki>a</nowiki>")

    def test_an_entity_for_a_reserved_character_is_refused(self) -> None:
        """Decoding happens after the scan, so an encoded placeholder collides too."""
        with self.assertRaisesRegex(cal.CalibrationError, "entity"):
            cal.normalise_reference("<nowiki>a</nowiki>&#xE000;")
        with self.assertRaisesRegex(cal.CalibrationError, "entity"):
            cal.normalise_reference("<nowiki>a</nowiki>&#57344;")

    def test_a_numbered_parameter_is_positional(self) -> None:
        """MediaWiki numbers `2=` as the second positional parameter, not as a style."""
        self.assertEqual(cal.normalise_reference("{{right|2=5|1=1}}"), "1")
        self.assertEqual(cal.normalise_reference("{{right|1=1|2=5}}"), "1")

    def test_an_explicitly_empty_field_is_not_a_gap(self) -> None:
        """`2=` is a position the page left blank, so the plain field takes position one."""
        self.assertEqual(cal.normalise_reference("{{fs|1=180%|2=|replacement}}"), "")

    def test_an_out_of_range_parameter_number_is_refused(self) -> None:
        """Fetched text decides the number, so it must not size an allocation."""
        with self.assertRaisesRegex(cal.CalibrationError, "out of range"):
            cal.normalise_reference("{{c|999999999=z}}")
        with self.assertRaisesRegex(cal.CalibrationError, "out of range"):
            cal.normalise_reference("{{c|" + "9" * 50 + "=z}}")

    def test_a_plain_field_fills_an_earlier_numbered_gap(self) -> None:
        """`{{fs|2=AN INDEX|180%}}` puts the plain size in the empty first slot."""
        self.assertEqual(cal.normalise_reference("{{fs|2=AN INDEX|180%}}"), "AN INDEX")

    def test_a_gap_left_by_a_numbered_parameter_prints_nothing(self) -> None:
        """`{{c|2=hello}}` leaves the first field empty, and the wrapper prints that field."""
        self.assertEqual(cal.normalise_reference("{{c|2=hello}}"), "")

    def test_an_unnamed_field_is_counted_separately_from_numbered_ones(self) -> None:
        """A bare field is the first bare field, as MediaWiki numbers it, not the next slot.

        It is assigned last, so it overwrites an explicit `1=` that came before it.
        """
        self.assertEqual(cal.normalise_reference("{{fs|1=180%|AN INDEX}}"), "")
        self.assertEqual(cal.normalise_reference("{{fs|2=AN INDEX|180%}}"), "AN INDEX")

    def test_an_empty_bare_field_keeps_its_position(self) -> None:
        """`{{fs|180%||replacement}}` has three fields, so the wrapper refuses rather than
        printing `replacement` as though it were the text."""
        with self.assertRaisesRegex(cal.CalibrationError, "unsupported parameters"):
            cal.normalise_reference("{{fs|180%||replacement}}")
        self.assertEqual(cal.normalise_reference("{{fs|180%|text|}}"), "text")

    def test_a_template_without_a_separator_has_no_parameters(self) -> None:
        """`{{c}}` passes no parameter string; `{{c|}}` passes one empty field."""
        self.assertEqual(cal._template_fields(None), ([], []))
        self.assertEqual(cal._template_fields(""), ([""], []))
        # The difference is visible where a template needs a word: no field at all is a
        # refusal, an empty field is a word of nothing.
        with self.assertRaisesRegex(cal.CalibrationError, "no word"):
            cal.normalise_reference("{{hws}}")
        self.assertEqual(cal.normalise_reference("{{hws|}}"), "-")

    def test_a_trailing_pipe_does_not_change_a_sized_tail(self) -> None:
        """`{{right|5|2em|}}` and `{{di|K|4.5em|}}` still print their text, not a refusal."""
        self.assertEqual(cal.normalise_reference("{{right|5|2em|}}"), "5")
        self.assertEqual(cal.normalise_reference("{{di|K|4.5em|}}"), "K")
        # An internal empty field is a position, so an empty text still prints nothing.
        self.assertEqual(cal.normalise_reference("{{right||2em}}"), "")

    def test_a_trailing_pipe_does_not_add_a_running_head_field(self) -> None:
        """Three filled fields are a running head; a fourth is refused."""
        self.assertEqual(
            cal.normalise_reference("{{rh|a|b|c|}}", include_running_heads=True), "a b c"
        )
        with self.assertRaisesRegex(cal.CalibrationError, "too many fields"):
            cal.normalise_reference("{{rh|a|b|c|d}}", include_running_heads=True)

    def test_a_non_ascii_digit_name_is_not_a_position(self) -> None:
        """A superscript is a digit to `str` but not to `int`, so it must not reach one."""
        with self.assertRaises(cal.CalibrationError):
            cal.normalise_reference("{{c|\u00b2=z}}")

    def test_a_zero_numbered_parameter_is_a_name(self) -> None:
        """`0=` is a parameter name, not a position, so no text is invented for it."""
        with self.assertRaisesRegex(cal.CalibrationError, "unsupported template parameter"):
            cal.normalise_reference("{{c|0=z}}")

    def test_unsupported_tag_is_rejected(self) -> None:
        with self.assertRaisesRegex(cal.CalibrationError, "unsupported tag"):
            cal.normalise_reference("<math>x</math>")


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

    def test_a_noinclude_inside_nowiki_is_text_not_a_section(self) -> None:
        """A span prints its contents, so a marker written inside one does not split the page."""
        header, body, footer = cal.split_reference_sections(
            "body<nowiki><noinclude>head</noinclude></nowiki>end"
        )
        self.assertEqual((header, footer), ("", ""))
        self.assertEqual(cal.normalise_reference(body), "body<noinclude>head</noinclude>end")
        self.assertEqual(
            cal.normalise_reference("body<nowiki><noinclude>head</noinclude></nowiki>end"),
            "body<noinclude>head</noinclude>end",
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

    def test_a_bordered_block_keeps_its_contents(self) -> None:
        """A border prints whatever it contains, so its words survive."""
        self.assertEqual(cal.normalise_reference("{{border|{{smaller|THE WORDS}}}}"), "THE WORDS")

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


class SharedFold(unittest.TestCase):
    """The scorer folds printed text through this module, so its own output must not move."""

    def test_the_reference_output_is_unchanged_for_the_shapes_in_use(self) -> None:
        """Golden output, so moving the fold into a shared module cannot shift the pins."""
        long_s = chr(0x17F)
        ligature = chr(0xFB01)
        cases = {
            "lo" + long_s + "t " + ligature + "ne": "lost fine",
            "wonder-\nful": "wonderful",
            "one<br/>two": "one two",
            "don't O'Brien": "don't O'Brien",
            "wonder-ful": "wonder-ful",
        }
        for source, expected in cases.items():
            self.assertEqual(cal.normalise_reference(source), expected, source)

    def test_the_fold_runs_after_the_markup_rules(self) -> None:
        """A template's words are printed text too, so they fold like the rest."""
        long_s = chr(0x17F)
        self.assertEqual(cal.normalise_reference("{{c|lo" + long_s + "t}}"), "lost")


class ReferenceWriter(unittest.TestCase):
    """The writer is where the splitter's comment handling reaches the written text."""

    def test_a_comment_inside_nowiki_reaches_the_written_body(self) -> None:
        """The splitter must leave a comment a span prints, so the writer keeps it."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            record = cal.write_reference_sections(
                root, "scan", 1, "<nowiki><!-- x --></nowiki>body"
            )
            body = (root / record["body_text_file"]).read_text(encoding="utf-8")
        self.assertEqual(body.strip(), "<!-- x -->body")


    def test_empty_body_does_not_publish_reference_sections(self) -> None:
        """Printed headers and footers cannot make a markup-only body scorable."""
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            raw = (
                "<noinclude>Chapter One</noinclude>"
                "<!-- no body text -->"
                "<noinclude>42</noinclude>"
            )
            with self.assertRaisesRegex(cal.CalibrationError, "Page:scan/1 body is empty"):
                cal.write_reference_sections(root, "scan", 1, raw)
            self.assertEqual(list(root.iterdir()), [])


class PrintedTextForms(unittest.TestCase):
    """Markup that stands for printed text, not metadata about the page."""

    def test_a_trailing_hyphen_at_a_line_end_is_kept(self) -> None:
        """A word the page broke to the next page prints its hyphen, so the reference keeps it."""
        self.assertEqual(cal.normalise_reference("{{hws|opportu|opportunity}}\n"), "opportu-")

    def test_a_standalone_hyphen_at_a_line_end_is_kept(self) -> None:
        """A hyphen with a space before it is punctuation, not a broken word."""
        self.assertEqual(cal.normalise_reference("wonder -\nful"), "wonder - ful")

    def test_a_break_with_a_gap_still_rejoins_the_word(self) -> None:
        """A `<br>` and a `{{gap}}` put two newlines and a space between the halves."""
        self.assertEqual(cal.normalise_reference("Con-<br/>\n{{gap}}stitution"), "Constitution")

    def test_a_hyphen_after_punctuation_is_not_a_broken_word(self) -> None:
        """A price mark such as `1/-` is punctuation; the next line does not continue it."""
        self.assertEqual(cal.normalise_reference("1/-\n\nThe"), "1/- The")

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

    def test_adjacent_block_tags_separate_words(self) -> None:
        """A block tag ends a line, so two blocks must not run together as `onetwo`."""
        self.assertEqual(cal.normalise_reference("<div>one</div><div>two</div>"), "one two")
        self.assertEqual(cal.normalise_reference("<poem>one</poem><poem>two</poem>"), "one two")

    def test_an_inline_tag_does_not_split_a_word(self) -> None:
        """An inline tag prints nothing, so the letters around it stay one word."""
        self.assertEqual(cal.normalise_reference("wo<i>rd</i>"), "word")

    def test_a_bare_positional_one_is_text(self) -> None:
        """`{{right|1}}` prints the numeral; only `1=` takes the leading value."""
        self.assertEqual(cal.normalise_reference("{{right|1}}"), "1")
        self.assertEqual(cal.normalise_reference("{{c|1=word}}"), "word")

    def test_markup_inside_nowiki_is_printed_text(self) -> None:
        """A comment or a ref inside `<nowiki>` is shown, so it is not markup to process."""
        self.assertEqual(cal.normalise_reference("<nowiki><!-- x --></nowiki>"), "<!-- x -->")
        self.assertEqual(cal.normalise_reference("<nowiki><ref>y</ref></nowiki>"), "<ref>y</ref>")

    def test_a_nowiki_inside_a_comment_is_dropped_with_it(self) -> None:
        """A comment is not printed, so a span opened inside one cannot shield what follows."""
        self.assertEqual(cal.normalise_reference("a<!-- <nowiki>x -->b</nowiki>c"), "abc")

    def test_an_unclosed_nowiki_still_lets_a_comment_be_removed(self) -> None:
        """An opener that never closes is text, so a comment after it is still markup."""
        self.assertEqual(cal.normalise_reference("x<nowiki>y<!-- c -->z"), "xyz")

    def test_the_splitter_drops_a_comment_before_any_span_inside_it(self) -> None:
        """The splitter itself removes the comment; a span inside it must not shield the text.

        Asserting on the split body, not on its normalised form, is what pins the order: the
        normaliser would strip the same comment again and hide a splitter that left it in.
        """
        _header, body, _footer = cal.split_reference_sections("a<!-- <nowiki> -->b</nowiki>c")
        self.assertEqual(body, "ab</nowiki>c")

    def test_the_splitter_keeps_a_comment_written_inside_nowiki(self) -> None:
        """The splitter must not strip a comment a span prints before sectioning."""
        _header, body, _footer = cal.split_reference_sections("<nowiki><!-- x --></nowiki>")
        self.assertEqual(cal.normalise_reference(body), "<!-- x -->")

    def test_a_malformed_empty_comment_keeps_the_text_after_it(self) -> None:
        """HTML reads `<!-->` and `<!--->` as closed empty comments, not as open ones."""
        self.assertEqual(cal.normalise_reference("x<!-->y"), "xy")
        self.assertEqual(cal.normalise_reference("x<!--->y"), "xy")

    def test_a_nowiki_opener_inside_a_comment_does_not_shield(self) -> None:
        """Scanning in encounter order keeps a comment's opener from swallowing later text."""
        self.assertEqual(cal.normalise_reference("a<!-- <nowiki> -->b</nowiki>c"), "abc")

    def test_onlyinclude_is_a_marker_not_a_block(self) -> None:
        """`<onlyinclude>` marks what is transcluded; it prints nothing and breaks no word."""
        self.assertEqual(
            cal.normalise_reference("<onlyinclude>one</onlyinclude><onlyinclude>two</onlyinclude>"),
            "onetwo",
        )

    def test_a_nowiki_span_inside_a_footnote_still_prints(self) -> None:
        """A footnote body gets the page's shielded spans, or a placeholder would leak through."""
        self.assertEqual(cal.normalise_reference("a<ref><nowiki>x</nowiki></ref>"), "a x")

    def test_a_line_break_separates_words(self) -> None:
        """<br> ends a line, so the words either side of it stay separate."""
        self.assertEqual(cal.normalise_reference("one<br/>two"), "one two")
        self.assertEqual(cal.normalise_reference("one<br />two"), "one two")


if __name__ == "__main__":
    unittest.main()
