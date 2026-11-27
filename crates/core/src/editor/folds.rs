use std::collections::BTreeSet;
use std::ops::Range;

use tree_sitter::InputEdit;

use crate::syntax::FoldRange;

#[derive(Clone, Debug, Default)]
pub(crate) struct Folds {
    ranges: Vec<FoldRange>,
    folded: BTreeSet<usize>,
    waiting: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Anchor {
    Start,
    End,
}

fn ordered(edits: &[InputEdit], up: bool) -> bool {
    let pt = |p: tree_sitter::Point| (p.row, p.column);
    edits.windows(2).all(|w| {
        if up {
            pt(w[1].start_position) >= pt(w[0].new_end_position)
        } else {
            pt(w[1].old_end_position) <= pt(w[0].start_position)
        }
    })
}

fn moved(row: usize, d: i64) -> usize {
    let r = i64::try_from(row).unwrap_or(i64::MAX).saturating_add(d);
    usize::try_from(r).unwrap_or(0)
}

pub(crate) fn map_rows(
    rows: &[usize],
    edits: &[InputEdit],
    anchor: Anchor,
) -> Option<(Vec<Option<usize>>, usize)> {
    let up = ordered(edits, true);
    if !up && !ordered(edits, false) {
        return None;
    }
    let col = match anchor {
        Anchor::Start => 0,
        Anchor::End => usize::MAX,
    };
    let batch: Vec<&InputEdit> = if up {
        edits.iter().collect()
    } else {
        edits.iter().rev().collect()
    };
    let mut out = Vec::with_capacity(rows.len());
    let (mut i, mut d, mut steps) = (0, 0_i64, 0);
    for e in batch {
        steps += 1;
        let (lift, here) = if up { (0, d) } else { (d, 0) };
        let key = |row: usize| moved(row, here);
        let start = (e.start_position.row, e.start_position.column);
        let old = (e.old_end_position.row, e.old_end_position.column);
        while let Some(&r) = rows.get(i) {
            let p = (key(r), col);
            if p >= old {
                break;
            }
            steps += 1;
            out.push(if p < start {
                Some(moved(key(r), lift))
            } else {
                match anchor {
                    Anchor::Start => (key(r) == start.0).then(|| moved(start.0, lift)),
                    Anchor::End => Some(moved(e.new_end_position.row, lift)),
                }
            });
            i += 1;
        }
        let rows_new = i64::try_from(e.new_end_position.row).unwrap_or(0);
        let rows_old = i64::try_from(e.old_end_position.row).unwrap_or(0);
        d += rows_new - rows_old;
    }
    for &r in &rows[i.min(rows.len())..] {
        steps += 1;
        out.push(Some(moved(r, d)));
    }
    Some((out, steps))
}

impl Folds {
    pub(crate) fn ranges(&self) -> &[FoldRange] {
        &self.ranges
    }

    pub(crate) fn range_at(&self, line: usize) -> Option<FoldRange> {
        let i = self.ranges.partition_point(|r| r.start_line < line);
        self.ranges.get(i).filter(|r| r.start_line == line).copied()
    }

    pub(crate) fn folded_at(&self, line: usize) -> Option<FoldRange> {
        self.folded
            .contains(&line)
            .then(|| self.range_at(line))
            .flatten()
    }

    pub(crate) fn any(&self) -> bool {
        !self.folded.is_empty()
    }

    pub(crate) fn hidden(&self) -> Vec<Range<usize>> {
        let mut out: Vec<Range<usize>> = Vec::new();
        for r in self.folded.iter().filter_map(|l| self.range_at(*l)) {
            let h = r.start_line + 1..r.end_line + 1;
            match out.last_mut() {
                Some(last) if h.start <= last.end => last.end = last.end.max(h.end),
                _ => out.push(h),
            }
        }
        out
    }

    pub(crate) fn visible_line(&self, line: usize) -> usize {
        let hidden = self.hidden();
        let i = hidden.partition_point(|h| h.end <= line);
        match hidden.get(i) {
            Some(h) if h.start <= line => h.start - 1,
            _ => line,
        }
    }

    pub(crate) fn visible_rows(&self, top: usize, n: usize, total: usize) -> Vec<usize> {
        let hidden = self.hidden();
        let mut line = self.visible_line(top.min(total.saturating_sub(1)));
        let mut i = hidden.partition_point(|h| h.end <= line);
        let mut out = Vec::with_capacity(n.min(total));
        while out.len() < n && line < total {
            if let Some(h) = hidden.get(i).filter(|h| h.contains(&line)) {
                line = h.end;
                i += 1;
                continue;
            }
            out.push(line);
            line += 1;
        }
        out
    }

    pub(crate) fn step(&self, line: usize, delta: i64, total: usize) -> usize {
        let last = total.saturating_sub(1);
        let mut at = self.visible_line(line.min(last));
        let hidden = self.hidden();
        for _ in 0..delta.unsigned_abs() {
            let next = if delta > 0 {
                let n = at + 1;
                let i = hidden.partition_point(|h| h.end <= n);
                match hidden.get(i) {
                    Some(h) if h.start <= n => h.end,
                    _ => n,
                }
            } else {
                match at.checked_sub(1) {
                    Some(p) => {
                        let i = hidden.partition_point(|h| h.end <= p);
                        match hidden.get(i) {
                            Some(h) if h.start <= p => h.start - 1,
                            _ => p,
                        }
                    }
                    None => break,
                }
            };
            if next > last {
                break;
            }
            at = next;
        }
        at
    }

    pub(crate) fn rows_between(&self, a: usize, b: usize) -> usize {
        if b <= a {
            return 0;
        }
        let hidden: usize = self
            .hidden()
            .iter()
            .map(|h| h.end.min(b).saturating_sub(h.start.max(a)))
            .sum();
        b - a - hidden
    }

    pub(crate) fn fold(&mut self, line: usize) -> Option<usize> {
        let end = self.ranges.partition_point(|r| r.start_line <= line);
        let header = self.ranges[..end]
            .iter()
            .rev()
            .map(|r| r.start_line)
            .filter(|s| !self.folded.contains(s))
            .find(|s| self.range_at(*s).is_some_and(|r| r.end_line >= line))?;
        self.folded.insert(header);
        Some(header)
    }

    pub(crate) fn unfold(&mut self, line: usize) -> bool {
        let header = self.folded.remove(&line);
        self.reveal(line) || header
    }

    pub(crate) fn reveal(&mut self, line: usize) -> bool {
        let hiding: Vec<usize> = self
            .folded
            .range(..line)
            .copied()
            .filter(|s| self.range_at(*s).is_some_and(|r| r.end_line >= line))
            .collect();
        for s in &hiding {
            self.folded.remove(s);
        }
        !hiding.is_empty()
    }

    pub(crate) fn fold_all(&mut self) -> bool {
        let before = self.folded.len();
        self.folded.extend(self.ranges.iter().map(|r| r.start_line));
        self.folded.len() != before
    }

    pub(crate) fn unfold_all(&mut self) -> bool {
        let any = self.any();
        self.folded.clear();
        any
    }

    fn map_ranges(&mut self, edits: &[InputEdit]) -> usize {
        let starts: Vec<usize> = self.ranges.iter().map(|r| r.start_line).collect();
        let mut ends: Vec<(usize, usize)> = self
            .ranges
            .iter()
            .enumerate()
            .map(|(i, r)| (r.end_line, i))
            .collect();
        ends.sort_unstable();
        let end_rows: Vec<usize> = ends.iter().map(|(e, _)| *e).collect();
        let mapped =
            map_rows(&starts, edits, Anchor::Start).zip(map_rows(&end_rows, edits, Anchor::End));
        let Some(((new_starts, a), (new_ends, b))) = mapped else {
            return edits
                .iter()
                .map(|e| self.map_ranges(std::slice::from_ref(e)))
                .sum();
        };
        let mut end_of = vec![None; self.ranges.len()];
        for ((_, i), e) in ends.iter().zip(new_ends) {
            end_of[*i] = e;
        }
        self.ranges = self
            .ranges
            .iter()
            .zip(new_starts.into_iter().zip(end_of))
            .filter_map(|(r, (s, e))| {
                let (start_line, end_line) = (s?, e?);
                (end_line > start_line).then_some(FoldRange {
                    start_line,
                    end_line,
                    ..*r
                })
            })
            .collect();
        a + b
    }

    pub(crate) fn shift(&mut self, edits: &[InputEdit], keep_ranges: bool) -> usize {
        let flat = |e: &InputEdit| {
            e.start_position.row == e.old_end_position.row
                && e.old_end_position.row == e.new_end_position.row
        };
        if keep_ranges && edits.iter().all(flat) {
            return 0;
        }
        let headers: Vec<usize> = self.folded.iter().copied().collect();
        let mut steps = 0;
        self.folded = match map_rows(&headers, edits, Anchor::Start) {
            Some((rows, n)) => {
                steps += n;
                rows.into_iter().flatten().collect()
            }
            None => BTreeSet::new(),
        };
        if keep_ranges {
            steps += self.map_ranges(edits);
            if !self.waiting {
                self.drop_orphans();
            }
        } else {
            self.ranges.clear();
            self.waiting = true;
        }
        steps
    }

    fn drop_orphans(&mut self) {
        let gone: Vec<usize> = self
            .folded
            .iter()
            .copied()
            .filter(|l| self.range_at(*l).is_none())
            .collect();
        for l in gone {
            self.folded.remove(&l);
        }
    }

    pub(crate) fn set_ranges(&mut self, ranges: Vec<FoldRange>, later: &[InputEdit]) {
        self.ranges = ranges;
        self.waiting = false;
        self.map_ranges(later);
        self.drop_orphans();
    }
}

#[cfg(test)]
mod tests;
