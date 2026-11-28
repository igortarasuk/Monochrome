use std::collections::HashMap;
use std::ops::Range;

use super::{DiffDoc, Mode, Row};

const MAX_LINES: usize = 10_000;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct DiffHits {
    pub seq: u64,
    pub query: String,
    pub rows: [Vec<usize>; 2],
    pub marks: HashMap<usize, Vec<Range<usize>>>,
}

pub(crate) fn matches(text: &str, query: &str) -> Vec<Range<usize>> {
    if query.is_empty() {
        return Vec::new();
    }
    let (hay, needle) = (text.to_lowercase(), query.to_lowercase());
    let (hay, needle) = if hay.len() == text.len() && needle.len() == query.len() {
        (hay, needle)
    } else {
        (text.to_owned(), query.to_owned())
    };
    hay.match_indices(&needle)
        .map(|(i, m)| i..i + m.len())
        .collect()
}

fn row_lines(row: &Row) -> [Option<usize>; 2] {
    match row {
        Row::Pair { left, right } => [left.map(|c| c.line), right.map(|c| c.line)],
        Row::Line { line, .. } => [Some(*line), None],
        _ => [None, None],
    }
}

pub(crate) fn search(doc: &DiffDoc, query: &str, seq: u64) -> DiffHits {
    let mut marks = HashMap::new();
    for (ix, line) in doc.lines.iter().enumerate() {
        let found = matches(&line.text, query);
        if !found.is_empty() {
            marks.insert(ix, super::offsets::to_chars(&line.text, &found));
            if marks.len() == MAX_LINES {
                break;
            }
        }
    }
    let rows = [Mode::Mirror, Mode::Stacked].map(|mode| {
        doc.rows(mode)
            .iter()
            .enumerate()
            .filter(|(_, r)| row_lines(r).iter().flatten().any(|l| marks.contains_key(l)))
            .map(|(ix, _)| ix)
            .collect()
    });
    DiffHits {
        seq,
        query: query.to_owned(),
        rows,
        marks,
    }
}
