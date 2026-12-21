//! Bounded text-synthesis tests, kept here so the parent test module stays under its cap.

use crate::ocr::curator::synthesised_lines_bounded;

#[test]
fn synthesis_stops_at_its_line_and_word_limits() {
    // At the limits both survive; one past either returns None before growing further.
    assert!(synthesised_lines_bounded("a\nb\nc", 3, 10).is_some());
    assert!(synthesised_lines_bounded("a\nb\nc", 2, 10).is_none());
    assert!(synthesised_lines_bounded("a b c", 10, 3).is_some());
    assert!(synthesised_lines_bounded("a b c", 10, 2).is_none());
}
