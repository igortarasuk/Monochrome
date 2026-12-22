use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use mono_core::settings::DiffLayout;
use mono_git::state::Op;

use super::super::diff::{DiffDoc, DiffHits, DiffKey, HunkOp, Mode, Shown, Side};
use super::bars::Focus;
use super::error::ErrorCard;
use super::tree::{Section, first_file, in_snapshot};
use super::{DiffState, Effect, RepoModel, Tab};

#[derive(Clone, Debug)]
pub(crate) enum DiffMsg {
    Layout {
        mode: Mode,
        top: usize,
    },
    Default(DiffLayout),
    FoldFile(usize),
    FoldAll,
    StepFile {
        top: usize,
        down: bool,
    },
    Expand {
        generation: u64,
        revision: u64,
        file: usize,
        hunk: usize,
        side: Side,
    },
    Expanded {
        base: Arc<DiffDoc>,
        out: Result<Arc<DiffDoc>, ErrorCard>,
    },
    OpenFile {
        generation: u64,
        file: usize,
    },
    Find(FindAct),
    Found(Arc<DiffHits>),
    CopyId,
    Wrap {
        on: bool,
        top: Option<usize>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FindAct {
    Open,
    Close,
    Query(String),
    Step { back: bool, top: usize },
}

#[derive(Clone, Debug, Default)]
pub(crate) struct DiffFind {
    pub open: bool,
    pub query: String,
    seq: u64,
    pub hits: Option<Arc<DiffHits>>,
    pub at: Option<usize>,
}

#[derive(Debug, Default)]
pub(crate) struct DiffTabs {
    layouts: HashMap<DiffKey, Mode>,
    pub default: Mode,
    folds: HashMap<DiffKey, BTreeSet<usize>>,
    pub(crate) expanding: bool,
    pub find: DiffFind,
    unwrapped: bool,
    pub(super) jump: Option<String>,
}

impl DiffTabs {
    pub(super) fn forget(&mut self, key: &DiffKey) {
        self.layouts.remove(key);
        self.folds.remove(key);
    }
}

static NONE_FOLDED: BTreeSet<usize> = BTreeSet::new();

impl RepoModel {
    pub(super) fn auto_select(&mut self) -> Vec<Effect> {
        if self.diff_state.selection.is_some() && !self.diff_state.auto {
            return Vec::new();
        }
        match self.default_key() {
            Some(k) if Some(&k) != self.diff_state.selection.as_ref() => {
                let fx = self.choose(k);
                self.diff_state.auto = true;
                fx
            }
            _ => Vec::new(),
        }
    }

    pub(crate) fn default_key(&self) -> Option<DiffKey> {
        self.tree.get().and_then(|t| {
            first_file(&t.nodes)
                .map(|(section, path)| DiffKey::Path { section, path })
                .or_else(|| {
                    let log = self.log.get()?;
                    let row = log.head.unwrap_or(0);
                    log.commits.get(row).map(|c| DiffKey::Commit(c.id.clone()))
                })
        })
    }

    pub(super) fn choose(&mut self, key: DiffKey) -> Vec<Effect> {
        if let DiffKey::Path { section, path } = &key
            && !self
                .snapshot
                .as_ref()
                .is_some_and(|s| in_snapshot(s, *section, path))
        {
            return Vec::new();
        }
        self.diff_state.auto = false;
        if self.diff_state.selection.as_ref() == Some(&key) {
            return Vec::new();
        }
        self.diff_state.selection = Some(key.clone());
        self.diff_state.diff.clear();
        self.diff_state.diff_tabs.find.hits = None;
        self.diff_state.diff_tabs.find.seq += 1;
        let mut fx = vec![Effect::ScrollDiff(0, 0)];
        fx.extend(self.load_selected(key));
        fx
    }

    pub(super) fn load_selected(&self, key: DiffKey) -> Option<Effect> {
        match key {
            DiffKey::Session(id) => self.load_review(id),
            key => Some(Effect::LoadDiff(self.latest(), key)),
        }
    }

    pub(crate) fn shown(&self) -> Option<Shown> {
        let doc = self.diff_state.diff.get()?;
        Some(self.shown_in(doc, self.diff_state.mode()))
    }

    fn shown_in(&self, doc: &DiffDoc, mode: Mode) -> Shown {
        Shown::new(doc, mode, self.diff_state.folded()).with_cards(&self.card_ats(mode))
    }

    pub(crate) fn diff_rows(&self) -> usize {
        self.shown().map_or(0, |s| s.count())
    }

    pub(super) fn doc_row(&self, top: usize) -> usize {
        self.shown().and_then(|s| s.doc_row(top)).unwrap_or(top)
    }

    pub(crate) fn current_hunk(&self, top: usize) -> Option<(usize, usize)> {
        let doc = self.diff_state.diff.get()?;
        doc.hunk_at(self.diff_state.mode(), self.doc_row(top))
            .or_else(|| {
                let f = doc.files.iter().position(|f| !f.hunks.is_empty())?;
                Some((f, 0))
            })
    }

    pub(crate) fn target(&self, top: usize) -> Option<(String, u32)> {
        let doc = self.diff_state.diff.get()?;
        let (mode, row) = (self.diff_state.mode(), self.doc_row(top));
        let file = doc.file_at(mode, row)?;
        let rel = doc.files.get(file)?.path();
        (!rel.is_empty()).then(|| (rel.to_owned(), doc.line_at(mode, row)))
    }

    pub(crate) fn selected_file(&self, top: usize) -> Option<usize> {
        self.diff_state
            .diff
            .get()?
            .file_at(self.diff_state.mode(), self.doc_row(top))
    }

    pub(super) fn open_card(&mut self, file: usize, top: usize) -> Vec<Effect> {
        if self.diff_state.open_file_refusal(file).is_some() {
            return Vec::new();
        }
        if !self.diff_live() {
            self.set_notice("the diff changed underneath: look again");
            return Vec::new();
        }
        let Some(doc) = self.diff_state.diff.get() else {
            return Vec::new();
        };
        let (mode, row) = (self.diff_state.mode(), self.doc_row(top));
        let line = if doc.file_at(mode, row) == Some(file) {
            doc.line_at(mode, row)
        } else {
            doc.files[file]
                .hunks
                .first()
                .map_or(1, |h| h.new_start.max(1))
        };
        let rel = doc.files[file].path().to_owned();
        self.open_at(&rel, line)
    }

    pub(super) fn hunk_allowed(&self, doc: &DiffDoc, op: HunkOp) -> bool {
        let needed = match op {
            HunkOp::Stage => Op::Stage,
            HunkOp::Unstage => Op::Unstage,
            HunkOp::None => return false,
        };
        let shown = self.pending.is_none() && self.diff_shown() && self.diff_live();
        if !shown || !doc.offers(op) {
            return false;
        }
        match doc.key {
            DiffKey::Session(id) => self.review_offers(id, op),
            _ => self.allowed().contains(&needed),
        }
    }

    pub(crate) fn hunk_label_for(&self, op: HunkOp) -> Option<&'static str> {
        let doc = self.diff_state.diff.get()?;
        let label = match op {
            HunkOp::Stage => "Stage hunk",
            HunkOp::Unstage => "Unstage hunk",
            HunkOp::None => return None,
        };
        self.hunk_allowed(doc, op).then_some(label)
    }

    pub(crate) fn hunk_label(&self) -> Option<&'static str> {
        let doc = self.diff_state.diff.get()?;
        if self.hunk_allowed(doc, HunkOp::Stage) {
            Some("Stage hunk")
        } else if self.hunk_allowed(doc, HunkOp::Unstage) {
            Some("Unstage hunk")
        } else {
            None
        }
    }

    pub(super) fn hunk(&mut self, file: usize, hunk: usize) -> Vec<Effect> {
        let (Some(doc), Some(snap)) = (self.diff_state.diff.get(), &self.snapshot) else {
            return Vec::new();
        };
        if let DiffKey::Session(id) = doc.key
            && self.review_live(id).is_none()
        {
            self.review_moved(id);
            return Vec::new();
        }
        if !self.hunk_allowed(doc, doc.op_of(file))
            || doc.files.get(file).is_none_or(|f| hunk >= f.hunks.len())
        {
            return Vec::new();
        }
        if let DiffKey::Session(id) = doc.key {
            return self.review_hunk(id, file, hunk);
        }
        vec![Effect::HunkPatch {
            snapshot: snap.clone(),
            policy: self.policy(),
            doc: doc.clone(),
            file,
            hunk,
        }]
    }

    pub(super) fn jump_pending(&mut self) -> Vec<Effect> {
        let (Some(key), Some(doc)) = (
            self.diff_state.selection.clone(),
            self.diff_state.diff.get().cloned(),
        ) else {
            return Vec::new();
        };
        if doc.key != key {
            return Vec::new();
        }
        let Some(path) = self.diff_state.diff_tabs.jump.take() else {
            return Vec::new();
        };
        let named = |p: &Option<String>| p.as_deref() == Some(path.as_str());
        let Some(f) = doc
            .files
            .iter()
            .position(|d| named(&d.new_path) || named(&d.old_path))
        else {
            return Vec::new();
        };
        if let Some(folds) = self.diff_state.diff_tabs.folds.get_mut(&key) {
            folds.remove(&f);
        }
        let mode = self.diff_state.mode();
        let shown = self.shown_in(&doc, mode);
        let row = doc
            .header_row(mode, f)
            .and_then(|r| shown.position(r))
            .unwrap_or(0);
        vec![Effect::ScrollDiff(row, shown.count())]
    }

    fn step_file(&self, top: usize, down: bool) -> Vec<Effect> {
        let Some(doc) = self.diff_state.diff.get() else {
            return Vec::new();
        };
        let n = doc.files.len();
        if n == 0 {
            return Vec::new();
        }
        let mode = self.diff_state.mode();
        let shown = self.shown_in(doc, mode);
        let next = match (doc.file_at(mode, self.doc_row(top)), down) {
            (None, _) => 0,
            (Some(f), true) => (f + 1).min(n - 1),
            (Some(f), false) => f.saturating_sub(1),
        };
        let row = doc
            .header_row(mode, next)
            .and_then(|r| shown.position(r))
            .unwrap_or(0);
        vec![Effect::ScrollDiff(row, shown.count())]
    }

    pub(crate) fn file_place(&self, top: usize) -> Option<(usize, usize)> {
        let doc = self.diff_state.diff.get()?;
        let f = doc
            .file_at(self.diff_state.mode(), self.doc_row(top))
            .unwrap_or(0);
        Some((f + 1, doc.files.len()))
    }

    pub(super) fn set_layout(&mut self, mode: Mode, top: usize) -> Vec<Effect> {
        let (Some(key), Some(doc)) = (
            self.diff_state.selection.clone(),
            self.diff_state.diff.get().cloned(),
        ) else {
            return Vec::new();
        };
        let old = self.diff_state.mode();
        if old == mode {
            return Vec::new();
        }
        let file = doc.file_at(old, self.doc_row(top));
        self.diff_state.diff_tabs.layouts.insert(key, mode);
        self.diff_state.diff_tabs.find.at = None;
        let shown = self.shown_in(&doc, mode);
        let row = file
            .and_then(|f| doc.header_row(mode, f))
            .and_then(|r| shown.position(r))
            .unwrap_or(0);
        vec![Effect::ScrollDiff(row, shown.count())]
    }

    fn folded_drafts(&mut self) {
        if let Some(DiffKey::Session(id)) = self.diff_state.selection {
            self.close_lost_draft(id);
        }
    }

    pub(super) fn diff_msg(&mut self, msg: DiffMsg) -> Vec<Effect> {
        match msg {
            DiffMsg::Layout { mode, top } => self.set_layout(mode, top),
            DiffMsg::Default(layout) => {
                self.diff_state.diff_tabs.default = Mode::of(layout);
                Vec::new()
            }
            DiffMsg::FoldFile(file) => {
                let (Some(key), Some(doc)) =
                    (&self.diff_state.selection, self.diff_state.diff.get())
                else {
                    return Vec::new();
                };
                if file < doc.files.len() {
                    let folds = self
                        .diff_state
                        .diff_tabs
                        .folds
                        .entry(key.clone())
                        .or_default();
                    if !folds.remove(&file) {
                        folds.insert(file);
                    }
                }
                self.folded_drafts();
                Vec::new()
            }
            DiffMsg::StepFile { top, down } => self.step_file(top, down),
            DiffMsg::FoldAll => {
                let (Some(key), Some(doc)) =
                    (&self.diff_state.selection, self.diff_state.diff.get())
                else {
                    return Vec::new();
                };
                let n = doc.files.len();
                let folds = self
                    .diff_state
                    .diff_tabs
                    .folds
                    .entry(key.clone())
                    .or_default();
                if folds.len() < n {
                    folds.extend(0..n);
                } else {
                    folds.clear();
                }
                self.folded_drafts();
                vec![Effect::ScrollDiff(0, 0)]
            }
            DiffMsg::Expand {
                generation,
                revision,
                file,
                hunk,
                side,
            } => self.expand((generation, revision), file, hunk, side),
            DiffMsg::Expanded { base, out } => self.expanded(&base, out),
            DiffMsg::OpenFile { generation, file } => {
                if generation != self.latest() {
                    self.set_notice("the diff changed underneath: look again");
                    return Vec::new();
                }
                self.open_card(file, 0)
            }
            DiffMsg::Find(act) => self.find_act(act),
            DiffMsg::Found(hits) => {
                if hits.seq == self.diff_state.diff_tabs.find.seq {
                    self.diff_state.diff_tabs.find.hits = Some(hits);
                    self.diff_state.diff_tabs.find.at = None;
                }
                Vec::new()
            }
            DiffMsg::CopyId => match self.diff_state.diff.get().and_then(|d| d.card.as_ref()) {
                Some(card) => vec![Effect::CopyText(card.id.clone())],
                None => Vec::new(),
            },
            DiffMsg::Wrap { on, top } => {
                let was = self.diff_state.wraps();
                self.diff_state.diff_tabs.unwrapped = !on;
                let n = self.diff_rows();
                match top {
                    Some(top) if was != on && n > 0 => vec![Effect::ScrollDiff(top.min(n - 1), n)],
                    _ => Vec::new(),
                }
            }
        }
    }

    fn expand(
        &mut self,
        (generation, revision): (u64, u64),
        file: usize,
        hunk: usize,
        side: Side,
    ) -> Vec<Effect> {
        let Some(doc) = self.diff_state.diff.live(self.latest()) else {
            return Vec::new();
        };
        let fits = doc.files.get(file).is_some_and(|f| hunk < f.hunks.len());
        if generation != self.diff_state.diff.generation()
            || revision != doc.revision
            || !fits
            || !self.diff_shown()
            || self.diff_state.diff_tabs.expanding
        {
            return Vec::new();
        }
        self.diff_state.diff_tabs.expanding = true;
        vec![Effect::Expand {
            doc: doc.clone(),
            file,
            hunk,
            side,
        }]
    }

    fn expanded(
        &mut self,
        base: &Arc<DiffDoc>,
        out: Result<Arc<DiffDoc>, ErrorCard>,
    ) -> Vec<Effect> {
        self.diff_state.diff_tabs.expanding = false;
        let live = self
            .diff_state
            .diff
            .live(self.latest())
            .is_some_and(|d| Arc::ptr_eq(d, base));
        if !live {
            return Vec::new();
        }
        match out {
            Ok(doc) => {
                let g = self.diff_state.diff.generation();
                self.diff_state.diff.offer(g, self.latest(), doc);
                self.diff_state.diff_changed()
            }
            Err(e) => {
                self.error(e);
                Vec::new()
            }
        }
    }

    fn find_act(&mut self, act: FindAct) -> Vec<Effect> {
        match act {
            FindAct::Open => {
                self.diff_state.diff_tabs.find.open = true;
                vec![Effect::Focus(Focus::DiffFind)]
            }
            FindAct::Close => {
                self.diff_state.diff_tabs.find = DiffFind {
                    seq: self.diff_state.diff_tabs.find.seq + 1,
                    ..DiffFind::default()
                };
                Vec::new()
            }
            FindAct::Query(q) => {
                let find = &mut self.diff_state.diff_tabs.find;
                find.query = q;
                find.hits = None;
                find.at = None;
                if find.query.is_empty() {
                    find.seq += 1;
                    return Vec::new();
                }
                self.diff_state.search_diff()
            }
            FindAct::Step { back, top } => self.step_find(back, top),
        }
    }

    fn step_find(&mut self, back: bool, top: usize) -> Vec<Effect> {
        let mode = self.diff_state.mode();
        let (Some(doc), Some(hits)) = (
            self.diff_state.diff.get().cloned(),
            self.diff_state.diff_tabs.find.hits.clone(),
        ) else {
            return Vec::new();
        };
        let rows = &hits.rows[mode.ix()];
        if rows.is_empty() {
            return Vec::new();
        }
        let from = self.doc_row(top);
        let at = match (self.diff_state.diff_tabs.find.at, back) {
            (Some(i), false) => (i + 1) % rows.len(),
            (Some(i), true) => i.checked_sub(1).unwrap_or(rows.len() - 1),
            (None, false) => rows.partition_point(|r| *r < from) % rows.len(),
            (None, true) => rows
                .partition_point(|r| *r < from)
                .checked_sub(1)
                .unwrap_or(rows.len() - 1),
        };
        self.diff_state.diff_tabs.find.at = Some(at);
        let row = rows[at];
        if let (Some(f), Some(key)) = (doc.file_at(mode, row), &self.diff_state.selection)
            && let Some(folds) = self.diff_state.diff_tabs.folds.get_mut(key)
        {
            folds.remove(&f);
        }
        let shown = self.shown_in(&doc, mode);
        let pos = shown.position(row).unwrap_or(0);
        vec![Effect::ScrollDiff(pos, shown.count())]
    }
    pub(super) fn select_key(&mut self, key: DiffKey) -> Vec<Effect> {
        let known = match &key {
            DiffKey::Path { section, path } => self
                .snapshot
                .as_ref()
                .is_some_and(|s| in_snapshot(s, *section, path)),
            DiffKey::Commit(_) | DiffKey::CommitFile { .. } => true,
            DiffKey::Session(_) => return Vec::new(),
            DiffKey::Changes => self.snapshot.is_some(),
        };
        if known {
            self.tabs.open(Tab::Diff(key.clone()));
        }
        self.choose(key)
    }

    pub(super) fn open_from_diff(&mut self, generation: u64, rel: &str, line: u32) -> Vec<Effect> {
        if generation == self.latest() && self.diff_live() {
            self.open_at(rel, line)
        } else {
            self.set_notice("the diff changed underneath: look again");
            Vec::new()
        }
    }
}

impl DiffState {
    pub(super) fn diff_changed(&mut self) -> Vec<Effect> {
        let find = &mut self.diff_tabs.find;
        find.hits = None;
        find.at = None;
        if !find.open || find.query.is_empty() {
            return Vec::new();
        }
        self.search_diff()
    }
}

impl DiffState {
    pub(crate) fn mode(&self) -> Mode {
        let tabs = &self.diff_tabs;
        self.selection
            .as_ref()
            .and_then(|k| tabs.layouts.get(k))
            .copied()
            .unwrap_or(tabs.default)
    }

    pub(crate) fn wraps(&self) -> bool {
        !self.diff_tabs.unwrapped
    }

    pub(crate) fn folded(&self) -> &BTreeSet<usize> {
        self.selection
            .as_ref()
            .and_then(|k| self.diff_tabs.folds.get(k))
            .unwrap_or(&NONE_FOLDED)
    }

    pub(crate) fn open_file_refusal(&self, file: usize) -> Option<&'static str> {
        let doc = self.diff.get()?;
        if matches!(doc.key, DiffKey::Commit(_)) {
            return Some("a commit's file has no read-only tab yet");
        }
        if matches!(doc.key, DiffKey::Session(_)) {
            return Some("the file lives in the session's worktree");
        }
        match doc.files.get(file) {
            Some(f) if f.new_path.is_some() => None,
            Some(_) => Some("the file was deleted"),
            None => Some("no such file"),
        }
    }

    pub(super) fn selected_path(&self) -> Option<(Section, &str)> {
        match &self.selection {
            Some(DiffKey::Path { section, path }) => Some((*section, path.as_str())),
            _ => None,
        }
    }

    fn search_diff(&mut self) -> Vec<Effect> {
        let Some(doc) = self.diff.get().cloned() else {
            return Vec::new();
        };
        let find = &mut self.diff_tabs.find;
        find.seq += 1;
        vec![Effect::DiffFind {
            doc,
            query: find.query.clone(),
            seq: find.seq,
        }]
    }
}

#[cfg(test)]
mod tests;
