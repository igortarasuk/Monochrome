use std::ops::Range;

use imara_diff::{Algorithm, Diff, InternedInput};
use ropey::Rope;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HunkKind {
    Added,
    Modified,
    Deleted,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    pub kind: HunkKind,
    pub lines: Range<usize>,
}

pub(crate) fn hunks(base: &str, text: &Rope) -> Vec<Hunk> {
    let current = text.to_string();
    let input = InternedInput::new(base, current.as_str());
    let mut diff = Diff::compute(Algorithm::Histogram, &input);
    diff.postprocess_lines(&input);
    diff.hunks()
        .map(|h| {
            let lines = h.after.start as usize..h.after.end as usize;
            let kind = if h.is_pure_insertion() {
                HunkKind::Added
            } else if h.is_pure_removal() {
                HunkKind::Deleted
            } else {
                HunkKind::Modified
            };
            Hunk { kind, lines }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use HunkKind::*;

    fn h(kind: HunkKind, lines: Range<usize>) -> Hunk {
        Hunk { kind, lines }
    }

    #[test]
    fn hunks_against_head_table() {
        let base = "a\nb\nc\nd\n";
        let cases: &[(&str, &str, Vec<Hunk>)] = &[
            ("unchanged", base, vec![]),
            (
                "added in the middle",
                "a\nb\nx\nc\nd\n",
                vec![h(Added, 2..3)],
            ),
            (
                "added at the end",
                "a\nb\nc\nd\ne\nf\n",
                vec![h(Added, 4..6)],
            ),
            ("modified", "a\nB\nc\nd\n", vec![h(Modified, 1..2)]),
            ("deleted", "a\nd\n", vec![h(Deleted, 1..1)]),
            ("deleted at the top", "c\nd\n", vec![h(Deleted, 0..0)]),
            (
                "two hunks",
                "a\nX\nc\nd\nz\n",
                vec![h(Modified, 1..2), h(Added, 4..5)],
            ),
            ("emptied", "", vec![h(Deleted, 0..0)]),
            (
                "last newline removed",
                "a\nb\nc\nd",
                vec![h(Modified, 3..4)],
            ),
        ];
        for (name, text, want) in cases {
            assert_eq!(hunks(base, &Rope::from_str(text)), *want, "{name}");
        }
        assert_eq!(hunks("", &Rope::from_str("x\ny\n")), vec![h(Added, 0..2)]);
    }
}
