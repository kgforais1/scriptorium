//! Word-box mapping tests that need a base larger than the fixtures in the parent module.

use super::*;

#[test]
fn a_huge_merged_group_is_interned_once_and_splits_identically() {
    // One merged word can reference every key in the base layer. Each source group is stored
    // once and keys point at its id, so the memory is proportional to the key count, and two
    // words sharing the identical group still divide one union box.
    let per_line = 50;
    let build_base = || -> Vec<StoredLine> {
        (0..4)
            .map(|line_i| {
                line(
                    [0.0, 0.0, 1.0, 0.1],
                    (0..per_line)
                        .map(|word_i| {
                            word(
                                &format!("w{line_i}x{word_i}"),
                                [0.01 * word_i as f64, 0.0, 0.005, 0.1],
                            )
                        })
                        .collect(),
                )
            })
            .collect()
    };
    let every_key: Vec<SourceKey> = (0..4)
        .flat_map(|line_i| (0..per_line).map(move |word_i| [line_i, word_i]))
        .collect();

    let book = Book::new("boxes-huge-group");
    book.write_ocr(build_base());
    let one_word = save_req_ocr(
        &book,
        "",
        "c1",
        vec![vec![("merged", Some(every_key.clone()))]],
    );
    let merged = save_curator_text(&book.page(), &one_word).unwrap();
    let layer = merged.layer.lines.as_ref().unwrap();
    assert_eq!(
        layer[0].words[0].bbox,
        Some([0.0, 0.0, 0.495, 0.1]),
        "the union of every source box"
    );

    // Two words on the identical group divide that union by character count.
    let split_book = Book::new("boxes-huge-group-split");
    split_book.write_ocr(build_base());
    let split = save_req_ocr(
        &split_book,
        "",
        "c1",
        vec![vec![
            ("aa", Some(every_key.clone())),
            ("bbb", Some(every_key)),
        ]],
    );
    let split_write = save_curator_text(&split_book.page(), &split).unwrap();
    let layer = split_write.layer.lines.as_ref().unwrap();
    assert_eq!(layer[0].text, "aa bbb");
    assert_eq!(layer[0].words[0].bbox, Some([0.0, 0.0, 0.198, 0.1]));
    assert_eq!(layer[0].words[1].bbox, Some([0.198, 0.0, 0.297, 0.1]));

    // A group that shares keys without being identical is still rejected.
    let overlap_book = Book::new("boxes-huge-group-overlap");
    overlap_book.write_ocr(build_base());
    let partial: Vec<SourceKey> = (0..per_line).map(|word_i| [0, word_i]).collect();
    let all: Vec<SourceKey> = (0..4)
        .flat_map(|line_i| (0..per_line).map(move |word_i| [line_i, word_i]))
        .collect();
    let overlap = save_req_ocr(
        &overlap_book,
        "",
        "c1",
        vec![vec![("all", Some(all)), ("part", Some(partial))]],
    );
    assert!(matches!(
        save_curator_text(&overlap_book.page(), &overlap),
        Err(CuratorError::Invalid(_))
    ));
}
