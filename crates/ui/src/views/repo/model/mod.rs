mod actions;
mod arrivals;
mod ask;
mod bars;
mod blame;
mod branch_state;
mod branches;
mod changes_acts;
mod changes_menu;
mod changes_state;
mod ci;
mod comments;
mod commit_chain;
mod commit_flow;
mod diff_state;
mod diffs;
mod editors;
mod error;
mod escape;
mod explorer;
mod find_state;
mod finder;
mod found;
mod generate;
mod generation;
mod history;
mod lint;
mod markdown;
mod mr;
mod orphans;
mod panels;
mod popover;
mod preview;
mod primary;
mod remote_state;
mod reveal;
mod review;
mod review_comments;
mod search;
mod segments;
mod stash_acts;
mod stashes;
mod tab_acts;
mod tree;
mod words;

#[cfg(test)]
pub(crate) mod fixtures;

use std::collections::HashSet;
use std::sync::Arc;

use mono_agents::forge::Pipeline;
use mono_core::diagnostics::Diagnostic;
use mono_core::editor::find::{FindJob, Found};
use mono_core::editor::load::{Binary, Loader, Piece};
use mono_core::editor::{
    CheckJob, Checked, EditorModel, HunkJob, HunksDone, MinimapDone, MinimapJob, ParseJob, Parsed,
    SaveDone, SaveJob,
};
use mono_core::layout::splits::Splits;
use mono_core::settings::TrailingNewline;
use mono_git::ops::{OpRequest, Policy};
use mono_git::parse::ignore::IgnoreRule;
use mono_git::read::{DirEntry, RefScope};
use mono_git::state::{Op, Snapshot};

use super::diff::{DiffDoc, DiffKey, HunkOp};
use super::log::LogDoc;
use crate::widgets::menu::{Key as MenuKey, Nav};

pub(crate) use crate::tabs::{SplitAct, Tab, Tabs};
pub(crate) use actions::RepoAction;
pub(crate) use ask::{Answer, Ask, Closing};
pub(crate) use bars::{Bar, BarAct, BarKind, Focus};
pub(crate) use blame::{BlameCard, BlameJob, BlameKey, BlameOut, InlineBlame};
use branch_state::BranchState;
pub(crate) use branches::{
    Binding, BranchDoc, Card, CardCtx, OrphanRow, RemoteBranch, RootTask, attach_block, card,
    orphan_row, remote_branch, remotes_or_error, root_tasks,
};
pub(crate) use changes_acts::{AllAct, ChangesKey, DiscardAsk, FileAct};
pub(crate) use changes_menu::{Act as ChangesAct, Open as ChangesOpen, Target as ChangesTarget};
use changes_state::ChangesState;
pub(crate) use comments::{CommentCard, Place, line_rows, place};
use commit_flow::CommitFlow;
use diff_state::DiffState;
pub(crate) use diffs::{DiffFind, DiffMsg, DiffTabs, FindAct};
pub(crate) use editors::{
    Doc, EditorInput, EditorView, Editors, ExternalAct, FoldAct, Handoff, Input, MAX_ZOOM,
    MIN_ZOOM, PAGE_GAP, PdfDoc, PdfOpen, binary_notice, loading_text, opened_msg, step_msg,
};
pub(crate) use error::ErrorCard;
pub(crate) use explorer::{
    Explorer, ExplorerDoc, ExplorerId, ExplorerKey, LayoutInput, Line, Listing, Mark, Prompt,
    PromptKind, change_marks, layout, lines,
};
pub(crate) use explorer::{menu as explorer_menu, ops as explorer_ops};
use find_state::FindState;
pub(crate) use finder::{Finder, FinderMsg, RankJob, match_positions, rank};
pub(crate) use generate::{GENERATING, Generate, Generated};
pub(crate) use generation::Gen;
pub(crate) use history::{
    DetailDoc, DetailRow, FilterJob, History, HistoryKey, HistoryMsg, detail_doc,
    filter as history_filter, marker_of,
};
pub(crate) use lint::severity_icon;
pub(crate) use lint::{
    LineMark, LintAsk, LintCounts, LintEnd, LintScope, ProblemRow, ToolStatus, Trigger,
    severity_tone, worst_in,
};
pub(crate) use markdown::{
    Align, Block, CodeLine, Inline, Item, MAX_BLOCKS, MdDoc, parse as parse_markdown, parse_chat,
};
pub(crate) use mr::{MrAsk, MrEnd, MrJob, MrLink, failure as mr_failure};
pub(crate) use orphans::{AttachChoice, AttachMenu, attach_refusal};
pub(crate) use panels::{
    ConflictRow, Explain, OpEnd, PanelAct, PanelButton, PanelKind, PanelState, op_end,
};
pub(crate) use popover::{Pick, PopMsg, PopRow, PopTab, Popover};
pub(crate) use preview::{PreviewJob, PreviewMsg, Previews, is_markdown};
pub(crate) use primary::Primary;
pub(crate) use review::{
    CommentAct, RangeRow, Review, ReviewDoc, ReviewFx, ReviewMsg, SyncEnd, SyncPlan, Target,
};
pub(crate) use review_comments::{ENDED, NOTHING_TO_SEND, cell_of};
pub(crate) use search::MAX_HITS;
pub(crate) use search::{
    ContextJob, Done, FileHits, ReplaceJob, Results, Row, Search, SearchField, SearchJob,
    SearchMsg, SearchOut, Span, Toggle, group, line_range, rows as search_rows,
};
pub(crate) use segments::menu_items;
pub(crate) use segments::{Choice, Menu, Segment, segments, symbol_label};
pub(crate) use stashes::{
    StashDoc, StashEnd, StashJob, StashLine, StashRow, StashVerb, Stat, stash_row,
};
pub(crate) use tree::{Group, Layout, Section, TreeDoc, TreeId, in_snapshot, refold, tree_doc};
pub(crate) use words::chip_words;
pub(crate) use words::{NO_REPO, age, head_words, short_id};

#[cfg(test)]
pub(crate) use crate::pages::Page;
pub(crate) use ci::{
    CiRow, chip_text, rows_folded as ci_rows_folded, status_tone, tone as ci_tone,
};
use panels::Pending;
use remote_state::RemoteState;
#[cfg(test)]
pub(crate) use {
    comments::hunk_text,
    explorer::Counts,
    history::HistoryAct,
    lint::{LINTING, MarkRange, NO_LINTER, line_marks},
    markdown::Run,
    panels::{Link, panel_state},
    popover::RowAct,
    review::{Stop, plan},
    search::Fields,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum WorkspaceTab {
    Sessions,
    Explorer,
    #[default]
    Changes,
}

impl WorkspaceTab {
    pub(crate) const ALL: [WorkspaceTab; 3] = [
        WorkspaceTab::Sessions,
        WorkspaceTab::Explorer,
        WorkspaceTab::Changes,
    ];

    pub(crate) fn title(self) -> &'static str {
        match self {
            WorkspaceTab::Sessions => "Sessions",
            WorkspaceTab::Explorer => "Explorer",
            WorkspaceTab::Changes => "Changes",
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) enum Msg {
    Opened {
        snapshot: Arc<Snapshot>,
        policy: Option<Policy>,
        watch_error: Option<String>,
    },
    OpenFailed(ErrorCard),
    PolicyChanged,
    PolicyRead(Policy),
    ForgeRead(bool),
    Changed(Arc<Snapshot>),
    Tree(u64, Arc<TreeDoc>),
    Diff(u64, DiffKey, Result<Arc<DiffDoc>, ErrorCard>),
    Log(u64, Result<Arc<LogDoc>, ErrorCard>),
    Branches(u64, Result<Arc<BranchDoc>, ErrorCard>),
    Select(DiffKey),
    Toggle(TreeId),
    Hunk(u64, usize, usize),
    OpDone(Result<(), ErrorCard>),
    Dismiss(usize),
    Action {
        action: RepoAction,
        top: usize,
    },
    MessageEdited(String),
    Panel {
        generation: u64,
        act: PanelAct,
    },
    PanelEnd(OpEnd),
    Workspace(WorkspaceTab),
    ExpandDir(String),
    Listed(
        u64,
        u64,
        String,
        Result<Option<Arc<Vec<DirEntry>>>, ErrorCard>,
    ),
    ExplorerLaid(u64, Arc<ExplorerDoc>),
    IgnoreRules(u64, String, Vec<(String, IgnoreRule)>),
    ShowIgnored(bool),
    OpenFile(String),
    OpenWorktree(String),
    PinFile(String),
    ExplorerKey(ExplorerKey),
    ExplorerMenu {
        path: Option<String>,
        at: (f32, f32),
    },
    ToggleIgnored,
    ExplorerPick(explorer_menu::Act),
    ChangesMenu {
        target: ChangesTarget,
        at: (f32, f32),
    },
    ChangesLayout,
    FileAct {
        generation: u64,
        section: Section,
        path: String,
        act: FileAct,
    },
    AllAct {
        generation: u64,
        act: AllAct,
    },
    ConfirmDiscard {
        generation: u64,
        yes: bool,
    },
    ChangesKey(ChangesKey),
    ChangesRow(DiffKey),
    ChangesBlur,
    ChangesPick(ChangesAct),
    PromptEdit(String),
    PromptSubmit,
    ConfirmDelete(bool),
    FsDone(
        explorer_ops::FsOp,
        Result<explorer_ops::FsDone, explorer_ops::FsError>,
    ),
    NewFile,
    ExplorerBlur,
    #[cfg(test)]
    OpenAt(String, u32),
    OpenFromDiff {
        generation: u64,
        rel: String,
        line: u32,
    },
    DocLoaded(String, Result<Arc<EditorModel>, ErrorCard>),
    DocPartial(String, Handoff<(Box<EditorModel>, Loader)>),
    DocBinary(String, Binary),
    PdfOpened(String, Result<Vec<crate::pdf::Size>, String>),
    PdfDrawn(String, usize, f32, Result<Arc<crate::pdf::Page>, String>),
    PdfAllocated(
        String,
        usize,
        iced::advanced::image::Id,
        Result<iced::advanced::image::Allocation, String>,
    ),
    PdfWanted {
        rel: String,
        width: f32,
        offset: f32,
        height: f32,
    },
    PdfZoom(String, i8),
    DocPiece(String, Handoff<(Piece, Option<Loader>)>),
    DocStepLost(String),
    Base(u64, String, Option<String>),
    Parsed(String, Arc<Parsed>),
    HunksDone(String, Arc<HunksDone>),
    MinimapDone(String, Arc<MinimapDone>),
    Saved(String, SaveDone),
    JobLost(String),
    Blamed {
        rel: String,
        seq: u64,
        now_unix: i64,
        out: Arc<BlameOut>,
    },
    InlineBlame(bool),
    SoftWrap(bool),
    CommitMessage {
        oid: String,
        text: Option<String>,
    },
    Split(SplitAct),
    LayoutLoaded(Option<Box<Splits<Tab>>>),
    Edit {
        group: u32,
        rel: String,
        input: EditorInput,
    },
    FocusTab(Tab),
    CloseTab(Tab),
    Dirty(u64, Option<(u64, u64)>),
    Committed(u64, Option<mono_git::committed::Committed>),
    CommittedBase(u64, String, Option<String>),
    Primary {
        generation: u64,
        act: Primary,
    },
    ConfirmPush {
        generation: u64,
        yes: bool,
    },
    ConfirmCommit {
        generation: u64,
        yes: bool,
    },
    Generate(Generate),
    Generated(Generate, Result<Generated, String>),
    SessionQuery(String),
    Bar {
        group: u32,
        act: BarAct,
    },
    Found {
        group: u32,
        rel: String,
        found: Arc<Found>,
    },
    FindLost(u32),
    Answer(Answer),
    Segment(Segment),
    SymbolMenu {
        group: u32,
        rel: String,
        part: usize,
        at: iced::Point,
    },
    Pick(Choice),
    MenuHover(Vec<usize>),
    MenuKey(MenuKey),
    Checked(String, Arc<Checked>),
    External {
        rel: String,
        act: ExternalAct,
    },
    Trailing(TrailingNewline),
    SaveAll,
    Escape,
    RevealBranch(String),
    ShowFound(String),
    MrTitle(String),
    MrBase(String),
    ConfirmMr {
        generation: u64,
        yes: bool,
    },
    MrEnd(Box<MrEnd>),
    DismissMrLink,
    OpenLink(String),
    OpenMr {
        generation: u64,
        url: String,
    },
    UrlOpened(Result<(), String>),
    Pipeline(Option<Box<(u64, Pipeline)>>),
    ToggleCi,
    FoldCiStage(String),
    OpenCi {
        generation: u64,
        url: String,
    },
    TasksChanged,
    ToggleOrphans,
    OrphanAttach {
        generation: u64,
        branch: String,
        at: (f32, f32),
    },
    OrphanDelete {
        generation: u64,
        branch: String,
    },
    AttachPick(AttachChoice),
    Attached(Result<(), ErrorCard>),
    Pop(PopMsg),
    Search(SearchMsg),
    Finder(FinderMsg),
    Preview(PreviewMsg),
    DiffView(DiffMsg),
    History(HistoryMsg),
    Lint(Trigger),
    LintDone(Option<Box<LintEnd>>),
    Diagnostics(Option<Box<(u64, Arc<Vec<Diagnostic>>)>>),
    OpenProblem {
        generation: u64,
        rel: String,
        line: u32,
        col: Option<u32>,
    },
    OpenProblemUrl {
        generation: u64,
        url: String,
    },
    Review(ReviewMsg),
}

#[derive(Clone, Debug)]
pub(crate) enum Effect {
    LoadTree(Arc<Snapshot>, HashSet<TreeId>, Layout),
    Refold(u64, Arc<TreeDoc>, HashSet<TreeId>),
    LoadLog(u64, RefScope),
    LoadBranches(Arc<Snapshot>, u64),
    ReadPolicy,
    LoadDiff(u64, DiffKey),
    Op(Arc<Snapshot>, Policy, OpRequest),
    PanelOp(Arc<Snapshot>, Policy, OpRequest),
    Resolve(Arc<Snapshot>),
    HunkPatch {
        snapshot: Arc<Snapshot>,
        policy: Policy,
        doc: Arc<DiffDoc>,
        file: usize,
        hunk: usize,
    },
    Copy(String),
    CopyText(String),
    Why(String),
    ShowIgnored(bool),
    Fs(explorer_ops::FsOp),
    OpenPath(String),
    OpenTerminal(String),
    ScrollDiff(usize, usize),
    ListDir(u64, u64, String),
    LayoutExplorer(Box<LayoutInput>),
    IgnoreRules(u64, String, Vec<(String, bool)>),
    LoadDoc(String),
    LoadStep(String, Handoff<Loader>),
    OpenPdf(String),
    KeepPdfs(HashSet<String>),
    DrawPdf {
        rel: String,
        page: usize,
        scale: f32,
    },
    AllocPdf {
        rel: String,
        page: usize,
        handle: iced::widget::image::Handle,
    },
    ReadBase(u64, String),
    Parse(String, ParseJob),
    Hunks(String, HunkJob),
    Minimap(String, MinimapJob),
    Blame(BlameJob),
    CommitMessage(String),
    Save(String, SaveJob),
    SaveLayout(Box<Splits<Tab>>),
    Numstat(u64),
    ReadCommitted(u64, String, Option<String>),
    Find(u32, String, FindJob),
    Check(String, CheckJob),
    Focus(Focus),
    RevealHistory(usize, usize),
    LoadDetail(String),
    FilterLog(Box<FilterJob>),
    PushMr(Box<MrJob>),
    Generate(Generate),
    OpenUrl(String),
    LoadStashes(u64),
    StashStat(String),
    Stash(StashJob),
    Attach {
        branch: String,
        task: mono_core::domain::TaskId,
    },
    ListFiles(u64),
    Search(Box<SearchJob>),
    ReadContext(Box<ContextJob>),
    Replace(Box<ReplaceJob>),
    RevealSearch(usize),
    Rank(Box<RankJob>),
    RevealFinder(usize, usize),
    PreviewParse(PreviewJob),
    PreviewCheck {
        rel: String,
        target: String,
    },
    Expand {
        doc: Arc<DiffDoc>,
        file: usize,
        hunk: usize,
        side: super::diff::Side,
    },
    DiffFind {
        doc: Arc<DiffDoc>,
        query: String,
        seq: u64,
    },
    Lint(LintAsk),
    Review(ReviewFx),
}

pub(crate) fn in_changes(snapshot: &Snapshot, path: &str) -> bool {
    snapshot
        .staged
        .iter()
        .chain(&snapshot.unstaged)
        .any(|c| c.path == path || c.from.as_deref() == Some(path))
        || snapshot.conflicted.iter().any(|c| c.path == path)
        || snapshot.untracked.iter().any(|p| p == path)
}

fn is_clean(snapshot: &Snapshot) -> bool {
    snapshot.staged.is_empty()
        && snapshot.unstaged.is_empty()
        && snapshot.untracked.is_empty()
        && snapshot.conflicted.is_empty()
}

pub(crate) fn sum_numstat(stats: &[mono_git::parse::numstat::FileStat]) -> (u64, u64) {
    stats.iter().fold((0, 0), |(a, d), s| {
        (
            a + u64::from(s.added.unwrap_or(0)),
            d + u64::from(s.deleted.unwrap_or(0)),
        )
    })
}

const MAX_ERRORS: usize = 4;

#[derive(Debug, Default)]
pub(crate) struct RepoModel {
    pub snapshot: Option<Arc<Snapshot>>,
    pub start_failed: bool,
    store_policy: Option<Policy>,
    pub(crate) remote: RemoteState,
    pub tree: Gen<TreeDoc>,
    pub(crate) changes: ChangesState,
    pub(crate) diff_state: DiffState,
    pub log: Gen<LogDoc>,
    pub(crate) branch_state: BranchState,
    pub errors: Vec<ErrorCard>,
    message: String,
    message_epoch: u32,
    pending: Option<Pending>,
    notice: Option<(u64, String)>,
    pub workspace: WorkspaceTab,
    pub explorer: Explorer,
    pub tabs: Tabs,
    pub editors: Editors,
    pub(crate) sessions: Vec<crate::views::repo::sessions::SessionRow>,
    pub session_query: String,
    pub ask: Option<Ask>,
    pub menu: Option<Menu>,
    pub(crate) menu_nav: Nav,
    pub(crate) commit: CommitFlow,
    worktree: bool,
    pub(crate) search: Search,
    pub(crate) finding: FindState,
    pub previews: Previews,
    pub history: History,
    pub(crate) lint: lint::Lint,
    pub(crate) reviews: Vec<Review>,
}

#[derive(Debug, Default)]
struct Reload {
    running: Option<u64>,
    again: bool,
    issued: u64,
    applied: u64,
}

impl RepoModel {
    pub(crate) fn tree_live(&self) -> bool {
        self.tree.live(self.latest()).is_some()
    }

    pub(crate) fn diff_live(&self) -> bool {
        self.diff_state.diff.live(self.latest()).is_some()
    }

    pub(crate) fn no_repo(&self) -> bool {
        self.snapshot.as_ref().is_some_and(|s| !s.tracked())
    }

    pub(crate) fn latest(&self) -> u64 {
        self.snapshot.as_ref().map_or(0, |s| s.generation)
    }

    fn tasks_changed(&mut self) -> Vec<Effect> {
        let Some(snap) = self.snapshot.clone() else {
            return Vec::new();
        };
        if self.branch_state.reload.running.is_some() {
            self.branch_state.reload.again = true;
            return Vec::new();
        }
        let load = self.branch_state.load_branches(snap);
        self.branch_state.reload.running = Some(self.branch_state.reload.issued);
        vec![load]
    }

    fn reload_done(&mut self, read: Option<u64>) -> Vec<Effect> {
        if read.is_some() && read != self.branch_state.reload.running {
            return Vec::new();
        }
        self.branch_state.reload.running = None;
        if std::mem::take(&mut self.branch_state.reload.again) {
            self.tasks_changed()
        } else {
            Vec::new()
        }
    }

    fn error(&mut self, card: ErrorCard) {
        if self.errors.last() != Some(&card) {
            self.errors.push(card);
        }
        if self.errors.len() > MAX_ERRORS {
            self.errors.remove(0);
        }
    }

    pub(crate) fn for_worktree() -> Self {
        Self {
            worktree: true,
            ..Self::default()
        }
    }

    pub(crate) fn policy(&self) -> Policy {
        if let Some(b) = self.branch_state.branches.get() {
            return b.policy.clone();
        }
        self.store_policy.clone().unwrap_or_else(|| Policy {
            default_branch: "main".into(),
            direct_commits_allowed: false,
            ..Policy::default()
        })
    }

    pub(crate) fn allowed(&self) -> Vec<Op> {
        let Some(s) = &self.snapshot else {
            return Vec::new();
        };
        self.policy().allowed(s)
    }

    fn on_snapshot(&mut self, snap: &Arc<Snapshot>) -> Vec<Effect> {
        if snap.generation <= self.latest() {
            return Vec::new();
        }
        if let Some(DiffKey::Path { section, path }) = &self.diff_state.selection
            && !in_snapshot(snap, *section, path)
        {
            self.diff_state.selection = None;
            self.diff_state.diff.clear();
        }
        if self.snapshot.as_ref().map(|s| &s.head) != Some(&snap.head) {
            self.remote.ci_open = false;
        }
        let g = snap.generation;
        if self
            .pending
            .as_ref()
            .is_some_and(|p| p.finished && g > p.generation)
        {
            self.pending = None;
        }
        if self.notice.as_ref().is_some_and(|(at, _)| g > *at) {
            self.notice = None;
        }
        if self
            .commit
            .confirm_push
            .as_ref()
            .is_some_and(|a| g > a.generation)
        {
            self.commit.confirm_push = None;
        }
        if self
            .commit
            .commit_ask
            .as_ref()
            .is_some_and(|a| g > a.generation)
        {
            self.commit.commit_ask = None;
        }
        if self
            .changes
            .discard_ask
            .as_ref()
            .is_some_and(|a| g > a.generation)
        {
            self.changes.discard_ask = None;
        }
        if self
            .branch_state
            .attach_menu
            .as_ref()
            .is_some_and(|a| g > a.generation)
        {
            self.branch_state.attach_menu = None;
            self.menu_nav = Nav::default();
        }
        self.history_snapshot(g);
        let before = self.tabs.active().cloned();
        self.tabs.retain(|t| match t {
            Tab::Diff(DiffKey::Path { section, path }) => in_snapshot(snap, *section, path),
            _ => true,
        });
        let switched = self.tabs.active() != before.as_ref();
        let prev = self.snapshot.replace(snap.clone());
        self.follow_mr_ask(snap);
        let mut fx = vec![Effect::LoadTree(
            snap.clone(),
            self.changes.collapsed.clone(),
            self.changes.changes_layout,
        )];
        if snap.tracked() {
            fx.push(Effect::LoadLog(g, self.history.scope()));
            fx.push(self.branch_state.load_branches(snap.clone()));
        }
        self.reviews_snapshot(snap);
        if let Some(k) = self.diff_state.selection.clone() {
            fx.extend(self.load_selected(k));
        }
        if is_clean(snap) {
            self.changes.dirty.offer(g, g, Arc::new((0, 0)));
        } else {
            fx.push(Effect::Numstat(g));
        }
        fx.extend(self.explorer_snapshot());
        fx.extend(self.pop_snapshot(g));
        fx.extend(self.search_snapshot());
        fx.extend(self.editors.editors_snapshot(snap, prev.as_deref()));
        fx.extend(self.lint.lint_snapshot(snap, prev.as_deref()));
        if switched {
            fx.extend(self.activated());
        }
        fx.extend(self.after_commit(g));
        fx
    }

    pub(crate) fn diff_shown(&self) -> bool {
        matches!(
            (self.tabs.active(), &self.diff_state.selection),
            (Some(Tab::Diff(k)), Some(s)) if k == s
        )
    }

    fn activated(&mut self) -> Vec<Effect> {
        match self.tabs.active().cloned() {
            Some(Tab::Diff(key)) => self.choose(key),
            Some(Tab::File(rel)) => {
                self.explorer.selected = Some(rel.clone());
                self.finding.touch_recent(&rel);
                self.ensure_doc(&rel)
            }
            Some(Tab::Page(_) | Tab::Search | Tab::Preview(_) | Tab::History | Tab::Session)
            | None => Vec::new(),
        }
    }

    pub(crate) fn dirty_lines(&self) -> Option<(u64, u64)> {
        let snap = self.snapshot.as_ref()?;
        if is_clean(snap) {
            return None;
        }
        self.changes.dirty.get().map(|d| **d)
    }

    fn op(&self, req: OpRequest) -> Vec<Effect> {
        if self.pending.is_some() {
            return Vec::new();
        }
        match &self.snapshot {
            Some(s) => vec![Effect::Op(s.clone(), self.policy(), req)],
            None => Vec::new(),
        }
    }

    pub(crate) fn update(&mut self, msg: Msg) -> Vec<Effect> {
        let before = self.tabs.layout().clone();
        let mut fx = self.apply(msg);
        fx.extend(self.previews_pass());
        self.drop_stale_symbol_menu();
        if *self.tabs.layout() != before {
            let layout = self.tabs.layout();
            self.editors
                .views
                .retain(|(g, _), _| layout.group(*g).is_some());
            self.editors.settle_views(layout);
            fx.push(Effect::SaveLayout(Box::new(self.tabs.layout().clone())));
        }
        fx
    }

    fn close_tab(&mut self, tab: &Tab) -> Vec<Effect> {
        let before = self.tabs.active().cloned();
        self.tabs.close(tab);
        let mut fx = Vec::new();
        if let Tab::Diff(k) = tab
            && !self.tabs.shows(tab)
        {
            self.diff_state.diff_tabs.forget(k);
            if let DiffKey::Session(id) = k {
                fx = self.close_review(*id);
            }
        }
        if let Tab::Diff(k) = tab
            && self.diff_state.selection.as_ref() == Some(k)
        {
            self.diff_state.selection = None;
            self.diff_state.diff.clear();
        }
        if let Tab::File(rel) | Tab::Preview(rel) = tab {
            let had = self.editors.pdfs.contains_key(rel);
            self.drop_unshown(rel);
            if had && !self.editors.pdfs.contains_key(rel) {
                fx.push(Effect::KeepPdfs(self.editors.pdf_paths()));
            }
        }
        if self.tabs.active() != before.as_ref() {
            fx.extend(self.activated());
        }
        fx
    }

    fn shown_files(&mut self) -> Vec<Effect> {
        let files: Vec<String> = self
            .tabs
            .layout()
            .groups()
            .iter()
            .filter_map(|g| match g.active_tab() {
                Some(Tab::File(rel)) => Some(rel.clone()),
                _ => None,
            })
            .collect();
        files.iter().flat_map(|rel| self.ensure_doc(rel)).collect()
    }

    fn split_act(&mut self, act: SplitAct) -> Vec<Effect> {
        let before = self.tabs.active().cloned();
        let closed = self.tabs.act(act);
        let mut gone = Vec::new();
        for t in &closed {
            if let Tab::Diff(DiffKey::Session(id)) = t
                && !self.tabs.shows(t)
            {
                gone.extend(self.close_review(*id));
            }
            if let Tab::Diff(k) = t
                && self.diff_state.selection.as_ref() == Some(k)
                && !self.tabs.shows(t)
            {
                self.diff_state.selection = None;
                self.diff_state.diff.clear();
            }
            if let Tab::File(rel) | Tab::Preview(rel) = t {
                self.drop_unshown(rel);
            }
        }
        let mut fx = if self.tabs.active() == before.as_ref() {
            Vec::new()
        } else {
            self.activated()
        };
        fx.extend(self.shown_files());
        fx.extend(gone);
        fx
    }

    fn layout_loaded(&mut self, splits: Option<Box<Splits<Tab>>>) -> Vec<Effect> {
        let Some(splits) = splits else {
            return Vec::new();
        };
        if !self.tabs.restore(*splits) {
            return Vec::new();
        }
        if let Some(snap) = self.snapshot.clone() {
            self.tabs.retain(|t| match t {
                Tab::Diff(DiffKey::Path { section, path }) => in_snapshot(&snap, *section, path),
                _ => true,
            });
        }
        self.tabs
            .retain(|t| !matches!(t, Tab::Diff(DiffKey::Session(_))));
        let mut fx = self.activated();
        fx.extend(self.shown_files());
        fx
    }

    fn apply(&mut self, msg: Msg) -> Vec<Effect> {
        match msg {
            Msg::Opened {
                snapshot,
                policy,
                watch_error,
            } => self.opened(&snapshot, policy, watch_error),
            Msg::PolicyChanged => self.policy_changed(),
            Msg::ForgeRead(ready) => {
                self.remote.forge = Some(ready);
                Vec::new()
            }
            Msg::PolicyRead(p) => self.policy_read(p),
            Msg::OpenFailed(e) => {
                self.start_failed = true;
                self.error(e);
                Vec::new()
            }
            Msg::Changed(s) => self.on_snapshot(&s),
            Msg::Tree(g, t) => self.tree_read(g, t),
            Msg::Diff(g, key, r) => self.diff_read(g, key, r),
            Msg::Log(g, r) => self.log_read(g, r),
            Msg::Branches(g, r) => self.branches_read(g, r),
            Msg::Select(key) => self.select_key(key),
            Msg::Toggle(id) => self.toggle_tree(id),
            Msg::Hunk(rev, f, h) => match self.diff_state.diff.get() {
                Some(d) if d.revision == rev => self.hunk(f, h),
                _ => Vec::new(),
            },
            Msg::OpDone(r) => {
                if let Err(e) = r {
                    self.error(e);
                }
                Vec::new()
            }
            Msg::Dismiss(ix) => {
                if ix < self.errors.len() {
                    self.errors.remove(ix);
                }
                Vec::new()
            }
            Msg::Action { action, top } => self.action(action, top),
            Msg::MessageEdited(text) => {
                self.message = text;
                Vec::new()
            }
            Msg::Panel { generation, act } => self.panel_act(generation, act),
            Msg::PanelEnd(end) => self.panel_end(end),
            Msg::Workspace(tab) => {
                self.workspace = tab;
                Vec::new()
            }
            Msg::ExpandDir(dir) => self.expand_dir(&dir),
            Msg::Listed(g, seq, dir, r) => self.listed(g, seq, dir, r),
            Msg::ExplorerLaid(g, doc) => {
                self.explorer_laid(g, doc);
                Vec::new()
            }
            Msg::IgnoreRules(g, dir, rules) => {
                self.explorer.ignore_rules(g, dir, rules);
                Vec::new()
            }
            Msg::ShowIgnored(show) => self.set_show_ignored(show),
            Msg::OpenFile(rel) => self.open_file(&rel),
            Msg::OpenWorktree(rel) => self.open_worktree(&rel),
            Msg::PinFile(rel) => self.pin_file(rel),
            Msg::ExplorerKey(key) => self.explorer_key(key),
            Msg::ExplorerMenu { path, at } => self.open_explorer_menu(path, at),
            Msg::ToggleIgnored => self.explorer.toggle_ignored(),
            Msg::ExplorerPick(act) => self.explorer_pick(act),
            Msg::ChangesMenu { target, at } => self.open_changes_menu(target, at),
            Msg::ChangesLayout => self.toggle_layout(),
            Msg::FileAct {
                generation,
                section,
                path,
                act,
            } => self.file_act(generation, section, path, act),
            Msg::AllAct { generation, act } => self.all_act(generation, act),
            Msg::ConfirmDiscard { generation, yes } => self.confirm_discard(generation, yes),
            Msg::ChangesKey(key) => self.changes_key(key),
            Msg::ChangesRow(key) => {
                self.changes.changes_focused = true;
                self.apply(Msg::Select(key))
            }
            Msg::ChangesBlur => {
                self.changes.changes_focused = false;
                Vec::new()
            }
            Msg::ChangesPick(act) => self.changes_pick(act),
            Msg::PromptEdit(text) => {
                self.explorer.prompt_edit(text);
                Vec::new()
            }
            Msg::PromptSubmit => self.prompt_submit(),
            Msg::ConfirmDelete(yes) => self.confirm_delete(yes),
            Msg::FsDone(op, r) => self.fs_done(&op, r),
            Msg::NewFile => self.new_file(),
            Msg::ExplorerBlur => {
                self.explorer.focused = false;
                Vec::new()
            }
            #[cfg(test)]
            Msg::OpenAt(rel, line) => self.open_at(&rel, line),
            Msg::OpenFromDiff {
                generation,
                rel,
                line,
            } => self.open_from_diff(generation, &rel, line),
            Msg::DocLoaded(rel, r) => self.doc_loaded(&rel, r),
            Msg::DocPartial(rel, h) => self.doc_partial(&rel, &h),
            Msg::DocBinary(rel, b) => self.editors.doc_binary(&rel, b),
            Msg::PdfOpened(rel, r) => self.editors.pdf_opened(&rel, r),
            Msg::PdfDrawn(rel, page, scale, r) => self.pdf_drawn(&rel, page, scale, r),
            Msg::PdfAllocated(rel, page, id, r) => self.editors.pdf_allocated(&rel, page, id, r),
            Msg::PdfWanted {
                rel,
                width,
                offset,
                height,
            } => self.editors.pdf_wanted(&rel, width, offset, height),
            Msg::PdfZoom(rel, step) => self.editors.pdf_zoom(&rel, step),
            Msg::DocPiece(rel, h) => self.doc_piece(&rel, &h),
            Msg::DocStepLost(rel) => {
                self.editors.doc_step_lost(&rel);
                Vec::new()
            }
            Msg::Base(g, rel, text) => self.base_read(g, &rel, text),
            Msg::Parsed(rel, p) => self.parsed(&rel, p),
            Msg::MinimapDone(rel, d) => self.minimap_done(&rel, d),
            Msg::HunksDone(rel, d) => self.hunks_done(&rel, d),
            Msg::Blamed {
                rel,
                seq,
                now_unix,
                out,
            } => self.editors.blamed(&rel, seq, now_unix, out),
            Msg::InlineBlame(on) => self.editors.set_inline_blame(on),
            Msg::SoftWrap(on) => {
                self.editors.soft_wrap = on;
                Vec::new()
            }
            Msg::DiffView(m) => self.diff_msg(m),
            Msg::History(m) => self.history_msg(m),
            Msg::Lint(why) => self.lint.lint_trigger(why),
            Msg::LintDone(end) => self.lint.lint_done(end),
            Msg::Diagnostics(entry) => {
                self.lint.set_diagnostics(entry.map(|b| *b));
                Vec::new()
            }
            Msg::OpenProblem {
                generation,
                rel,
                line,
                col,
            } => self.open_problem(generation, &rel, (line, col)),
            Msg::OpenProblemUrl { generation, url } => self.open_problem_url(generation, url),
            Msg::Review(m) => self.review_msg(m),
            Msg::CommitMessage { oid, text } => self.editors.message_read(&oid, text),
            Msg::Saved(rel, d) => self.saved(&rel, d),
            Msg::JobLost(rel) => {
                self.job_lost(&rel);
                Vec::new()
            }
            Msg::Edit { group, rel, input } => self.edit(group, &rel, input),
            Msg::Split(act) => self.split_or_ask(act),
            Msg::LayoutLoaded(splits) => self.layout_loaded(splits),
            Msg::FocusTab(tab) => self.focus_tab(&tab),
            Msg::CloseTab(tab) => self.close_or_ask(&tab),
            Msg::Bar { group, act } => self.bar(group, act),
            Msg::Found { group, rel, found } => self.found(group, rel, found),
            Msg::FindLost(group) => {
                self.find_lost(group);
                Vec::new()
            }
            Msg::Answer(a) => self.answer(a),
            Msg::Segment(seg) => self.segment(seg),
            Msg::SymbolMenu {
                group,
                rel,
                part,
                at,
            } => self.symbol_menu(group, rel, part, at),
            Msg::Pick(choice) => self.pick(choice),
            Msg::MenuHover(path) => {
                self.menu_nav.hover(&path);
                Vec::new()
            }
            Msg::MenuKey(key) => self.menu_key(key),
            Msg::Checked(rel, c) => self.checked(&rel, c),
            Msg::External { rel, act } => self.external(&rel, act),
            Msg::Trailing(policy) => {
                self.editors.trailing = policy;
                Vec::new()
            }
            Msg::SaveAll => self.save_dirty(),
            Msg::Escape => self.escape(),
            Msg::Primary { generation, act } => self.primary(generation, act),
            Msg::ConfirmPush { generation, yes } => self.confirm(generation, yes),
            Msg::ConfirmCommit { generation, yes } => self.confirm_commit(generation, yes),
            Msg::Generate(kind) => self.generate(kind),
            Msg::Generated(kind, r) => {
                self.generated(kind, r);
                Vec::new()
            }
            Msg::SessionQuery(q) => {
                self.session_query = q;
                Vec::new()
            }
            Msg::RevealBranch(name) => self.reveal_branch(name),
            Msg::ShowFound(rel) => self.show_found(rel),
            Msg::MrTitle(text) => {
                if let Some(ask) = &mut self.remote.confirm_mr {
                    ask.title = text;
                }
                Vec::new()
            }
            Msg::MrBase(text) => {
                if let Some(ask) = &mut self.remote.confirm_mr {
                    ask.base = text;
                }
                Vec::new()
            }
            Msg::ConfirmMr { generation, yes } => self.confirm_mr(generation, yes),
            Msg::MrEnd(done) => self.mr_end(*done),
            Msg::DismissMrLink => {
                self.remote.mr_link = None;
                Vec::new()
            }
            Msg::OpenLink(url) => self.open_url(url),
            Msg::OpenMr { generation, url } => self.open_mr(generation, url),
            Msg::Pipeline(entry) => {
                self.remote.set_pipeline(entry.map(|b| *b));
                Vec::new()
            }
            Msg::ToggleCi => {
                self.toggle_ci();
                Vec::new()
            }
            Msg::FoldCiStage(stage) => {
                self.remote.fold_ci_stage(stage);
                Vec::new()
            }
            Msg::OpenCi { generation, url } => self.open_ci(generation, url),
            Msg::UrlOpened(r) => {
                if let Err(e) = r {
                    self.error(ErrorCard::plain("Cannot open the link", e));
                }
                Vec::new()
            }
            Msg::TasksChanged => self.tasks_changed(),
            Msg::ToggleOrphans => {
                self.branch_state.toggle_orphans();
                Vec::new()
            }
            Msg::OrphanAttach {
                generation,
                branch,
                at,
            } => self.orphan_attach(generation, branch, Some(at)),
            Msg::OrphanDelete { generation, branch } => self.orphan_delete(generation, branch),
            Msg::AttachPick(choice) => self.attach_pick(choice),
            Msg::Attached(r) => self.attached(r),
            Msg::Pop(m) => self.pop_msg(m),
            Msg::Search(m) => self.search_msg(m),
            Msg::Finder(m) => self.finder_msg(m),
            Msg::Preview(m) => self.preview_msg(m),
            Msg::Committed(g, layer) => self.committed_layer(g, layer),
            Msg::CommittedBase(g, rel, text) => self.committed_read(g, &rel, text),
            Msg::Dirty(g, counts) => self.changes.dirty_read(g, counts),
        }
    }

    pub(crate) fn head_text(&self) -> Option<String> {
        let snap = self.snapshot.as_ref()?;
        let names = self.branch_state.branches.get().map(|b| &b.names);
        Some(head_words(&snap.head, |oid| {
            names.and_then(|n| n.get(oid).cloned())
        }))
    }

    pub(crate) fn status_branch(&self) -> String {
        let Some(snap) = &self.snapshot else {
            let text = if self.start_failed {
                "not a repository"
            } else {
                "opening…"
            };
            return text.into();
        };
        let names = self.branch_state.branches.get().map(|b| &b.names);
        words::branch_words(&snap.head, |oid| names.and_then(|n| n.get(oid).cloned()))
    }

    pub(crate) fn status_sync(&self) -> Option<String> {
        self.snapshot.as_deref().and_then(words::sync_words)
    }

    pub(crate) fn status_sync_act(&self) -> Option<(Primary, String)> {
        let s = self.snapshot.as_deref()?;
        if s.upstream_gone || self.pending.is_some() {
            return None;
        }
        Some(match s.behind {
            0 => (Primary::Fetch, "Fetch".to_owned()),
            1 => (Primary::Pull, "Pull 1 commit".to_owned()),
            n => (Primary::Pull, format!("Pull {n} commits")),
        })
    }

    pub(crate) fn branch_chip(&self) -> Option<String> {
        self.snapshot.as_ref().map(|s| words::chip_words(&s.head))
    }
}

impl DiffState {
    pub(crate) fn diff_error(&self) -> Option<&ErrorCard> {
        self.diff_error
            .as_ref()
            .filter(|(k, _)| Some(k) == self.selection.as_ref())
            .map(|(_, e)| e)
    }
}

impl BranchState {
    pub(super) fn load_branches(&mut self, snap: Arc<Snapshot>) -> Effect {
        self.reload.issued += 1;
        Effect::LoadBranches(snap, self.reload.issued)
    }
}

#[cfg(test)]
mod tests {
    use super::fixtures::*;
    use super::*;
    use mono_git::state::HeadState;

    #[test]
    fn msg_opened_loads_everything_for_the_first_generation() {
        let (m, fx) = opened();
        assert_eq!(
            kinds(&fx),
            ["tree", "log", "branches", "numstat", "list", "layout"]
        );
        assert_eq!(m.latest(), 1);
        assert!(m.errors.is_empty());
        let mut m = RepoModel::default();
        m.update(Msg::Opened {
            snapshot: at(1),
            policy: Some(Policy {
                default_branch: "trunk".into(),
                direct_commits_allowed: true,
                ..Policy::default()
            }),
            watch_error: Some("inotify limit".into()),
        });
        assert_eq!(m.errors[0].title, "Watcher did not start");
        assert_eq!(m.policy().default_branch, "trunk");
    }

    #[test]
    fn msg_open_failed_shows_a_card() {
        let mut m = RepoModel::default();
        assert!(!m.start_failed);
        let fx = m.update(Msg::OpenFailed(ErrorCard::plain(
            "Cannot open",
            "not a repo",
        )));
        assert!(fx.is_empty() && m.start_failed);
        assert_eq!(m.status_branch(), "not a repository");
        assert_eq!(RepoModel::default().status_branch(), "opening…");
        assert_eq!(m.branch_chip(), None, "no chip before a snapshot");
    }

    #[test]
    fn msg_changed_reloads_and_drops_a_path_that_left_the_snapshot() {
        let mut m = loaded();
        assert!(m.update(Msg::Changed(at(1))).is_empty(), "same generation");
        let mut gone = (*at(2)).clone();
        gone.unstaged.clear();
        let fx = m.update(Msg::Changed(Arc::new(gone)));
        assert_eq!(
            kinds(&fx),
            [
                "tree", "log", "branches", "numstat", "list", "layout", "lint"
            ]
        );
        assert!(m.diff_state.selection.is_none() && m.diff_state.diff.get().is_none());
        assert!(m.tabs.list().is_empty(), "its diff tab went with it");
        let mut m = loaded();
        let fx = m.update(Msg::Changed(at(2)));
        assert_eq!(
            kinds(&fx),
            [
                "tree", "log", "branches", "diff", "numstat", "list", "layout", "lint"
            ]
        );
        assert_eq!(m.diff_state.selection, Some(unstaged_key()));
        assert_eq!(m.tabs.active(), Some(&Tab::Diff(unstaged_key())));
    }

    #[test]
    fn msg_tree_auto_selects_the_first_change_and_drops_stale_trees() {
        let (mut m, _) = opened();
        let tree = Arc::new(tree_doc(&at(1), &HashSet::new(), Layout::Tree));
        let fx = m.update(Msg::Tree(1, tree.clone()));
        assert_eq!(kinds(&fx), ["scroll", "diff"]);
        assert!(m.diff_state.auto);
        assert_eq!(m.diff_state.selection, Some(staged_key()));
        m.update(Msg::Changed(at(2)));
        assert!(m.update(Msg::Tree(1, tree)).is_empty());
    }

    #[test]
    fn msg_diff_is_taken_only_for_the_selection_and_generation() {
        let mut m = loaded();
        assert!(m.diff_state.diff.get().is_some());
        m.update(Msg::Diff(1, staged_key(), Err(ErrorCard::plain("x", "y"))));
        assert!(m.errors.is_empty());
        m.update(Msg::Changed(at(2)));
        m.update(Msg::Diff(
            1,
            unstaged_key(),
            Err(ErrorCard::plain("old", "y")),
        ));
        assert!(m.errors.is_empty());
        m.update(Msg::Diff(
            2,
            unstaged_key(),
            Err(ErrorCard::plain("new", "y")),
        ));
        assert_eq!(
            m.diff_state.diff_error().map(|e| e.title.as_str()),
            Some("new")
        );
        assert!(m.errors.is_empty());
    }

    #[test]
    fn msg_log_selects_head_on_a_clean_tree() {
        let mut m = RepoModel::default();
        let mut clean = (*at(1)).clone();
        clean.staged.clear();
        clean.unstaged.clear();
        clean.untracked.clear();
        let clean = Arc::new(clean);
        m.update(Msg::Opened {
            snapshot: clean.clone(),
            policy: None,
            watch_error: None,
        });
        assert!(
            m.update(Msg::Tree(
                1,
                Arc::new(tree_doc(&clean, &HashSet::new(), Layout::Tree))
            ))
            .is_empty()
        );
        let fx = m.update(Msg::Log(1, Ok(log_doc())));
        assert_eq!(kinds(&fx), ["scroll", "diff"]);
        let head = log_doc().commits[0].id.clone();
        assert_eq!(m.diff_state.selection, Some(DiffKey::Commit(head)));
        m.update(Msg::Log(1, Err(ErrorCard::plain("log", "failed"))));
        assert_eq!(m.errors.len(), 1);
        m.update(Msg::Changed(Arc::new(Snapshot {
            generation: 2,
            ..(*clean).clone()
        })));
        assert!(m.update(Msg::Log(1, Ok(log_doc()))).is_empty());
    }

    #[test]
    fn msg_branches_set_policy_names_and_errors() {
        let (mut m, _) = opened();
        m.update(Msg::Branches(1, Ok(branch_doc(true))));
        assert_eq!(m.branch_state.branches.get().unwrap().cards.len(), 1);
        assert_eq!(m.status_branch(), "feat/x");
        assert_eq!(m.status_sync().as_deref(), Some("↑2 ↓1"));
        assert_eq!(m.branch_chip().as_deref(), Some("feat/x"));
        let mut r = (*at(2)).clone();
        r.head = HeadState::Rebasing {
            onto: "c0ffee".into(),
            head_name: Some("feat/x".into()),
            step: Some(1),
            total: Some(2),
        };
        let mut m2 = RepoModel::default();
        m2.update(Msg::Opened {
            snapshot: Arc::new(r),
            policy: None,
            watch_error: None,
        });
        m2.update(Msg::Branches(2, Ok(branch_doc(true))));
        assert_eq!(m2.status_branch(), "rebasing feat/x 1/2 onto main");
        assert_eq!(
            m2.head_text().as_deref(),
            Some("rebasing feat/x 1/2 onto main")
        );
        assert_eq!(m2.branch_chip().as_deref(), Some("rebasing 1/2"));
        m.update(Msg::Branches(
            1,
            Err(ErrorCard::plain("branches", "failed")),
        ));
        assert_eq!(m.errors.len(), 1);
        m.update(Msg::Changed(at(2)));
        m.update(Msg::Branches(1, Err(ErrorCard::plain("stale", "failed"))));
        assert_eq!(m.errors.len(), 1);
    }

    #[test]
    fn msg_select_is_a_user_choice() {
        let mut m = loaded();
        assert!(m.update(Msg::Select(unstaged_key())).is_empty());
        let fx = m.update(Msg::Select(DiffKey::Commit("abc".into())));
        assert_eq!(kinds(&fx), ["scroll", "diff"]);
        assert!(!m.diff_state.auto && m.diff_state.diff.get().is_none());
        let tree = Arc::new(tree_doc(&at(1), &HashSet::new(), Layout::Tree));
        assert!(m.update(Msg::Tree(1, tree)).is_empty());
    }

    #[test]
    fn msg_toggle_folds_and_refolds() {
        let mut m = loaded();
        let id = TreeId::Section(Group::Changes);
        let fx = m.update(Msg::Toggle(id.clone()));
        assert_eq!(kinds(&fx), ["refold"]);
        assert!(m.changes.collapsed.contains(&id));
        m.update(Msg::Toggle(id.clone()));
        assert!(!m.changes.collapsed.contains(&id));
        assert!(RepoModel::default().update(Msg::Toggle(id)).is_empty());
    }

    #[test]
    fn the_current_hunk_is_the_rows_or_the_first() {
        let mut m = loaded();
        assert_eq!(m.current_hunk(0), Some((0, 0)));
        assert_eq!(m.current_hunk(99), Some((0, 0)));
        m.diff_state.diff.clear();
        assert_eq!(m.current_hunk(0), None);
    }

    #[test]
    fn msg_hunk_asks_for_a_patch_only_when_allowed() {
        let mut m = loaded();
        assert_eq!(kinds(&m.update(Msg::Hunk(0, 0, 0))), ["hunk"]);
        assert!(m.update(Msg::Hunk(0, 0, 9)).is_empty(), "no such hunk");
        assert!(m.update(Msg::Hunk(0, 5, 0)).is_empty(), "no such file");
        let mut s = (*at(2)).clone();
        s.head = HeadState::Detached {
            commit: "c0ffee".into(),
        };
        m.update(Msg::Changed(Arc::new(s)));
        m.update(Msg::Diff(
            2,
            unstaged_key(),
            Ok(doc(unstaged_key(), WORKTREE, HunkOp::Stage)),
        ));
        assert!(m.update(Msg::Hunk(0, 0, 0)).is_empty());
        assert_eq!(m.hunk_label(), None);
    }

    #[test]
    fn msg_op_done_shows_only_failures() {
        let mut m = RepoModel::default();
        m.update(Msg::OpDone(Ok(())));
        assert!(m.errors.is_empty());
        let e = ErrorCard::plain("Stage failed", "x");
        m.update(Msg::OpDone(Err(e.clone())));
        m.update(Msg::OpDone(Err(e)));
        assert_eq!(m.errors.len(), 1, "the same card is not repeated");
        for i in 0..6 {
            m.update(Msg::OpDone(Err(ErrorCard::plain(format!("e{i}"), ""))));
        }
        assert_eq!(m.errors.len(), MAX_ERRORS);
        assert_eq!(m.errors[0].title, "e2");
    }

    #[test]
    fn msg_dismiss_removes_one_card() {
        let mut m = RepoModel::default();
        m.update(Msg::OpDone(Err(ErrorCard::plain("a", ""))));
        m.update(Msg::OpDone(Err(ErrorCard::plain("b", ""))));
        m.update(Msg::Dismiss(0));
        assert_eq!(m.errors[0].title, "b");
        m.update(Msg::Dismiss(7));
        assert_eq!(m.errors.len(), 1);
    }

    #[test]
    fn allowed_follows_the_policy_and_the_snapshot() {
        assert!(RepoModel::default().allowed().is_empty());
        let m = loaded();
        let ops = m.allowed();
        assert!(ops.contains(&Op::Stage) && ops.contains(&Op::DeleteBranch));
    }

    fn superseded() -> RepoModel {
        let mut m = loaded();
        m.update(Msg::Changed(at(2)));
        m
    }

    #[test]
    fn refold_of_a_stale_tree_cannot_replace_a_newer_one() {
        let mut m = superseded();
        let fx = m.update(Msg::Toggle(TreeId::Section(Group::Changes)));
        for e in &fx {
            if let Effect::Refold(g, ..) = e {
                assert_eq!(*g, 1, "a refold is tagged with its tree's generation");
            }
        }
        let old = m.tree.get().unwrap().clone();
        let refolded = Arc::new(refold(&old, &HashSet::new()));
        m.update(Msg::Tree(1, refolded.clone()));
        assert!(!Arc::ptr_eq(m.tree.get().unwrap(), &refolded));
    }

    #[test]
    fn a_path_not_in_the_latest_snapshot_cannot_be_selected() {
        let mut m = loaded();
        let ghost = DiffKey::Path {
            section: Section::Untracked,
            path: "deleted-meanwhile.txt".into(),
        };
        assert!(m.update(Msg::Select(ghost)).is_empty());
        assert_eq!(m.diff_state.selection, Some(unstaged_key()));
    }

    #[test]
    fn stale_tree_and_diff_are_not_interactive() {
        let m = superseded();
        assert!(!m.tree_live() && !m.diff_live());
        assert_eq!(m.hunk_label(), None);
        assert!(!m.available(RepoAction::StageHunk, 0));
        let fresh = loaded();
        assert!(fresh.tree_live() && fresh.diff_live());
    }

    #[test]
    fn a_stale_diff_is_never_staged_against_a_newer_snapshot() {
        let mut m = superseded();
        assert!(m.update(Msg::Hunk(0, 0, 0)).is_empty());
        assert!(
            m.update(Msg::Action {
                action: RepoAction::StageHunk,
                top: 0
            })
            .is_empty()
        );
    }

    #[test]
    fn a_failed_diff_shows_its_error_instead_of_reading_forever() {
        let mut m = loaded();
        m.update(Msg::Select(staged_key()));
        m.update(Msg::Diff(
            1,
            staged_key(),
            Err(ErrorCard::plain("Cannot read the diff", "boom")),
        ));
        assert_eq!(
            m.diff_state.diff_error().map(|e| e.detail.as_str()),
            Some("boom")
        );
        m.update(Msg::Select(unstaged_key()));
        assert!(m.diff_state.diff_error().is_none());
    }

    fn policy(branch: &str, direct: bool) -> Policy {
        Policy {
            default_branch: branch.into(),
            direct_commits_allowed: direct,
            ..Policy::default()
        }
    }

    fn doc_under(p: Policy) -> Arc<BranchDoc> {
        let mut d = (*branch_doc(true)).clone();
        d.policy = p;
        Arc::new(d)
    }

    #[test]
    fn msg_policy_changed_asks_for_a_read_once_a_repository_is_open() {
        let mut m = RepoModel::default();
        assert!(m.update(Msg::PolicyChanged).is_empty());
        let (mut m, _) = opened();
        assert_eq!(kinds(&m.update(Msg::PolicyChanged)), ["read-policy"]);
    }

    #[test]
    fn msg_policy_read_reloads_the_branches_only_when_it_differs() {
        let mut m = loaded();
        m.update(Msg::PolicyRead(policy("main", false)));
        assert_eq!(
            kinds(&m.update(Msg::PolicyRead(policy("trunk", true)))),
            ["branches"]
        );
        assert!(m.update(Msg::PolicyRead(policy("trunk", true))).is_empty());
        let mut m = loaded();
        m.update(Msg::PolicyRead(policy("trunk", true)));
        m.update(Msg::Branches(1, Ok(doc_under(policy("trunk", true)))));
        assert_eq!(m.policy(), policy("trunk", true));
    }

    #[test]
    fn a_branch_document_under_an_old_policy_is_not_shown() {
        let mut m = loaded();
        m.update(Msg::PolicyRead(policy("trunk", true)));
        let mut late = (*branch_doc(false)).clone();
        late.policy = policy("main", false);
        let fx = m.update(Msg::Branches(1, Ok(Arc::new(late))));
        assert_eq!(kinds(&fx), ["read-policy"], "settle which policy holds");
        assert!(
            m.branch_state.branches.get().unwrap().cards[0].offer_delete,
            "the late document was not taken"
        );
        m.update(Msg::Branches(1, Ok(doc_under(policy("trunk", true)))));
        assert_eq!(m.policy(), policy("trunk", true));
    }

    #[test]
    fn msg_workspace_switches_the_tab() {
        let mut m = RepoModel::default();
        assert_eq!(m.workspace, WorkspaceTab::Changes);
        for t in WorkspaceTab::ALL {
            assert!(m.update(Msg::Workspace(t)).is_empty());
            assert_eq!(m.workspace, t);
            assert!(!t.title().is_empty());
        }
    }

    #[test]
    fn msg_select_opens_a_tab_only_for_a_known_change() {
        let mut m = loaded();
        assert_eq!(m.tabs.list(), [Tab::Diff(unstaged_key())]);
        m.update(Msg::Select(staged_key()));
        assert_eq!(m.tabs.active(), Some(&Tab::Diff(staged_key())));
        let commit = DiffKey::Commit("abc".into());
        m.update(Msg::Select(commit.clone()));
        assert_eq!(m.tabs.active(), Some(&Tab::Diff(commit)));
        let ghost = DiffKey::Path {
            section: Section::Untracked,
            path: "never.txt".into(),
        };
        assert!(m.update(Msg::Select(ghost.clone())).is_empty());
        assert!(!m.tabs.list().contains(&Tab::Diff(ghost)));
    }

    #[test]
    fn msg_focus_tab_selects_its_diff_or_reads_its_file() {
        let mut m = loaded();
        m.update(Msg::Select(staged_key()));
        let fx = m.update(Msg::FocusTab(Tab::Diff(unstaged_key())));
        assert_eq!(kinds(&fx), ["scroll", "diff"]);
        assert_eq!(m.diff_state.selection, Some(unstaged_key()));
        assert!(m.update(Msg::FocusTab(Tab::File("x".into()))).is_empty());
        m.tabs.open(Tab::File("README.md".into()));
        m.update(Msg::FocusTab(Tab::Diff(unstaged_key())));
        let fx = m.update(Msg::FocusTab(Tab::File("README.md".into())));
        assert_eq!(kinds(&fx), ["load-doc", "read-base"]);
        m.update(Msg::FocusTab(Tab::Diff(unstaged_key())));
        let fx = m.update(Msg::FocusTab(Tab::File("README.md".into())));
        assert!(kinds(&fx).is_empty(), "being read already");
        assert!(m.update(Msg::FocusTab(Tab::Page(Page::Board))).is_empty());
    }

    #[test]
    fn msg_close_tab_activates_the_neighbour() {
        let mut m = loaded();
        m.tabs.open(Tab::File("a.txt".into()));
        let fx = m.update(Msg::CloseTab(Tab::File("a.txt".into())));
        assert_eq!(m.tabs.active(), Some(&Tab::Diff(unstaged_key())));
        assert!(kinds(&fx).is_empty(), "its diff is already selected");
        m.tabs.open(Tab::File("b.txt".into()));
        let fx = m.update(Msg::CloseTab(Tab::Diff(unstaged_key())));
        assert!(kinds(&fx).is_empty());
        assert!(
            matches!(&fx[..], [Effect::SaveLayout(s)] if s.groups()[0].tabs == [Tab::File("b.txt".into())]),
            "the groups changed: they are stored"
        );
        assert_eq!(m.tabs.active(), Some(&Tab::File("b.txt".into())));
        let fx = m.update(Msg::CloseTab(Tab::File("b.txt".into())));
        assert!(kinds(&fx).is_empty());
        assert_eq!(m.tabs.active(), None);
        assert!(m.update(Msg::CloseTab(Tab::File("zzz".into()))).is_empty());
    }

    #[test]
    fn msg_dirty_counts_follow_the_latest_snapshot() {
        let mut m = loaded();
        assert_eq!(m.dirty_lines(), None, "not counted yet");
        m.update(Msg::Dirty(1, Some((12, 3))));
        assert_eq!(m.dirty_lines(), Some((12, 3)));
        m.update(Msg::Changed(at(2)));
        assert_eq!(m.dirty_lines(), Some((12, 3)), "the last counts known");
        m.update(Msg::Dirty(2, Some((5, 5))));
        m.update(Msg::Dirty(1, Some((1, 1))));
        assert_eq!(m.dirty_lines(), Some((5, 5)), "older than shown");
        m.update(Msg::Dirty(1, None));
        assert_eq!(
            m.dirty_lines(),
            Some((5, 5)),
            "an older failure changes nothing"
        );
        m.update(Msg::Dirty(2, None));
        assert_eq!(m.dirty_lines(), None);
        let mut clean = (*at(3)).clone();
        clean.staged.clear();
        clean.unstaged.clear();
        clean.untracked.clear();
        let fx = m.update(Msg::Changed(Arc::new(clean)));
        assert!(!kinds(&fx).contains(&"numstat"));
        assert_eq!(m.dirty_lines(), None, "clean is not dirty");
        assert_eq!(m.changes.dirty.get().map(|d| **d), Some((0, 0)));
    }

    #[test]
    fn numstat_sums_added_and_deleted_lines() {
        let raw = include_bytes!("../../../../../../tests/fixtures/git/numstat.txt");
        let stats = mono_git::parse::numstat::parse_numstat(raw).unwrap();
        let (a, d) = sum_numstat(&stats);
        let want_a: u64 = stats.iter().map(|s| u64::from(s.added.unwrap_or(0))).sum();
        let want_d: u64 = stats
            .iter()
            .map(|s| u64::from(s.deleted.unwrap_or(0)))
            .sum();
        assert_eq!((a, d), (want_a, want_d));
        assert!(
            stats.iter().any(|s| s.added.is_none()),
            "a binary file counts 0"
        );
        assert_eq!(sum_numstat(&[]), (0, 0));
    }

    #[test]
    fn a_snapshot_that_drops_the_active_diff_tab_shows_the_next_one() {
        let mut m = loaded();
        m.update(Msg::Select(staged_key()));
        m.update(Msg::FocusTab(Tab::Diff(unstaged_key())));
        let mut gone = (*at(2)).clone();
        gone.unstaged.clear();
        let fx = m.update(Msg::Changed(Arc::new(gone)));
        assert_eq!(m.tabs.active(), Some(&Tab::Diff(staged_key())));
        assert_eq!(
            m.diff_state.selection,
            Some(staged_key()),
            "the shown tab is selected"
        );
        assert!(kinds(&fx).contains(&"diff"), "and its diff is read");
    }

    #[test]
    fn counts_overtaken_by_a_snapshot_are_still_shown() {
        let mut m = loaded();
        m.update(Msg::Changed(at(2)));
        m.update(Msg::Dirty(1, Some((4, 2))));
        assert_eq!(m.dirty_lines(), Some((4, 2)), "the last counts known");
    }

    #[test]
    fn a_snapshot_storm_faster_than_the_log_read_still_moves_history() {
        let (mut m, _) = opened();
        for g in 2..6 {
            m.update(Msg::Changed(at(g)));
            m.update(Msg::Log(g - 1, Ok(log_doc())));
            assert_eq!(m.log.generation(), g - 1, "the read of {}", g - 1);
        }
        assert!(
            m.log.live(m.latest()).is_none(),
            "acting waits for the latest"
        );
        assert!(
            m.update(Msg::Log(3, Ok(log_doc()))).is_empty(),
            "older stays out"
        );
        assert_eq!(m.log.generation(), 4);
    }

    #[test]
    fn a_snapshot_storm_faster_than_the_branch_read_still_moves_the_list() {
        let (mut m, _) = opened();
        for g in 2..6 {
            m.update(Msg::Changed(at(g)));
            m.update(Msg::Branches(g - 1, Ok(branch_doc(true))));
            assert_eq!(
                m.branch_state.branches.generation(),
                g - 1,
                "the read of {}",
                g - 1
            );
        }
        assert!(m.branch_state.branches.live(m.latest()).is_none());
    }

    #[test]
    fn in_changes_names_every_group_and_rename_sources() {
        assert!(in_changes(&at(1), "letters.txt") && !in_changes(&at(1), "nope"));
        assert!(in_changes(&at(1), "src/old.rs"), "a rename source");
        assert!(in_changes(&fixtures::snap(), "c.txt"), "a conflicted path");
        assert!(in_changes(&at(1), "notes.txt"), "an untracked path");
    }
}
