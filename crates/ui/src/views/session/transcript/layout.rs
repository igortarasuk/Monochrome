use std::collections::HashSet;
use std::sync::Arc;

use mono_agents::harness::Hunk;
use mono_git::parse::diff::LineKind;

use super::rows::{
    BUBBLE_PAD, Bubble, Laid, Row, Side, THOUGHT_LEAD, Tone, bubble_cols, card_row, cut, extra,
};
use super::selection::row_text;
use super::{
    ANSWERED, BODY_LINES, Card, CardState, Entry, Gate, HIDDEN_THINKING, NEST_COLS, Open,
    QUEUED_LINE, Request, Seg, one_line,
};
use super::{compact, gate, md, note, prose};

use crate::views::repo::diff;

pub(super) fn wrap(text: &str, cols: usize) -> Vec<(String, bool)> {
    let cols = cols.max(8);
    let mut out = Vec::new();
    for line in text.split('\n') {
        let line = line.trim_end_matches('\r').replace('\t', "    ");
        let chars: Vec<char> = line.chars().collect();
        if chars.is_empty() {
            out.push((String::new(), false));
            continue;
        }
        let mut at = 0;
        while at < chars.len() {
            let end = (at + cols).min(chars.len());
            let cut = if end == chars.len() {
                end
            } else {
                chars[at..end]
                    .iter()
                    .rposition(|c| *c == ' ')
                    .map_or(end, |p| at + p + 1)
            };
            out.push((chars[at..cut].iter().collect(), at > 0));
            at = cut;
        }
    }
    out
}

pub(super) fn capped(lines: Vec<(String, bool)>) -> Vec<(String, bool)> {
    let n = lines.len();
    if n <= BODY_LINES {
        return lines;
    }
    let mut kept: Vec<_> = lines.into_iter().take(BODY_LINES).collect();
    kept.push((format!("… {} more lines", n - BODY_LINES), false));
    kept
}

pub(super) fn outcome(result: Option<&(String, bool)>) -> &'static str {
    match result {
        None => "…",
        Some((_, false)) => "✓",
        Some((_, true)) => "✗",
    }
}

pub(crate) fn seconds(ms: u64) -> String {
    format!("{}.{} s", ms / 1000, ms % 1000 / 100)
}

pub(super) fn call_head(summary: &str, name: &str, cols: usize) -> String {
    let fixed = name.chars().count() + 1 + 6;
    cut(&head_line(summary), cols.saturating_sub(fixed).max(1))
}

pub(super) fn head_line(text: &str) -> String {
    let mut lines = text.lines().filter(|l| !l.trim().is_empty());
    let mut head = one_line(lines.next().unwrap_or_default());
    if lines.next().is_some() {
        head.push_str(" …");
    }
    head
}

pub(super) fn command(e: &Entry) -> bool {
    matches!(e, Entry::Call { name, .. } if name != compact::NOTE_TOOL)
}

pub(super) fn run_member(e: &Entry) -> bool {
    command(e) || matches!(e, Entry::Diff { .. })
}

pub(super) fn run_span(entries: &[Arc<Entry>], ixs: &[usize]) -> usize {
    if !ixs.first().is_some_and(|i| command(&entries[*i])) {
        return 0;
    }
    let span = ixs.iter().take_while(|i| run_member(&entries[**i])).count();
    let calls = ixs[..span]
        .iter()
        .filter(|i| command(&entries[**i]))
        .count();
    if calls < 2 { 0 } else { span }
}

fn run_label(members: &[&Entry]) -> (String, Tone) {
    let results: Vec<_> = members
        .iter()
        .filter_map(|e| match e {
            Entry::Call { result, .. } => Some(result.as_ref()),
            _ => None,
        })
        .collect();
    let calls = results.len();
    let (mut pending, mut failed) = (false, false);
    for r in results {
        pending |= r.is_none();
        failed |= matches!(r, Some((_, true)));
    }
    let mark = if failed {
        "✗"
    } else if pending {
        "…"
    } else {
        "✓"
    };
    let tone = if failed { Tone::Error } else { Tone::Muted };
    (format!("{calls} commands  {mark}"), tone)
}

pub(crate) fn layout(entries: &[Arc<Entry>], open: &Open, cols: usize) -> Laid {
    layout_fit(entries, open, cols, None)
}

fn turn_over(entries: &[Arc<Entry>], top: &[usize]) -> bool {
    top.iter()
        .rev()
        .take_while(|ix| !matches!(&*entries[**ix], Entry::User(_)))
        .any(|ix| matches!(&*entries[*ix], Entry::Done { .. }))
}

pub(crate) fn layout_fit(
    entries: &[Arc<Entry>],
    open: &Open,
    cols: usize,
    fit: Option<prose::Fit>,
) -> Laid {
    let inner: HashSet<usize> = entries
        .iter()
        .filter_map(|e| match &**e {
            Entry::Child(c) => Some(c.children.iter().copied()),
            _ => None,
        })
        .flatten()
        .collect();
    let mut lay = Lay {
        entries,
        open,
        cols,
        last_msg: None,
        asked: Vec::new(),
        fit,
        out: Laid {
            starts: vec![0; entries.len()],
            ..Laid::default()
        },
    };
    let top: Vec<usize> = (0..entries.len())
        .filter(|ix| !inner.contains(ix))
        .collect();
    lay.top(&top);
    if turn_over(entries, &top) {
        lay.gateway();
    } else {
        let end = lay.out.rows.len().saturating_sub(1);
        for ix in std::mem::take(&mut lay.asked) {
            lay.out.starts[ix] = end;
        }
    }
    lay.out.extra = extra(&lay.out);
    lay.out
}

struct Lay<'a> {
    entries: &'a [Arc<Entry>],
    open: &'a Open,
    cols: usize,
    last_msg: Option<bool>,
    asked: Vec<usize>,
    fit: Option<prose::Fit>,
    out: Laid,
}

impl Lay<'_> {
    fn top(&mut self, top: &[usize]) {
        let plan = compact::plan(self.entries, top);
        let hidden: HashSet<usize> = plan
            .iter()
            .filter(|f| !self.open.full.contains(&f.head))
            .flat_map(|f| f.work.iter().filter(|ix| !f.keep.contains(ix)))
            .copied()
            .collect();
        let mut counter = 0;
        for &ix in top {
            if matches!(&*self.entries[ix], Entry::User(_)) {
                self.gateway();
            }
            if let Some(f) = plan.iter().find(|f| f.head == ix) {
                counter = self.counter(f);
            }
            if hidden.contains(&ix) {
                self.out.starts[ix] = counter;
                continue;
            }
            self.entry(ix, 0);
        }
    }

    fn counter(&mut self, f: &compact::Fold) -> usize {
        self.sep(false);
        let at = self.out.rows.len();
        let spans = f.work.iter().filter_map(|ix| self.open.spans.get(ix));
        let from = spans.clone().map(|s| s.0).min();
        let to = spans.map(|s| s.1).max();
        let took = from
            .zip(to)
            .and_then(|(a, b)| u64::try_from(b - a).ok())
            .map(|ms| format!(" · {}", seconds(ms)))
            .unwrap_or_default();
        self.out.rows.push(Row::Run {
            first: f.head,
            label: format!("{}{took}", f.summary),
            open: self.open.full.contains(&f.head),
            tone: Tone::Muted,
        });
        self.out.depth.push(0);
        at
    }

    fn sep(&mut self, msg: bool) {
        let after = self.last_msg.replace(msg);
        if after.is_some_and(|prev| prev || msg) && !self.out.rows.is_empty() {
            self.out.rows.push(Row::Gap);
            self.out.depth.push(0);
        }
    }

    fn work_cols(&self, cols: usize) -> usize {
        self.fit.as_ref().map_or(cols, |f| f.small_cols(cols))
    }

    fn gateway(&mut self) {
        let asked = std::mem::take(&mut self.asked);
        let Some(&first) = asked.first() else {
            return;
        };
        let reqs: Vec<&Request> = asked
            .iter()
            .filter_map(|ix| match &*self.entries[*ix] {
                Entry::Request(r) => Some(&**r),
                _ => None,
            })
            .collect();
        self.sep(false);
        let head = self.out.rows.len();
        let open = self.open.gates.contains(&first);
        self.out.rows.push(Row::Run {
            first,
            label: gate::turn_label(&reqs),
            open,
            tone: Tone::Muted,
        });
        self.out.depth.push(0);
        for &ix in &asked {
            self.out.starts[ix] = head;
        }
        if !open {
            return;
        }
        let cols = self.work_cols(self.cols.saturating_sub(NEST_COLS));
        for &ix in &asked {
            let Entry::Request(r) = &*self.entries[ix] else {
                continue;
            };
            self.out.starts[ix] = self.out.rows.len();
            let unfolded = self.open.entries.contains(&ix);
            let rows = &mut self.out.rows;
            rows.push(Row::Fold {
                entry: ix,
                label: r.label(),
                open: unfolded,
                tone: Tone::Muted,
            });
            if unfolded {
                gate_body(rows, &r.gate, cols);
            }
            self.out.depth.resize(self.out.rows.len(), 1);
        }
    }

    fn bubble(&mut self, from: usize, side: Side) {
        let Some(last) = self.out.rows.len().checked_sub(1).filter(|l| *l >= from) else {
            return;
        };
        let width = match side {
            Side::Note(_) => self.cols,
            Side::Mine | Side::Model => {
                let longest = (from..=last).map(|r| self.row_cols(r)).max().unwrap_or(0);
                (longest + 2 * BUBBLE_PAD).min(self.cols)
            }
        };
        let at = match side {
            Side::Model | Side::Note(_) => 0,
            Side::Mine => self.cols - width,
        };
        self.out.bubbles.push(Bubble {
            first: from,
            last,
            side,
            at,
            width,
        });
    }

    fn row_cols(&self, r: usize) -> usize {
        match (&self.fit, self.out.rows.get(r)) {
            (Some(fit), Some(row @ Row::Md { segs, .. })) if prose::prose(row) => {
                fit.cols(prose::x_of(fit, segs, usize::MAX))
            }
            _ => row_text(&self.out, r).chars().count(),
        }
    }

    fn prose(&self, text: &str, tone: Tone, indent: usize, cols: usize) -> Vec<Row> {
        md::rows_fit(text, tone, indent, cols, self.fit.as_ref())
    }

    fn said_by_me(&mut self, text: &str, cols: usize) {
        let seg = [Seg {
            text: text.to_owned(),
            ..Seg::default()
        }];
        let lines = match &self.fit {
            Some(fit) => md::wrap_fit(&seg, fit, fit.px(cols)),
            None => md::wrap_segs(&seg, cols),
        };
        for (segs, cont) in lines {
            self.out.rows.push(Row::Md {
                segs,
                tone: Tone::User,
                code: false,
                cont: cont.then_some(0),
            });
        }
    }

    fn list(&mut self, ixs: &[usize], depth: usize) {
        let mut at = 0;
        while at < ixs.len() {
            let n = run_span(self.entries, &ixs[at..]);
            if n == 0 {
                self.entry(ixs[at], depth);
                at += 1;
                continue;
            }
            self.run(&ixs[at..at + n], depth);
            at += n;
        }
    }

    fn run(&mut self, calls: &[usize], depth: usize) {
        if depth == 0 {
            self.sep(false);
        }
        let head = self.out.rows.len();
        let first = calls[0];
        let open = !self.open.shut_runs.contains(&first);
        let entries: Vec<&Entry> = calls.iter().map(|ix| &*self.entries[*ix]).collect();
        let (label, tone) = run_label(&entries);
        self.out.rows.push(Row::Run {
            first,
            label,
            open,
            tone,
        });
        self.out.depth.push(depth);
        for &ix in calls {
            if open {
                self.entry(ix, depth + 1);
            } else {
                self.out.starts[ix] = head;
            }
        }
        self.out.starts[first] = head;
    }

    fn lines(&mut self, text: &str, tone: Tone, indent: bool, cols: usize) {
        for (line, cont) in wrap(text, cols.saturating_sub(if indent { 4 } else { 0 })) {
            self.out.rows.push(Row::Line {
                text: line,
                tone,
                indent,
                cont,
            });
        }
    }

    fn entry(&mut self, ix: usize, depth: usize) {
        let entries = self.entries;
        let e = &entries[ix];
        if depth == 0 && matches!(&**e, Entry::Request(_)) {
            self.asked.push(ix);
            return;
        }
        let cols = self.cols.saturating_sub(depth * NEST_COLS);
        let silent = match &**e {
            Entry::Cost(_) => true,
            Entry::Done { text, .. } => text.trim().is_empty() || said(&entries[..ix], text),
            _ => false,
        };
        let msg = match &**e {
            Entry::User(_) | Entry::Text(_) | Entry::Done { .. } => true,
            Entry::Call { name, .. } => name == compact::NOTE_TOOL,
            _ => false,
        };
        if !silent && depth == 0 {
            self.sep(msg);
        }
        self.out.starts[ix] = self.out.rows.len();
        let thought = matches!(&**e, Entry::Thinking(_)) && !self.open.shut_thoughts.contains(&ix);
        let unfolded = thought || self.open.entries.contains(&ix);
        let room = self.work_cols(cols);
        let rows = &mut self.out.rows;
        match &**e {
            Entry::Text(t) if depth == 0 => {
                let r = self.prose(t, Tone::Plain, 0, bubble_cols(Side::Model, cols));
                self.out.rows.extend(r);
            }
            Entry::Text(t) => {
                let r = self.prose(t, Tone::Plain, 0, cols);
                self.out.rows.extend(r);
            }
            Entry::User(t) => {
                self.said_by_me(t, bubble_cols(Side::Mine, cols));
                if self.open.queued.contains(&ix) {
                    self.out.rows.push(Row::Line {
                        text: QUEUED_LINE.to_owned(),
                        tone: Tone::Muted,
                        indent: false,
                        cont: false,
                    });
                }
            }
            Entry::Thinking(t) if t.trim().is_empty() => rows.push(Row::Line {
                text: HIDDEN_THINKING.to_owned(),
                tone: Tone::Thinking,
                indent: false,
                cont: false,
            }),
            Entry::Thinking(t) => {
                let room = room.saturating_sub(THOUGHT_LEAD);
                let mut lines = if unfolded {
                    wrap(t.trim(), room)
                } else {
                    vec![(cut(&one_line(t), room), false)]
                }
                .into_iter();
                let (first, _) = lines.next().unwrap_or_default();
                rows.push(Row::Fold {
                    entry: ix,
                    label: first,
                    open: unfolded,
                    tone: Tone::Thinking,
                });
                for (text, cont) in lines {
                    rows.push(Row::Line {
                        text,
                        tone: Tone::Thinking,
                        indent: true,
                        cont,
                    });
                }
            }
            Entry::Call {
                name,
                input,
                result,
                ..
            } if depth == 0 && name == compact::NOTE_TOOL => {
                let card = note::card(
                    input,
                    result.as_ref(),
                    bubble_cols(Side::Note(0), cols),
                    self.fit.as_ref(),
                );
                rows.extend(card.rows);
                self.out.depth.resize(self.out.rows.len(), depth);
                self.bubble(self.out.starts[ix], Side::Note(card.tone));
                return;
            }
            Entry::Call {
                name,
                input,
                summary,
                result,
            } => {
                rows.push(Row::Tool {
                    entry: ix,
                    name: name.clone(),
                    summary: call_head(summary, name, room),
                    took: self
                        .open
                        .took
                        .get(&ix)
                        .map_or_else(String::new, |ms| seconds(*ms)),
                    started: result
                        .is_none()
                        .then(|| self.open.started.get(&ix).copied())
                        .flatten(),
                    mark: outcome(result.as_ref()),
                    open: unfolded,
                });
                if unfolded {
                    body(rows, input, Tone::Muted, room);
                    if let Some((content, err)) = result {
                        let tone = if *err { Tone::Error } else { Tone::Plain };
                        body(rows, content, tone, room);
                    }
                }
            }
            Entry::Result { content, is_error } => {
                let tone = if *is_error { Tone::Error } else { Tone::Plain };
                body(rows, content, tone, room);
            }
            Entry::Diff { path, hunks } => diff_rows(&mut self.out, path, hunks),
            Entry::Cost(_) => {}
            Entry::Done { text, .. } => {
                if !silent {
                    let cols = if depth == 0 {
                        bubble_cols(Side::Model, cols)
                    } else {
                        cols
                    };
                    let r = self.prose(text, Tone::Plain, 0, cols);
                    self.out.rows.extend(r);
                }
            }
            Entry::Error(m) => self.lines(m, Tone::Error, false, room),
            Entry::Warning(m) => self.lines(&format!("⚠ {m}"), Tone::Warn, false, room),
            Entry::Note(m) => self.lines(m, Tone::Muted, false, room),
            Entry::Ask {
                answer: Some(said),
                tool,
                summary,
                input,
                ..
            } => {
                rows.push(Row::Fold {
                    entry: ix,
                    label: format!("{ANSWERED}{said}"),
                    open: unfolded,
                    tone: Tone::Answered,
                });
                if unfolded {
                    let head = format!("{tool}: {summary}");
                    body(rows, &head, Tone::Muted, room);
                    body(rows, input, Tone::Muted, room);
                }
            }
            Entry::Ask {
                tool,
                summary,
                input,
                description,
                state,
                ..
            } => {
                let head = format!("{tool} asks for permission: {summary}");
                self.lines(&head, Tone::Ask, false, room);
                let rows = &mut self.out.rows;
                if !description.trim().is_empty() {
                    body(rows, description, Tone::Muted, room);
                }
                body(rows, input, Tone::Muted, room);
                let (line, tone) = state.line();
                self.lines(line, tone, false, room);
            }
            Entry::Request(r) => {
                rows.push(Row::Fold {
                    entry: ix,
                    label: r.label(),
                    open: unfolded,
                    tone: Tone::Muted,
                });
                if unfolded {
                    gate_body(rows, &r.gate, room);
                }
            }
            Entry::Child(c) => return self.card(ix, c, unfolded, depth),
            Entry::Pass { pass, undone } => {
                let summary = crate::views::memory::pass::summary(pass);
                rows.push(Row::Pass {
                    entry: ix,
                    label: if *undone {
                        format!("{summary} · {}", crate::views::memory::pass::UNDONE)
                    } else {
                        summary
                    },
                    open: unfolded,
                    undone: *undone,
                });
                if unfolded {
                    for line in crate::views::memory::pass::lines(pass) {
                        rows.extend(note::pass_line(&line, cols, self.fit.as_ref()));
                    }
                }
            }
        }
        if matches!(&**e, Entry::Text(_) | Entry::Done { .. }) {
            self.blocks_from(self.out.starts[ix]);
        }
        self.out.depth.resize(self.out.rows.len(), depth);
        if depth == 0 && !silent {
            match &**e {
                Entry::User(_) => self.bubble(self.out.starts[ix], Side::Mine),
                Entry::Text(_) | Entry::Done { .. } => {
                    self.bubble(self.out.starts[ix], Side::Model);
                }
                _ => {}
            }
        }
    }

    fn blocks_from(&mut self, from: usize) {
        let mut open: Option<(usize, String)> = None;
        for r in from..self.out.rows.len() {
            let Row::Md {
                segs,
                code: true,
                cont,
                ..
            } = &self.out.rows[r]
            else {
                self.out.blocks.extend(open.take());
                continue;
            };
            let line: String = segs.iter().map(|s| s.text.as_str()).collect();
            match (&mut open, cont) {
                (Some((_, text)), Some(lead)) => text.extend(line.chars().skip(*lead)),
                (Some((_, text)), None) => {
                    text.push('\n');
                    text.push_str(&line);
                }
                (None, _) => open = Some((r, line)),
            }
        }
        self.out.blocks.extend(open);
    }

    fn card(&mut self, ix: usize, c: &Card, open: bool, depth: usize) {
        let cols = self.cols.saturating_sub(depth * NEST_COLS);
        let row = card_row(ix, c, open, cols);
        self.out.rows.push(Row::Card(Box::new(row)));
        self.out.depth.resize(self.out.rows.len(), depth);
        if !open {
            let at = self.out.starts[ix];
            self.hide(c, at);
            return;
        }
        self.list(&c.children, depth + 1);
        if c.state == CardState::Running {
            let step = c
                .last_tool
                .as_ref()
                .map_or_else(|| "Running".to_owned(), |t| format!("Running {t}"));
            let cols = cols.saturating_sub(NEST_COLS);
            self.out.rows.push(Row::Line {
                text: cut(&step, cols.max(1)),
                tone: Tone::Muted,
                indent: false,
                cont: false,
            });
            self.out.depth.resize(self.out.rows.len(), depth + 1);
        }
    }

    fn hide(&mut self, c: &Card, at: usize) {
        for &child in &c.children {
            self.out.starts[child] = at;
            if let Entry::Child(inner) = &*self.entries[child] {
                self.hide(inner, at);
            }
        }
    }
}

pub(super) fn said(before: &[Arc<Entry>], text: &str) -> bool {
    before
        .iter()
        .rev()
        .take_while(|e| !matches!(***e, Entry::User(_)))
        .any(|e| matches!(&**e, Entry::Text(t) if t == text))
}

fn gate_body(rows: &mut Vec<Row>, g: &Gate, cols: usize) {
    match g {
        Gate::Pending => body(rows, gate::PENDING, Tone::Muted, cols),
        Gate::Missing => body(rows, gate::MISSING, Tone::Muted, cols),
        Gate::Unread(why) => body(rows, &format!("{}: {why}", gate::UNREAD), Tone::Error, cols),
        Gate::Seen { masked, body: sent } => {
            for m in masked {
                body(rows, &format!("masked: {m}"), Tone::Ask, cols);
            }
            body(rows, sent, Tone::Plain, cols);
        }
    }
}

pub(super) fn body(rows: &mut Vec<Row>, text: &str, tone: Tone, cols: usize) {
    for (line, cont) in capped(wrap(text, cols.saturating_sub(THOUGHT_LEAD))) {
        rows.push(Row::Line {
            text: line,
            tone,
            indent: true,
            cont,
        });
    }
}

fn diff_rows(out: &mut Laid, path: &str, hunks: &[Hunk]) {
    let file = out.diff_paths.len();
    out.diff_paths.push(path.to_owned());
    let (mut added, mut removed) = (0u32, 0u32);
    let header = out.rows.len();
    out.rows.push(Row::Gap);
    for (h, hunk) in hunks.iter().enumerate() {
        if h > 0 {
            out.rows.push(Row::Diff(diff::Row::Rule));
        }
        let (mut old, mut new) = (hunk.old_start, hunk.new_start);
        for raw in &hunk.lines {
            let (kind, text) = match raw.chars().next() {
                Some('+') => (LineKind::Added, &raw[1..]),
                Some('-') => (LineKind::Removed, &raw[1..]),
                Some(' ') => (LineKind::Context, &raw[1..]),
                _ => (LineKind::Context, raw.as_str()),
            };
            let no = |n: u64| u32::try_from(n).ok();
            let (o, n) = match kind {
                LineKind::Added => (None, no(new)),
                LineKind::Removed => (no(old), None),
                LineKind::Context => (no(old), no(new)),
            };
            match kind {
                LineKind::Added => {
                    added += 1;
                    new += 1;
                }
                LineKind::Removed => {
                    removed += 1;
                    old += 1;
                }
                LineKind::Context => {
                    old += 1;
                    new += 1;
                }
            }
            out.rows.push(Row::Diff(diff::Row::Line {
                kind,
                old: o,
                new: n,
                line: out.diff_lines.len(),
            }));
            out.diff_lines.push(diff::display(text));
        }
    }
    out.rows[header] = Row::Diff(diff::Row::FileHeader {
        file,
        added,
        removed,
    });
}
