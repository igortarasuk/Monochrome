use imara_diff::{Algorithm, Diff, InternedInput};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    Same,
    Removed,
    Added,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: LineKind,
    pub text: String,
}

fn line(kind: LineKind, raw: &str) -> DiffLine {
    let text = raw.strip_suffix('\n').unwrap_or(raw);
    DiffLine {
        kind,
        text: text.strip_suffix('\r').unwrap_or(text).to_owned(),
    }
}

pub fn line_diff(old: &str, new: &str) -> Vec<DiffLine> {
    let before: Vec<&str> = old.split_inclusive('\n').collect();
    let after: Vec<&str> = new.split_inclusive('\n').collect();
    let input = InternedInput::new(old, new);
    let mut diff = Diff::compute(Algorithm::Histogram, &input);
    diff.postprocess_lines(&input);
    let mut out = Vec::with_capacity(before.len().max(after.len()));
    let mut at = 0;
    for h in diff.hunks() {
        let (b, a) = (h.before.start as usize..h.before.end as usize, h.after);
        out.extend(before[at..b.start].iter().map(|s| line(LineKind::Same, s)));
        out.extend(before[b.clone()].iter().map(|s| line(LineKind::Removed, s)));
        let added = a.start as usize..a.end as usize;
        out.extend(after[added].iter().map(|s| line(LineKind::Added, s)));
        at = b.end;
    }
    out.extend(before[at..].iter().map(|s| line(LineKind::Same, s)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use LineKind::*;

    fn kinds(d: &[DiffLine]) -> Vec<(LineKind, &str)> {
        d.iter().map(|l| (l.kind, l.text.as_str())).collect()
    }

    #[test]
    fn a_changed_line_is_removed_then_added_between_same_lines() {
        let d = line_diff("a\nb\nc\n", "a\nB\nc\nd\n");
        assert_eq!(
            kinds(&d),
            [
                (Same, "a"),
                (Removed, "b"),
                (Added, "B"),
                (Same, "c"),
                (Added, "d")
            ]
        );
    }

    #[test]
    fn empty_sides_and_crlf_lines() {
        assert!(line_diff("", "").is_empty());
        assert_eq!(kinds(&line_diff("", "x")), [(Added, "x")]);
        assert_eq!(
            kinds(&line_diff("x\r\ny", "")),
            [(Removed, "x"), (Removed, "y")]
        );
    }
}
