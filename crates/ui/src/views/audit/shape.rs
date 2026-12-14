use crate::theme::Look;
use std::fmt::Write as _;
use std::ops::Range;
use std::sync::Arc;

use mono_agents::audit::{Hit, Kind};
use mono_git::parse::diff::LineKind;
use serde_json::Value;

use super::model::{LINE_MAX, line_ranges, outcome_tone};
use crate::theme;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Section {
    Gateway,
    #[default]
    Command,
    Timeline,
    Rules,
}

const GATEWAY: [Kind; 3] = [Kind::Request, Kind::Response, Kind::Redaction];
const COMMAND: [Kind; 13] = [
    Kind::Command,
    Kind::Output,
    Kind::FileRead,
    Kind::FileWrite,
    Kind::ToolCall,
    Kind::ToolResult,
    Kind::Policy,
    Kind::Net,
    Kind::SecretUse,
    Kind::Child,
    Kind::Thinking,
    Kind::Text,
    Kind::Audit,
];

impl Section {
    pub(crate) const ALL: [Section; 4] = [
        Section::Gateway,
        Section::Command,
        Section::Timeline,
        Section::Rules,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Section::Gateway => "Gateway API",
            Section::Command => "Command",
            Section::Timeline => "Timeline",
            Section::Rules => "Rules",
        }
    }

    pub(crate) fn kinds(self) -> &'static [Kind] {
        match self {
            Section::Gateway => &GATEWAY,
            Section::Command => &COMMAND,
            Section::Timeline | Section::Rules => &[],
        }
    }

    pub(crate) fn every(self) -> Vec<Kind> {
        match self {
            Section::Gateway => vec![Kind::Request, Kind::Response],
            s => s.kinds().to_vec(),
        }
    }

    pub(crate) fn of(kind: &str) -> Section {
        if traffic(kind) {
            Section::Gateway
        } else {
            Section::Command
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RowChip {
    pub(crate) label: String,
    pub(crate) tone: u32,
    pub(crate) keep: bool,
}

fn traffic(kind: &str) -> bool {
    GATEWAY.iter().any(|k| k.as_str() == kind)
}

pub(crate) fn source_label(source: &str) -> Option<&'static str> {
    match source {
        "shim" => Some("command console"),
        "pre_hook" => Some("pre hook"),
        "post_hook" => Some("post hook"),
        "gate" => Some("gate"),
        "secret" => Some("broker"),
        "transcript" => Some("transcript"),
        "engineer" => Some("engineer"),
        "app" => Some("app"),
        _ => None,
    }
}

pub(crate) fn decision(l: Look, hit: &Hit) -> (String, u32) {
    let o = hit.outcome.as_str();
    match o {
        "denied" => ("Deny".into(), theme::REMOVED),
        "masked" => ("Mask".into(), theme::MODIFIED),
        "allowed" if hit.hits.unwrap_or(0) > 0 => ("Mask".into(), theme::MODIFIED),
        "allowed" => ("Allow".into(), theme::ADDED),
        "error" => ("Error".into(), theme::ERROR),
        _ => match o.strip_prefix("status:") {
            Some(code) if code.starts_with('2') => (code.to_owned(), l.ink_muted()),
            Some(code) => (code.to_owned(), theme::REMOVED),
            None => (o.replace(':', " "), outcome_tone(l, o)),
        },
    }
}

fn program(subject: &str) -> Option<String> {
    let argv = argv(subject)?;
    let first = argv.first()?;
    Some(first.rsplit('/').next().unwrap_or(first).to_owned())
}

pub(crate) fn method(hit: &Hit) -> Option<String> {
    let hooked = matches!(hit.source.as_str(), "pre_hook" | "post_hook");
    match Kind::parse(&hit.kind)? {
        Kind::Request => hit
            .subject
            .split_whitespace()
            .next()
            .filter(|m| m.chars().all(|c| c.is_ascii_uppercase()))
            .map(str::to_owned),
        Kind::Redaction => hit.policy_rule.clone(),
        Kind::Response => None,
        _ if hit.tool.is_some() => hit.tool.clone(),
        Kind::Command | Kind::Output if hooked => Some("Bash".into()),
        Kind::Command | Kind::Output => program(&hit.subject),
        Kind::FileRead => Some("Read".into()),
        Kind::FileWrite => Some("Write".into()),
        _ => None,
    }
}

pub(crate) fn row_chips(
    l: Look,
    hit: &Hit,
    project: Option<&str>,
    domain: Option<&str>,
) -> Vec<RowChip> {
    let mut out = Vec::new();
    let mut push = |label: String, tone: u32, keep: bool| out.push(RowChip { label, tone, keep });
    if traffic(&hit.kind)
        && let Some(d) = domain
    {
        push(d.to_owned(), l.ink_muted(), false);
    }
    if let Some(p) = project {
        push(p.to_owned(), l.ink_muted(), false);
    }
    if let Some(s) = source_label(&hit.source) {
        push(s.to_owned(), l.ink_muted(), false);
    }
    let (label, tone) = decision(l, hit);
    push(label, tone, true);
    if let Some(m) = method(hit) {
        push(m, l.ink(), true);
    }
    out
}

pub(crate) fn fit_chips(widths: &[(f32, bool)], room: f32, least: f32, gap: f32) -> Vec<bool> {
    let used = |shown: &[bool]| -> f32 {
        widths
            .iter()
            .zip(shown)
            .filter(|(_, s)| **s)
            .map(|((w, _), _)| w + gap)
            .sum()
    };
    let mut shown: Vec<bool> = widths.iter().map(|(_, keep)| *keep).collect();
    for ix in (0..widths.len()).rev() {
        if shown[ix] {
            continue;
        }
        shown[ix] = true;
        if room - used(&shown) < least {
            shown[ix] = false;
        }
    }
    shown
}

pub(crate) fn size_text(bytes: u64) -> String {
    const K: u64 = 1024;
    if bytes < K {
        format!("{bytes} B")
    } else if bytes < K * K {
        format!("{} KB", bytes.div_ceil(K))
    } else {
        let tenths = bytes * 10 / (K * K);
        format!("{}.{} MB", tenths / 10, tenths % 10)
    }
}

pub(crate) fn argv(subject: &str) -> Option<Vec<String>> {
    serde_json::from_str::<Vec<String>>(subject.trim()).ok()
}

pub(crate) fn argv_line(argv: &[String]) -> String {
    argv.iter()
        .map(|a| {
            if a.is_empty() || a.chars().any(char::is_whitespace) {
                format!("'{a}'")
            } else {
                a.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn summary_folded(hit: &Hit, fold: Option<&super::model::Fold>) -> String {
    let base = summary(hit);
    let Some(f) = fold else {
        return base;
    };
    let mut parts = vec![base];
    if let Some(s) = &f.status {
        let back = f
            .back
            .map(|b| format!(" ← {}", size_text(b)))
            .unwrap_or_default();
        parts.push(format!("{s}{back}"));
    }
    if f.masks > 0 {
        parts.push(format!("{} masked", f.masks));
    }
    parts.join(" · ")
}

pub(crate) fn summary(hit: &Hit) -> String {
    let size = hit.wire_bytes.map(size_text);
    let line = match Kind::parse(&hit.kind) {
        Some(Kind::Request) => {
            let path = hit
                .subject
                .split_once(' ')
                .map_or(hit.subject.as_str(), |(_, p)| p);
            let mut parts = vec![path.to_owned()];
            parts.extend(size);
            match hit.hits.unwrap_or(0) {
                0 => {}
                1 => parts.push("1 hit".into()),
                n => parts.push(format!("{n} hits")),
            }
            parts.join(" · ")
        }
        Some(Kind::Response) => {
            let status = hit.outcome.replace(':', " ");
            size.map_or(status.clone(), |s| format!("{status} · {s}"))
        }
        _ => argv(&hit.subject).map_or_else(|| hit.subject.clone(), |a| argv_line(&a)),
    };
    line.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(crate) fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let host = rest.split(['/', '?', '#']).next()?;
    (!host.is_empty()).then(|| host.to_owned())
}

const BREAK_DEPTH: usize = 6;

pub(crate) fn json_lines(text: &str) -> Vec<(usize, usize)> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let (mut start, mut depth, mut i, mut quoted) = (0, 0usize, 0, false);
    while i < b.len() {
        let c = b[i];
        let mut cut = false;
        if quoted {
            if c == b'\\' {
                let rest = &text[i + 1..];
                let next = rest.chars().next().map_or(0, char::len_utf8);
                i += 1 + next;
                if rest.starts_with('n') {
                    push_line(text, start, i, &mut out);
                    start = i;
                }
                continue;
            }
            quoted = c != b'"';
        } else {
            match c {
                b'"' => quoted = true,
                b'{' | b'[' => {
                    depth += 1;
                    cut = depth <= BREAK_DEPTH;
                }
                b'}' | b']' => depth = depth.saturating_sub(1),
                b',' => cut = depth <= BREAK_DEPTH,
                b'\n' => {
                    push_line(text, start, i, &mut out);
                    start = i + 1;
                }
                _ => {}
            }
        }
        i += 1;
        if cut {
            push_line(text, start, i, &mut out);
            start = i;
        }
    }
    if start < text.len() || out.is_empty() {
        push_line(text, start, text.len(), &mut out);
    }
    out
}

fn push_line(text: &str, a: usize, b: usize, out: &mut Vec<(usize, usize)>) {
    let mut from = a;
    while b - from > LINE_MAX {
        let mut end = from + LINE_MAX;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        out.push((from, end));
        from = end;
    }
    if b > from || a == b {
        out.push((from, b));
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RuleHit {
    pub(crate) rule: String,
    pub(crate) action: String,
    pub(crate) start: usize,
    pub(crate) len: usize,
    pub(crate) class: usize,
    pub(crate) part: String,
    pub(crate) tool_use_id: Option<String>,
    pub(crate) excerpt: String,
}

impl RuleHit {
    pub(crate) fn of(v: &Value) -> Option<Self> {
        let n = |k: &str| {
            v[k].as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .unwrap_or(0)
        };
        let s = |k: &str| v[k].as_str().unwrap_or_default().to_owned();
        Some(Self {
            rule: v["rule"].as_str()?.to_owned(),
            action: s("action"),
            start: n("start"),
            len: n("len"),
            class: n("class"),
            part: s("part"),
            tool_use_id: v["tool_use_id"].as_str().map(str::to_owned),
            excerpt: s("excerpt"),
        })
    }

    pub(crate) fn tone(&self) -> u32 {
        action_tone(&self.action)
    }

    pub(crate) fn line(&self) -> String {
        let mut s = format!("{} · {} · @{}", self.rule, self.action, self.start);
        if !self.excerpt.is_empty() {
            s.push_str(" · ");
            s.push_str(&self.excerpt.replace('\n', " "));
        }
        s
    }
}

pub(crate) fn action_tone(action: &str) -> u32 {
    match action {
        "deny" | "denied" => theme::REMOVED,
        "allow" | "allowed" => theme::ADDED,
        _ => theme::MODIFIED,
    }
}

pub(crate) fn hits_in(v: &Value) -> Vec<RuleHit> {
    v["hits"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(RuleHit::of)
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Mark {
    pub(crate) range: Range<usize>,
    pub(crate) tone: u32,
    pub(crate) rule: String,
    pub(crate) kept: bool,
}

pub(crate) fn place(text: &str, lines: &[(usize, usize)], hits: &[RuleHit]) -> Vec<Vec<Mark>> {
    let mut out = vec![Vec::new(); lines.len()];
    for h in hits {
        let (a, b) = (h.start, h.start.saturating_add(h.len));
        let off = b > text.len() || !text.is_char_boundary(a) || !text.is_char_boundary(b);
        if h.len == 0 || off {
            continue;
        }
        let first = lines.partition_point(|&(_, end)| end <= a);
        for (ix, &(la, lb)) in lines.iter().enumerate().skip(first) {
            if la >= b {
                break;
            }
            let (s, e) = (a.max(la), b.min(lb));
            if s < e {
                out[ix].push(Mark {
                    range: s - la..e - la,
                    tone: h.tone(),
                    rule: h.rule.clone(),
                    kept: h.action == "allow",
                });
            }
        }
    }
    for marks in &mut out {
        marks.sort_by_key(|m| m.range.start);
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Change {
    Gap,
    Line {
        kind: LineKind,
        number: usize,
        text: String,
        tints: Vec<(Range<usize>, u32)>,
    },
}

pub(crate) fn changed(text: &str, lines: &[(usize, usize)], marks: &[Vec<Mark>]) -> Vec<Change> {
    let mut out = Vec::new();
    let mut last: Option<usize> = None;
    for (ix, (&(a, b), ms)) in lines.iter().zip(marks).enumerate() {
        let ms: Vec<&Mark> = ms.iter().filter(|m| !m.kept).collect();
        if ms.is_empty() {
            continue;
        }
        if last.is_some_and(|l| l + 1 != ix) {
            out.push(Change::Gap);
        }
        last = Some(ix);
        let line = &text[a..b];
        let (mut was, mut tints, mut at) = (String::new(), Vec::new(), 0);
        for m in &ms {
            if m.range.start < at {
                continue;
            }
            was.push_str(&line[at..m.range.start]);
            let name = format!("‹{}›", m.rule);
            tints.push((was.len()..was.len() + name.len(), theme::REMOVED));
            was.push_str(&name);
            at = m.range.end;
        }
        was.push_str(&line[at..]);
        out.push(Change::Line {
            kind: LineKind::Removed,
            number: ix + 1,
            text: was,
            tints,
        });
        out.push(Change::Line {
            kind: LineKind::Added,
            number: ix + 1,
            text: line.to_owned(),
            tints: ms.iter().map(|m| (m.range.clone(), theme::ADDED)).collect(),
        });
    }
    out
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Block {
    pub(crate) text: Arc<str>,
    pub(crate) lines: Vec<(usize, usize)>,
    pub(crate) marks: Vec<Vec<Mark>>,
}

impl Block {
    pub(crate) fn plain(text: &str, hits: &[RuleHit]) -> Self {
        Self::with(text, line_ranges(text), hits)
    }

    pub(crate) fn json(text: &str, hits: &[RuleHit]) -> Self {
        Self::with(text, json_lines(text), hits)
    }

    fn with(text: &str, lines: Vec<(usize, usize)>, hits: &[RuleHit]) -> Self {
        if text.is_empty() {
            return Self::default();
        }
        let marks = place(text, &lines, hits);
        Self {
            text: Arc::from(text),
            lines,
            marks,
        }
    }

    #[cfg(test)]
    pub(crate) fn line(&self, ix: usize) -> &str {
        self.lines
            .get(ix)
            .and_then(|&(a, b)| self.text.get(a..b))
            .unwrap_or_default()
    }

    pub(crate) fn changed(&self) -> Vec<Change> {
        changed(&self.text, &self.lines, &self.marks)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Answer {
    pub(crate) thinking: String,
    pub(crate) thinking_hits: Vec<RuleHit>,
    pub(crate) text: String,
    pub(crate) hits: Vec<RuleHit>,
    pub(crate) tools: Vec<Range<usize>>,
}

const BLOCK_GAP: &str = "\n\n";

struct Part {
    thinking: bool,
    id: Option<String>,
    at: usize,
    text: String,
}

pub(crate) fn answer(payload: &Value) -> Answer {
    let mut out = Answer::default();
    let mut out_tools = Vec::new();
    let mut parts = Vec::new();
    for b in payload["blocks"].as_array().into_iter().flatten() {
        let kind = b["kind"].as_str().unwrap_or_default();
        let text = b["text"].as_str().unwrap_or_default();
        let thinking = kind.contains("thinking");
        let into = if thinking {
            &mut out.thinking
        } else {
            &mut out.text
        };
        if !into.is_empty() {
            into.push_str(BLOCK_GAP);
        }
        if kind == "tool_use" {
            into.push_str(b["name"].as_str().unwrap_or("tool"));
            into.push(' ');
        }
        if kind == "tool_use" && !thinking {
            out_tools.push(into.len()..into.len() + text.len());
        }
        parts.push(Part {
            thinking,
            id: b["id"].as_str().map(str::to_owned),
            at: into.len(),
            text: text.to_owned(),
        });
        into.push_str(text);
    }
    out.tools = out_tools;
    for h in hits_in(payload) {
        let masks = |p: &Part| {
            p.text
                .get(h.start..h.start + h.len)
                .is_some_and(|s| !s.is_empty() && s.bytes().all(|c| c == b'*'))
        };
        let part = match &h.tool_use_id {
            Some(id) => parts.iter().find(|p| p.id.as_deref() == Some(id)),
            None => parts.iter().find(|p| masks(p)),
        };
        let Some(p) = part else { continue };
        let moved = RuleHit {
            start: h.start + p.at,
            ..h
        };
        if p.thinking {
            out.thinking_hits.push(moved);
        } else {
            out.hits.push(moved);
        }
    }
    out
}

pub(crate) fn pattern_of(text: &str) -> String {
    let mut out = String::new();
    let mut run = String::new();
    let flush = |run: &mut String, out: &mut String| {
        if run.is_empty() {
            return;
        }
        let n = run.chars().count();
        if run.chars().all(|c| c.is_ascii_digit()) {
            let _ = write!(out, "\\d{{{n}}}");
        } else if run.chars().any(|c| c.is_ascii_digit()) {
            let _ = write!(out, "[A-Za-z0-9]{{{n}}}");
        } else {
            out.push_str(&regex_escape(run));
        }
        run.clear();
    };
    for c in text.chars() {
        if c.is_ascii_alphanumeric() {
            run.push(c);
        } else {
            flush(&mut run, &mut out);
            out.push_str(&regex_escape(&c.to_string()));
        }
    }
    flush(&mut run, &mut out);
    out
}

fn regex_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if "\\.+*?()|[]{}^$".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

pub(crate) fn free_id(taken: &[&str], base: &str) -> String {
    (1..=taken.len() + 1)
        .map(|n| format!("{base}-{n}"))
        .find(|id| !taken.contains(&id.as_str()))
        .unwrap_or_else(|| base.to_owned())
}

#[cfg(test)]
mod tests;
