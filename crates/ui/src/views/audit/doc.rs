use std::ops::Range;

use mono_git::parse::diff::LineKind;

use super::model::line_ranges;
use super::shape::{Block, Change, Mark, RuleHit};
use crate::theme;

const EMBED_MAX: u8 = 4;
pub(crate) const NOT_JSON: &str = "not JSON";
pub(crate) const EMBEDDED: &str = "embedded JSON";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Gutter {
    #[default]
    None,
    Line {
        kind: LineKind,
        number: usize,
    },
    Gap,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Row {
    pub(crate) depth: u16,
    pub(crate) text: String,
    pub(crate) runs: Vec<(Range<usize>, u32)>,
    pub(crate) marks: Vec<Mark>,
    pub(crate) tints: Vec<(Range<usize>, u32)>,
    pub(crate) gutter: Gutter,
    pub(crate) end: Option<usize>,
    pub(crate) pick: Range<usize>,
    pub(crate) path: Option<String>,
    pub(crate) chars: usize,
}

impl Row {
    fn plain(depth: u16, text: String, tone: u32) -> Self {
        let n = text.len();
        Self {
            depth,
            chars: text.chars().count(),
            runs: vec![(0..n, tone)],
            pick: 0..n,
            text,
            ..Self::default()
        }
    }

    pub(crate) fn all_tints(&self) -> Vec<(Range<usize>, u32)> {
        self.marks
            .iter()
            .map(|m| (m.range.clone(), m.tone))
            .chain(self.tints.iter().cloned())
            .collect()
    }

    pub(crate) fn picked(&self) -> &str {
        self.text.get(self.pick.clone()).unwrap_or_default()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Doc {
    pub(crate) rows: Vec<Row>,
    pub(crate) note: Option<&'static str>,
    pub(crate) folds: bool,
}

impl Doc {
    fn of(rows: Vec<Row>, note: Option<&'static str>) -> Self {
        let folds = rows.iter().any(|r| r.end.is_some());
        Self { rows, note, folds }
    }

    pub(crate) fn shown(&self, folded: &std::collections::BTreeSet<usize>) -> Vec<usize> {
        let mut out = Vec::with_capacity(self.rows.len());
        let mut i = 0;
        while i < self.rows.len() {
            out.push(i);
            i = match self.rows[i].end {
                Some(end) if folded.contains(&i) => end.max(i + 1),
                _ => i + 1,
            };
        }
        out
    }
}

fn block_marks(b: &Block) -> Vec<Mark> {
    let mut out: Vec<Mark> = Vec::new();
    for (&(a, _), marks) in b.lines.iter().zip(&b.marks) {
        for m in marks {
            let range = a + m.range.start..a + m.range.end;
            match out.last_mut() {
                Some(p) if p.range.end == range.start && p.rule == m.rule && p.tone == m.tone => {
                    p.range.end = range.end;
                }
                _ => out.push(Mark { range, ..m.clone() }),
            }
        }
    }
    out
}

fn clip(marks: &[Mark], range: &Range<usize>, base: usize) -> Vec<Mark> {
    marks
        .iter()
        .filter_map(|m| {
            let (s, e) = (m.range.start.max(range.start), m.range.end.min(range.end));
            (s < e).then(|| Mark {
                range: s - base..e - base,
                ..m.clone()
            })
        })
        .collect()
}

fn plain_rows(text: &str, range: Range<usize>, marks: &[Mark], depth: u16, out: &mut Vec<Row>) {
    let part = &text[range.clone()];
    for (a, b) in line_ranges(part) {
        let (a, b) = (range.start + a, range.start + b);
        let mut row = Row::plain(depth, text[a..b].to_owned(), theme::TEXT);
        row.marks = clip(marks, &(a..b), a);
        out.push(row);
    }
}

pub(crate) fn text_doc(b: &Block) -> Doc {
    if b.text.is_empty() {
        return Doc::default();
    }
    let mut rows = Vec::new();
    plain_rows(&b.text, 0..b.text.len(), &block_marks(b), 0, &mut rows);
    Doc::of(rows, None)
}

pub(crate) fn body_doc(b: &Block) -> Doc {
    if b.text.is_empty() {
        return Doc::default();
    }
    let marks = block_marks(b);
    if let Some(rows) = json_rows(&b.text, &marks, 0) {
        return Doc::of(rows, None);
    }
    let mut rows = Vec::new();
    plain_rows(&b.text, 0..b.text.len(), &marks, 0, &mut rows);
    Doc::of(rows, Some(NOT_JSON))
}

pub(crate) fn answer_doc(b: &Block, tools: &[Range<usize>]) -> Doc {
    if b.text.is_empty() {
        return Doc::default();
    }
    let text = &b.text;
    let marks = block_marks(b);
    let mut rows = Vec::new();
    let mut at = 0;
    for t in tools {
        let Some(input) = text.get(t.clone()) else {
            continue;
        };
        if t.start < at {
            continue;
        }
        let inner = clip(&marks, t, t.start);
        let Some(json) = json_rows(input, &inner, 1) else {
            continue;
        };
        let head = text[at..t.start].trim_end_matches([' ', '\n']);
        if !head.is_empty() {
            plain_rows(text, at..at + head.len(), &marks, 0, &mut rows);
        }
        let base = rows.len();
        rows.extend(json.into_iter().map(|mut r| {
            r.end = r.end.map(|e| e + base);
            r
        }));
        at = t.end;
    }
    if at < text.len() {
        let tail = text[at..].trim_start_matches('\n');
        let from = text.len() - tail.len();
        if !tail.is_empty() {
            plain_rows(text, from..text.len(), &marks, 0, &mut rows);
        }
    }
    Doc::of(rows, None)
}

pub(crate) fn log_doc(log: &[RuleHit]) -> Doc {
    let rows = log
        .iter()
        .map(|h| {
            let text = h.line();
            let n = h.rule.len().min(text.len());
            let mut row = Row::plain(0, text, theme::TEXT);
            row.runs = vec![(0..n, h.tone()), (n..row.text.len(), theme::TEXT)];
            row
        })
        .collect();
    Doc::of(rows, None)
}

fn named(line: &str, marks: &[&Mark]) -> (String, Vec<(Range<usize>, u32)>) {
    let (mut was, mut tints, mut at) = (String::new(), Vec::new(), 0);
    for m in marks {
        if m.range.start < at || m.range.end > line.len() {
            continue;
        }
        was.push_str(&line[at..m.range.start]);
        let name = format!("‹{}›", m.rule);
        tints.push((was.len()..was.len() + name.len(), theme::REMOVED));
        was.push_str(&name);
        at = m.range.end;
    }
    was.push_str(&line[at..]);
    (was, tints)
}

fn change_row(kind: LineKind, number: usize, text: String, tints: Vec<(Range<usize>, u32)>) -> Row {
    let tone = if kind == LineKind::Removed {
        theme::TEXT_MUTED
    } else {
        theme::TEXT
    };
    let mut row = Row::plain(0, text, tone);
    row.tints = tints;
    row.gutter = Gutter::Line { kind, number };
    row
}

pub(crate) fn changed_doc(sent: &Doc, json: bool, lines: &[Change]) -> Doc {
    if !json {
        let rows = lines
            .iter()
            .map(|c| match c {
                Change::Gap => Row {
                    gutter: Gutter::Gap,
                    ..Row::default()
                },
                Change::Line {
                    kind,
                    number,
                    text,
                    tints,
                } => change_row(*kind, *number, text.clone(), tints.clone()),
            })
            .collect();
        return Doc::of(rows, None);
    }
    let mut rows = Vec::new();
    for (ix, r) in sent.rows.iter().enumerate() {
        let ms: Vec<&Mark> = r.marks.iter().filter(|m| !m.kept).collect();
        if ms.is_empty() {
            continue;
        }
        if let Some(path) = &r.path {
            rows.push(Row::plain(0, path.clone(), theme::TEXT_MUTED));
        }
        let inside = ms
            .iter()
            .all(|m| m.range.start >= r.pick.start && m.range.end <= r.pick.end);
        let (line, base) = if inside {
            (r.picked(), r.pick.start)
        } else {
            (r.text.as_str(), 0)
        };
        let moved: Vec<Mark> = ms
            .iter()
            .map(|m| Mark {
                range: m.range.start - base..m.range.end - base,
                ..(*m).clone()
            })
            .collect();
        let refs: Vec<&Mark> = moved.iter().collect();
        let (was, tints) = named(line, &refs);
        rows.push(change_row(LineKind::Removed, ix + 1, was, tints));
        let added = moved
            .iter()
            .map(|m| (m.range.clone(), theme::ADDED))
            .collect();
        rows.push(change_row(LineKind::Added, ix + 1, line.to_owned(), added));
    }
    Doc::of(rows, None)
}

fn is_json(text: &str) -> bool {
    serde_json::from_str::<serde::de::IgnoredAny>(text).is_ok()
}

pub(crate) fn json_rows(text: &str, marks: &[Mark], depth: u16) -> Option<Vec<Row>> {
    if !is_json(text) {
        return None;
    }
    let mut w = Walk {
        t: text,
        i: 0,
        marks,
        rows: Vec::new(),
        path: Vec::new(),
        embed: 0,
    };
    w.root(depth);
    Some(w.rows)
}

enum Label {
    None,
    Key(String, Vec<Mark>),
    Index(usize),
}

struct Walk<'t> {
    t: &'t str,
    i: usize,
    marks: &'t [Mark],
    rows: Vec<Row>,
    path: Vec<String>,
    embed: u8,
}

impl Walk<'_> {
    fn peek(&self) -> Option<u8> {
        self.t.as_bytes().get(self.i).copied()
    }

    fn ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\n' | b'\r' | b'\t')) {
            self.i += 1;
        }
    }

    fn root(&mut self, depth: u16) {
        self.ws();
        match self.peek() {
            Some(b'{') => {
                self.members(depth, true);
            }
            Some(b'[') => {
                self.members(depth, false);
            }
            _ => self.value(&Label::None, depth),
        }
    }

    fn members(&mut self, depth: u16, object: bool) -> usize {
        let close = if object { b'}' } else { b']' };
        self.i += 1;
        let mut n = 0;
        loop {
            self.ws();
            match self.peek() {
                None => return n,
                Some(c) if c == close => {
                    self.i += 1;
                    return n;
                }
                Some(b',') => {
                    self.i += 1;
                    continue;
                }
                Some(_) => {}
            }
            if object {
                let (key, marks) = self.string();
                self.ws();
                if self.peek() == Some(b':') {
                    self.i += 1;
                }
                self.path.push(key.clone());
                self.value(&Label::Key(key, marks), depth);
            } else {
                self.path.push(format!("[{n}]"));
                self.value(&Label::Index(n), depth);
            }
            self.path.pop();
            n += 1;
        }
    }

    fn path_text(&self) -> String {
        let mut s = String::new();
        for p in &self.path {
            if !s.is_empty() && !p.starts_with('[') {
                s.push('.');
            }
            s.push_str(p);
        }
        s
    }

    fn row(&self, label: &Label, depth: u16, value: &str, tone: u32, marks: &[Mark]) -> Row {
        let mut text = String::new();
        let mut runs = Vec::new();
        let mut all = Vec::new();
        match label {
            Label::None => {}
            Label::Key(k, km) => {
                text.push_str(k);
                runs.push((0..k.len(), theme::SYN_PROPERTY));
                all.extend(km.iter().cloned());
                runs.push((k.len()..k.len() + 2, theme::SYN_PUNCT));
                text.push_str(": ");
            }
            Label::Index(n) => {
                let s = n.to_string();
                runs.push((0..s.len() + 2, theme::TEXT_MUTED));
                text.push_str(&s);
                text.push_str(": ");
            }
        }
        let at = text.len();
        text.push_str(value);
        runs.push((at..text.len(), tone));
        all.extend(marks.iter().map(|m| Mark {
            range: m.range.start + at..m.range.end + at,
            ..m.clone()
        }));
        let changed = all.iter().any(|m| !m.kept);
        Row {
            depth,
            chars: text.chars().count(),
            pick: at..text.len(),
            text,
            runs,
            marks: all,
            path: changed.then(|| self.path_text()),
            ..Row::default()
        }
    }

    fn value(&mut self, label: &Label, depth: u16) {
        self.ws();
        match self.peek() {
            Some(b'{') => self.open(label, depth, true, ""),
            Some(b'[') => self.open(label, depth, false, ""),
            Some(b'"') => {
                let (s, marks) = self.string();
                self.text_value(label, depth, &s, &marks);
            }
            Some(_) => {
                let start = self.i;
                while let Some(c) = self.peek() {
                    if matches!(c, b',' | b'}' | b']' | b' ' | b'\n' | b'\r' | b'\t') {
                        break;
                    }
                    self.i += 1;
                }
                let raw = &self.t[start..self.i];
                let tone = if raw.starts_with(['t', 'f', 'n']) {
                    theme::SYN_KEYWORD
                } else {
                    theme::SYN_NUMBER
                };
                let row = self.row(label, depth, raw, tone, &[]);
                self.rows.push(row);
            }
            None => {}
        }
    }

    fn open(&mut self, label: &Label, depth: u16, object: bool, extra: &str) {
        let at = self.rows.len();
        let row = self.row(label, depth, "", theme::TEXT_MUTED, &[]);
        self.rows.push(row);
        let n = self.members(depth.saturating_add(1), object);
        let summary = match (object, n) {
            (true, 1) => "{1 key}".to_owned(),
            (true, n) => format!("{{{n} keys}}"),
            (false, 1) => "[1 item]".to_owned(),
            (false, n) => format!("[{n} items]"),
        };
        let end = self.rows.len();
        let r = &mut self.rows[at];
        let from = r.text.len();
        r.text.push_str(&summary);
        r.runs.pop();
        r.runs.push((from..r.text.len(), theme::TEXT_MUTED));
        if !extra.is_empty() {
            r.text.push(' ');
            if let Some(last) = r.runs.last_mut() {
                last.0.end = r.text.len();
            }
            let at = r.text.len();
            r.text.push_str(extra);
            r.runs.push((at..r.text.len(), theme::TEXT_FAINT));
        }
        r.pick = from..from;
        r.chars = r.text.chars().count();
        r.end = Some(end);
    }

    fn text_value(&mut self, label: &Label, depth: u16, s: &str, marks: &[Mark]) {
        let t = s.trim_start();
        if self.embed < EMBED_MAX && t.starts_with(['{', '[']) && is_json(s) {
            self.embedded(label, depth, s, marks);
            return;
        }
        if s.is_empty() {
            let row = self.row(label, depth, "\"\"", theme::SYN_STRING, &[]);
            self.rows.push(row);
            return;
        }
        for (k, (a, b)) in line_ranges(s).into_iter().enumerate() {
            let m = clip(marks, &(a..b), a);
            let row = if k == 0 {
                self.row(label, depth, &s[a..b], theme::SYN_STRING, &m)
            } else {
                let deeper = depth.saturating_add(1);
                self.row(&Label::None, deeper, &s[a..b], theme::SYN_STRING, &m)
            };
            self.rows.push(row);
        }
    }

    fn embedded(&mut self, label: &Label, depth: u16, s: &str, marks: &[Mark]) {
        let mut inner = Walk {
            t: s,
            i: 0,
            marks,
            rows: std::mem::take(&mut self.rows),
            path: std::mem::take(&mut self.path),
            embed: self.embed + 1,
        };
        inner.ws();
        let object = inner.peek() == Some(b'{');
        inner.open(label, depth, object, EMBEDDED);
        self.rows = inner.rows;
        self.path = inner.path;
    }

    fn string(&mut self) -> (String, Vec<Mark>) {
        let b = self.t.as_bytes();
        let start = self.i + 1;
        let mut j = start;
        let mut escaped = false;
        while j < b.len() && b[j] != b'"' {
            if b[j] == b'\\' {
                escaped = true;
                j += 1;
            }
            j += 1;
        }
        let end = j.min(b.len());
        self.i = (end + 1).min(b.len());
        let raw = &self.t[start..end];
        let hits = clip(self.marks, &(start..end), 0);
        if !escaped {
            let moved = hits
                .into_iter()
                .map(|m| Mark {
                    range: m.range.start - start..m.range.end - start,
                    ..m
                })
                .collect();
            return (raw.to_owned(), moved);
        }
        let (out, from) = unescape(raw, start);
        let at = |raw_at: usize| -> usize {
            let k = from.partition_point(|&r| r < raw_at);
            let mut k = k.min(out.len());
            while !out.is_char_boundary(k) {
                k += 1;
            }
            k
        };
        let moved = hits
            .into_iter()
            .filter_map(|m| {
                let (s, e) = (at(m.range.start), at(m.range.end));
                (s < e).then_some(Mark { range: s..e, ..m })
            })
            .collect();
        (out, moved)
    }
}

fn unescape(raw: &str, base: usize) -> (String, Vec<usize>) {
    let mut out = String::with_capacity(raw.len());
    let mut from = Vec::with_capacity(raw.len());
    let mut it = raw.char_indices().peekable();
    let push = |out: &mut String, from: &mut Vec<usize>, c: char, at: usize| {
        out.push(c);
        from.resize(out.len(), base + at);
    };
    while let Some((at, c)) = it.next() {
        if c != '\\' {
            push(&mut out, &mut from, c, at);
            continue;
        }
        let Some((_, e)) = it.next() else { break };
        let c = match e {
            'n' => '\n',
            't' => '\t',
            'r' => '\r',
            'b' => '\u{8}',
            'f' => '\u{c}',
            'u' => {
                let hex = |it: &mut std::iter::Peekable<std::str::CharIndices<'_>>| {
                    let s: String = (0..4).filter_map(|_| it.next().map(|(_, c)| c)).collect();
                    u32::from_str_radix(&s, 16).ok()
                };
                let hi = hex(&mut it).unwrap_or(0xFFFD);
                let code = if (0xD800..0xDC00).contains(&hi) && raw[at..].len() >= 12 {
                    let rest = &raw[at + 6..];
                    if rest.starts_with("\\u") {
                        it.next();
                        it.next();
                        let lo = hex(&mut it).unwrap_or(0);
                        0x10000 + ((hi - 0xD800) << 10) + (lo.wrapping_sub(0xDC00) & 0x3FF)
                    } else {
                        0xFFFD
                    }
                } else {
                    hi
                };
                char::from_u32(code).unwrap_or('\u{FFFD}')
            }
            other => other,
        };
        push(&mut out, &mut from, c, at);
    }
    (out, from)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Docs(pub(crate) [Doc; 5]);

#[cfg(test)]
mod tests;
