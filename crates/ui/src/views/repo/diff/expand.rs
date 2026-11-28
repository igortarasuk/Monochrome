use mono_git::parse::diff::{FileDiff, Hunk, Line, LineKind};
use mono_git::read::CONTEXT;

pub(crate) const MORE: u32 = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Side {
    Top,
    Bottom,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Text {
    pub lines: Vec<Vec<u8>>,
    pub no_newline: bool,
}

impl Text {
    pub(crate) fn of(bytes: &[u8]) -> Self {
        if bytes.is_empty() {
            return Self::default();
        }
        let no_newline = !bytes.ends_with(b"\n");
        let body = bytes.strip_suffix(b"\n").unwrap_or(bytes);
        Self {
            lines: body.split(|b| *b == b'\n').map(<[u8]>::to_vec).collect(),
            no_newline,
        }
    }

    pub(crate) fn count(&self) -> u32 {
        u32::try_from(self.lines.len()).unwrap_or(u32::MAX)
    }
}

fn first(start: u32, lines: u32) -> u32 {
    if lines == 0 { start + 1 } else { start }
}

pub(super) fn new_end(h: &Hunk) -> u32 {
    first(h.new_start, h.new_lines) + h.new_lines
}

pub(super) fn new_first(h: &Hunk) -> u32 {
    first(h.new_start, h.new_lines)
}

pub(super) fn gap_before(f: &FileDiff, ix: usize) -> u32 {
    let Some(h) = f.hunks.get(ix) else {
        return 0;
    };
    let from = match ix.checked_sub(1) {
        Some(p) => new_end(&f.hunks[p]),
        None => 1,
    };
    new_first(h).saturating_sub(from)
}

pub(super) fn known_end(f: &FileDiff) -> Option<u32> {
    let h = f.hunks.last()?;
    let new_side = |l: &&Line| l.kind != LineKind::Removed;
    let trailing = h
        .lines
        .iter()
        .rev()
        .take_while(|l| l.kind == LineKind::Context)
        .count();
    let eof = h.lines.iter().filter(new_side).any(|l| l.no_newline) || trailing < CONTEXT;
    eof.then(|| new_end(h) - 1)
}

fn context(text: &Text, lo: u32, hi: u32) -> Vec<Line> {
    let n = text.count();
    (lo..hi)
        .filter_map(|no| {
            let raw = text.lines.get(usize::try_from(no).ok()?.checked_sub(1)?)?;
            Some(Line {
                kind: LineKind::Context,
                raw: raw.clone(),
                no_newline: no == n && text.no_newline,
            })
        })
        .collect()
}

fn merge(hunks: &mut Vec<Hunk>, ix: usize) {
    let b = hunks.remove(ix + 1);
    let a = &mut hunks[ix];
    let (old_a, new_a) = (first(a.old_start, a.old_lines), new_first(a));
    let old_b_end = first(b.old_start, b.old_lines) + b.old_lines;
    a.old_start = old_a;
    a.new_start = new_a;
    a.old_lines = old_b_end - old_a;
    a.new_lines = new_end(&b) - new_a;
    a.lines.extend(b.lines);
}

pub(super) fn splice(f: &FileDiff, ix: usize, side: Side, text: &Text, n: u32) -> Option<FileDiff> {
    let h = f.hunks.get(ix)?;
    let mut out = f.clone();
    let limit = text.count() + 1;
    match side {
        Side::Top => {
            let hi = new_first(h).min(limit);
            let floor = ix.checked_sub(1).map_or(1, |p| new_end(&f.hunks[p]));
            let lo = hi.saturating_sub(n).max(floor);
            let lines = context(text, lo, hi);
            let k = u32::try_from(lines.len()).ok()?;
            if k == 0 {
                return Some(out);
            }
            let h = &mut out.hunks[ix];
            h.old_start = first(h.old_start, h.old_lines) - k;
            h.new_start = new_first(h) - k;
            h.old_lines += k;
            h.new_lines += k;
            h.lines.splice(0..0, lines);
            if ix > 0 && lo == floor {
                merge(&mut out.hunks, ix - 1);
            }
        }
        Side::Bottom => {
            let lo = new_end(h);
            let cap = f.hunks.get(ix + 1).map_or(limit, new_first).min(limit);
            let hi = lo.saturating_add(n).min(cap);
            let lines = context(text, lo, hi.max(lo));
            let k = u32::try_from(lines.len()).ok()?;
            if k == 0 {
                return Some(out);
            }
            let h = &mut out.hunks[ix];
            h.old_start = first(h.old_start, h.old_lines);
            h.new_start = new_first(h);
            h.old_lines += k;
            h.new_lines += k;
            h.lines.extend(lines);
            if ix + 1 < out.hunks.len() && hi == cap {
                merge(&mut out.hunks, ix);
            }
        }
    }
    Some(out)
}
