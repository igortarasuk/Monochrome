use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use mono_git::search::{Hit, Query, Replaced};

use super::{Effect, Focus, Gen, RepoModel, Tab};

const CONTEXT: u32 = 2;
pub(crate) const REVEAL: u32 = 10;
const CONTEXT_CAP: usize = 200;
const LINE_CHARS: usize = 500;
pub(crate) const MAX_HITS: usize = 10_000;
pub(crate) const STALE: &str = "the files changed since this search: search again";
pub(crate) const SEARCH_FIRST: &str = "search first: the results are not for this query";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Toggle {
    Case,
    Word,
    Pattern,
    Filters,
    Replace,
}

impl Toggle {
    pub(crate) const ALL: [Toggle; 5] = [
        Toggle::Filters,
        Toggle::Replace,
        Toggle::Pattern,
        Toggle::Case,
        Toggle::Word,
    ];

    pub(crate) fn title(self) -> &'static str {
        match self {
            Toggle::Filters => "Include/exclude paths",
            Toggle::Replace => "Find and replace",
            Toggle::Pattern => "Match with regular expressions",
            Toggle::Case => "Match case",
            Toggle::Word => "Match whole words",
        }
    }

    pub(crate) fn chip(self) -> &'static str {
        match self {
            Toggle::Case => "Aa",
            Toggle::Word => "wd",
            Toggle::Pattern => ".*",
            Toggle::Filters => "Filters",
            Toggle::Replace => "Replace",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum SearchField {
    Query,
    Include,
    Exclude,
    Replace,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Fields {
    pub text: String,
    pub case: bool,
    pub word: bool,
    pub pattern: bool,
    pub include: String,
    pub exclude: String,
}

pub(crate) fn globs(s: &str) -> Vec<String> {
    s.split(',')
        .map(str::trim)
        .filter(|g| !g.is_empty())
        .map(str::to_owned)
        .collect()
}

impl Fields {
    pub(crate) fn query(&self) -> Query {
        Query {
            text: self.text.clone(),
            case_sensitive: self.case,
            whole_word: self.word,
            pattern: self.pattern,
            include: globs(&self.include),
            exclude: globs(&self.exclude),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Span {
    pub line: u32,
    pub col: u32,
    pub len: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct FileHits {
    pub path: String,
    pub spans: Vec<Span>,
    pub lines: BTreeMap<u32, String>,
    pub total: u32,
    pub crumb: Option<String>,
}

impl FileHits {
    pub(crate) fn spans_on(&self, line: u32) -> &[Span] {
        let from = self.spans.partition_point(|s| s.line < line);
        let to = self.spans.partition_point(|s| s.line <= line);
        &self.spans[from..to]
    }

    pub(crate) fn excerpts(&self) -> Vec<(u32, u32)> {
        let mut runs: Vec<(u32, u32)> = Vec::new();
        for n in self.lines.keys() {
            match runs.last_mut() {
                Some((_, last)) if *last + 1 == *n => *last = *n,
                _ => runs.push((*n, *n)),
            }
        }
        runs
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Results {
    pub fields: Fields,
    pub files: Vec<FileHits>,
    pub stopped: bool,
}

impl Results {
    pub(crate) fn hits(&self) -> usize {
        self.files.iter().map(|f| f.spans.len()).sum()
    }

    pub(crate) fn locate(&self, mut n: usize) -> Option<(usize, usize)> {
        for (ix, f) in self.files.iter().enumerate() {
            if n < f.spans.len() {
                return Some((ix, n));
            }
            n -= f.spans.len();
        }
        None
    }

    pub(crate) fn number_of(&self, path: &str, line: u32, col: u32) -> Option<usize> {
        let mut before = 0;
        for f in &self.files {
            if f.path == path {
                let k = f
                    .spans
                    .iter()
                    .position(|s| s.line == line && (col == 0 || s.col == col))?;
                return Some(before + k);
            }
            before += f.spans.len();
        }
        None
    }

    fn file(&self, path: &str) -> Option<usize> {
        self.files.iter().position(|f| f.path == path)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Row {
    File(usize),
    Line { file: usize, line: u32 },
    Edge { file: usize, above: bool, line: u32 },
}

pub(crate) fn rows<S: std::hash::BuildHasher>(
    files: &[FileHits],
    collapsed: &HashSet<String, S>,
) -> Vec<Row> {
    let mut out = Vec::new();
    for (file, f) in files.iter().enumerate() {
        out.push(Row::File(file));
        if collapsed.contains(&f.path) {
            continue;
        }
        for (first, last) in f.excerpts() {
            if first > 1 && f.total > 0 {
                out.push(Row::Edge {
                    file,
                    above: true,
                    line: first,
                });
            }
            out.extend((first..=last).map(|line| Row::Line { file, line }));
            if last < f.total {
                out.push(Row::Edge {
                    file,
                    above: false,
                    line: last,
                });
            }
        }
    }
    out
}

#[derive(Debug, Default)]
pub(crate) struct SearchOut {
    pub results: Results,
    pub rows: Vec<Row>,
}

fn shown(piece: &str) -> String {
    let line = piece
        .strip_suffix('\n')
        .map_or(piece, |l| l.strip_suffix('\r').unwrap_or(l));
    line.chars().take(LINE_CHARS).collect()
}

pub(crate) fn context_lines(text: &str, hit_lines: &[u32]) -> (BTreeMap<u32, String>, u32) {
    let all: Vec<&str> = text.split_inclusive('\n').collect();
    let total = u32::try_from(all.len()).unwrap_or(u32::MAX);
    let mut out = BTreeMap::new();
    let mut budget = CONTEXT_CAP;
    for &hit in hit_lines.iter().filter(|h| **h >= 1 && **h <= total) {
        for n in hit.saturating_sub(CONTEXT).max(1)..=(hit + CONTEXT).min(total) {
            if out.contains_key(&n) {
                continue;
            }
            if n != hit {
                if budget == 0 {
                    continue;
                }
                budget -= 1;
            }
            let at = usize::try_from(n - 1).unwrap_or(0);
            out.insert(n, shown(all[at]));
        }
    }
    (out, total)
}

pub(crate) fn line_range(text: &str, from: u32, to: u32) -> (Vec<(u32, String)>, u32) {
    let all: Vec<&str> = text.split_inclusive('\n').collect();
    let total = u32::try_from(all.len()).unwrap_or(u32::MAX);
    let lines = (from.max(1)..=to.min(total))
        .map(|n| (n, shown(all[usize::try_from(n - 1).unwrap_or(0)])))
        .collect();
    (lines, total)
}

pub(crate) fn md_crumb(text: &str, line: u32) -> Option<String> {
    let mut stack: Vec<(usize, String)> = Vec::new();
    let mut fence: Option<&str> = None;
    for piece in text.split('\n').take(usize::try_from(line).unwrap_or(0)) {
        let piece = piece.strip_suffix('\r').unwrap_or(piece);
        let trimmed = piece.trim_start();
        let mark = ["```", "~~~"].into_iter().find(|m| trimmed.starts_with(m));
        match (fence, mark) {
            (Some(open), Some(m)) if open == m => fence = None,
            (None, Some(m)) => fence = Some(m),
            _ => {}
        }
        if fence.is_some() || mark.is_some() {
            continue;
        }
        let level = piece.chars().take_while(|c| *c == '#').count();
        let Some(title) = piece[level..].strip_prefix(' ') else {
            continue;
        };
        if (1..=6).contains(&level) {
            stack.retain(|(l, _)| *l < level);
            stack.push((level, title.trim().trim_end_matches('#').trim().to_owned()));
        }
    }
    let names: Vec<&str> = stack.iter().map(|(_, t)| t.as_str()).collect();
    (!names.is_empty()).then(|| names.join(" › "))
}

pub(crate) fn group(hits: Vec<Hit>, mut read: impl FnMut(&str) -> Option<String>) -> Vec<FileHits> {
    let mut files: Vec<FileHits> = Vec::new();
    for hit in hits {
        let path = hit.path.to_string_lossy().into_owned();
        if files.last().is_none_or(|f| f.path != path) {
            files.push(FileHits {
                path,
                ..FileHits::default()
            });
        }
        let Some(file) = files.last_mut() else {
            continue;
        };
        file.spans.push(Span {
            line: hit.line,
            col: hit.col,
            len: hit.len,
        });
        file.lines.entry(hit.line).or_insert(hit.text);
    }
    for file in &mut files {
        let Some(text) = read(&file.path) else {
            continue;
        };
        let mut at: Vec<u32> = file.spans.iter().map(|s| s.line).collect();
        at.dedup();
        let (lines, total) = context_lines(&text, &at);
        file.lines.extend(lines);
        file.total = total;
        if file.path.to_ascii_lowercase().ends_with(".md") {
            file.crumb = at.first().and_then(|first| md_crumb(&text, *first));
        }
    }
    files
}

pub(crate) fn replace_line(r: &Replaced) -> String {
    let plural =
        |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    let mut line = format!(
        "Replaced {} in {}",
        plural(r.count, "match", "matches"),
        plural(r.files.len(), "file", "files")
    );
    if !r.skipped.is_empty() {
        let n = plural(r.skipped.len(), "file", "files");
        let _ = write!(line, ", skipped {n} (not UTF-8)");
    }
    if let Some((path, why)) = &r.failed {
        let _ = write!(line, ", failed at {}: {why}", path.display());
    }
    line
}

#[derive(Clone, Debug)]
pub(crate) struct SearchJob {
    pub seq: u64,
    pub generation: u64,
    pub files: Arc<Vec<PathBuf>>,
    pub fields: Fields,
    pub cancel: Arc<AtomicBool>,
}

#[derive(Clone, Debug)]
pub(crate) struct ContextJob {
    pub seq: u64,
    pub generation: u64,
    pub path: String,
    pub from: u32,
    pub to: u32,
}

#[derive(Clone, Debug)]
pub(crate) struct ReplaceJob {
    pub files: Arc<Vec<PathBuf>>,
    pub fields: Fields,
    pub replacement: String,
}

#[derive(Debug)]
pub(crate) struct Done {
    pub seq: u64,
    pub generation: u64,
    pub out: SearchOut,
}

#[derive(Debug, Default)]
pub(crate) struct Search {
    pub fields: Fields,
    pub filters: bool,
    pub replace: bool,
    pub replacement: String,
    pub(crate) files: Gen<Vec<PathBuf>>,
    listing: Option<u64>,
    seq: u64,
    cancel: Option<Arc<AtomicBool>>,
    want: bool,
    pub running: bool,
    pub replacing: bool,
    rerun_at: Option<u64>,
    pub done: Option<Done>,
    pub error: Option<String>,
    pub replaced: Option<String>,
    pub notice: Option<String>,
    pub current: Option<usize>,
    pub collapsed: HashSet<String>,
}

impl Search {
    pub(crate) fn effective(&self) -> Fields {
        let mut f = self.fields.clone();
        if !self.filters {
            f.include.clear();
            f.exclude.clear();
        }
        f
    }

    pub(crate) fn rows(&self) -> &[Row] {
        self.done.as_ref().map_or(&[], |d| &d.out.rows)
    }

    pub(crate) fn row_of(&self, n: usize) -> Option<usize> {
        let d = self.done.as_ref()?;
        let (file, k) = d.out.results.locate(n)?;
        let line = d.out.results.files[file].spans[k].line;
        self.rows()
            .iter()
            .position(|r| matches!(r, Row::Line { file: f, line: l } if *f == file && *l == line))
    }

    pub(crate) fn count_text(&self) -> String {
        let Some(d) = &self.done else {
            return String::new();
        };
        let n = d.out.results.hits();
        match self.current {
            Some(c) if n > 0 => format!("{}/{n}", c + 1),
            _ => format!("0/{n}"),
        }
    }

    fn rebuild(&mut self) {
        if let Some(d) = &mut self.done {
            d.out.rows = rows(&d.out.results.files, &self.collapsed);
        }
    }

    fn cancel_running(&mut self) {
        if let Some(c) = self.cancel.take() {
            c.store(true, Ordering::Relaxed);
        }
        self.running = false;
    }
}

#[derive(Clone, Debug)]
pub(crate) enum SearchMsg {
    Open,
    Field(SearchField, String),
    Toggle(Toggle),
    Submit,
    Listed(u64, Result<Arc<Vec<PathBuf>>, String>),
    Done {
        seq: u64,
        generation: u64,
        out: Result<Arc<SearchOut>, String>,
    },
    Step {
        back: bool,
    },
    Press {
        generation: u64,
        path: String,
        line: u32,
        col: u32,
    },
    OpenFile {
        generation: u64,
        path: String,
    },
    OpenCurrent,
    Fold(String),
    FoldAll,
    Reveal {
        generation: u64,
        path: String,
        above: bool,
        anchor: u32,
    },
    Context {
        seq: u64,
        generation: u64,
        path: String,
        lines: Vec<(u32, String)>,
        total: u32,
    },
    ReplaceAll(u64),
    ReplaceIn {
        generation: u64,
        path: String,
    },
    Replaced {
        out: Result<Replaced, String>,
        wait_for: u64,
    },
    Lost,
    Rescoped,
}

impl RepoModel {
    pub(crate) fn search_live(&self) -> Option<&Done> {
        self.search
            .done
            .as_ref()
            .filter(|d| d.generation == self.latest())
    }

    pub(crate) fn search_shown(&self) -> bool {
        self.tabs.active() == Some(&Tab::Search)
    }

    pub(crate) fn search_hits(&self) -> Option<usize> {
        self.search.done.as_ref().map(|d| d.out.results.hits())
    }

    pub(super) fn ensure_files(&mut self) -> Option<Effect> {
        let latest = self.latest();
        if latest == 0
            || self.search.files.live(latest).is_some()
            || self.search.listing == Some(latest)
        {
            return None;
        }
        self.search.listing = Some(latest);
        Some(Effect::ListFiles(latest))
    }

    pub(super) fn search_pump(&mut self) -> Vec<Effect> {
        let latest = self.latest();
        if self.search.rerun_at.is_some_and(|g| latest >= g) {
            self.search.rerun_at = None;
            self.search.want = true;
        }
        if !self.search.want {
            return Vec::new();
        }
        if self.search.files.live(latest).is_some() {
            return self.start_search();
        }
        self.ensure_files().into_iter().collect()
    }

    fn start_search(&mut self) -> Vec<Effect> {
        let latest = self.latest();
        let Some(files) = self.search.files.live(latest).cloned() else {
            return Vec::new();
        };
        let s = &mut self.search;
        s.want = false;
        s.cancel_running();
        s.seq += 1;
        s.running = true;
        s.error = None;
        let cancel = Arc::new(AtomicBool::new(false));
        s.cancel = Some(cancel.clone());
        vec![Effect::Search(Box::new(SearchJob {
            seq: s.seq,
            generation: latest,
            files,
            fields: s.effective(),
            cancel,
        }))]
    }

    fn run_search(&mut self) -> Vec<Effect> {
        let s = &mut self.search;
        s.cancel_running();
        s.replaced = None;
        s.notice = None;
        if s.fields.text.is_empty() {
            s.want = false;
            s.error = None;
            s.done = None;
            s.current = None;
            s.seq += 1;
            return Vec::new();
        }
        s.want = true;
        self.search_pump()
    }

    fn results_current(&self) -> bool {
        let s = &self.search;
        let same = |d: &Done| d.out.results.fields == s.effective();
        !s.running && self.search_live().is_some_and(same)
    }

    fn search_done(
        &mut self,
        seq: u64,
        generation: u64,
        out: Result<Arc<SearchOut>, String>,
    ) -> Vec<Effect> {
        if seq != self.search.seq {
            return Vec::new();
        }
        let s = &mut self.search;
        s.running = false;
        s.cancel = None;
        match out {
            Err(e) => {
                s.error = Some(e);
                s.done = None;
                s.current = None;
            }
            Ok(out) => {
                let out = Arc::try_unwrap(out).unwrap_or_else(|a| SearchOut {
                    results: a.results.clone(),
                    rows: a.rows.clone(),
                });
                s.collapsed.clear();
                s.current = (out.results.hits() > 0).then_some(0);
                s.done = Some(Done {
                    seq,
                    generation,
                    out,
                });
            }
        }
        self.reveal_current()
    }

    fn reveal_current(&mut self) -> Vec<Effect> {
        let Some(n) = self.search.current else {
            return Vec::new();
        };
        let path = self.search.done.as_ref().and_then(|d| {
            let (file, _) = d.out.results.locate(n)?;
            Some(d.out.results.files[file].path.clone())
        });
        let Some(path) = path else {
            return Vec::new();
        };
        if self.search.collapsed.remove(&path) {
            self.search.rebuild();
        }
        match self.search.row_of(n) {
            Some(row) => vec![Effect::RevealSearch(row)],
            None => Vec::new(),
        }
    }

    fn search_step(&mut self, back: bool) -> Vec<Effect> {
        let n = self
            .search
            .done
            .as_ref()
            .map_or(0, |d| d.out.results.hits());
        if n == 0 {
            return Vec::new();
        }
        self.search.current = Some(match (self.search.current, back) {
            (None, false) => 0,
            (None | Some(0), true) => n - 1,
            (Some(c), true) => c - 1,
            (Some(c), false) => (c + 1) % n,
        });
        self.reveal_current()
    }

    fn current_span(&self) -> Option<(String, Span)> {
        let d = self.search.done.as_ref()?;
        let (file, k) = d.out.results.locate(self.search.current?)?;
        let f = &d.out.results.files[file];
        Some((f.path.clone(), f.spans[k]))
    }

    fn submit(&mut self) -> Vec<Effect> {
        if self.results_current()
            && let Some((path, s)) = self.current_span()
        {
            return self.open_found(&path, s.line, s.col, false);
        }
        self.run_search()
    }

    fn acts(&mut self, generation: u64) -> bool {
        if generation == self.latest() && self.search_live().is_some() {
            return true;
        }
        self.search.notice = Some(STALE.into());
        false
    }

    fn press(&mut self, generation: u64, path: &str, line: u32, col: u32) -> Vec<Effect> {
        if !self.acts(generation) {
            return Vec::new();
        }
        let number = self
            .search
            .done
            .as_ref()
            .and_then(|d| d.out.results.number_of(path, line, col));
        if col > 0 && number.is_some() {
            self.search.current = number;
        }
        self.open_found(path, line, col.max(1), false)
    }

    fn reveal(&mut self, generation: u64, path: &str, above: bool, anchor: u32) -> Vec<Effect> {
        if !self.acts(generation) {
            return Vec::new();
        }
        let Some(d) = &self.search.done else {
            return Vec::new();
        };
        let (from, to) = if above {
            (
                anchor.saturating_sub(REVEAL).max(1),
                anchor.saturating_sub(1),
            )
        } else {
            (anchor + 1, anchor + REVEAL)
        };
        if d.out.results.file(path).is_none() || from > to {
            return Vec::new();
        }
        vec![Effect::ReadContext(Box::new(ContextJob {
            seq: d.seq,
            generation: d.generation,
            path: path.to_owned(),
            from,
            to,
        }))]
    }

    fn context(
        &mut self,
        seq: u64,
        generation: u64,
        path: &str,
        lines: Vec<(u32, String)>,
        total: u32,
    ) -> Vec<Effect> {
        let latest = self.latest();
        let Some(d) = &mut self.search.done else {
            return Vec::new();
        };
        if d.seq != seq || d.generation != generation || generation != latest {
            return Vec::new();
        }
        let Some(ix) = d.out.results.file(path) else {
            return Vec::new();
        };
        let file = &mut d.out.results.files[ix];
        file.lines.extend(lines);
        if total > 0 {
            file.total = total;
        }
        self.search.rebuild();
        Vec::new()
    }

    fn fold_all(&mut self) {
        let Some(d) = &self.search.done else {
            return;
        };
        let all: HashSet<String> = d.out.results.files.iter().map(|f| f.path.clone()).collect();
        if self.search.collapsed.len() < all.len() {
            self.search.collapsed = all;
        } else {
            self.search.collapsed.clear();
        }
        self.search.rebuild();
    }

    fn toggle(&mut self, t: Toggle) -> Vec<Effect> {
        let before = self.search.effective();
        let s = &mut self.search;
        let mut fx = Vec::new();
        match t {
            Toggle::Case => s.fields.case = !s.fields.case,
            Toggle::Word => s.fields.word = !s.fields.word,
            Toggle::Pattern => s.fields.pattern = !s.fields.pattern,
            Toggle::Filters => {
                s.filters = !s.filters;
                if s.filters {
                    fx.push(Effect::Focus(Focus::Search(SearchField::Include)));
                }
            }
            Toggle::Replace => {
                s.replace = !s.replace;
                if s.replace {
                    fx.push(Effect::Focus(Focus::Search(SearchField::Replace)));
                }
            }
        }
        let asked = self.search.done.is_some() || self.search.running;
        if self.search.effective() != before && asked {
            fx.extend(self.run_search());
        }
        fx
    }

    fn field(&mut self, field: SearchField, text: String) {
        let s = &mut self.search;
        s.notice = None;
        match field {
            SearchField::Query => {
                s.fields.text = text;
                s.error = None;
            }
            SearchField::Include => s.fields.include = text,
            SearchField::Exclude => s.fields.exclude = text,
            SearchField::Replace => s.replacement = text,
        }
    }

    fn replace_request(&mut self, generation: u64, only: Option<String>) -> Vec<Effect> {
        if self.search.replacing || !self.acts(generation) {
            return Vec::new();
        }
        let Some((fields, stopped, listed)) = self.search_live().map(|d| {
            let r = &d.out.results;
            let paths: Vec<PathBuf> = r.files.iter().map(|f| PathBuf::from(&f.path)).collect();
            (r.fields.clone(), r.stopped, paths)
        }) else {
            return Vec::new();
        };
        if fields != self.search.effective() {
            self.search.notice = Some(SEARCH_FIRST.into());
            return Vec::new();
        }
        let files = match only {
            Some(path) => Arc::new(vec![PathBuf::from(path)]),
            None if stopped => {
                self.search.notice = Some(format!(
                    "Replace all refused: the search stopped at {MAX_HITS} matches, \
                     so some are not shown; narrow the search or replace file by file"
                ));
                return Vec::new();
            }
            // Only the files the results list: nothing the user was not shown.
            None => Arc::new(listed),
        };
        self.search.replacing = true;
        self.search.notice = None;
        vec![Effect::Replace(Box::new(ReplaceJob {
            files,
            fields,
            replacement: self.search.replacement.clone(),
        }))]
    }

    fn replaced(&mut self, out: Result<Replaced, String>, wait_for: u64) -> Vec<Effect> {
        self.search.replacing = false;
        self.search.replaced = Some(match out {
            Ok(r) => replace_line(&r),
            Err(e) => format!("Replace failed: {e}"),
        });
        self.search.cancel_running();
        self.search.want = false;
        self.search.rerun_at = Some(wait_for);
        self.search_pump()
    }

    fn open_current(&mut self) -> Vec<Effect> {
        if !self.acts(self.latest()) {
            return Vec::new();
        }
        match self.current_span() {
            Some((path, s)) => self.open_found(&path, s.line, s.col, true),
            None => Vec::new(),
        }
    }

    pub(super) fn open_found(&mut self, rel: &str, line: u32, col: u32, pin: bool) -> Vec<Effect> {
        if !super::super::file::inside(rel) {
            return Vec::new();
        }
        self.show_file(rel, pin);
        let mut fx = self.place_cursor(rel, line, col);
        fx.push(Effect::Focus(Focus::Editor(self.tabs.focus_group())));
        fx
    }

    pub(super) fn show_file(&mut self, rel: &str, pin: bool) {
        let dirty: Vec<String> = self
            .editors
            .docs
            .keys()
            .filter(|p| {
                self.editors
                    .model(p)
                    .is_some_and(mono_core::editor::EditorModel::is_dirty)
            })
            .cloned()
            .collect();
        for p in dirty {
            self.tabs.pin(&Tab::File(p));
        }
        let tab = Tab::File(rel.to_owned());
        if pin {
            self.tabs.open(tab.clone());
            self.tabs.pin(&tab);
        } else if let Some(Tab::File(old)) = self.tabs.open_preview(tab) {
            self.drop_unshown(&old);
        }
        self.explorer.selected = Some(rel.to_owned());
        self.touch_recent(rel);
    }

    pub(super) fn search_msg(&mut self, msg: SearchMsg) -> Vec<Effect> {
        match msg {
            SearchMsg::Open => {
                self.pop_close();
                self.finder = None;
                self.tabs.open(Tab::Search);
                self.explorer.focused = false;
                let mut fx = vec![Effect::Focus(Focus::Search(SearchField::Query))];
                fx.extend(self.ensure_files());
                fx
            }
            SearchMsg::Field(f, text) => {
                self.field(f, text);
                Vec::new()
            }
            SearchMsg::Toggle(t) => self.toggle(t),
            SearchMsg::Submit => self.submit(),
            SearchMsg::Listed(g, r) => self.files_listed(g, r),
            SearchMsg::Done {
                seq,
                generation,
                out,
            } => self.search_done(seq, generation, out),
            SearchMsg::Step { back } => self.search_step(back),
            SearchMsg::Press {
                generation,
                path,
                line,
                col,
            } => self.press(generation, &path, line, col),
            SearchMsg::OpenFile { generation, path } => self.open_file_of(generation, &path),
            SearchMsg::OpenCurrent => self.open_current(),
            SearchMsg::Fold(path) => {
                if !self.search.collapsed.remove(&path) {
                    self.search.collapsed.insert(path);
                }
                self.search.rebuild();
                Vec::new()
            }
            SearchMsg::FoldAll => {
                self.fold_all();
                Vec::new()
            }
            SearchMsg::Reveal {
                generation,
                path,
                above,
                anchor,
            } => self.reveal(generation, &path, above, anchor),
            SearchMsg::Context {
                seq,
                generation,
                path,
                lines,
                total,
            } => self.context(seq, generation, &path, lines, total),
            SearchMsg::ReplaceAll(generation) => self.replace_request(generation, None),
            SearchMsg::ReplaceIn { generation, path } => {
                self.replace_request(generation, Some(path))
            }
            SearchMsg::Replaced { out, wait_for } => self.replaced(out, wait_for),
            SearchMsg::Rescoped => self.search_rescoped(),
            SearchMsg::Lost => {
                let lost_replace = self.search.replacing;
                let s = &mut self.search;
                s.running = false;
                s.replacing = false;
                if lost_replace {
                    s.replaced = Some("Replace failed: the job stopped".into());
                    s.rerun_at = Some(0);
                    return self.search_pump();
                }
                s.error = Some("the search job stopped".into());
                Vec::new()
            }
        }
    }

    fn open_file_of(&mut self, generation: u64, path: &str) -> Vec<Effect> {
        if !self.acts(generation) {
            return Vec::new();
        }
        let first = self.search.done.as_ref().and_then(|d| {
            let f = &d.out.results.files[d.out.results.file(path)?];
            f.spans.first().copied()
        });
        match first {
            Some(s) => self.open_found(path, s.line, s.col, true),
            None => Vec::new(),
        }
    }

    fn files_listed(&mut self, g: u64, r: Result<Arc<Vec<PathBuf>>, String>) -> Vec<Effect> {
        if self.search.listing == Some(g) {
            self.search.listing = None;
        }
        match r {
            Ok(files) => {
                self.search.files.offer_newer(g, files);
            }
            Err(e) => {
                self.search.want = false;
                self.search.error = Some(e.clone());
                self.search.running = false;
                if let Some(f) = &mut self.finder {
                    f.error = Some(e);
                }
                return Vec::new();
            }
        }
        let mut fx = self.search_pump();
        fx.extend(self.finder_files());
        fx
    }

    fn search_rescoped(&mut self) -> Vec<Effect> {
        let shown = self.search_shown();
        let s = &mut self.search;
        s.files = Gen::default();
        s.listing = None;
        let had = s.done.take().is_some() || s.running;
        s.cancel_running();
        s.seq += 1;
        s.want = had && shown;
        self.finder_rescoped();
        let mut fx = self.search_pump();
        if self.finder.is_some() {
            fx.extend(self.ensure_files());
        }
        fx
    }

    pub(super) fn search_snapshot(&mut self) -> Vec<Effect> {
        let mut fx = self.search_pump();
        if self.finder.is_some() {
            fx.extend(self.ensure_files());
        }
        fx
    }
}

#[cfg(test)]
mod tests;
