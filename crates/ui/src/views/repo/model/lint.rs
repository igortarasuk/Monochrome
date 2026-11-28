use std::collections::HashMap;
use std::sync::Arc;

use mono_core::diagnostics::{Diagnostic, Severity, Tool};
use mono_git::state::Snapshot;

use super::panels::STALE;
use super::{Effect, RepoModel};
use crate::icons::ui::Ui;
use crate::theme;

const TIP_LINES: usize = 6;
pub(crate) const LINTING: &str = "Linting…";
pub(crate) const NO_LINTER: &str = "No linter applies to this project";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Trigger {
    Open,
    Commit,
    Palette,
    Settings,
    Refresh,
    Snapshot,
}

impl Trigger {
    pub(crate) fn vulns(self) -> bool {
        self == Trigger::Commit
    }

    pub(crate) fn scope(self) -> LintScope {
        match self {
            Trigger::Commit | Trigger::Snapshot => LintScope::Changed,
            Trigger::Open | Trigger::Palette | Trigger::Settings | Trigger::Refresh => {
                LintScope::All
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LintScope {
    Files(Vec<String>),
    Changed,
    All,
}

impl LintScope {
    fn join(self, other: LintScope) -> LintScope {
        match (self, other) {
            (LintScope::All, _) | (_, LintScope::All) => LintScope::All,
            (LintScope::Changed, _) | (_, LintScope::Changed) => LintScope::Changed,
            (LintScope::Files(mut a), LintScope::Files(b)) => {
                a.extend(b);
                a.sort();
                a.dedup();
                LintScope::Files(a)
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LintAsk {
    pub vulns: bool,
    pub scope: LintScope,
    pub seq: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ToolStatus {
    Skipped,
    Unsupported,
    Failed(String),
    Ran,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LintEnd {
    pub ticket: u64,
    pub seq: u64,
    pub files: Option<Vec<String>>,
    pub asked: Vec<Tool>,
    pub enabled: Vec<Tool>,
    pub statuses: Vec<(Tool, ToolStatus)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MarkRange {
    pub col: Option<usize>,
    pub severity: Severity,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LineMark {
    pub line: usize,
    pub severity: Severity,
    pub text: String,
    pub ranges: Vec<MarkRange>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct LintCounts {
    pub errors: usize,
    pub warnings: usize,
}

impl LintCounts {
    pub(crate) fn of<'a>(found: impl IntoIterator<Item = &'a Diagnostic>) -> Self {
        found.into_iter().fold(Self::default(), |mut c, d| {
            match d.severity {
                Severity::Error => c.errors += 1,
                Severity::Warning => c.warnings += 1,
                Severity::Info => {}
            }
            c
        })
    }

    #[cfg(test)]
    pub(crate) fn any(self) -> bool {
        self.errors + self.warnings > 0
    }
}

pub(crate) fn severity_tone(s: Severity) -> u32 {
    match s {
        Severity::Error => theme::ERROR,
        Severity::Warning => theme::MODIFIED,
        Severity::Info => theme::INFO,
    }
}

pub(crate) fn severity_icon(s: Severity) -> Ui {
    match s {
        Severity::Error => Ui::XCircle,
        Severity::Warning => Ui::Warning,
        Severity::Info => Ui::Info,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ProblemRow {
    Tool {
        tool: Tool,
        text: String,
        tone: u32,
    },
    Item {
        rel: String,
        line: u32,
        col: Option<u32>,
        severity: Severity,
        code: String,
        message: String,
        url: Option<String>,
    },
}

impl ProblemRow {
    pub(crate) fn label(&self) -> String {
        match self {
            ProblemRow::Tool { tool, text, .. } => format!("{} · {text}", tool.binary()),
            ProblemRow::Item {
                rel, code, message, ..
            } => {
                let at = format!("{rel}:{}", self.place());
                if code.is_empty() {
                    format!("{at}  {message}")
                } else {
                    format!("{at}  {code}  {message}")
                }
            }
        }
    }

    pub(crate) fn place(&self) -> String {
        match self {
            ProblemRow::Item {
                line, col: Some(c), ..
            } => format!("{line}:{c}"),
            ProblemRow::Item { line, .. } => line.to_string(),
            ProblemRow::Tool { .. } => String::new(),
        }
    }
}

fn outcome_text(status: Option<&ToolStatus>, count: usize) -> (String, u32) {
    let counted = match count {
        0 => "no problems".to_owned(),
        1 => "1 problem".to_owned(),
        n => format!("{n} problems"),
    };
    match status {
        Some(ToolStatus::Skipped) => (
            "skipped: not found on the app's PATH".to_owned(),
            theme::TEXT_MUTED,
        ),
        Some(ToolStatus::Unsupported) => ("unsupported".to_owned(), theme::TEXT_MUTED),
        Some(ToolStatus::Failed(why)) => (format!("failed: {why}"), theme::ERROR),
        Some(ToolStatus::Ran) | None => (counted, theme::TEXT_MUTED),
    }
}

pub(crate) fn problem_rows(
    found: &[Diagnostic],
    statuses: &[(Tool, ToolStatus)],
) -> Vec<ProblemRow> {
    let mut out = Vec::new();
    for tool in Tool::ALL {
        let status = statuses.iter().find(|(t, _)| *t == tool).map(|(_, s)| s);
        let mine: Vec<&Diagnostic> = found.iter().filter(|d| d.tool == tool).collect();
        if mine.is_empty() && status.is_none() {
            continue;
        }
        let (text, tone) = outcome_text(status, mine.len());
        out.push(ProblemRow::Tool { tool, text, tone });
        out.extend(mine.into_iter().map(|d| ProblemRow::Item {
            rel: d.path.to_string_lossy().into_owned(),
            line: d.line,
            col: d.col,
            severity: d.severity,
            code: d.code.clone(),
            message: d.message.clone(),
            url: d.url.clone(),
        }));
    }
    out
}

fn tip_line(d: &Diagnostic) -> String {
    if d.code.is_empty() {
        format!("{}: {}", d.tool.binary(), d.message)
    } else {
        format!("{} {}: {}", d.tool.binary(), d.code, d.message)
    }
}

pub(crate) fn line_marks(found: &[&Diagnostic]) -> Vec<LineMark> {
    let mut sorted: Vec<&Diagnostic> = found.to_vec();
    sorted.sort_by_key(|d| d.line);
    let mut out: Vec<LineMark> = Vec::new();
    let mut at = 0;
    while at < sorted.len() {
        let line = sorted[at].line;
        let end = sorted[at..].partition_point(|d| d.line == line) + at;
        let group = &sorted[at..end];
        let severity = group.iter().map(|d| d.severity).min();
        let mut lines: Vec<String> = group.iter().take(TIP_LINES).map(|d| tip_line(d)).collect();
        if group.len() > TIP_LINES {
            lines.push(format!("… and {} more", group.len() - TIP_LINES));
        }
        let mut ranges: Vec<MarkRange> = group
            .iter()
            .map(|d| MarkRange {
                col: d.col.and_then(|c| usize::try_from(c.max(1) - 1).ok()),
                severity: d.severity,
            })
            .collect();
        ranges.sort_by_key(|r| std::cmp::Reverse(r.severity));
        out.push(LineMark {
            line: usize::try_from(line.max(1) - 1).unwrap_or(0),
            severity: severity.unwrap_or(Severity::Info),
            text: lines.join("\n"),
            ranges,
        });
        at = end;
    }
    out
}

pub(crate) fn worst_in(marks: &[LineMark], from: usize, to: usize) -> Option<&LineMark> {
    let first = marks.partition_point(|m| m.line < from);
    marks[first..]
        .iter()
        .take_while(|m| m.line <= to)
        .min_by_key(|m| m.severity)
}

pub(crate) fn merge_statuses(old: &[(Tool, ToolStatus)], end: &LintEnd) -> Vec<(Tool, ToolStatus)> {
    let pick =
        |list: &[(Tool, ToolStatus)], tool: Tool| list.iter().find(|(t, _)| *t == tool).cloned();
    Tool::ALL
        .into_iter()
        .filter(|t| end.enabled.contains(t))
        .filter_map(|t| {
            pick(&end.statuses, t).or_else(|| {
                let kept = !end.asked.contains(&t);
                pick(old, t).filter(|_| kept)
            })
        })
        .collect()
}

#[derive(Debug, Default)]
struct FileLint {
    marks: Vec<LineMark>,
    #[cfg(test)]
    counts: LintCounts,
}

#[derive(Debug, Default)]
pub(super) struct Lint {
    running: bool,
    again: Option<(bool, LintScope)>,
    next: u64,
    stale: HashMap<String, u64>,
    stale_all: Option<u64>,
    found: Option<(u64, Arc<Vec<Diagnostic>>)>,
    statuses: (u64, Vec<(Tool, ToolStatus)>),
    files: HashMap<String, FileLint>,
    totals: LintCounts,
    rows: Vec<ProblemRow>,
    #[cfg(test)]
    folded: bool,
    scanned: bool,
}

impl Lint {
    fn rebuild(&mut self) {
        let empty = Vec::new();
        let found = self.found.as_ref().map_or(&empty, |(_, d)| d.as_ref());
        let mut by_file: HashMap<String, Vec<&Diagnostic>> = HashMap::new();
        for d in found {
            by_file
                .entry(d.path.to_string_lossy().into_owned())
                .or_default()
                .push(d);
        }
        self.files = by_file
            .into_iter()
            .map(|(rel, list)| {
                let marks = line_marks(&list);
                let file = FileLint {
                    marks,
                    #[cfg(test)]
                    counts: LintCounts::of(list.iter().copied()),
                };
                (rel, file)
            })
            .collect();
        self.totals = LintCounts::of(found);
        self.rows = problem_rows(found, &self.statuses.1);
    }
}

impl RepoModel {
    pub(crate) fn lint_marks(&self, rel: &str) -> &[LineMark] {
        self.lint.files.get(rel).map_or(&[], |f| f.marks.as_slice())
    }

    pub(crate) fn lint_marks_shown(&self, rel: &str) -> &[LineMark] {
        let dirty = self
            .editors
            .model(rel)
            .is_some_and(mono_core::editor::EditorModel::is_dirty);
        let stale = self.lint.stale_all.is_some() || self.lint.stale.contains_key(rel);
        if dirty || stale {
            &[]
        } else {
            self.lint_marks(rel)
        }
    }

    pub(crate) fn lint_message(&self, rel: &str, line: usize) -> Option<(Severity, &str)> {
        let marks = self.lint_marks_shown(rel);
        let at = marks.binary_search_by_key(&line, |m| m.line).ok()?;
        let mark = &marks[at];
        Some((mark.severity, mark.text.lines().next().unwrap_or_default()))
    }

    #[cfg(test)]
    pub(crate) fn lint_counts(&self, rel: &str) -> LintCounts {
        self.lint
            .files
            .get(rel)
            .map_or_else(Default::default, |f| f.counts)
    }

    pub(crate) fn lint_totals(&self) -> LintCounts {
        self.lint.totals
    }

    #[cfg(test)]
    pub(crate) fn tool_status(&self, tool: Tool) -> Option<&ToolStatus> {
        self.lint
            .statuses
            .1
            .iter()
            .find(|(t, _)| *t == tool)
            .map(|(_, s)| s)
    }

    pub(crate) fn problem_rows(&self) -> &[ProblemRow] {
        &self.lint.rows
    }

    pub(crate) fn problems_generation(&self) -> u64 {
        self.lint.found.as_ref().map_or(0, |(g, _)| *g)
    }

    #[cfg(test)]
    pub(crate) fn problems_open(&self) -> bool {
        !self.lint.folded
    }

    pub(crate) fn lint_running(&self) -> bool {
        self.lint.running
    }

    pub(crate) fn lint_note(&self) -> Option<&'static str> {
        if !self.lint.rows.is_empty() {
            return None;
        }
        if self.lint.running {
            return Some(LINTING);
        }
        (self.lint.scanned && self.lint.statuses.1.is_empty()).then_some(NO_LINTER)
    }

    pub(super) fn lint_trigger(&mut self, why: Trigger) -> Vec<Effect> {
        self.lint_ask(why.vulns(), why.scope())
    }

    fn lint_ask(&mut self, vulns: bool, scope: LintScope) -> Vec<Effect> {
        if self.lint.running {
            self.lint.again = Some(match self.lint.again.take() {
                Some((v, s)) => (v || vulns, s.join(scope)),
                None => (vulns, scope),
            });
            return Vec::new();
        }
        self.lint.running = true;
        let seq = self.lint.next;
        self.lint.next += 1;
        vec![Effect::Lint(LintAsk { vulns, scope, seq })]
    }

    pub(super) fn lint_saved(&mut self, rel: &str) -> Vec<Effect> {
        self.lint.stale.insert(rel.to_owned(), self.lint.next);
        self.lint_ask(false, LintScope::Files(vec![rel.to_owned()]))
    }

    pub(super) fn lint_reloaded(&mut self, rel: &str) {
        self.lint.stale.insert(rel.to_owned(), self.lint.next);
    }

    pub(super) fn lint_snapshot(
        &mut self,
        snap: &Snapshot,
        prev: Option<&Snapshot>,
    ) -> Vec<Effect> {
        let Some(prev) = prev else {
            return Vec::new();
        };
        if prev.head != snap.head {
            self.lint.stale_all = Some(self.lint.next);
        }
        self.lint_trigger(Trigger::Snapshot)
    }

    pub(super) fn lint_done(&mut self, end: Option<Box<LintEnd>>) -> Vec<Effect> {
        self.lint.running = false;
        if let Some(end) = end.filter(|e| e.ticket >= self.lint.statuses.0) {
            self.lint.scanned = true;
            self.lint.statuses = (end.ticket, merge_statuses(&self.lint.statuses.1, &end));
            self.lint_fresh(end.seq, end.files.as_deref());
            self.lint.rebuild();
        }
        match self.lint.again.take() {
            Some((vulns, scope)) => self.lint_ask(vulns, scope),
            None => Vec::new(),
        }
    }

    fn lint_fresh(&mut self, seq: u64, files: Option<&[String]>) {
        match files {
            None => {
                self.lint.stale.retain(|_, since| *since > seq);
                if self.lint.stale_all.is_some_and(|since| since <= seq) {
                    self.lint.stale_all = None;
                }
            }
            Some(list) => self
                .lint
                .stale
                .retain(|rel, since| *since > seq || !list.contains(rel)),
        }
    }

    pub(super) fn set_diagnostics(&mut self, entry: Option<(u64, Arc<Vec<Diagnostic>>)>) {
        match entry {
            Some((g, _)) if self.lint.found.as_ref().is_some_and(|(old, _)| g < *old) => {}
            other => {
                self.lint.found = other;
                self.lint.rebuild();
            }
        }
    }

    #[cfg(test)]
    pub(super) fn toggle_problems(&mut self) {
        self.lint.folded = !self.lint.folded;
    }

    pub(super) fn open_problem(
        &mut self,
        generation: u64,
        rel: &str,
        (line, col): (u32, Option<u32>),
    ) -> Vec<Effect> {
        if generation != self.problems_generation() {
            self.set_notice(STALE);
            return Vec::new();
        }
        self.open_at_col(rel, line, col.unwrap_or(1))
    }

    pub(super) fn open_problem_url(&mut self, generation: u64, url: String) -> Vec<Effect> {
        let known = self.lint.found.as_ref().is_some_and(|(g, d)| {
            *g == generation && d.iter().any(|d| d.url.as_deref() == Some(url.as_str()))
        });
        if !known {
            self.set_notice(STALE);
            return Vec::new();
        }
        self.open_url(url)
    }
}

#[cfg(test)]
mod tests;
