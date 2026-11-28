mod expand;
mod find;
mod offsets;
mod words;

use std::collections::BTreeSet;
use std::ops::Range;

use mono_core::settings::DiffLayout;
use mono_core::syntax::{self, Lang};
use mono_git::limit::TooLarge;
use mono_git::parse::diff::{Content, FileDiff, FileStatus, LineKind};
use mono_git::parse::log::Commit;
use mono_git::read::CommitHeader;

use super::model::Section;
use crate::highlight::Span;

pub(crate) use expand::{MORE, Side, Text};
pub(crate) use find::{DiffHits, search};
pub(crate) use offsets::Prefix;
pub(crate) use words::word_runs;

const MAX_LINE: usize = 2_000;
#[allow(clippy::cast_lossless, reason = "u16 to usize in a const")]
pub(crate) const LONG_LINE: usize = mono_core::settings::DIFF_LONG_LINE_DEFAULT as usize;
const MAX_HIGHLIGHT: usize = 2 * 1024 * 1024;
const TAB: &str = "    ";

#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub(crate) enum DiffKey {
    Path { section: Section, path: String },
    Commit(String),
    CommitFile { id: String, path: String },
    Session(mono_core::domain::SessionId),
    Changes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HunkOp {
    None,
    Stage,
    Unstage,
}

impl HunkOp {
    pub(crate) fn for_section(section: Section) -> Self {
        match section {
            Section::Unstaged => HunkOp::Stage,
            Section::Staged => HunkOp::Unstage,
            Section::Untracked | Section::Conflicted => HunkOp::None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct HLine {
    pub text: String,
    pub spans: Vec<Span>,
    pub no_newline: bool,
    pub word: Vec<Range<usize>>,
    pub paired: bool,
    pub cut: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Mode {
    #[default]
    Mirror,
    Stacked,
}

impl Mode {
    pub(crate) fn of(layout: DiffLayout) -> Self {
        match layout {
            DiffLayout::Mirror => Mode::Mirror,
            DiffLayout::Stacked => Mode::Stacked,
        }
    }

    #[must_use]
    pub(crate) fn other(self) -> Self {
        match self {
            Mode::Mirror => Mode::Stacked,
            Mode::Stacked => Mode::Mirror,
        }
    }

    pub(crate) const fn ix(self) -> usize {
        match self {
            Mode::Mirror => 0,
            Mode::Stacked => 1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Cell {
    pub kind: LineKind,
    pub no: u32,
    pub line: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Row {
    Author,
    Subject,
    Body(usize),
    Note(String),
    FileHeader {
        file: usize,
        added: u32,
        removed: u32,
    },
    ExcerptEdge {
        file: usize,
        hunk: usize,
        side: Side,
        more: u32,
    },
    Rule,
    HunkHead {
        file: usize,
        hunk: usize,
    },
    Pair {
        left: Option<Cell>,
        right: Option<Cell>,
    },
    Line {
        kind: LineKind,
        old: Option<u32>,
        new: Option<u32>,
        line: usize,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct CommitCard {
    pub id: String,
    pub author: String,
    pub date: String,
    pub email: String,
    pub subject: String,
    pub body: Vec<String>,
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

pub(crate) fn commit_date(t: time::OffsetDateTime) -> String {
    let month = MONTHS[usize::from(u8::from(t.month())) - 1];
    format!(
        "{} {month} {} {:02}:{:02}",
        t.day(),
        t.year(),
        t.hour(),
        t.minute()
    )
}

impl CommitCard {
    pub(crate) fn new(c: &Commit, header: Option<CommitHeader>) -> Self {
        let header = header.unwrap_or_default();
        Self {
            id: c.id.clone(),
            author: c.author.clone(),
            date: commit_date(c.time),
            email: header.email,
            subject: c.subject.clone(),
            body: header.body,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct RowAt {
    file: Option<usize>,
    hunk: Option<(usize, usize)>,
    first: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct DiffDoc {
    pub key: DiffKey,
    pub card: Option<CommitCard>,
    pub files: Vec<FileDiff>,
    #[cfg(test)]
    pub stats: Vec<(u32, u32)>,
    pub totals: (u32, u32),
    pub ends: Vec<Option<u32>>,
    pub lines: Vec<HLine>,
    pub hunk_op: HunkOp,
    pub file_ops: Vec<HunkOp>,
    pub revision: u64,
    rows: [Vec<Row>; 2],
    at: [Vec<RowAt>; 2],
    headers: [Vec<usize>; 2],
    cap: usize,
    wide: [Vec<Wide>; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Wide {
    len: usize,
    row: usize,
    sides: [(usize, usize); 2],
}

pub(crate) const EOL: &str = "  ⏎ no newline at end of file";

pub(crate) fn marker(n: usize) -> String {
    format!("… +{n} chars")
}

pub(crate) fn tail(l: &HLine) -> Option<String> {
    if l.cut > 0 {
        Some(format!("  {}", marker(l.cut)))
    } else if l.no_newline {
        Some(EOL.to_owned())
    } else {
        None
    }
}

pub(crate) fn parts(chars: usize, tail: usize, cols: usize) -> usize {
    let cols = cols.max(1);
    let base = chars.div_ceil(cols).max(1);
    let last = chars - (base - 1) * cols;
    if tail > 0 && last + tail > cols {
        base + 1
    } else {
        base
    }
}

fn sized(lines: &[HLine], ix: usize) -> (usize, usize) {
    let l = &lines[ix];
    let tail = tail(l).map_or(0, |t| t.chars().count());
    (l.text.chars().count(), tail)
}

fn wide_rows(rows: &[Row], lines: &[HLine]) -> Vec<Wide> {
    let mut out: Vec<Wide> = rows
        .iter()
        .enumerate()
        .filter_map(|(row, r)| {
            let side = |c: &Option<Cell>| c.map_or((0, 0), |c| sized(lines, c.line));
            let sides = match r {
                Row::Pair { left, right } => [side(left), side(right)],
                Row::Line { line, .. } => [sized(lines, *line), (0, 0)],
                _ => return None,
            };
            let len = sides.iter().map(|(a, b)| a + b).max().unwrap_or(0);
            Some(Wide { len, row, sides })
        })
        .collect();
    out.sort_unstable_by(|a, b| b.len.cmp(&a.len).then(a.row.cmp(&b.row)));
    out
}

impl DiffDoc {
    pub(crate) fn op_of(&self, file: usize) -> HunkOp {
        self.file_ops.get(file).copied().unwrap_or(self.hunk_op)
    }

    pub(crate) fn offers(&self, op: HunkOp) -> bool {
        let files = self.files.iter().enumerate();
        files
            .filter(|(_, f)| !f.hunks.is_empty())
            .any(|(i, _)| self.op_of(i) == op)
    }

    pub(crate) fn rows(&self, mode: Mode) -> &[Row] {
        &self.rows[mode.ix()]
    }

    pub(crate) fn len(&self, mode: Mode) -> usize {
        self.rows[mode.ix()].len()
    }

    fn at(&self, mode: Mode, ix: usize) -> Option<RowAt> {
        let at = &self.at[mode.ix()];
        at.get(ix.min(at.len().checked_sub(1)?)).copied()
    }

    pub(crate) fn hunk_at(&self, mode: Mode, ix: usize) -> Option<(usize, usize)> {
        self.at(mode, ix)?.hunk
    }

    pub(crate) fn hunk_starts(&self, mode: Mode, ix: usize) -> Option<(usize, usize)> {
        let at = self.at[mode.ix()].get(ix)?;
        at.hunk.filter(|_| at.first)
    }

    pub(crate) fn file_at(&self, mode: Mode, ix: usize) -> Option<usize> {
        self.at(mode, ix)
            .and_then(|a| a.file)
            .or_else(|| (!self.files.is_empty()).then_some(0))
    }

    pub(crate) fn wraps(&self, mode: Mode, cols: usize, cap: usize) -> Vec<(usize, usize)> {
        let wide = &self.wide[mode.ix()];
        let n = wide.partition_point(|w| w.len > cols);
        let mut out: Vec<(usize, usize)> = wide[..n]
            .iter()
            .map(|w| {
                let k = w.sides.iter().map(|(a, b)| parts(*a, *b, cols)).max();
                (w.row, k.unwrap_or(1).min(cap.max(2)))
            })
            .collect();
        out.sort_unstable();
        out
    }

    pub(crate) fn header_row(&self, mode: Mode, file: usize) -> Option<usize> {
        self.headers[mode.ix()].get(file).copied()
    }

    pub(crate) fn line_at(&self, mode: Mode, ix: usize) -> u32 {
        self.rows(mode)
            .get(ix..)
            .unwrap_or_default()
            .iter()
            .find_map(|r| match r {
                Row::Pair { left, right } => right.or(*left).map(|c| c.no),
                Row::Line { new, old, .. } => new.or(*old),
                Row::ExcerptEdge {
                    file,
                    hunk,
                    side: Side::Top,
                    ..
                } => Some(self.files[*file].hunks[*hunk].new_start),
                _ => None,
            })
            .unwrap_or(1)
            .max(1)
    }

    pub(crate) fn name_and_dir(&self, file: usize) -> (&str, &str) {
        let path = self.files.get(file).map_or("", FileDiff::path);
        match path.rfind('/') {
            Some(i) => (&path[i + 1..], &path[..i]),
            None => (path, ""),
        }
    }

    pub(crate) fn expanded(
        &self,
        file: usize,
        hunk: usize,
        side: Side,
        text: &Text,
    ) -> Option<DiffDoc> {
        let spliced = expand::splice(self.files.get(file)?, hunk, side, text, MORE)?;
        let mut files = self.files.clone();
        files[file] = spliced;
        let mut ends = self.ends.clone();
        ends[file] = Some(text.count());
        let mut doc = build_with(
            Input {
                key: self.key.clone(),
                card: self.card.clone(),
                files,
                hunk_op: self.hunk_op,
                file_ops: self.file_ops.clone(),
                cap: self.cap,
                notice: None,
            },
            &ends,
        );
        doc.revision = self.revision + 1;
        Some(doc)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Entry {
    Row(usize),
    Card(usize),
    Note,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CardAt {
    pub(crate) after: Option<usize>,
    pub(crate) card: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Extra {
    pos: usize,
    key: usize,
    entry: Entry,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Shown {
    runs: Vec<(usize, usize)>,
    starts: Vec<usize>,
    len: usize,
    extras: Vec<Extra>,
}

impl Shown {
    pub(crate) fn new(doc: &DiffDoc, mode: Mode, folded: &BTreeSet<usize>) -> Self {
        let n = doc.len(mode);
        let headers = &doc.headers[mode.ix()];
        let mut runs = Vec::new();
        let mut from = 0;
        for &f in folded {
            let Some(&head) = headers.get(f) else {
                continue;
            };
            let end = headers.get(f + 1).copied().unwrap_or(n);
            runs.push((from, head + 1 - from));
            from = end;
        }
        if from < n || runs.is_empty() {
            runs.push((from, n - from.min(n)));
        }
        let mut starts = Vec::with_capacity(runs.len());
        let mut len = 0;
        for (_, k) in &runs {
            starts.push(len);
            len += k;
        }
        Self {
            runs,
            starts,
            len,
            extras: Vec::new(),
        }
    }

    #[must_use]
    pub(crate) fn with_cards(mut self, cards: &[CardAt]) -> Self {
        let mut inner: Vec<(usize, usize)> = cards
            .iter()
            .filter_map(|c| Some((self.rows_position(c.after?)? + 1, c.card)))
            .collect();
        inner.sort_by_key(|(key, _)| *key);
        let ends: Vec<usize> = cards
            .iter()
            .filter(|c| c.after.is_none())
            .map(|c| c.card)
            .collect();
        let mut extras: Vec<Extra> = inner
            .iter()
            .enumerate()
            .map(|(j, &(key, card))| Extra {
                pos: key + j,
                key,
                entry: Entry::Card(card),
            })
            .collect();
        if !ends.is_empty() {
            let key = self.len;
            let at = self.len + extras.len();
            let note = Extra {
                pos: at,
                key,
                entry: Entry::Note,
            };
            extras.push(note);
            for (j, card) in ends.into_iter().enumerate() {
                let entry = Entry::Card(card);
                extras.push(Extra {
                    pos: at + 1 + j,
                    key,
                    entry,
                });
            }
        }
        self.extras = extras;
        self
    }

    pub(crate) fn count(&self) -> usize {
        self.len + self.extras.len()
    }

    pub(crate) fn entry(&self, ix: usize) -> Option<Entry> {
        if ix >= self.count() {
            return None;
        }
        let k = self.extras.partition_point(|e| e.pos < ix);
        match self.extras.get(k) {
            Some(e) if e.pos == ix => Some(e.entry),
            _ => self.rows_doc_row(ix - k).map(Entry::Row),
        }
    }

    pub(crate) fn extras(&self) -> impl Iterator<Item = (usize, Entry)> + '_ {
        self.extras.iter().map(|e| (e.pos, e.entry))
    }

    pub(crate) fn doc_row(&self, ix: usize) -> Option<usize> {
        match self.entry(ix)? {
            Entry::Row(r) => Some(r),
            Entry::Card(_) | Entry::Note => {
                let k = self.extras.partition_point(|e| e.pos < ix);
                let key = self.extras[k].key;
                self.rows_doc_row(key.checked_sub(1)?)
            }
        }
    }

    pub(crate) fn position(&self, row: usize) -> Option<usize> {
        let p = self.rows_position(row)?;
        Some(p + self.extras.partition_point(|e| e.key <= p))
    }

    fn rows_doc_row(&self, ix: usize) -> Option<usize> {
        if ix >= self.len {
            return None;
        }
        let r = self.starts.partition_point(|s| *s <= ix) - 1;
        Some(self.runs[r].0 + ix - self.starts[r])
    }

    fn rows_position(&self, row: usize) -> Option<usize> {
        let r = self
            .runs
            .partition_point(|(s, _)| *s <= row)
            .checked_sub(1)?;
        let (start, k) = self.runs[r];
        (row < start + k).then(|| self.starts[r] + row - start)
    }
}

fn capped(text: &str, cap: usize) -> (String, usize) {
    let (kept, cut) = match text.char_indices().nth(cap) {
        Some((at, _)) => (&text[..at], text[at..].chars().count()),
        None => (text, 0),
    };
    (kept.replace('\t', TAB), cut)
}

pub(crate) fn display(text: &str) -> String {
    let expanded = if text.contains('\t') {
        text.replace('\t', TAB)
    } else {
        text.to_owned()
    };
    match expanded.char_indices().nth(MAX_LINE) {
        Some((cut, _)) => format!("{}…", &expanded[..cut]),
        None => expanded,
    }
}

fn first_line(f: &FileDiff) -> Option<String> {
    let h = f.hunks.first().filter(|h| h.new_start == 1)?;
    let l = h.lines.iter().find(|l| l.kind != LineKind::Removed)?;
    Some(String::from_utf8_lossy(&l.raw).into_owned())
}

fn source_text(l: &HLine) -> &str {
    if l.cut > 0 { "" } else { &l.text }
}

pub(crate) fn side_spans(lines: &[HLine], idx: &[usize], lang: Lang) -> Option<Vec<Vec<Span>>> {
    if idx.is_empty() {
        return Some(Vec::new());
    }
    let source: String = idx
        .iter()
        .map(|&i| source_text(&lines[i]))
        .collect::<Vec<_>>()
        .join("\n");
    if source.len() > MAX_HIGHLIGHT {
        return None;
    }
    Some(syntax::highlight(lang, &source))
}

pub(crate) fn assign(lines: &mut [HLine], idx: &[usize], spans: Vec<Vec<Span>>) {
    for (&i, line_spans) in idx.iter().zip(spans) {
        let text = &lines[i].text;
        let len = text.len();
        let kept: Vec<Span> = line_spans
            .into_iter()
            .filter(|s| s.range.start < len)
            .map(|mut s| {
                s.range.end = s.range.end.min(len);
                s
            })
            .collect();
        let ranges: Vec<Range<usize>> = kept.iter().map(|s| s.range.clone()).collect();
        let chars = offsets::to_chars(text, &ranges);
        lines[i].spans = kept
            .into_iter()
            .zip(chars)
            .map(|(s, range)| Span { range, ..s })
            .collect();
    }
}

struct Input {
    key: DiffKey,
    card: Option<CommitCard>,
    files: Vec<FileDiff>,
    hunk_op: HunkOp,
    file_ops: Vec<HunkOp>,
    cap: usize,
    notice: Option<String>,
}

#[derive(Default)]
struct Out {
    rows: [Vec<Row>; 2],
    at: [Vec<RowAt>; 2],
    headers: [Vec<usize>; 2],
    fresh: [bool; 2],
}

impl Out {
    fn push(&mut self, mode: Mode, row: Row, mut at: RowAt) {
        let m = mode.ix();
        if matches!(row, Row::Pair { .. } | Row::Line { .. }) {
            at.first = std::mem::take(&mut self.fresh[m]);
        }
        if matches!(row, Row::FileHeader { .. }) {
            self.headers[m].push(self.rows[m].len());
        }
        self.rows[m].push(row);
        self.at[m].push(at);
    }

    fn both(&mut self, row: &Row, at: RowAt) {
        self.push(Mode::Mirror, row.clone(), at);
        self.push(Mode::Stacked, row.clone(), at);
    }
}

fn edges_for(key: &DiffKey) -> bool {
    match key {
        DiffKey::Path { section, .. } => matches!(section, Section::Staged | Section::Unstaged),
        DiffKey::Commit(_) | DiffKey::CommitFile { .. } | DiffKey::Changes => true,
        DiffKey::Session(_) => false,
    }
}

type Waiting = Vec<(usize, u32)>;

fn word_chars(old: &HLine, new: &HLine) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    if old.cut > 0 || new.cut > 0 {
        return (Vec::new(), Vec::new());
    }
    let (wo, wn) = word_runs(&old.text, &new.text);
    (
        offsets::to_chars(&old.text, &wo),
        offsets::to_chars(&new.text, &wn),
    )
}

fn flush(
    out: &mut Out,
    lines: &mut [HLine],
    at: RowAt,
    removed: &mut Waiting,
    added: &mut Waiting,
) {
    let pairs = removed.len().min(added.len());
    for i in 0..pairs {
        let (r, a) = (removed[i].0, added[i].0);
        let (wr, wa) = word_chars(&lines[r], &lines[a]);
        (lines[r].word, lines[r].paired) = (wr, true);
        (lines[a].word, lines[a].paired) = (wa, true);
    }
    let cell = |kind, (line, no): (usize, u32)| Cell { kind, no, line };
    for i in 0..removed.len().max(added.len()) {
        let left = removed.get(i).map(|w| cell(LineKind::Removed, *w));
        let right = added.get(i).map(|w| cell(LineKind::Added, *w));
        out.push(Mode::Mirror, Row::Pair { left, right }, at);
    }
    let stacked = |kind, (line, no): (usize, u32)| Row::Line {
        kind,
        old: (kind == LineKind::Removed).then_some(no),
        new: (kind == LineKind::Added).then_some(no),
        line,
    };
    for i in 0..pairs {
        out.push(Mode::Stacked, stacked(LineKind::Removed, removed[i]), at);
        out.push(Mode::Stacked, stacked(LineKind::Added, added[i]), at);
    }
    for w in &removed[pairs..] {
        out.push(Mode::Stacked, stacked(LineKind::Removed, *w), at);
    }
    for w in &added[pairs..] {
        out.push(Mode::Stacked, stacked(LineKind::Added, *w), at);
    }
    removed.clear();
    added.clear();
}

fn edges_before(out: &mut Out, f: &FileDiff, fi: usize, hi: usize, grow: bool) {
    let at = RowAt {
        file: Some(fi),
        hunk: Some((fi, hi)),
        first: false,
    };
    let gap = expand::gap_before(f, hi);
    if hi > 0 {
        if grow && gap > MORE {
            let bottom = Row::ExcerptEdge {
                file: fi,
                hunk: hi - 1,
                side: Side::Bottom,
                more: MORE,
            };
            let prev = RowAt {
                hunk: Some((fi, hi - 1)),
                ..at
            };
            out.both(&bottom, prev);
        }
        out.both(&Row::Rule, at);
    }
    if grow && gap > 0 {
        let top = Row::ExcerptEdge {
            file: fi,
            hunk: hi,
            side: Side::Top,
            more: gap.min(MORE),
        };
        out.both(&top, at);
    }
}

fn edge_after(out: &mut Out, f: &FileDiff, fi: usize, end: Option<u32>) {
    let Some(last) = f.hunks.len().checked_sub(1) else {
        return;
    };
    let after = expand::new_end(&f.hunks[last]);
    let left = end.map(|e| (e + 1).saturating_sub(after));
    if left == Some(0) {
        return;
    }
    let edge = Row::ExcerptEdge {
        file: fi,
        hunk: last,
        side: Side::Bottom,
        more: left.unwrap_or(MORE).min(MORE),
    };
    let at = RowAt {
        file: Some(fi),
        hunk: Some((fi, last)),
        first: false,
    };
    out.both(&edge, at);
}

fn highlight(f: &FileDiff, lines: &mut [HLine], sides: [&[usize]; 3]) {
    let [old_side, new_side, removed_ix] = sides;
    let Some(lang) = syntax::detect(f.path(), first_line(f).as_deref()) else {
        return;
    };
    if let Some(spans) = side_spans(lines, new_side, lang) {
        assign(lines, new_side, spans);
    }
    if !removed_ix.is_empty()
        && let Some(spans) = side_spans(lines, old_side, lang)
    {
        let (idx, spans): (Vec<usize>, Vec<Vec<Span>>) = old_side
            .iter()
            .zip(spans)
            .filter(|(i, _)| removed_ix.binary_search(i).is_ok())
            .map(|(i, s)| (*i, s))
            .unzip();
        assign(lines, &idx, spans);
    }
}

pub(crate) fn build(
    key: DiffKey,
    card: Option<CommitCard>,
    files: Vec<FileDiff>,
    hunk_op: HunkOp,
    cap: usize,
) -> DiffDoc {
    let ends = vec![None; files.len()];
    build_with(
        Input {
            key,
            card,
            files,
            hunk_op,
            file_ops: Vec::new(),
            cap,
            notice: None,
        },
        &ends,
    )
}

pub(crate) fn build_review(key: DiffKey, files: Vec<(FileDiff, HunkOp)>, cap: usize) -> DiffDoc {
    let ends = vec![None; files.len()];
    let (files, file_ops) = files.into_iter().unzip();
    build_with(
        Input {
            key,
            card: None,
            files,
            hunk_op: HunkOp::None,
            file_ops,
            cap,
            notice: None,
        },
        &ends,
    )
}

/// The document of a diff git printed too much of to read: the commit card when there is one
/// and a note where the files would be.
pub(crate) fn too_large(key: DiffKey, card: Option<CommitCard>, e: &TooLarge) -> DiffDoc {
    let input = Input {
        key,
        card,
        files: Vec::new(),
        hunk_op: HunkOp::None,
        file_ops: Vec::new(),
        cap: LONG_LINE,
        notice: Some(format!(
            "diff too large to display (over {})",
            e.limit_text()
        )),
    };
    build_with(input, &[])
}

/// What stands in the place of the hunks of a file that has none to show.
fn content_note(content: &Content) -> Option<String> {
    match content {
        Content::Text => None,
        Content::Binary => Some("binary file, not shown".into()),
        Content::TooLarge(e) => Some(format!(
            "file too large to display (over {})",
            e.limit_text()
        )),
    }
}

fn head_rows(out: &mut Out, card: Option<&CommitCard>, empty: bool, key: &DiffKey) {
    let top = RowAt::default();
    if let Some(c) = card {
        out.both(&Row::Author, top);
        out.both(&Row::Subject, top);
        for i in 0..c.body.len() {
            out.both(&Row::Body(i), top);
        }
        if empty {
            out.both(&Row::Note("no changes".into()), top);
        }
    } else if empty && matches!(key, DiffKey::Session(_)) {
        out.both(
            &Row::Note("no changes in the session's worktree".into()),
            top,
        );
    } else if empty && *key == DiffKey::Changes {
        out.both(&Row::Note("working tree clean".into()), top);
    } else if empty {
        let note = Row::Note("no changes for this path in this snapshot".into());
        out.both(&note, top);
    }
}

fn counts(f: &FileDiff) -> (u32, u32) {
    let count = |k| {
        let n = f
            .hunks
            .iter()
            .flat_map(|h| &h.lines)
            .filter(|l| l.kind == k);
        u32::try_from(n.count()).unwrap_or(u32::MAX)
    };
    (count(LineKind::Added), count(LineKind::Removed))
}

fn hunk_rows(
    out: &mut Out,
    lines: &mut Vec<HLine>,
    (f, cap): (&FileDiff, usize),
    at: RowAt,
    sides: &mut [Vec<usize>; 3],
) {
    let Some((fi, hi)) = at.hunk else {
        return;
    };
    let h = &f.hunks[hi];
    debug_assert_eq!(at.file, Some(fi));
    out.fresh = [true; 2];
    let (mut old_no, mut new_no) = (h.old_start, h.new_start);
    let (mut removed, mut added): (Waiting, Waiting) = (Vec::new(), Vec::new());
    for l in &h.lines {
        let ix = lines.len();
        let (text, cut) = capped(&l.text(), cap);
        lines.push(HLine {
            text,
            spans: Vec::new(),
            no_newline: l.no_newline,
            word: Vec::new(),
            paired: false,
            cut,
        });
        match l.kind {
            LineKind::Context => {
                flush(out, lines, at, &mut removed, &mut added);
                let cell = |no| Cell {
                    kind: l.kind,
                    no,
                    line: ix,
                };
                let pair = Row::Pair {
                    left: Some(cell(old_no)),
                    right: Some(cell(new_no)),
                };
                out.push(Mode::Mirror, pair, at);
                let line = Row::Line {
                    kind: l.kind,
                    old: Some(old_no),
                    new: Some(new_no),
                    line: ix,
                };
                out.push(Mode::Stacked, line, at);
                sides[0].push(ix);
                sides[1].push(ix);
                old_no += 1;
                new_no += 1;
            }
            LineKind::Removed => {
                removed.push((ix, old_no));
                sides[0].push(ix);
                sides[2].push(ix);
                old_no += 1;
            }
            LineKind::Added => {
                added.push((ix, new_no));
                sides[1].push(ix);
                new_no += 1;
            }
        }
    }
    flush(out, lines, at, &mut removed, &mut added);
}

fn build_with(input: Input, known: &[Option<u32>]) -> DiffDoc {
    let Input {
        key,
        card,
        files,
        hunk_op,
        file_ops,
        cap,
        notice,
    } = input;
    let mut lines: Vec<HLine> = Vec::new();
    let mut out = Out::default();
    head_rows(
        &mut out,
        card.as_ref(),
        files.is_empty() && notice.is_none(),
        &key,
    );
    if let Some(note) = notice {
        out.both(&Row::Note(note), RowAt::default());
    }
    let heads = key == DiffKey::Changes;
    let grows = edges_for(&key);
    let mut stats = Vec::with_capacity(files.len());
    let mut ends = Vec::with_capacity(files.len());
    for (fi, f) in files.iter().enumerate() {
        let (added, removed) = counts(f);
        stats.push((added, removed));
        let at_file = RowAt {
            file: Some(fi),
            ..RowAt::default()
        };
        let header = Row::FileHeader {
            file: fi,
            added,
            removed,
        };
        out.both(&header, at_file);
        if let Some(note) = content_note(&f.content) {
            out.both(&Row::Note(note), at_file);
        }
        let grow = grows
            && f.is_text()
            && matches!(
                f.status,
                FileStatus::Modified | FileStatus::Renamed { .. } | FileStatus::Copied { .. }
            );
        let end = known
            .get(fi)
            .copied()
            .flatten()
            .or_else(|| expand::known_end(f));
        ends.push(end);
        let mut sides: [Vec<usize>; 3] = Default::default();
        for hi in 0..f.hunks.len() {
            edges_before(&mut out, f, fi, hi, grow);
            let at = RowAt {
                file: Some(fi),
                hunk: Some((fi, hi)),
                first: false,
            };
            if heads {
                out.both(&Row::HunkHead { file: fi, hunk: hi }, at);
            }
            hunk_rows(&mut out, &mut lines, (f, cap), at, &mut sides);
        }
        if grow {
            edge_after(&mut out, f, fi, end);
        }
        let [old_side, new_side, removed_ix] = &sides;
        highlight(f, &mut lines, [old_side, new_side, removed_ix]);
    }
    let totals = stats.iter().fold((0u32, 0u32), |(a, r), (x, y)| {
        (a.saturating_add(*x), r.saturating_add(*y))
    });
    let wide = [
        wide_rows(&out.rows[0], &lines),
        wide_rows(&out.rows[1], &lines),
    ];
    DiffDoc {
        key,
        card,
        files,
        #[cfg(test)]
        stats,
        totals,
        ends,
        lines,
        hunk_op,
        file_ops,
        revision: 0,
        rows: out.rows,
        at: out.at,
        headers: out.headers,
        cap,
        wide,
    }
}

#[cfg(test)]
mod tests;
