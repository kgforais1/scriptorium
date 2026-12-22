//! The Unicode normalization shared by page text and the query.
//!
//! One pipeline serves both sides of a match: NFKC, then full case folding, then OCR
//! hyphen repair (`-`, U+00AD, U+2010 or U+2011 before a line break), soft-hyphen removal,
//! whitespace collapse, and CJK space removal. Page text is assembled word by word so
//! every word keeps a char range in the haystack; the query goes through the same
//! assembly as a single word.

use unicode_casefold::UnicodeCaseFold;
use unicode_normalization::UnicodeNormalization;

/// A word id that belongs to no word; separators carry it.
pub(crate) const NO_WORD: u32 = u32::MAX;

/// Most Unicode scalars a normalized query may have.
pub(crate) const MAX_QUERY_CHARS: usize = 200;

/// A normalized token stream plus each input word's char range.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Assembled {
    /// The normalized haystack.
    pub text: String,
    /// Number of chars in `text`.
    pub chars: usize,
    /// `ranges[word]` is the word's char range in `text`, or `None` when it folded away.
    pub ranges: Vec<Option<(u32, u32)>>,
}

/// One character flowing through the pipeline.
#[derive(Clone, Copy, Debug)]
struct Atom {
    ch: char,
    /// The word this character came from, or [`NO_WORD`].
    word: u32,
    /// Char offset in the source text, for mapped streams.
    origin: u32,
    origin_end: u32,
}

/// A normalized stream that remembers where every output char came from.
#[derive(Debug, Default)]
pub(crate) struct Mapped {
    /// The normalized text.
    pub text: String,
    /// Per output char: its char offset in the source text.
    pub origin: Vec<u32>,
    /// Per output char: the exclusive end of its original source cluster.
    pub origin_end: Vec<u32>,
    /// Per output char: its source word id, or [`NO_WORD`].
    pub word: Vec<u32>,
}

/// Normalize a query: rules 1-7 with no line structure, then trim the edges.
///
/// A whitespace- or soft-hyphen-only query normalizes to an empty string.
pub(crate) fn query(raw: &str) -> String {
    assemble(&[vec![raw]]).text.trim().to_string()
}

/// Whether a normalized query is over [`MAX_QUERY_CHARS`] Unicode scalars.
pub(crate) fn too_long(normalized: &str) -> bool {
    normalized.chars().count() > MAX_QUERY_CHARS
}

/// Assemble lines of words into the normalized haystack and per-word ranges.
///
/// Words within a line are joined by one space and lines by `\n` before normalization, so
/// a blank line is an empty line (a paragraph break).
pub(crate) fn assemble(lines: &[Vec<&str>]) -> Assembled {
    assemble_with_limit(lines, None, None).unwrap_or_default()
}

/// [`assemble`], giving up as soon as the output would exceed `limit` chars.
///
/// Returns `None` when the limit is exceeded. The retained structures are built only up to
/// the limit, so an over-budget page never materialises them in full.
pub(crate) fn assemble_with_limit(
    lines: &[Vec<&str>],
    limit: Option<usize>,
    record_limit: Option<usize>,
) -> Option<Assembled> {
    let atoms = lines
        .iter()
        .enumerate()
        .scan(0u32, |first_word, (line_index, line)| {
            let start = *first_word;
            *first_word += line.len() as u32;
            let words = line.iter().enumerate().flat_map(move |(index, text)| {
                let word = start + index as u32;
                let chars = text.nfkc().case_fold().map(move |ch| Atom {
                    ch,
                    word,
                    origin: 0,
                    origin_end: 0,
                });
                (index > 0).then(|| separator(' ')).into_iter().chain(chars)
            });
            Some(
                (line_index > 0)
                    .then(|| separator('\n'))
                    .into_iter()
                    .chain(words),
            )
        })
        .flatten();
    let mut text = String::new();
    let mut ranges = Vec::new();
    let mut position = 0u32;
    let mut records = 0usize;
    for atom in pipeline(atoms) {
        if limit.is_some_and(|limit| position as usize >= limit) {
            return None;
        }
        text.push(atom.ch);
        if atom.word != NO_WORD {
            if ranges.len() <= atom.word as usize {
                ranges.resize(atom.word as usize + 1, None);
            }
            let slot = &mut ranges[atom.word as usize];
            match slot {
                Some((_, end)) => *end = position + 1,
                None => {
                    if record_limit.is_some_and(|limit| records >= limit) {
                        return None;
                    }
                    records += 1;
                    *slot = Some((position, position + 1));
                }
            }
        }
        position += 1;
    }
    ranges.resize(lines.iter().map(Vec::len).sum(), None);
    Some(Assembled {
        text,
        chars: position as usize,
        ranges,
    })
}

/// Normalize a stream that carries per-char origin and word ids.
pub(crate) fn mapped(input: impl Iterator<Item = (char, u32, u32)>) -> Mapped {
    let atoms = input.map(|(ch, word, origin)| Atom {
        ch,
        word,
        origin,
        origin_end: origin + 1,
    });
    let mut out = Mapped::default();
    for atom in pipeline(fold_clusters(atoms)) {
        out.text.push(atom.ch);
        out.origin.push(atom.origin);
        out.origin_end.push(atom.origin_end);
        out.word.push(atom.word);
    }
    out
}

/// A separator character that belongs to no word.
fn separator(ch: char) -> Atom {
    Atom {
        ch,
        word: NO_WORD,
        origin: 0,
        origin_end: 0,
    }
}

/// Rules 1 and 2: NFKC then full case folding, cluster by cluster so every output char
/// keeps a source origin.
///
/// A cluster is a base character with its combining marks. Folding per cluster keeps
/// decomposed accents composed with their base (NFKC) and expands ligatures and `ß`
/// exactly as whole-string folding does for these cases.
fn fold_clusters(input: impl Iterator<Item = Atom>) -> impl Iterator<Item = Atom> {
    let mut input = input.peekable();
    let mut folded = Vec::new().into_iter();
    let mut cluster = String::new();
    std::iter::from_fn(move || loop {
        if let Some(atom) = folded.next() {
            return Some(atom);
        }
        let mut anchor = input.next()?;
        cluster.clear();
        cluster.push(anchor.ch);
        while let Some(atom) = input.next_if(|atom| continues_cluster(&cluster, atom.ch)) {
            cluster.push(atom.ch);
            anchor.origin_end = atom.origin_end;
        }
        folded = cluster
            .nfkc()
            .case_fold()
            .map(|ch| Atom { ch, ..anchor })
            .collect::<Vec<_>>()
            .into_iter();
    })
}

/// Combining marks and composable Hangul jamo stay with the preceding source cluster.
fn continues_cluster(cluster: &str, next: char) -> bool {
    use unicode_normalization::char::{compose, is_combining_mark};
    if is_combining_mark(next) {
        return true;
    }
    let mut chars = cluster.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    let starter = match (chars.next(), chars.next()) {
        (None, _) => Some(first),
        (Some(second), None) => compose(first, second),
        _ => None,
    };
    starter.and_then(|first| compose(first, next)).is_some() || compat_composes(cluster, next)
}

/// Whether appending `next` composes under compatibility normalization. Halfwidth katakana
/// and their voiced marks only combine that way (ｶ + ﾞ = ガ), and checking the halfwidth
/// block first keeps ordinary CJK pairs from paying for two normalizations.
fn compat_composes(cluster: &str, next: char) -> bool {
    let halfwidth = |ch: char| matches!(ch as u32, 0xFF00..=0xFFEF);
    if !halfwidth(next) && !cluster.chars().next_back().is_some_and(halfwidth) {
        return false;
    }
    let base: String = cluster.nfkc().collect();
    let joined: String = cluster
        .chars()
        .chain(std::iter::once(next))
        .collect::<String>()
        .nfkc()
        .collect();
    joined.chars().count() < base.chars().count() + 1
}

/// Stream the separator rules without materializing expanded intermediate vectors.
fn pipeline(atoms: impl Iterator<Item = Atom>) -> impl Iterator<Item = Atom> {
    let mut previous = None;
    let mut atoms = collapse_whitespace(join_hyphenated(atoms)).peekable();
    std::iter::from_fn(move || loop {
        let atom = atoms.next()?;
        if atom.ch != ' '
            || !previous.is_some_and(is_cjk)
            || !atoms.peek().is_some_and(|next| is_cjk(next.ch))
        {
            previous = Some(atom.ch);
            return Some(atom);
        }
    })
}

/// What followed a join hyphen: a line break (so the parts join) or the spaces that stay
/// buffered in front of the next atom.
enum AfterHyphen {
    LineBreak,
    Spaces(Option<Atom>),
}

/// Consume the spaces after a join hyphen and say whether a line break follows them.
fn after_join_hyphen<I: Iterator<Item = Atom>>(atoms: &mut std::iter::Peekable<I>) -> AfterHyphen {
    let mut space = None;
    while let Some(next) = atoms.next_if(|next| matches!(next.ch, ' ' | '\t')) {
        space.get_or_insert(next);
    }
    if atoms.next_if(|next| next.ch == '\n').is_some() {
        AfterHyphen::LineBreak
    } else {
        AfterHyphen::Spaces(space)
    }
}

/// Delete line-final hyphens and strip the remaining soft hyphens.
fn join_hyphenated(atoms: impl Iterator<Item = Atom>) -> impl Iterator<Item = Atom> {
    let mut atoms = atoms.peekable();
    let mut buffered_space = None;
    std::iter::from_fn(move || loop {
        let atom = buffered_space.take().or_else(|| atoms.next())?;
        if is_join_hyphen(atom.ch) {
            match after_join_hyphen(&mut atoms) {
                AfterHyphen::LineBreak => continue,
                AfterHyphen::Spaces(space) => buffered_space = space,
            }
        }
        if atom.ch != '\u{00AD}' {
            return Some(atom);
        }
    })
}

/// Whether a hyphen character may join a line break.
fn is_join_hyphen(ch: char) -> bool {
    matches!(ch, '-' | '\u{00AD}' | '\u{2010}' | '\u{2011}')
}

/// Collapse each whitespace run to one space.
fn collapse_whitespace(atoms: impl Iterator<Item = Atom>) -> impl Iterator<Item = Atom> {
    let mut in_whitespace = false;
    atoms.filter_map(move |atom| {
        let whitespace = atom.ch.is_whitespace();
        let already_in_whitespace = std::mem::replace(&mut in_whitespace, whitespace);
        if whitespace && already_in_whitespace {
            None
        } else if whitespace {
            Some(Atom { ch: ' ', ..atom })
        } else {
            Some(atom)
        }
    })
}

/// Whether a character is CJK for space removal: ideographs, kana, hangul, CJK
/// punctuation, and the extension blocks.
fn is_cjk(ch: char) -> bool {
    matches!(ch as u32,
        0x3000..=0x303F
            | 0x3040..=0x30FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xAC00..=0xD7AF
            | 0xF900..=0xFAFF
            | 0x20000..=0x2FA1F
            | 0x30000..=0x3134F
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(lines: &[&[&str]]) -> Assembled {
        let owned: Vec<Vec<&str>> = lines.iter().map(|line| line.to_vec()).collect();
        assemble(&owned)
    }

    #[test]
    fn a_hyphen_before_a_line_break_joins_the_word_parts() {
        let text = lines(&[&["exam-"], &["ple"]]);
        assert_eq!(text.text, "example");
        assert_eq!(text.ranges, [Some((0, 4)), Some((4, 7))]);
        assert!(query("exam-\nple") == "example");
    }

    #[test]
    fn a_soft_hyphen_before_a_line_break_joins_and_a_mid_line_one_strips() {
        assert_eq!(lines(&[&["co\u{00AD}"], &["op"]]).text, "coop");
        assert_eq!(query("co\u{00AD}op"), "coop");
        assert_eq!(query("co\u{00AD}\nop"), "coop");
    }

    #[test]
    fn a_mid_line_hyphen_stays() {
        assert_eq!(query("well-known"), "well-known");
    }

    #[test]
    fn lines_and_paragraph_breaks_become_single_spaces() {
        let text = lines(&[&["one", "two"], &[], &["three"]]);
        assert_eq!(text.text, "one two three");
        assert_eq!(text.ranges, [Some((0, 3)), Some((4, 7)), Some((8, 13))]);
    }

    #[test]
    fn blank_lines_yield_empty_ranges_and_keep_word_ids() {
        let text = lines(&[&[""]]);
        assert_eq!(text.text, "");
        assert_eq!(text.ranges, [None]);

        let text = lines(&[&["a"], &[], &["b"]]);
        assert_eq!(text.text, "a b");
        assert_eq!(text.ranges, [Some((0, 1)), Some((2, 3))]);
    }

    #[test]
    fn cjk_phrases_match_with_and_without_spaces_in_text_and_query() {
        let text = lines(&[&["中文", "测试"]]);
        assert_eq!(text.text, "中文测试");
        assert_eq!(query("中文 测试"), "中文测试");
        assert_eq!(query("中文测试"), "中文测试");
        // Split across a line break: the newline collapses, then the space is removed.
        let text = lines(&[&["中文"], &["测试"]]);
        assert_eq!(text.text, "中文测试");
    }

    #[test]
    fn a_space_between_non_cjk_characters_stays() {
        assert_eq!(query("one two"), "one two");
        assert_eq!(query("中 one"), "中 one");
    }

    #[test]
    fn case_folding_expands_sharp_s_and_folds_final_sigma() {
        assert_eq!(query("Straße"), "strasse");
        assert_eq!(query("ς"), "σ");
        assert_eq!(query("Σ"), "σ");
    }

    #[test]
    fn nfkc_covers_ligatures_and_decomposed_accents() {
        assert_eq!(query("ﬁle"), "file");
        assert_eq!(query("e\u{0301}"), "é");
        assert_eq!(query("é"), "é");
    }

    #[test]
    fn arabic_is_kept_as_written_and_right_to_left() {
        let text = query("مرحبا بالعالم");
        assert_eq!(text, "مرحبا بالعالم");
    }

    #[test]
    fn literal_special_characters_are_not_a_pattern() {
        assert_eq!(query("a+b (c)"), "a+b (c)");
        assert_eq!(query(".*"), ".*");
    }

    #[test]
    fn whitespace_only_and_soft_hyphen_only_queries_are_empty() {
        assert_eq!(query("   \n\t "), "");
        assert_eq!(query("\u{00AD}"), "");
    }

    #[test]
    fn the_query_limit_is_two_hundred_scalars_after_normalization() {
        assert!(!too_long(&"a".repeat(MAX_QUERY_CHARS)));
        assert!(too_long(&"a".repeat(MAX_QUERY_CHARS + 1)));
        // ß expands to ss, so 101 of them are 202 scalars after normalization.
        assert!(too_long(&query(&"ß".repeat(101))));
        assert!(!too_long(&query(&"ß".repeat(100))));
    }

    #[test]
    fn the_limit_aborts_before_materializing_the_full_output() {
        let long = "x".repeat(50);
        let text = lines(&[&[long.as_str()]]);
        assert_eq!(text.chars, 50);
        let owned = vec![vec![long.as_str()]];
        assert!(assemble_with_limit(&owned, Some(49), None).is_none());
        assert_eq!(
            assemble_with_limit(&owned, Some(50), None).unwrap().chars,
            50
        );
    }

    #[test]
    fn a_halfwidth_voiced_mark_stays_with_its_base() {
        let source = "ｶﾞ";
        let mapped = mapped(source.chars().enumerate().map(|(i, ch)| (ch, 0, i as u32)));
        // NFKC composes the pair to ガ, and the output maps back to the whole cluster.
        assert_eq!(mapped.text, "ガ");
        assert_eq!(mapped.origin_end, [2]);
    }

    #[test]
    fn mapped_keeps_origins_through_expansion_and_joins() {
        let source = "a-\nb";
        let mapped = mapped(source.chars().enumerate().map(|(i, ch)| {
            let word = match ch {
                'a' | '-' => 0,
                'b' => 1,
                _ => NO_WORD,
            };
            (ch, word, i as u32)
        }));
        assert_eq!(mapped.text, "ab");
        assert_eq!(mapped.word, [0, 1]);
        // The hyphen and newline are deleted; `b` keeps its source offset 3.
        assert_eq!(mapped.origin, [0, 3]);
    }
}
