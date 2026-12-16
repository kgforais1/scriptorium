//! Deterministic curator word-box mapping and source-base validation.

use super::{
    legacy_text, synthesised_lines, CuratorError, CuratorLine, CuratorSaveLine, CuratorSourceBase,
    CuratorState, CuratorWord, SourceKey,
};
use crate::ocr::engine::StoredLine;
use crate::ocr::store::ocr_layer;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};

pub(super) fn base_lines(
    state: &CuratorState,
    source_base: CuratorSourceBase,
    page: Option<&Value>,
) -> Result<Vec<Vec<Option<[f64; 4]>>>, CuratorError> {
    match source_base {
        CuratorSourceBase::None => Ok(Vec::new()),
        CuratorSourceBase::Ocr => {
            match state {
                CuratorState::Missing => {}
                CuratorState::Legacy(value) if legacy_text(value).is_none() => {}
                CuratorState::New(layer) if layer.text.is_none() && layer.lines.is_none() => {}
                _ => {
                    return Err(CuratorError::Invalid(
                        "sourceBase ocr requires a curator layer without text".into(),
                    ))
                }
            }
            let Some(page) = page else {
                return Ok(Vec::new());
            };
            let Some(layer) = ocr_layer(page) else {
                return Ok(Vec::new());
            };
            Ok(sorted_line_boxes(&layer.lines))
        }
        CuratorSourceBase::Curator => match state {
            CuratorState::New(layer) => {
                if let Some(lines) = &layer.lines {
                    Ok(curator_line_boxes(lines))
                } else if let Some(text) = &layer.text {
                    Ok(curator_line_boxes(&synthesised_lines(text)))
                } else {
                    Err(CuratorError::Invalid(
                        "sourceBase curator requires curator lines".into(),
                    ))
                }
            }
            CuratorState::Legacy(value) => {
                let Some(text) = legacy_text(value) else {
                    return Err(CuratorError::Invalid(
                        "sourceBase curator requires legacy text".into(),
                    ));
                };
                Ok(curator_line_boxes(&synthesised_lines(&text)))
            }
            CuratorState::Missing => Err(CuratorError::Invalid(
                "sourceBase curator requires curator lines".into(),
            )),
        },
    }
}

fn sorted_line_boxes(lines: &[StoredLine]) -> Vec<Vec<Option<[f64; 4]>>> {
    lines
        .iter()
        .map(|line| line.words.iter().map(|word| Some(word.bbox)).collect())
        .collect()
}

fn curator_line_boxes(lines: &[CuratorLine]) -> Vec<Vec<Option<[f64; 4]>>> {
    lines
        .iter()
        .map(|line| line.words.iter().map(|word| word.bbox).collect())
        .collect()
}

struct FlatWord<'a> {
    text: &'a str,
    /// The interned group id this word's source keys refer to, or null for a new word.
    group: Option<usize>,
}

/// The source groups of one save request, each interned once.
///
/// A merged word can reference every key in the base layer, so cloning a group per key it holds
/// is quadratic in the key count. Keys point at a group id and each distinct group is stored
/// once: an identical group reuses its id (so an identical-group split still divides one box),
/// and a key already bound to another group is an overlapping-group rejection.
#[derive(Default)]
struct SourceGroups {
    keys: HashMap<SourceKey, usize>,
    groups: Vec<Vec<SourceKey>>,
    by_group: BTreeMap<Vec<SourceKey>, usize>,
}

impl SourceGroups {
    /// Intern `group` and return its id, rejecting a key already bound to another group.
    fn intern(&mut self, group: &[SourceKey]) -> Result<usize, CuratorError> {
        if let Some(id) = self.by_group.get(group) {
            return Ok(*id);
        }
        let id = self.groups.len();
        for key in group {
            if let Some(existing) = self.keys.get(key) {
                if *existing != id {
                    return Err(CuratorError::Invalid(
                        "overlapping source-key groups".into(),
                    ));
                }
            } else {
                self.keys.insert(*key, id);
            }
        }
        self.groups.push(group.to_vec());
        self.by_group.insert(group.to_vec(), id);
        Ok(id)
    }
}

fn validate_word_text(text: &str) -> Result<(), CuratorError> {
    if text.is_empty() || text.chars().any(char::is_whitespace) {
        return Err(CuratorError::Invalid(
            "a word must be non-empty and contain no whitespace".into(),
        ));
    }
    Ok(())
}

/// Validate and intern one word's source keys, returning the id of its group.
fn validate_source(
    list: &[SourceKey],
    base: &[Vec<Option<[f64; 4]>>],
    groups: &mut SourceGroups,
) -> Result<usize, CuratorError> {
    if list.is_empty() {
        return Err(CuratorError::Invalid("an empty source list".into()));
    }
    let mut group = list.to_vec();
    group.sort();
    for pair in group.windows(2) {
        if pair[0] == pair[1] {
            return Err(CuratorError::Invalid(
                "a duplicate source key in one word".into(),
            ));
        }
    }
    for key in &group {
        if base.get(key[0]).and_then(|line| line.get(key[1])).is_none() {
            return Err(CuratorError::Invalid(format!(
                "source key [{}, {}] is outside the base layer",
                key[0], key[1]
            )));
        }
    }
    groups.intern(&group)
}

fn group_box(group: &[SourceKey], base: &[Vec<Option<[f64; 4]>>]) -> Option<[f64; 4]> {
    let boxes: Vec<[f64; 4]> = group
        .iter()
        .filter_map(|key| {
            base.get(key[0])
                .and_then(|line| line.get(key[1]))
                .copied()
                .flatten()
        })
        .collect();
    union_boxes(&boxes)
}

struct Collected<'a> {
    flat: Vec<FlatWord<'a>>,
    line_flat: Vec<Vec<usize>>,
    /// Each interned group's word indices, by group id.
    groups: Vec<Vec<usize>>,
    /// The interned groups, by group id.
    keys: Vec<Vec<SourceKey>>,
}

fn collect_words<'a>(
    lines: &'a [CuratorSaveLine],
    base: &[Vec<Option<[f64; 4]>>],
    ignore_sources: bool,
) -> Result<Collected<'a>, CuratorError> {
    let mut flat = Vec::new();
    let mut line_flat = vec![Vec::new(); lines.len()];
    let mut groups = SourceGroups::default();
    let mut by_id: Vec<Vec<usize>> = Vec::new();
    for (line_i, line) in lines.iter().enumerate() {
        for word in &line.words {
            validate_word_text(&word.text)?;
            let group = if ignore_sources {
                None
            } else {
                word.source
                    .as_deref()
                    .map(|list| validate_source(list, base, &mut groups))
                    .transpose()?
            };
            let flat_i = flat.len();
            flat.push(FlatWord {
                text: word.text.as_str(),
                group,
            });
            line_flat[line_i].push(flat_i);
            if let Some(id) = flat[flat_i].group {
                if by_id.len() <= id {
                    by_id.resize(id + 1, Vec::new());
                }
                by_id[id].push(flat_i);
            }
        }
    }
    Ok(Collected {
        flat,
        line_flat,
        groups: by_id,
        keys: groups.groups,
    })
}

fn assign_group_boxes(
    collected: &Collected<'_>,
    base: &[Vec<Option<[f64; 4]>>],
) -> Vec<Option<[f64; 4]>> {
    let mut boxes = vec![None; collected.flat.len()];
    for (id, word_indices) in collected.groups.iter().enumerate() {
        let group = &collected.keys[id];
        let Some(union) = group_box(group, base) else {
            continue;
        };
        if word_indices.len() == 1 {
            boxes[word_indices[0]] = Some(union);
        } else {
            let lens: Vec<usize> = word_indices
                .iter()
                .map(|index| collected.flat[*index].text.chars().count())
                .collect();
            for (position, index) in word_indices.iter().enumerate() {
                boxes[*index] = Some(split_box(union, &lens, position));
            }
        }
    }
    boxes
}

fn insertion_container(
    prev: Option<[f64; 4]>,
    next: Option<[f64; 4]>,
    line_union: [f64; 4],
) -> Option<[f64; 4]> {
    let left = prev.map_or(line_union[0], |b| b[0] + b[2]);
    let right = next.map_or(line_union[0] + line_union[2], |b| b[0]);
    (right > left).then(|| [left, line_union[1], right - left, line_union[3]])
}

fn assign_line_new_words(flat: &[FlatWord<'_>], indices: &[usize], boxes: &mut [Option<[f64; 4]>]) {
    let line_boxes: Vec<[f64; 4]> = indices.iter().filter_map(|index| boxes[*index]).collect();
    let Some(line_union) = union_boxes(&line_boxes) else {
        return;
    };
    let mut pos = 0;
    while pos < indices.len() {
        if flat[indices[pos]].group.is_some() {
            pos += 1;
            continue;
        }
        let start = pos;
        while pos < indices.len() && flat[indices[pos]].group.is_none() {
            pos += 1;
        }
        let prev = (0..start).rev().find_map(|i| boxes[indices[i]]);
        let next = (pos..indices.len()).find_map(|i| boxes[indices[i]]);
        let Some(container) = insertion_container(prev, next, line_union) else {
            continue;
        };
        let run = &indices[start..pos];
        let lens: Vec<usize> = run
            .iter()
            .map(|index| flat[*index].text.chars().count())
            .collect();
        for (position, index) in run.iter().enumerate() {
            boxes[*index] = Some(split_box(container, &lens, position));
        }
    }
}

fn build_lines(
    lines: &[CuratorSaveLine],
    flat: &[FlatWord<'_>],
    line_flat: &[Vec<usize>],
    boxes: &[Option<[f64; 4]>],
) -> Vec<CuratorLine> {
    let mut out = Vec::with_capacity(lines.len());
    for (line_i, _) in lines.iter().enumerate() {
        let indices = &line_flat[line_i];
        let words: Vec<CuratorWord> = indices
            .iter()
            .map(|index| CuratorWord {
                text: flat[*index].text.to_string(),
                bbox: boxes[*index],
            })
            .collect();
        let text = words
            .iter()
            .map(|word| word.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let word_boxes: Vec<[f64; 4]> = words.iter().filter_map(|word| word.bbox).collect();
        out.push(CuratorLine {
            text,
            bbox: union_boxes(&word_boxes),
            words,
        });
    }
    out
}

pub(super) fn map_lines(
    lines: &[CuratorSaveLine],
    base: &[Vec<Option<[f64; 4]>>],
    ignore_sources: bool,
) -> Result<Vec<CuratorLine>, CuratorError> {
    let collected = collect_words(lines, base, ignore_sources)?;
    let mut boxes = assign_group_boxes(&collected, base);
    for indices in &collected.line_flat {
        assign_line_new_words(&collected.flat, indices, &mut boxes);
    }
    Ok(build_lines(
        lines,
        &collected.flat,
        &collected.line_flat,
        &boxes,
    ))
}

fn clamp5(value: f64) -> f64 {
    let clamped = value.clamp(0.0, 1.0);
    (clamped * 100_000.0).round() / 100_000.0
}

fn union_boxes(boxes: &[[f64; 4]]) -> Option<[f64; 4]> {
    if boxes.is_empty() {
        return None;
    }
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for [x, y, w, h] in boxes {
        min_x = min_x.min(*x);
        min_y = min_y.min(*y);
        max_x = max_x.max(*x + *w);
        max_y = max_y.max(*y + *h);
    }
    let x = clamp5(min_x);
    let y = clamp5(min_y);
    Some([x, y, clamp5(max_x.min(1.0) - x), clamp5(max_y.min(1.0) - y)])
}

fn split_box(source: [f64; 4], lens: &[usize], index: usize) -> [f64; 4] {
    let [x, y, w, h] = source;
    let left = clamp5(x);
    let right = clamp5(x + w);
    let y = clamp5(y);
    let h = clamp5(h);
    let total: usize = lens.iter().sum();
    if total == 0 || index >= lens.len() {
        return [left, y, 0.0, h];
    }
    let before: usize = lens[..index].iter().sum();
    let current = lens[index];
    let start = if index == 0 {
        left
    } else {
        clamp5(left + (right - left) * before as f64 / total as f64)
    };
    let end = if index + 1 == lens.len() {
        right
    } else {
        clamp5(left + (right - left) * (before + current) as f64 / total as f64)
    };
    [start, y, clamp5(end - start), h]
}
