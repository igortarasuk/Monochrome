use std::cell::OnceCell;

use mono_core::domain::{CommentPart, CommentSide, ReviewComment, ReviewCommentId};
use mono_core::redact::Redacted;
use mono_git::parse::diff::{Hunk, LineKind};

use super::super::diff::{DiffDoc, Mode, Row};

pub(crate) const NO_ROW: usize = usize::MAX;

pub(crate) const DRAFT_ID: ReviewCommentId = ReviewCommentId(0);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    Row([usize; 2]),
    Outdated { file: Option<usize> },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Placed {
    pub id: ReviewCommentId,
    pub at: Place,
    pub line: u32,
    pub hunk: String,
}

impl Placed {
    pub(crate) fn moved(&self, c: &ReviewComment) -> bool {
        let outdated = matches!(self.at, Place::Outdated { .. });
        self.line != c.line || self.hunk != c.hunk || outdated != c.outdated
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CommentCard {
    pub comment: ReviewComment,
    pub at: Place,
    pub age: String,
}

impl CommentCard {
    pub(crate) fn new(mut c: ReviewComment, p: &Placed, age: String) -> Self {
        c.line = p.line;
        c.hunk.clone_from(&p.hunk);
        c.outdated = matches!(p.at, Place::Outdated { .. });
        Self {
            comment: c,
            at: p.at,
            age,
        }
    }
}

pub(crate) fn hunk_text(h: &Hunk) -> String {
    let head = format!(
        "@@ -{},{} +{},{} @@",
        h.old_start, h.old_lines, h.new_start, h.new_lines
    );
    if h.section.is_empty() {
        head
    } else {
        format!("{head} {}", h.section)
    }
}

fn section_of(text: &str) -> &str {
    let rest = text.strip_prefix("@@").unwrap_or(text);
    rest.find("@@").map_or("", |i| rest[i + 2..].trim())
}

pub(crate) fn line_rows(doc: &DiffDoc) -> [Vec<usize>; 2] {
    let n = doc.lines.len();
    let mut out = [vec![NO_ROW; n], vec![NO_ROW; n]];
    for mode in [Mode::Mirror, Mode::Stacked] {
        let rows = &mut out[mode.ix()];
        for (r, row) in doc.rows(mode).iter().enumerate() {
            let cells = match row {
                Row::Pair { left, right } => [left.map(|c| c.line), right.map(|c| c.line)],
                Row::Line { line, .. } => [Some(*line), None],
                _ => [None, None],
            };
            for ix in cells.into_iter().flatten() {
                if let Some(slot) = rows.get_mut(ix) {
                    *slot = r;
                }
            }
        }
    }
    out
}

#[derive(Clone, Copy, Debug)]
struct SideLine {
    hunk: usize,
    no: u32,
    ix: usize,
}

fn side_lines(doc: &DiffDoc, fi: usize, side: CommentSide, start: usize) -> Vec<SideLine> {
    let mut out = Vec::new();
    let mut ix = start;
    for (hi, h) in doc.files[fi].hunks.iter().enumerate() {
        let (mut old, mut new) = (h.old_start, h.new_start);
        for l in &h.lines {
            let (on_old, on_new) = match l.kind {
                LineKind::Context => (true, true),
                LineKind::Removed => (true, false),
                LineKind::Added => (false, true),
            };
            let no = match side {
                CommentSide::Old if on_old => Some(old),
                CommentSide::New if on_new => Some(new),
                _ => None,
            };
            if let Some(no) = no {
                out.push(SideLine { hunk: hi, no, ix });
            }
            old += u32::from(on_old);
            new += u32::from(on_new);
            ix += 1;
        }
    }
    out
}

/// The text of a diff line or hunk head as the store keeps it: masked for the precise surface, so
/// an ordinary line is unchanged and only a line that holds a secret differs. Every comparison of
/// a stored copy with the live diff goes through here.
fn masked(text: &str) -> String {
    Redacted::precise(text).into_string()
}

/// The live diff lines, each masked at most once and only when a comparison reaches it.
struct Live<'d> {
    doc: &'d DiffDoc,
    lines: Vec<OnceCell<String>>,
}

impl<'d> Live<'d> {
    fn new(doc: &'d DiffDoc) -> Self {
        Self {
            doc,
            lines: vec![OnceCell::new(); doc.lines.len()],
        }
    }

    fn text(&self, ix: usize) -> Option<&str> {
        let line = self.doc.lines.get(ix)?;
        let cell = self.lines.get(ix)?;
        Some(cell.get_or_init(|| masked(&line.text)).as_str())
    }
}

/// What a comment looks for, masked like the live side.
struct Wanted {
    anchor: String,
    before: Option<String>,
    after: Option<String>,
    section: String,
}

impl Wanted {
    fn of(c: &ReviewComment) -> Self {
        Self {
            anchor: masked(&c.anchor),
            before: c.anchor_before.as_deref().map(masked),
            after: c.anchor_after.as_deref().map(masked),
            section: section_of(&masked(&c.hunk)).to_owned(),
        }
    }

    fn in_context(&self, before: Option<&str>, after: Option<&str>) -> bool {
        let same = |want: &Option<String>, got: Option<&str>| {
            want.as_deref().is_some_and(|w| Some(w) == got)
        };
        let bare = self.before.is_none() && self.after.is_none();
        bare || same(&self.before, before) || same(&self.after, after)
    }
}

fn beside<'d>(live: &'d Live, lines: &[SideLine], i: usize, step: isize) -> Option<&'d str> {
    let j = i.checked_add_signed(step)?;
    let n = lines.get(j).filter(|n| n.hunk == lines[i].hunk)?;
    live.text(n.ix)
}

fn nearest(
    shown: &Live,
    lines: &[SideLine],
    want: &Wanted,
    (line, keep): (u32, impl Fn(&SideLine) -> bool),
) -> Option<SideLine> {
    let text = |s: &SideLine| shown.text(s.ix) == Some(want.anchor.as_str());
    let around =
        |i: usize| want.in_context(beside(shown, lines, i, -1), beside(shown, lines, i, 1));
    lines
        .iter()
        .enumerate()
        .filter(|(i, s)| keep(s) && text(s) && around(*i))
        .map(|(_, s)| *s)
        .min_by_key(|s| (s.no.abs_diff(line), s.no))
}

pub(super) fn neighbours(
    doc: &DiffDoc,
    rows: &[Vec<usize>; 2],
    side: CommentSide,
    ix: usize,
) -> (Option<String>, Option<String>) {
    let all = doc.rows(Mode::Stacked);
    let Some(&r) = rows[Mode::Stacked.ix()].get(ix).filter(|r| **r < all.len()) else {
        return (None, None);
    };
    let text = |rows: &mut dyn Iterator<Item = &Row>| -> Option<String> {
        for row in rows {
            let on = match (row, side) {
                (Row::Line { old, line, .. }, CommentSide::Old) => old.map(|_| *line),
                (Row::Line { new, line, .. }, CommentSide::New) => new.map(|_| *line),
                _ => return None,
            };
            if let Some(i) = on {
                return doc.lines.get(i).map(|l| l.text.clone());
            }
        }
        None
    };
    (
        text(&mut all[..r].iter().rev()),
        text(&mut all[r + 1..].iter()),
    )
}

fn place_one(
    live: &Live,
    parts: &[CommentPart],
    (starts, rows): (&[usize], &[Vec<usize>; 2]),
    c: &ReviewComment,
) -> Placed {
    let doc = live.doc;
    let outdated = |file| Placed {
        id: c.id,
        at: Place::Outdated { file },
        line: c.line,
        hunk: c.hunk.clone(),
    };
    let same = |i: &usize| doc.files[*i].path() == c.path && parts.get(*i) == Some(&c.part);
    let Some(fi) = (0..doc.files.len()).find(same) else {
        return outdated(None);
    };
    let lines = side_lines(doc, fi, c.side, starts[fi]);
    let heads: Vec<String> = doc.files[fi]
        .hunks
        .iter()
        .map(|h| masked(&hunk_text(h)))
        .collect();
    let want = Wanted::of(c);
    let found = nearest(live, &lines, &want, (c.line, |s| s.no == c.line))
        .or_else(|| {
            nearest(
                live,
                &lines,
                &want,
                (c.line, |s| section_of(&heads[s.hunk]) == want.section),
            )
        })
        .or_else(|| nearest(live, &lines, &want, (c.line, |_| true)));
    let Some(s) = found else {
        return outdated(Some(fi));
    };
    let row = |m: Mode| rows[m.ix()].get(s.ix).copied().unwrap_or(NO_ROW);
    Placed {
        id: c.id,
        at: Place::Row([row(Mode::Mirror), row(Mode::Stacked)]),
        line: s.no,
        hunk: heads[s.hunk].clone(),
    }
}

pub(crate) fn place(
    comments: &[ReviewComment],
    doc: &DiffDoc,
    parts: &[CommentPart],
) -> Vec<Placed> {
    let rows = line_rows(doc);
    let mut starts = Vec::with_capacity(doc.files.len());
    let mut at = 0;
    for f in &doc.files {
        starts.push(at);
        at += f.hunks.iter().map(|h| h.lines.len()).sum::<usize>();
    }
    let live = Live::new(doc);
    comments
        .iter()
        .map(|c| place_one(&live, parts, (&starts, &rows), c))
        .collect()
}

#[cfg(test)]
mod tests;
