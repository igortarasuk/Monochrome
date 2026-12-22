use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

use mono_git::ops::OpRequest;
use mono_git::parse::diff::FileStatus;
use mono_git::read::{CommitDetail, RefScope};
use mono_git::state::{HeadState, Op};

use super::super::diff::DiffKey;
use super::super::log::LogDoc;
use super::panels::STALE;
use super::primary::BUSY;
use super::words::head_words;
use super::{Effect, ErrorCard, Msg, RepoModel, Tabs};
use crate::tabs::Tab;
use crate::widgets::menu::{Item, Key, Nav, Outcome};

pub(super) const MAX_DETAILS: usize = 200;
pub(super) const UI_FILTER_MAX: usize = 5_000;
pub(super) const NOT_YET: &str = "not in the state machine yet";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DetailRow {
    Dir {
        name: String,
        depth: usize,
    },
    File {
        name: String,
        depth: usize,
        file: usize,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DetailDoc {
    pub detail: CommitDetail,
    pub date: String,
    pub added: u64,
    pub removed: u64,
    pub rows: Vec<DetailRow>,
    pub listy: bool,
}

#[derive(Default)]
struct Level {
    dirs: BTreeMap<String, Level>,
    files: Vec<(String, usize)>,
}

impl Level {
    fn emit(&self, depth: usize, out: &mut Vec<DetailRow>) {
        for (name, sub) in &self.dirs {
            out.push(DetailRow::Dir {
                name: name.clone(),
                depth,
            });
            sub.emit(depth + 1, out);
        }
        let mut files = self.files.clone();
        files.sort();
        for (name, file) in files {
            out.push(DetailRow::File { name, depth, file });
        }
    }
}

pub(super) fn listy(body: &[String]) -> bool {
    body.iter().any(|l| {
        let t = l.trim_start();
        let digits = t.chars().take_while(char::is_ascii_digit).count();
        t.starts_with("- ")
            || t.starts_with("* ")
            || (digits > 0 && (t[digits..].starts_with(". ") || t[digits..].starts_with(") ")))
    })
}

pub(crate) fn detail_doc(d: CommitDetail) -> DetailDoc {
    let mut root = Level::default();
    for (ix, f) in d.files.iter().enumerate() {
        let mut parts: Vec<&str> = f.path.split('/').collect();
        let name = parts.pop().unwrap_or_default().to_owned();
        let mut at = &mut root;
        for p in parts {
            at = at.dirs.entry(p.to_owned()).or_default();
        }
        at.files.push((name, ix));
    }
    let mut rows = Vec::new();
    root.emit(0, &mut rows);
    let sum = |f: fn(&mono_git::read::CommitFile) -> Option<u32>| {
        d.files.iter().map(|x| u64::from(f(x).unwrap_or(0))).sum()
    };
    DetailDoc {
        date: super::super::diff::commit_date(d.date),
        added: sum(|f| f.added),
        removed: sum(|f| f.removed),
        rows,
        listy: listy(&d.body),
        detail: d,
    }
}

pub(crate) fn marker_of(kind: FileStatus) -> &'static str {
    match kind {
        FileStatus::Added => "A",
        FileStatus::Deleted => "D",
        FileStatus::Modified => "M",
        FileStatus::Renamed { .. } => "R",
        FileStatus::Copied { .. } => "C",
    }
}

pub(crate) fn filter(doc: &LogDoc, query: &str, case: bool) -> Vec<usize> {
    let fold = |s: &str| {
        if case { s.to_owned() } else { s.to_lowercase() }
    };
    let q = fold(query.trim());
    if q.is_empty() {
        return (0..doc.commits.len()).collect();
    }
    doc.commits
        .iter()
        .enumerate()
        .filter(|(_, c)| {
            fold(&c.subject).contains(&q)
                || fold(&c.author).contains(&q)
                || fold(&c.id).contains(&q)
        })
        .map(|(ix, _)| ix)
        .collect()
}

pub(super) fn step(at: Option<usize>, n: usize, back: bool) -> Option<usize> {
    if n == 0 {
        return None;
    }
    Some(match (at, back) {
        (None, false) => 0,
        (None, true) => n - 1,
        (Some(a), false) => (a + 1) % n,
        (Some(a), true) => (a + n - 1) % n,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HistoryAct {
    Checkout,
    CreateBranch,
    CherryPick,
    Revert,
    CopyId,
    CopySubject,
}

fn op_refusal(op: Op, head: &HeadState, allowed: &[Op], busy: bool) -> Option<String> {
    if busy {
        return Some(BUSY.to_owned());
    }
    if allowed.contains(&op) {
        return None;
    }
    Some(match (op, head) {
        (Op::Checkout, HeadState::OnBranch { .. }) => "only from a detached HEAD".to_owned(),
        _ => format!("not while {}", head_words(head, |_| None)),
    })
}

pub(crate) fn menu_items(
    head: &HeadState,
    allowed: &[Op],
    (busy, upstream_only): (bool, bool),
) -> Vec<Item<HistoryAct, ()>> {
    let gated = |label: &str, act, op| {
        let item = Item::act(label, act);
        match op_refusal(op, head, allowed, busy) {
            Some(why) => item.disabled(&why),
            None => item,
        }
    };
    let mut items = vec![
        gated("Checkout", HistoryAct::Checkout, Op::Checkout),
        gated(
            "Create branch here…",
            HistoryAct::CreateBranch,
            Op::CreateBranchForTask,
        ),
        Item::Sep,
        Item::act("Cherry-pick", HistoryAct::CherryPick).disabled(NOT_YET),
    ];
    if !upstream_only {
        items.push(Item::act("Revert", HistoryAct::Revert).disabled(NOT_YET));
    }
    items.extend([
        Item::Sep,
        Item::act("Copy id", HistoryAct::CopyId),
        Item::act("Copy subject", HistoryAct::CopySubject),
    ]);
    items
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct HistoryMenu {
    pub generation: u64,
    pub id: String,
    pub at: (f32, f32),
}

#[derive(Clone, Debug)]
struct Found {
    log: u64,
    query: String,
    case: bool,
    rows: Arc<Vec<usize>>,
}

#[derive(Clone, Debug)]
pub(crate) struct FilterJob {
    pub log: Arc<LogDoc>,
    pub generation: u64,
    pub query: String,
    pub case: bool,
    pub seq: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HistoryKey {
    Up,
    Down,
    Enter,
    Copy,
}

#[derive(Clone, Debug)]
pub(crate) enum HistoryMsg {
    Open {
        head: bool,
    },
    Query(String),
    Case,
    Scope(RefScope),
    Step {
        back: bool,
    },
    Filtered {
        seq: u64,
        generation: u64,
        rows: Arc<Vec<usize>>,
    },
    Select(String),
    Key(HistoryKey),
    OpenDiff {
        generation: u64,
        id: String,
    },
    OpenFile {
        generation: u64,
        id: String,
        path: String,
    },
    Detail(String, Result<Arc<DetailDoc>, ErrorCard>),
    Fold,
    Close,
    Copy(String),
    Menu {
        generation: u64,
        id: String,
        at: (f32, f32),
    },
    Pick(HistoryAct),
}

#[derive(Debug, Default)]
pub(crate) struct History {
    pub query: String,
    pub case: bool,
    found: Option<Found>,
    seq: u64,
    pub at: Option<usize>,
    pub selected: Option<String>,
    pub folded: bool,
    details: VecDeque<(String, Arc<DetailDoc>)>,
    failed: Option<(String, ErrorCard)>,
    reading: Option<String>,
    pub menu: Option<HistoryMenu>,
    pub scope: RefScope,
}

impl History {
    pub(crate) fn scope(&self) -> RefScope {
        self.scope
    }

    pub(crate) fn detail(&self, id: &str) -> Option<&Arc<DetailDoc>> {
        self.details.iter().find(|(k, _)| k == id).map(|(_, d)| d)
    }

    pub(crate) fn failure(&self, id: &str) -> Option<&ErrorCard> {
        self.failed
            .as_ref()
            .filter(|(k, _)| k == id)
            .map(|(_, e)| e)
    }

    #[cfg(test)]
    pub(crate) fn cached(&self) -> usize {
        self.details.len()
    }

    fn keep(&mut self, id: String, doc: Arc<DetailDoc>) {
        if self.failed.as_ref().is_some_and(|(k, _)| *k == id) {
            self.failed = None;
        }
        self.details.retain(|(k, _)| *k != id);
        self.details.push_back((id, doc));
        while self.details.len() > MAX_DETAILS {
            self.details.pop_front();
        }
    }
}

impl RepoModel {
    pub(crate) fn history_rows(&self) -> Option<&[usize]> {
        if self.history.query.trim().is_empty() {
            return None;
        }
        Some(self.found_now().map_or(&[], |f| f.rows.as_slice()))
    }

    fn found_now(&self) -> Option<&Found> {
        let generation = self.log.generation();
        self.history.found.as_ref().filter(|f| f.log == generation)
    }

    pub(crate) fn history_filtering(&self) -> bool {
        !self.history.query.trim().is_empty() && self.found_now().is_none()
    }

    pub(crate) fn history_count(&self) -> Option<(usize, usize)> {
        let rows = self.history_rows()?;
        Some((self.history.at.map_or(0, |a| a + 1), rows.len()))
    }

    pub(crate) fn history_menu_items(&self) -> Vec<Item<HistoryAct, ()>> {
        let Some(s) = &self.snapshot else {
            return Vec::new();
        };
        let id = self.history.menu.as_ref().map(|m| m.id.as_str());
        let log = self.log.get();
        let row = id.and_then(|id| log.and_then(|l| l.row_of(id)));
        let only = row.is_some_and(|ix| log.is_some_and(|l| l.upstream_tag_of(ix).is_some()));
        menu_items(&s.head, &self.allowed(), (self.pending.is_some(), only))
    }

    pub(super) fn refilter(&mut self) -> Vec<Effect> {
        let h = &mut self.history;
        let query = h.query.trim().to_owned();
        if query.is_empty() {
            h.found = None;
            h.at = None;
            return Vec::new();
        }
        let Some(log) = self.log.get().cloned() else {
            return Vec::new();
        };
        let generation = self.log.generation();
        let same = h
            .found
            .as_ref()
            .is_some_and(|f| f.log == generation && f.query == query && f.case == h.case);
        if same {
            return Vec::new();
        }
        h.at = None;
        h.seq += 1;
        if log.commits.len() <= UI_FILTER_MAX {
            let rows = Arc::new(filter(&log, &query, h.case));
            h.found = Some(Found {
                log: generation,
                query,
                case: h.case,
                rows,
            });
            return Vec::new();
        }
        vec![Effect::FilterLog(Box::new(FilterJob {
            log,
            generation,
            query,
            case: h.case,
            seq: h.seq,
        }))]
    }

    fn history_select(&mut self, id: String) -> Vec<Effect> {
        let h = &mut self.history;
        h.selected = Some(id.clone());
        if h.detail(&id).is_some() || h.reading.as_deref() == Some(&id) {
            return Vec::new();
        }
        h.reading = Some(id.clone());
        vec![Effect::LoadDetail(id)]
    }

    fn table(&self) -> Vec<usize> {
        match (self.history_rows(), self.log.get()) {
            (Some(rows), _) => rows.to_vec(),
            (None, Some(log)) => (0..log.commits.len()).collect(),
            (None, None) => Vec::new(),
        }
    }

    fn select_row(&mut self, table: &[usize], at: usize) -> Vec<Effect> {
        let Some(id) = self
            .log
            .get()
            .and_then(|log| log.commits.get(*table.get(at)?))
            .map(|c| c.id.clone())
        else {
            return Vec::new();
        };
        let mut fx = self.history_select(id);
        fx.push(Effect::RevealHistory(at, table.len()));
        fx
    }

    fn live_commit(&mut self, generation: u64, id: &str) -> Option<usize> {
        let latest = self.latest();
        let row = self
            .log
            .live(latest)
            .filter(|_| generation == latest)
            .and_then(|log| log.row_of(id));
        if row.is_none() {
            self.set_notice(STALE);
        }
        row
    }

    fn history_open(&mut self, head: bool) -> Vec<Effect> {
        self.tabs.open(Tab::History);
        self.explorer.focused = false;
        match self.log.get().map(|l| l.head.unwrap_or(0)) {
            Some(row) if head => self.history_reveal(row),
            _ => Vec::new(),
        }
    }

    pub(super) fn history_reveal(&mut self, row: usize) -> Vec<Effect> {
        self.tabs.open(Tab::History);
        self.explorer.focused = false;
        self.history.query.clear();
        self.history.found = None;
        self.history.at = None;
        let table = self.table();
        self.select_row(&table, row)
    }

    fn history_key(&mut self, key: HistoryKey) -> Vec<Effect> {
        let table = self.table();
        let at = self.history.selected.as_ref().and_then(|id| {
            let log = self.log.get()?;
            table
                .iter()
                .position(|r| log.commits.get(*r).is_some_and(|c| c.id == *id))
        });
        match key {
            HistoryKey::Up | HistoryKey::Down => {
                let next = match (at, key) {
                    (None, _) => 0,
                    (Some(a), HistoryKey::Up) => a.saturating_sub(1),
                    (Some(a), _) => (a + 1).min(table.len().saturating_sub(1)),
                };
                self.select_row(&table, next)
            }
            HistoryKey::Enter => match self.history.selected.clone() {
                Some(id) => {
                    let generation = self.latest();
                    self.history_msg(HistoryMsg::OpenDiff { generation, id })
                }
                None => Vec::new(),
            },
            HistoryKey::Copy => match &self.history.selected {
                Some(id) => vec![Effect::CopyText(id.clone())],
                None => Vec::new(),
            },
        }
    }

    pub(super) fn history_menu_key(&mut self, key: Key) -> Vec<Effect> {
        let items = self.history_menu_items();
        match self.menu_nav.key(key, &items) {
            Outcome::Act(act) => self.history_pick(act),
            Outcome::Close => {
                self.history.menu = None;
                self.menu_nav = Nav::default();
                Vec::new()
            }
            Outcome::Stay => Vec::new(),
        }
    }

    fn history_pick(&mut self, act: HistoryAct) -> Vec<Effect> {
        let Some(menu) = self.history.menu.take() else {
            return Vec::new();
        };
        self.menu_nav = Nav::default();
        let Some(row) = self.live_commit(menu.generation, &menu.id) else {
            return Vec::new();
        };
        let subject = self
            .log
            .get()
            .map(|l| l.commits[row].subject.clone())
            .unwrap_or_default();
        let (Some(snap), busy) = (self.snapshot.clone(), self.pending.is_some()) else {
            return Vec::new();
        };
        let allowed = self.allowed();
        let gate = |op| op_refusal(op, &snap.head, &allowed, busy);
        match act {
            HistoryAct::Checkout => match gate(Op::Checkout) {
                Some(why) => {
                    self.set_notice(format!("Checkout: {why}"));
                    Vec::new()
                }
                None => self.run_primary(menu.generation, OpRequest::Checkout { target: menu.id }),
            },
            HistoryAct::CreateBranch => match gate(Op::CreateBranchForTask) {
                Some(why) => {
                    self.set_notice(format!("Create branch: {why}"));
                    Vec::new()
                }
                None => self.pop_open_from(menu.id),
            },
            HistoryAct::CherryPick | HistoryAct::Revert => {
                self.set_notice(NOT_YET);
                Vec::new()
            }
            HistoryAct::CopyId => vec![Effect::CopyText(menu.id)],
            HistoryAct::CopySubject => vec![Effect::CopyText(subject)],
        }
    }

    pub(super) fn history_snapshot(&mut self, g: u64) {
        if self.history.menu.as_ref().is_some_and(|m| g > m.generation) {
            self.history.menu = None;
            self.menu_nav = Nav::default();
        }
    }

    pub(super) fn history_msg(&mut self, msg: HistoryMsg) -> Vec<Effect> {
        match msg {
            HistoryMsg::Open { head } => self.history_open(head),
            HistoryMsg::Query(q) => {
                self.history.query = q;
                self.refilter()
            }
            HistoryMsg::Case => {
                self.history.case = !self.history.case;
                self.refilter()
            }
            HistoryMsg::Scope(scope) => {
                if self.history.scope == scope {
                    return Vec::new();
                }
                self.history.scope = scope;
                self.history.menu = None;
                let Some(snap) = &self.snapshot else {
                    return Vec::new();
                };
                vec![Effect::LoadLog(snap.generation, self.history.scope())]
            }
            HistoryMsg::Step { back } => {
                let Some(rows) = self.history_rows().map(<[usize]>::to_vec) else {
                    return Vec::new();
                };
                let Some(at) = step(self.history.at, rows.len(), back) else {
                    return Vec::new();
                };
                self.history.at = Some(at);
                self.select_row(&rows, at)
            }
            HistoryMsg::Filtered {
                seq,
                generation,
                rows,
            } => {
                let h = &mut self.history;
                if seq == h.seq && generation == self.log.generation() {
                    h.found = Some(Found {
                        log: generation,
                        query: h.query.trim().to_owned(),
                        case: h.case,
                        rows,
                    });
                }
                Vec::new()
            }
            HistoryMsg::Select(id) => self.history_select(id),
            HistoryMsg::Key(key) => self.history_key(key),
            HistoryMsg::OpenDiff { generation, id } => {
                if self.live_commit(generation, &id).is_none() {
                    return Vec::new();
                }
                self.update(Msg::Select(DiffKey::Commit(id)))
            }
            HistoryMsg::OpenFile {
                generation,
                id,
                path,
            } => {
                if self.live_commit(generation, &id).is_none() {
                    return Vec::new();
                }
                self.update(Msg::Select(DiffKey::CommitFile { id, path }))
            }
            HistoryMsg::Detail(id, r) => {
                let h = &mut self.history;
                if h.reading.as_deref() == Some(&id) {
                    h.reading = None;
                }
                match r {
                    Ok(doc) => h.keep(id, doc),
                    Err(e) => h.failed = Some((id, e)),
                }
                Vec::new()
            }
            HistoryMsg::Fold => {
                self.history.folded = !self.history.folded;
                Vec::new()
            }
            HistoryMsg::Close => {
                self.history.selected = None;
                Vec::new()
            }
            HistoryMsg::Copy(text) => vec![Effect::CopyText(text)],
            HistoryMsg::Menu { generation, id, at } => {
                if self.live_commit(generation, &id).is_none() {
                    return Vec::new();
                }
                self.menu = None;
                self.branch_state.attach_menu = None;
                self.explorer.menu = None;
                self.menu_nav = Nav::default();
                self.history.menu = Some(HistoryMenu { generation, id, at });
                Vec::new()
            }
            HistoryMsg::Pick(act) => self.history_pick(act),
        }
    }
}

impl Tabs {
    pub(crate) fn history_shown(&self) -> bool {
        self.active() == Some(&Tab::History)
    }
}

#[cfg(test)]
mod tests;
