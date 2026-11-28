mod branch_view;
#[cfg(test)]
pub(crate) use branch_view::CARD_ID as POPOVER_ID;
mod changes_column;
mod changes_view;
mod clip;
mod comments_view;
#[cfg(test)]
pub(crate) use changes_view::more_button_id;
pub(crate) mod chrome;
pub(crate) mod ci_view;
pub(crate) mod commit_panel;
pub mod diff;
pub(crate) mod diff_view;
pub(crate) mod editor;
mod effects;
pub(crate) mod empty;
mod explorer_view;
pub(crate) mod file;
mod follow;
mod follow_act;
mod group_view;
mod history_view;
pub mod jobs;
mod lint_view;
pub(crate) mod log;
pub(crate) mod merge_panel;
pub mod model;
pub(crate) mod mr_view;
pub(crate) mod panel;
mod plexus;
pub(crate) mod preview_view;
pub(crate) mod rebase_panel;
pub(crate) mod remote;
mod review_view;
pub(crate) mod search_view;
mod usage_view;
pub(crate) use search_view::accent_runs;
#[cfg(test)]
pub(crate) use search_view::{FINDER_CARD_ID, FINDER_W};
mod session_host;
pub(crate) mod sessions;
mod sessions_tab;
mod sidebar;
pub(crate) mod start;
mod status_view;
mod terminal;

use std::path::PathBuf;
use std::sync::Arc;

use crate::widgets::virtual_list::Port;
use iced::widget::{button, column, container, mouse_area, row, text_editor};
use iced::{Color, Element, Length, Task};
use mono_agents::forge::RunnerFor;
use mono_core::domain::RepoId;
use mono_core::events::{Bus, Event};

use self::effects::{Lanes, LintWiring};
use self::jobs::{Session, SessionRef};
use self::model::{ErrorCard, RepoAction, RepoModel, WorkspaceTab};
use crate::kit;
use crate::pool::Pool;
use crate::tabs::{Tab, TabIcon};
use crate::theme::{self, Look, color};
use crate::views::session::{self, SessionEnv, SessionView};
use crate::widgets::virtual_list::VirtualList;
use crate::wiring::AgentWiring;

const TREE_FLOOR_ROWS: usize = 3;
const CHANGES_GAP: f32 = theme::MAX_PAD / 2.0;
const TREE_LIST: &str = "repo-tree";
const DIFF_LIST: &str = "repo-diff";
const HISTORY_LIST: &str = "repo-history";
const DETAIL_LIST: &str = "repo-history-files";
const BRANCH_LIST: &str = "repo-branches";
const STASH_LIST: &str = "repo-stashes";
const CONFLICT_LIST: &str = "repo-conflicts";
const EXPLORER_LIST: &str = "repo-explorer";
const PROMPT_ID: &str = "repo-explorer-prompt";
const SESSION_LIST: &str = "repo-sessions";
const ORPHAN_LIST: &str = "repo-orphans";
const MR_FILES_LIST: &str = "repo-mr-files";
const CI_LIST: &str = "repo-ci-jobs";
const PDF_LIST: &str = "repo-pdf-pages";
const SEARCH_LIST: &str = "repo-search";
const FINDER_LIST: &str = "repo-finder";
const PROBLEMS_LIST: &str = "repo-problems";
const REVIEW_LIST: &str = "repo-review-commits";
const FOLLOW_TREE_LIST: &str = "repo-follow-tree";
const FOLLOW_FILES_LIST: &str = "repo-follow-files";
const NO_W: f32 = 44.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum List {
    Tree,
    Diff,
    History,
    HistoryFiles,
    Branches,
    Stashes,
    Conflicts,
    Explorer,
    Sessions,
    Orphans,
    MrFiles,
    Ci,
    Search,
    Finder,
    Problems,
    Review,
    Pdf,
    FollowTree,
    FollowFiles,
}

type HistoryRows = (usize, Option<(usize, usize)>);

#[derive(Clone, Debug)]
pub(crate) enum Msg {
    Started(Result<SessionRef, ErrorCard>),
    Model(model::Msg),
    Scrolled(List, Port),
    Editor(text_editor::Action),
    OpenRepoSettings,
    ShowPanel,
    Why(String),
    Hover(String, bool),
    InExplorer(bool),
    ChangesHover(model::Section, String, bool),
    InChanges(bool),
    LayoutSaved(Result<(), String>),
    PdfsKept(Option<usize>),
    ToggleUsage,
    RefreshUsage,
    UsageRead(Result<usage_view::Refreshed, String>),
    ToggleContext,
    Initials(Option<String>),
    HistoryHover(String, bool),
    Session(session::Msg),
    Term(session::Msg),
    TermResize(f32, f32),
    ToggleTerminal,
    ShowProblems,
    Watched(
        mono_core::domain::SessionId,
        Result<Arc<jobs::Watched>, ErrorCard>,
    ),
    Start(start::Msg),
    CommentBox(text_editor::Action),
    NextComment,
    FollowWatched(u64, Result<Arc<jobs::Watched>, ErrorCard>),
    FollowRead(u64, u64, Result<Arc<follow::FollowDoc>, String>),
    FollowToggle(String),
    FollowFold(follow::Fold, model::TreeId),
    FollowReview(session::model::TabId, String),
    FollowOpen(String),
    SessionLines(session::model::TabId, Option<(u64, u64)>),
    Follow(follow_act::FollowMsg),
    FollowModel(u64, model::Msg),
    FollowEditor(u64, text_editor::Action),
    Scoped(u64, Box<model::Msg>),
    EditorClip(crate::widgets::menu::Msg<crate::widgets::clip::Act>),
    DiffClipOpen(iced::Point, Option<String>),
    DiffClip(crate::widgets::menu::Msg<crate::widgets::clip::Act>),
    DiffCopy(String),
}

impl From<model::Msg> for Msg {
    fn from(m: model::Msg) -> Self {
        Msg::Model(m)
    }
}

#[derive(Clone, Debug, Default)]
struct LaunchEnv {
    data_home: Option<std::ffi::OsString>,
    home: Option<std::ffi::OsString>,
    shell: Option<PathBuf>,
    exe: Option<PathBuf>,
}

impl LaunchEnv {
    #[allow(clippy::disallowed_methods, reason = "boot-time read")]
    fn from_env() -> Self {
        Self {
            data_home: std::env::var_os("XDG_DATA_HOME"),
            home: std::env::var_os("HOME"),
            shell: std::env::var_os("SHELL").map(PathBuf::from),
            exe: std::env::current_exe().ok(),
        }
    }
}

pub(crate) struct RepoView {
    pending_row: Option<start::RowKey>,
    id: RepoId,
    name: String,
    path: PathBuf,
    db: Option<PathBuf>,
    pool: Pool,
    lanes: Lanes,
    bus: Bus,
    session: Option<Arc<Session>>,
    pub(crate) model: RepoModel,
    tree_list: VirtualList,
    diff_list: VirtualList,
    history_list: VirtualList,
    detail_list: VirtualList,
    history_hover: Option<String>,
    history_hover_at: Option<(usize, HistoryRows)>,
    history_was_shown: bool,
    branch_list: VirtualList,
    stash_list: VirtualList,
    conflict_list: VirtualList,
    explorer_list: VirtualList,
    explorer_hover: Option<String>,
    in_explorer: bool,
    changes_hover: Option<(model::Section, String)>,
    in_changes: bool,
    session_list: VirtualList,
    orphan_list: VirtualList,
    mr_files_list: VirtualList,
    ci_list: VirtualList,
    usage: usage_view::Usage,
    context_open: bool,
    search_list: VirtualList,
    search_was_shown: bool,
    session_was_shown: bool,
    previews_drawn: std::collections::HashMap<String, Option<u64>>,
    finder_list: VirtualList,
    problems_list: VirtualList,
    review_list: VirtualList,
    pdf_list: VirtualList,
    follow: Option<follow::Follow>,
    follow_epoch: u64,
    term_dirs: std::collections::HashMap<session::model::TabId, PathBuf>,
    session_lines: std::collections::HashMap<session::model::TabId, (u64, u64)>,
    lines_reading: std::collections::HashMap<session::model::TabId, bool>,
    search_stamp: u64,
    follow_tree_list: VirtualList,
    follow_files_list: VirtualList,
    watched: std::collections::HashMap<mono_core::domain::SessionId, Arc<jobs::Watched>>,
    comment_box: text_editor::Content,
    box_seq: Option<u64>,
    cards: comments_view::Cards,
    wraps: diff_view::Wraps,
    look: Look,
    lint: Option<LintWiring>,
    lint_runner: Arc<dyn mono_agents::lint::ToolRun>,
    lint_stamps: Arc<std::sync::Mutex<Option<mono_agents::lint::Stamps>>>,
    finder_opened: u64,
    runners: RunnerFor,
    search_path: Option<std::ffi::OsString>,
    launch_env: LaunchEnv,
    offset: time::UtcOffset,
    message: text_editor::Content,
    message_epoch: u32,
    layout_seq: u64,
    layout_gate: Arc<std::sync::Mutex<u64>>,
    pub(crate) session_page: SessionView,
    pub(crate) term_page: SessionView,
    term: terminal::TermPane,
    pub(crate) start: start::Start,
    pub(crate) wiring: AgentWiring,
    clip: Option<crate::widgets::clip::Open<clip::EditorAt>>,
    diff_clip: Option<crate::widgets::clip::Open<Option<String>>>,
    diff_all: u64,
}

fn died<T>() -> Result<T, ErrorCard> {
    Err(ErrorCard::died())
}

fn job<T: Send + 'static>(
    pool: &Pool,
    f: impl FnOnce() -> T + Send + 'static,
    done: impl FnOnce(Option<T>) -> Msg + Send + 'static,
) -> Task<Msg> {
    pool.task(f, done)
}

impl RepoView {
    #[allow(clippy::disallowed_methods, reason = "boot-time read")]
    pub(crate) fn new(
        id: RepoId,
        name: String,
        path: PathBuf,
        db: Option<PathBuf>,
        pool: Pool,
        bus: Bus,
        wiring: AgentWiring,
    ) -> Self {
        let launch_env = LaunchEnv::from_env();
        let search_path = std::env::var_os("PATH");
        let session_env = SessionEnv {
            shell: launch_env.shell.clone(),
            path: search_path.clone(),
            home: launch_env.home.clone(),
            mcp_command: launch_env.exe.clone(),
        };
        let harness = start::harness(&wiring, launch_env.exe.as_deref());
        let ties = (wiring.clone(), bus.clone());
        let term_page = SessionView::new(&name, session_env.clone(), harness.clone(), ties.clone())
            .for_terminal();
        let session_page = SessionView::new(&name, session_env, harness, ties);
        Self {
            id,
            name,
            path,
            db,
            pool,
            lanes: Lanes::default(),
            bus,
            session: None,
            model: RepoModel::default(),
            tree_list: VirtualList::rows(TREE_LIST),
            diff_list: VirtualList::rows(DIFF_LIST).tracking_width(),
            history_list: VirtualList::rows(HISTORY_LIST),
            detail_list: VirtualList::rows(DETAIL_LIST),
            history_hover: None,
            history_hover_at: None,
            history_was_shown: false,
            branch_list: VirtualList::token(BRANCH_LIST, Look::row2),
            stash_list: VirtualList::token(STASH_LIST, Look::row2),
            conflict_list: VirtualList::rows(CONFLICT_LIST),
            explorer_list: VirtualList::rows(EXPLORER_LIST),
            explorer_hover: None,
            in_explorer: false,
            changes_hover: None,
            in_changes: false,
            session_list: VirtualList::token(SESSION_LIST, kit::row::row3),
            orphan_list: VirtualList::scaled(ORPHAN_LIST, 2.0),
            mr_files_list: VirtualList::rows(MR_FILES_LIST),
            ci_list: VirtualList::rows(CI_LIST),
            usage: usage_view::Usage::default(),
            context_open: false,
            search_list: VirtualList::rows(SEARCH_LIST),
            search_was_shown: false,
            session_was_shown: false,
            previews_drawn: std::collections::HashMap::new(),
            finder_list: VirtualList::rows(FINDER_LIST),
            problems_list: VirtualList::rows(PROBLEMS_LIST),
            review_list: VirtualList::token(REVIEW_LIST, Look::row2),
            pdf_list: VirtualList::rows(PDF_LIST).tracking_width(),
            watched: std::collections::HashMap::new(),
            follow: None,
            follow_epoch: 0,
            term_dirs: std::collections::HashMap::new(),
            session_lines: std::collections::HashMap::new(),
            lines_reading: std::collections::HashMap::new(),
            search_stamp: 0,
            follow_tree_list: VirtualList::rows(FOLLOW_TREE_LIST),
            follow_files_list: VirtualList::rows(FOLLOW_FILES_LIST),
            comment_box: text_editor::Content::new(),
            box_seq: None,
            cards: comments_view::Cards::default(),
            wraps: diff_view::Wraps::default(),
            look: Look::DEFAULT,
            lint: None,
            lint_runner: Arc::new(mono_agents::lint::GitRunner),
            lint_stamps: Arc::default(),
            finder_opened: 0,
            runners: mono_agents::forge::path_runners(),
            search_path,
            launch_env,
            offset: time::UtcOffset::UTC,
            message: text_editor::Content::new(),
            message_epoch: 0,
            layout_seq: 0,
            layout_gate: Arc::default(),
            session_page,
            term_page,
            term: terminal::TermPane::default(),
            start: start::Start::default(),
            pending_row: None,
            wiring,
            clip: None,
            diff_clip: None,
            diff_all: 0,
        }
    }

    #[cfg(test)]
    pub(crate) fn with_sessions(
        mut self,
        harness: Arc<dyn mono_agents::harness::Harness>,
        env: SessionEnv,
    ) -> Self {
        let ties = (self.wiring.clone(), self.bus.clone());
        self.term_page =
            SessionView::new(&self.name, env.clone(), harness.clone(), ties.clone()).for_terminal();
        self.session_page = SessionView::new(&self.name, env, harness, ties);
        self
    }

    pub(crate) fn with_runners(mut self, runners: RunnerFor) -> Self {
        self.runners = runners;
        self
    }

    pub(crate) fn with_offset(mut self, offset: time::UtcOffset) -> Self {
        self.offset = offset;
        self
    }

    pub(crate) fn with_lint(
        mut self,
        cache: Arc<mono_core::diagnostics::DiagnosticsCache>,
        cancel: Arc<std::sync::atomic::AtomicBool>,
    ) -> Self {
        self.lint = Some(LintWiring { cache, cancel });
        self
    }

    #[cfg(test)]
    pub(crate) fn lint_wired(&self) -> bool {
        self.lint.is_some()
    }

    #[cfg(test)]
    pub(crate) fn with_lint_runner(mut self, runner: Arc<dyn mono_agents::lint::ToolRun>) -> Self {
        self.lint_runner = runner;
        self
    }

    #[cfg(test)]
    pub(crate) fn with_search_path(mut self, path: std::ffi::OsString) -> Self {
        self.search_path = Some(path);
        self
    }

    pub(crate) fn id(&self) -> RepoId {
        self.id
    }

    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    pub(crate) fn set_window_profile(&mut self, name: Option<String>) -> Task<Msg> {
        if self.session_page.window_name() == name.as_deref() {
            return Task::none();
        }
        self.session_page.set_window(name);
        self.sync_who();
        self.usage.reset();
        self.refresh_usage();
        self.refresh_rows();
        self.read_window_usage()
    }

    pub(crate) fn window_identity(&self) -> Option<String> {
        let name = self.session_page.window_profile()?;
        let profile = self.session_page.profile_named(name);
        mono_agents::harness::profiles::identity(profile.as_ref(), &self.wiring.home)
    }

    pub(crate) fn profile_names(&self) -> Vec<String> {
        self.session_page.profile_names()
    }

    pub(crate) fn close_profile(&mut self, profile: &str) -> Task<Msg> {
        let tabs: Vec<_> = self
            .session_page
            .model
            .tabs
            .iter()
            .filter(|t| match &t.kind {
                session::model::Kind::Agent(a) => {
                    session::same_profile(a.profile.as_deref(), profile)
                }
                session::model::Kind::Shell(_) => false,
            })
            .map(|t| t.id)
            .collect();
        let mut tasks = Vec::with_capacity(tabs.len());
        for t in tabs {
            tasks.push(self.update(Msg::Session(session::Msg::Close(t))));
        }
        Task::batch(tasks)
    }

    pub(crate) fn live_by_profile(&self) -> Vec<crate::views::projects::profile_bar::Live> {
        self.session_page.live_by_profile()
    }

    pub(crate) fn set_face(&mut self, face: crate::kit::avatar::Face) {
        if self.session_page.model.face != face {
            self.session_page.model.face = face;
            self.refresh_rows();
        }
    }

    pub(crate) fn rename(&mut self, name: String) {
        self.session_page.model.rename(&name);
        self.term_page.model.rename(&name);
        self.name = name;
    }

    #[cfg(test)]
    pub(crate) fn open_session(&self) -> Option<&Arc<Session>> {
        self.session.as_ref()
    }

    pub(crate) fn boot(&self) -> Task<Msg> {
        let (path, bus, db, id) = (
            self.path.clone(),
            self.bus.clone(),
            self.db.clone(),
            self.id,
        );
        let audit = self.wiring.audit.clone();
        job(
            &self.pool,
            move || {
                let settings = db.as_deref().and_then(jobs::open_settings_at);
                let git = jobs::git_from(settings.as_ref())?;
                let store = db.as_deref().and_then(jobs::open_store_at);
                let started = jobs::start(&path, bus, store, settings, git, Some(id))?;
                if let Some(a) = audit {
                    started.0.attach_audit(a);
                }
                Ok(started)
            },
            |r| Msg::Started(r.unwrap_or_else(|| Err(ErrorCard::died()))),
        )
    }

    pub(crate) fn on_bus(&mut self, event: &Event) -> Task<Msg> {
        if matches!(event, Event::TaskChanged(_)) {
            return self.apply(model::Msg::TasksChanged);
        }
        if let Some(t) = self.follow_bus(event) {
            let review = self.review_bus(event).unwrap_or_else(Task::none);
            return Task::batch([t, review]);
        }
        if let Some(t) = self.review_bus(event) {
            return t;
        }
        let Event::RepoChanged { repo, generation } = event else {
            return Task::none();
        };
        let Some(s) = &self.session else {
            return Task::none();
        };
        if *repo != s.handle.id() || *generation <= self.model.latest() {
            return Task::none();
        }
        let snap = s.handle.latest();
        self.apply(model::Msg::Changed(snap))
    }

    pub(crate) fn on_lag(&mut self) -> Task<Msg> {
        let reviews = Task::batch([self.review_lag(), self.follow_lag()]);
        let Some(s) = &self.session else {
            return reviews;
        };
        let snap = s.handle.latest();
        if snap.generation <= self.model.latest() {
            return reviews;
        }
        Task::batch([reviews, self.apply(model::Msg::Changed(snap))])
    }

    fn top(&self) -> usize {
        let m = &self.model;
        if let Some(Tab::File(rel)) = m.tabs.active() {
            return m.editors.view(m.tabs.focus_group(), rel).top;
        }
        if !m.diff_shown() {
            return 0;
        }
        let Some(shown) = m.shown() else {
            return 0;
        };
        let extra = self.diff_extras(&shown);
        self.diff_list.visible_sparse(shown.count(), &extra).start
    }

    pub(crate) fn split(&mut self, act: model::SplitAct) -> Task<Msg> {
        let done = self.apply(model::Msg::Split(act));
        match self.model.tabs.active() {
            Some(Tab::File(_)) => {
                let id = editor_id(self.model.tabs.focus_group());
                done.chain(iced::widget::operation::focus(id))
            }
            _ => done,
        }
    }

    pub(crate) fn perform(&mut self, action: RepoAction) -> Task<Msg> {
        match action {
            RepoAction::ToggleTerminal => return self.toggle_terminal(),
            RepoAction::SendToTerminal => return self.send_editor_line(),
            _ => {}
        }
        let top = self.top();
        self.apply(model::Msg::Action { action, top })
    }

    pub(crate) fn available(&self, action: RepoAction) -> bool {
        self.model.available(action, self.top())
    }

    pub(crate) fn apply(&mut self, msg: model::Msg) -> Task<Msg> {
        if matches!(msg, model::Msg::Escape)
            && (self.close_clip()
                || (!self.model.above_status_open() && self.usage.close())
                || std::mem::take(&mut self.context_open)
                || self.start_escape())
        {
            return Task::none();
        }
        if matches!(msg, model::Msg::Escape)
            && let Some(f) = self.follow.as_ref()
            && f.model.changes_menu.is_some()
        {
            let epoch = f.epoch();
            return self.follow_apply(epoch, msg);
        }
        let moved = matches!(msg, model::Msg::ExplorerKey(_));
        let branches = matches!(msg, model::Msg::Branches(..));
        let forge = if matches!(msg, model::Msg::Opened { .. }) {
            effects::forge::read_forge(&self.jobs(), self.runners.clone())
        } else {
            Task::none()
        };
        let fx = self.model.update(msg);
        if self.model.ci_open() {
            self.usage.close();
        }
        self.drop_shifted_history_hover();
        let reveal = if moved {
            self.reveal_selected()
        } else {
            Task::none()
        };
        if self.model.message_epoch() != self.message_epoch {
            self.message_epoch = self.model.message_epoch();
            self.message = text_editor::Content::with_text(self.model.message());
        }
        let reset = self.sync_sources();
        self.refresh_cards();
        let card = self.sync_comment_box();
        let mut follow = self.follow_sync();
        if branches {
            follow = Task::batch([follow, self.follow_branches()]);
        }
        Task::batch(
            fx.into_iter()
                .map(|e| self.effect(e))
                .chain([reset, reveal, card, follow, forge]),
        )
    }

    fn reveal_selected(&mut self) -> Task<Msg> {
        let x = &self.model.explorer;
        let (Some(doc), Some(sel)) = (x.doc.get(), x.selected.as_deref()) else {
            return Task::none();
        };
        let all = model::lines(&doc.rows, x.prompt.as_ref());
        let at = all
            .iter()
            .position(|line| matches!(line, model::Line::Row(r) if doc.rows[*r].id.path == sel));
        match at {
            Some(ix) => self.explorer_list.reveal(ix, all.len()),
            None => Task::none(),
        }
    }

    const PDF_MARGIN: f32 = 24.0;

    fn pdf_look(&mut self) -> Task<Msg> {
        let shown: Vec<String> = self
            .model
            .tabs
            .layout()
            .groups()
            .iter()
            .filter_map(|g| match g.active_tab() {
                Some(Tab::File(rel)) if self.model.editors.pdfs.contains_key(rel) => {
                    Some(rel.clone())
                }
                _ => None,
            })
            .collect();
        if shown.is_empty() {
            return Task::none();
        }
        let width = (self.pdf_list.width().unwrap_or(0.0) - Self::PDF_MARGIN).max(0.0);
        let (offset, height) = (self.pdf_list.offset(), self.pdf_list.height());
        let mut tasks = Vec::new();
        for rel in shown {
            let fx = self.model.update(model::Msg::PdfWanted {
                rel,
                width,
                offset,
                height,
            });
            tasks.extend(fx.into_iter().map(|e| self.effect(e)));
        }
        Task::batch(tasks)
    }

    fn sync_sources(&mut self) -> Task<Msg> {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let shown = self.model.search_shown();
        let back = if shown && !self.search_was_shown {
            self.search_list.restore()
        } else {
            Task::none()
        };
        self.search_was_shown = shown;
        let history = self.model.history_shown();
        let again = if history && !self.history_was_shown {
            self.history_list.restore()
        } else {
            Task::none()
        };
        self.history_was_shown = history;
        let session = self.session_shown();
        let again = if session && !self.session_was_shown {
            Task::batch([again, self.session_page.restore().map(Msg::Session)])
        } else {
            again
        };
        self.session_was_shown = session;
        let mut files = DefaultHasher::new();
        self.model.history.selected.hash(&mut files);
        let files = self.detail_list.set_source(files.finish());
        let back = Task::batch([back, again, files, self.restore_previews(), self.pdf_look()]);
        let Some(tab) = self.model.tabs.active().cloned() else {
            return back;
        };
        let mut h = DefaultHasher::new();
        tab.hash(&mut h);
        match tab {
            Tab::Diff(super::repo::diff::DiffKey::Session(_)) => {
                let key = h.finish();
                let lists = [
                    self.diff_list.set_source(key),
                    self.review_list.set_source(key),
                ];
                Task::batch([back, Task::batch(lists)])
            }
            Tab::Diff(_) => Task::batch([back, self.diff_list.set_source(h.finish())]),
            Tab::File(_)
            | Tab::Page(_)
            | Tab::Search
            | Tab::Preview(_)
            | Tab::History
            | Tab::Session => back,
        }
    }

    fn restore_previews(&mut self) -> Task<Msg> {
        let tasks = self.previews_to_restore().into_iter().map(|(rel, y)| {
            iced::widget::operation::scroll_to(
                preview_view::preview_id(&rel),
                iced::widget::scrollable::AbsoluteOffset {
                    x: None,
                    y: Some(y),
                },
            )
        });
        Task::batch(tasks)
    }

    fn previews_to_restore(&mut self) -> Vec<(String, f32)> {
        let m = &self.model;
        let now: std::collections::HashMap<String, Option<u64>> = m
            .tabs
            .layout()
            .groups()
            .iter()
            .filter_map(|g| match g.active_tab() {
                Some(Tab::Preview(rel)) => Some(rel.clone()),
                _ => None,
            })
            .map(|rel| {
                let v = m.previews.get(&rel).and_then(|p| p.version);
                (rel, v)
            })
            .collect();
        let mut back: Vec<(String, f32)> = now
            .iter()
            .filter(|(rel, v)| self.previews_drawn.get(*rel) != Some(*v))
            .map(|(rel, _)| {
                let y = m.previews.get(rel).map_or(0.0, |p| p.scroll);
                (rel.clone(), y)
            })
            .collect();
        back.sort_by(|a, b| a.0.cmp(&b.0));
        self.previews_drawn = now;
        back
    }

    pub(crate) fn relayout(&mut self) -> Task<Msg> {
        for l in [
            &mut self.tree_list,
            &mut self.diff_list,
            &mut self.history_list,
            &mut self.detail_list,
            &mut self.branch_list,
            &mut self.stash_list,
            &mut self.conflict_list,
            &mut self.explorer_list,
            &mut self.session_list,
            &mut self.orphan_list,
            &mut self.mr_files_list,
            &mut self.ci_list,
            &mut self.search_list,
            &mut self.finder_list,
            &mut self.problems_list,
            &mut self.review_list,
        ] {
            l.reset_height();
        }
        self.restore()
    }

    #[cfg(test)]
    pub(crate) fn row_height(&self) -> f32 {
        self.history_list.row_height()
    }

    pub(crate) fn follow(&mut self, look: Look) {
        for l in [
            &mut self.tree_list,
            &mut self.diff_list,
            &mut self.history_list,
            &mut self.detail_list,
            &mut self.branch_list,
            &mut self.stash_list,
            &mut self.conflict_list,
            &mut self.explorer_list,
            &mut self.session_list,
            &mut self.orphan_list,
            &mut self.mr_files_list,
            &mut self.ci_list,
            &mut self.search_list,
            &mut self.finder_list,
            &mut self.problems_list,
            &mut self.review_list,
        ] {
            l.follow(look);
        }
        self.session_page.follow(look);
        self.term_page.follow(look);
        self.look = look;
        self.refresh_cards();
    }

    pub(crate) fn restore(&mut self) -> Task<Msg> {
        let transcript = self.session_page.restore().map(Msg::Session);
        Task::batch([
            transcript,
            self.tree_list.restore(),
            self.diff_list.restore(),
            self.history_list.restore(),
            self.detail_list.restore(),
            self.branch_list.restore(),
            self.stash_list.restore(),
            self.conflict_list.restore(),
            self.explorer_list.restore(),
            self.session_list.restore(),
            self.orphan_list.restore(),
            self.mr_files_list.restore(),
            self.ci_list.restore(),
            self.search_list.restore(),
            self.finder_list.restore(),
            self.problems_list.restore(),
            self.review_list.restore(),
        ])
    }

    pub(crate) fn update(&mut self, msg: Msg) -> Task<Msg> {
        let done = self.update_msg(msg);
        self.sync_who();
        Task::batch([done, self.follow_sync()])
    }

    fn sync_who(&self) {
        if let Some(s) = &self.session {
            let profile = self.session_page.window_launch_profile();
            s.set_who(profile.and_then(|p| p.git));
        }
    }

    fn update_msg(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::Started(Ok(SessionRef(s))) => {
                let snapshot = s.handle.latest();
                let policy = Some(s.policy.clone());
                let watch_error = s.watch_error.clone();
                self.session = Some(s);
                let opened = self.apply(model::Msg::Opened {
                    snapshot,
                    policy,
                    watch_error,
                });
                let layout = match &self.db {
                    Some(db) => {
                        let (db, id) = (db.clone(), self.id);
                        job(
                            &self.pool,
                            move || jobs::read_layout(&db, id).map(Box::new),
                            |r| model::Msg::LayoutLoaded(r.flatten()).into(),
                        )
                    }
                    _ => Task::none(),
                };
                let who = match self.session.as_ref() {
                    Some(s) => {
                        let (git, root) = (s.git.clone(), s.root.clone());
                        job(
                            &self.pool,
                            move || mono_git::read::user_name(&git, &root),
                            |r| Msg::Initials(r.flatten()),
                        )
                    }
                    None => Task::none(),
                };
                let lint = self.apply(model::Msg::Lint(model::Trigger::Open));
                let agents = self.start_opened();
                let row = match self.pending_row.take() {
                    Some(key) => self.open_row(key),
                    None => Task::none(),
                };
                Task::batch([opened, layout, who, lint, agents, row])
            }
            Msg::Started(Err(e)) => {
                self.session_page.unpark_failed(e.title.clone());
                self.apply(model::Msg::OpenFailed(e))
            }
            Msg::Model(model::Msg::Edit { group, rel, input })
                if matches!(input.input, model::Input::Menu(_)) =>
            {
                if let model::Input::Menu(at) = input.input {
                    self.editor_menu(group, rel.clone(), at);
                }
                self.apply(model::Msg::Edit { group, rel, input })
            }
            Msg::Model(m) => self.apply(m),
            Msg::EditorClip(m) => self.editor_clip(m),
            Msg::DiffClipOpen(at, text) => {
                let selected = text.is_some();
                self.diff_clip = Some(crate::widgets::clip::Open::new(
                    text,
                    crate::widgets::clip::Surface::Text,
                    at,
                    selected,
                ));
                Task::none()
            }
            Msg::DiffClip(m) => self.diff_clip_act(m),
            Msg::DiffCopy(text) => iced::clipboard::write(text),
            Msg::Scrolled(list, v) => {
                match list {
                    List::Tree => self.tree_list.scrolled(v),
                    List::Diff => self.diff_list.scrolled(v),
                    List::History => self.history_list.scrolled(v),
                    List::HistoryFiles => self.detail_list.scrolled(v),
                    List::Branches => self.branch_list.scrolled(v),
                    List::Stashes => self.stash_list.scrolled(v),
                    List::Conflicts => self.conflict_list.scrolled(v),
                    List::Explorer => self.explorer_list.scrolled(v),
                    List::Sessions => self.session_list.scrolled(v),
                    List::Orphans => self.orphan_list.scrolled(v),
                    List::MrFiles => self.mr_files_list.scrolled(v),
                    List::Ci => self.ci_list.scrolled(v),
                    List::Search => self.search_list.scrolled(v),
                    List::Finder => self.finder_list.scrolled(v),
                    List::Problems => self.problems_list.scrolled(v),
                    List::Review => self.review_list.scrolled(v),
                    List::Pdf => self.pdf_list.scrolled(v),
                    List::FollowTree => self.follow_tree_list.scrolled(v),
                    List::FollowFiles => self.follow_files_list.scrolled(v),
                }
                if list == List::Diff {
                    self.refresh_cards();
                }
                if list == List::Pdf {
                    return self.pdf_look();
                }
                Task::none()
            }
            Msg::Editor(action) => {
                let edit = action.is_edit();
                self.message.perform(action);
                if edit {
                    self.apply(model::Msg::MessageEdited(self.message.text()))
                } else {
                    Task::none()
                }
            }
            Msg::OpenRepoSettings | Msg::ShowPanel | Msg::Why(_) => Task::none(),
            Msg::Hover(path, on) => {
                if on {
                    self.explorer_hover = Some(path);
                } else if self.explorer_hover.as_ref() == Some(&path) {
                    self.explorer_hover = None;
                }
                Task::none()
            }
            Msg::InExplorer(inside) => {
                self.in_explorer = inside;
                if !inside {
                    self.explorer_hover = None;
                }
                Task::none()
            }
            Msg::ChangesHover(section, path, on) => {
                let key = (section, path);
                if on {
                    self.changes_hover = Some(key);
                } else if self.changes_hover.as_ref() == Some(&key) {
                    self.changes_hover = None;
                }
                Task::none()
            }
            Msg::InChanges(inside) => {
                self.in_changes = inside;
                if !inside {
                    self.changes_hover = None;
                }
                Task::none()
            }
            Msg::PdfsKept(n) => {
                tracing::debug!("pdf documents parsed: {n:?}");
                Task::none()
            }
            Msg::LayoutSaved(r) => {
                if let Err(e) = r {
                    tracing::warn!("tab groups not stored: {e}");
                }
                Task::none()
            }
            Msg::HistoryHover(id, on) => {
                if on {
                    let rows = self.history_rows_key();
                    self.history_hover_at = self.history_slot(&id).map(|s| (s, rows));
                    self.history_hover = Some(id);
                } else if self.history_hover.as_ref() == Some(&id) {
                    self.history_hover = None;
                    self.history_hover_at = None;
                }
                Task::none()
            }
            Msg::Session(session::Msg::SendText(text)) => self.send_to_terminal(text),
            Msg::Session(m) => {
                let task = self.session_hooked(m);
                self.one_focus(false);
                self.refresh_usage();
                task
            }
            Msg::Term(m) => self.term_msg(m, None),
            Msg::TermResize(first, total) => {
                self.terminal_resized(first, total);
                Task::none()
            }
            Msg::ToggleTerminal => self.toggle_terminal(),
            Msg::ShowProblems => self.show_problems(),
            Msg::ToggleUsage => {
                if self.model.ci_open() {
                    let _ = self.apply(model::Msg::ToggleCi);
                }
                self.context_open = false;
                self.usage.toggle();
                Task::none()
            }
            Msg::RefreshUsage => self.reread_usage(),
            Msg::UsageRead(read) => {
                self.usage_read(read);
                Task::none()
            }
            Msg::Initials(name) => {
                self.session_page.model.initials =
                    name.as_deref().map(crate::views::session::model::initials);
                Task::none()
            }
            Msg::ToggleContext => {
                if self.model.ci_open() {
                    let _ = self.apply(model::Msg::ToggleCi);
                }
                self.usage.close();
                self.context_open = !self.context_open && self.session_page.model.gauge().is_some();
                Task::none()
            }
            Msg::Watched(session, r) => self.watched(session, r),
            Msg::Start(m) => self.start_msg(m),
            Msg::CommentBox(action) => self.comment_box(action),
            Msg::NextComment => self.next_comment(),
            Msg::FollowWatched(epoch, r) => self.follow_watched(epoch, r),
            Msg::FollowRead(epoch, seq, r) => self.follow_done(epoch, seq, r),
            Msg::FollowToggle(dir) => self.follow_toggle(dir),
            Msg::FollowFold(fold, id) => self.follow_fold(fold, id),
            Msg::FollowReview(tab, file) => self.open_review(tab, Some(file)),
            Msg::FollowOpen(inner) => self.follow_open(&inner),
            Msg::SessionLines(tab, lines) => self.lines_counted(tab, lines),
            Msg::Follow(m) => self.follow_msg(m),
            Msg::FollowModel(epoch, m) => self.follow_apply(epoch, m),
            Msg::FollowEditor(epoch, a) => self.follow_editor(epoch, a),
            Msg::Scoped(stamp, m) => {
                if stamp == self.search_stamp {
                    self.apply(*m)
                } else {
                    Task::none()
                }
            }
        }
    }

    fn history_rows_key(&self) -> HistoryRows {
        let log = self.model.log.get().map_or(0, |d| Arc::as_ptr(d) as usize);
        let rows = self
            .model
            .history_rows()
            .map(|r| (r.as_ptr() as usize, r.len()));
        (log, rows)
    }

    fn history_slot(&self, id: &str) -> Option<usize> {
        let doc = self.model.log.get()?;
        match self.model.history_rows() {
            Some(rows) => rows.iter().position(|&c| doc.commits[c].id == id),
            None => doc.commits.iter().position(|c| c.id == id),
        }
    }

    fn drop_shifted_history_hover(&mut self) {
        let (Some(id), Some((slot, rows))) = (&self.history_hover, self.history_hover_at) else {
            return;
        };
        let now = self.history_rows_key();
        if now == rows {
            return;
        }
        if self.history_slot(id) == Some(slot) {
            self.history_hover_at = Some((slot, now));
        } else {
            self.history_hover = None;
            self.history_hover_at = None;
        }
    }

    pub(crate) fn pressed(&mut self) {
        if !self.in_explorer {
            self.model.update(model::Msg::ExplorerBlur);
        }
        if !self.in_changes {
            self.model.update(model::Msg::ChangesBlur);
        }
    }

    pub(crate) fn file_icon(&self, rel: &str) -> crate::icons::Icon {
        let doc = self.model.editors.model(rel);
        let first = doc.map(|d| {
            let t = d.doc().text();
            t.line(0).chars().take(200).collect::<String>()
        });
        crate::icons::for_file(rel, first.as_deref())
    }

    pub(crate) fn tab_icon(&self, tab: &Tab) -> TabIcon {
        use crate::icons::{Icon, ui::Ui};
        use crate::views::repo::diff::DiffKey;
        match tab {
            Tab::File(rel) | Tab::Preview(rel) | Tab::Diff(DiffKey::Path { path: rel, .. }) => {
                TabIcon::File(self.file_icon(rel))
            }
            Tab::Search => TabIcon::File(Icon::Search),
            Tab::Diff(DiffKey::Changes) => TabIcon::Glyph(Ui::GitDiff),
            Tab::History | Tab::Diff(_) => TabIcon::File(Icon::Git),
            Tab::Page(p) => TabIcon::Glyph(crate::tabs::page_glyph(*p)),
            Tab::Session => TabIcon::Glyph(Ui::Sparkle),
        }
    }

    pub(crate) fn branch_chip(&self) -> Option<String> {
        self.model.branch_chip()
    }

    pub(crate) fn focus_panel(&mut self) -> Task<Msg> {
        let shown = self.apply(model::Msg::Workspace(WorkspaceTab::Changes));
        if self.model.panel().is_some_and(|p| p.editor) {
            shown.chain(iced::widget::operation::focus(commit_panel::MESSAGE_ID))
        } else {
            shown
        }
    }

    pub(crate) fn primary(&mut self, act: model::Primary) -> Task<Msg> {
        let generation = self.model.latest();
        self.apply(model::Msg::Primary { generation, act })
    }

    pub(crate) fn ask_view(&self, l: Look) -> Option<Element<'_, Msg>> {
        let ask = self.model.ask.as_ref()?;
        Some(chrome::ask(l, &ask.files, ask.saving, |a| {
            model::Msg::Answer(a).into()
        }))
    }

    pub(crate) fn into_session(self) -> Option<Arc<jobs::Session>> {
        self.session
    }

    #[cfg(test)]
    pub(crate) fn session_probe(&self) -> Option<std::sync::Weak<jobs::Session>> {
        self.session.as_ref().map(Arc::downgrade)
    }

    pub(crate) fn menu_view(&self, l: Look) -> Option<Element<'_, Msg>> {
        let menu = self.model.menu.as_ref()?;
        let doc = self.model.editors.model(&menu.rel)?;
        Some(chrome::menu(
            l,
            model::menu_items(menu.seg, doc),
            self.model.menu_nav.clone(),
            menu.at,
        ))
    }
}

pub(crate) fn editor_id(group: u32) -> iced::widget::Id {
    iced::widget::Id::from(format!("editor-{group}"))
}

fn faint<'a>(l: Look, s: &str) -> Element<'a, Msg> {
    l.text(s.to_owned()).color(color(theme::TEXT_FAINT)).into()
}

const HEADER_PAD: f32 = 8.0;
const BODY_PAD: f32 = 4.0;

fn error_card(l: Look, dismiss: Option<usize>, e: &ErrorCard) -> Element<'_, Msg> {
    let mut title = row![
        l.text(e.title.as_str())
            .color(color(theme::ERROR))
            .width(Length::Fill)
    ];
    if let Some(ix) = dismiss {
        title = title.push(
            button(l.text("dismiss").color(color(theme::TEXT_MUTED)))
                .padding([0, 6])
                .style(button::text)
                .on_press(model::Msg::Dismiss(ix).into()),
        );
    }
    let mut body = column![title].spacing(2);
    if let Some(argv) = &e.argv {
        body = body.push(
            l.text(argv.as_str())
                .font(theme::mono_font())
                .size(l.mono)
                .color(color(theme::TEXT_MUTED)),
        );
    }
    body = body.push(
        l.text(e.detail.as_str())
            .font(theme::mono_font())
            .size(l.mono)
            .color(color(theme::ERROR)),
    );
    container(body).width(Length::Fill).into()
}

fn row_box<'a>(
    l: Look,
    content: impl Into<Element<'a, Msg>>,
    bg: Option<Color>,
) -> Element<'a, Msg> {
    container(content)
        .width(Length::Fill)
        .height(l.row_h())
        .align_y(iced::alignment::Vertical::Center)
        .clip(true)
        .style(move |_| container::Style {
            background: bg.map(Into::into),
            ..Default::default()
        })
        .into()
}

fn opens(el: Element<'_, Msg>, press: Option<Msg>) -> Element<'_, Msg> {
    match press {
        Some(m) => mouse_area(el)
            .on_press(m)
            .interaction(iced::mouse::Interaction::Pointer)
            .into(),
        None => el,
    }
}

#[cfg(test)]
mod tests {
    mod frames;

    use super::diff::DiffKey;
    use super::diff::Mode;
    use super::model::fixtures::{at, branch_doc, loaded, log_doc, unstaged_key};
    use super::model::{Effect, Section};
    use super::*;
    use crate::testing::simulator;

    fn view_with(model: RepoModel) -> (RepoView, tokio::runtime::Runtime) {
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let mut v = RepoView::new(
            RepoId::new(),
            "r".into(),
            "/r".into(),
            None,
            Pool::new(rt.handle().clone()),
            Bus::new(),
            crate::wiring::AgentWiring::default(),
        );
        v.model = model;
        (v, rt)
    }

    pub(super) fn main(v: &RepoView) -> Element<'_, Msg> {
        v.group_view(
            Look::DEFAULT,
            v.model.tabs.focus_group(),
            true,
            &empty::Backdrop::PLAIN,
        )
    }

    pub(super) fn click_main(v: &RepoView, label: &str) -> Vec<model::Msg> {
        click(main(v), label)
    }

    pub(super) fn view_with_model(model: RepoModel) -> (RepoView, tokio::runtime::Runtime) {
        view_with(model)
    }

    pub(super) fn click(el: Element<'_, Msg>, label: &str) -> Vec<model::Msg> {
        let mut ui = simulator(el);
        if let Err(e) = ui.click(label) {
            panic!("{label}: {e}");
        }
        ui.into_messages()
            .filter_map(|m| match m {
                Msg::Model(m) => Some(m),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn every_list_keeps_the_offset_its_own_scroll_report_carries() {
        let (mut v, _rt) = view_with(loaded());
        let lists = [
            List::Tree,
            List::Diff,
            List::History,
            List::HistoryFiles,
            List::Branches,
            List::Stashes,
            List::Conflicts,
            List::Explorer,
            List::Sessions,
            List::Orphans,
            List::MrFiles,
            List::Ci,
            List::Search,
            List::Finder,
            List::Problems,
            List::Review,
            List::Pdf,
        ];
        for (n, list) in lists.into_iter().enumerate() {
            let offset = 10.0 * f32::from(u8::try_from(n).unwrap() + 1);
            let port = crate::widgets::virtual_list::Port {
                offset,
                height: 300.0,
                width: 400.0,
                content: 9000.0,
            };
            let _ = v.update(Msg::Scrolled(list, port));
            let held = [
                v.tree_list.offset(),
                v.diff_list.offset(),
                v.history_list.offset(),
                v.detail_list.offset(),
                v.branch_list.offset(),
                v.stash_list.offset(),
                v.conflict_list.offset(),
                v.explorer_list.offset(),
                v.session_list.offset(),
                v.orphan_list.offset(),
                v.mr_files_list.offset(),
                v.ci_list.offset(),
                v.search_list.offset(),
                v.finder_list.offset(),
                v.problems_list.offset(),
                v.review_list.offset(),
                v.pdf_list.offset(),
            ];
            let same: Vec<usize> = (0..held.len())
                .filter(|i| (held[*i] - offset).abs() < f32::EPSILON)
                .collect();
            assert_eq!(same, vec![n], "{list:?} moved only its own list");
        }
    }

    #[test]
    fn a_hover_over_a_change_row_is_kept_until_the_pointer_leaves_that_row() {
        let (mut v, _rt) = view_with(loaded());
        let row = |p: &str| (Section::Staged, p.to_owned());
        let _ = v.update(Msg::ChangesHover(Section::Staged, "a.rs".into(), true));
        assert_eq!(v.changes_hover, Some(row("a.rs")));
        let _ = v.update(Msg::ChangesHover(Section::Staged, "b.rs".into(), false));
        assert_eq!(v.changes_hover, Some(row("a.rs")), "another row's leave");
        let _ = v.update(Msg::ChangesHover(Section::Staged, "a.rs".into(), false));
        assert_eq!(v.changes_hover, None);
    }

    #[test]
    fn an_error_card_shows_its_command_and_a_dismissable_one_sends_its_index() {
        let card = ErrorCard {
            title: "Cannot stage".into(),
            argv: Some("git add -- a.rs".into()),
            detail: "exit 1: refused by acme".into(),
        };
        let mut ui = simulator(error_card(Look::DEFAULT, Some(3), &card));
        for line in ["Cannot stage", "git add -- a.rs", "exit 1: refused by acme"] {
            assert!(ui.find(line).is_ok(), "{line}");
        }
        ui.click("dismiss").unwrap();
        let sent: Vec<Msg> = ui.into_messages().collect();
        assert!(
            sent.iter()
                .any(|m| matches!(m, Msg::Model(model::Msg::Dismiss(3)))),
            "{sent:?}"
        );
        let mut own = simulator(error_card(Look::DEFAULT, None, &card));
        assert!(own.find("dismiss").is_err(), "a pane's own error stays");
    }

    #[test]
    fn with_no_diff_or_file_in_view_the_top_row_is_zero_and_nothing_is_revealed() {
        let (mut v, _rt) = view_with(loaded());
        assert_eq!(v.top(), 0);
        assert_eq!(v.reveal_selected().units(), 0, "no listing yet");
        v.model.explorer.selected = Some("ghost.rs".into());
        assert_eq!(v.reveal_selected().units(), 0, "a row that is not listed");
    }

    #[test]
    fn a_rename_and_a_reveal_reach_the_view() {
        let (mut v, _rt) = view_with(loaded());
        v.rename("acme-renamed".into());
        assert_eq!(v.name(), "acme-renamed");
        let n = v.model.log.get().unwrap().commits.len();
        let _ = v.effect(Effect::RevealHistory(0, n));
        assert!(
            v.history_list.offset().abs() < f32::EPSILON,
            "the first row is in view: revealing it scrolls nothing"
        );
    }

    #[test]
    fn clicking_a_file_selects_its_diff() {
        let (v, _rt) = view_with(loaded());
        let msgs = click(v.changes(Look::DEFAULT), "a.rs");
        assert!(
            matches!(
                msgs.as_slice(),
                [model::Msg::ChangesRow(DiffKey::Path { section: Section::Staged, path })] if path == "src/a.rs"
            ),
            "{msgs:?}"
        );
    }

    pub(super) fn pump(
        v: &mut RepoView,
        start: impl FnOnce(&mut RepoView) -> Task<Msg>,
    ) -> Vec<Msg> {
        let t = start(v);
        let mut queue: std::collections::VecDeque<Msg> = crate::testing::drain(t).into();
        let mut seen = Vec::new();
        while let Some(m) = queue.pop_front() {
            seen.push(m.clone());
            assert!(seen.len() < 500, "no quiet point: {:?}", seen.last());
            queue.extend(crate::testing::drain(v.update(m)));
        }
        seen
    }

    pub(super) fn real_view(dir: &std::path::Path) -> (RepoView, tokio::runtime::Runtime) {
        real_view_on(dir, Bus::new())
    }

    fn real_view_on(dir: &std::path::Path, bus: Bus) -> (RepoView, tokio::runtime::Runtime) {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .build()
            .unwrap();
        let db = dir.join("m.db");
        let settings = mono_core::settings::Settings::open_at(&db).unwrap();
        let mut general = mono_core::settings::GeneralSettings::load(&settings).unwrap();
        general.editor = "/bin/true".into();
        general.save(&settings).unwrap();
        let mut v = RepoView::new(
            RepoId::new(),
            "repo".into(),
            dir.join("repo"),
            Some(db),
            Pool::new(rt.handle().clone()),
            bus,
            crate::wiring::AgentWiring::default(),
        );
        pump(&mut v, |v| v.boot());
        (v, rt)
    }

    #[test]
    fn a_lagged_bus_is_resynced_from_the_handle() {
        use tokio::sync::broadcast::error::TryRecvError;
        let dir = crate::testing::temp_repo();
        let bus = Bus::new();
        let mut rx = bus.subscribe();
        let (mut v, _rt) = real_view_on(dir.path(), bus.clone());
        let first = rx.blocking_recv();
        assert!(matches!(first, Ok(Event::RepoChanged { .. })), "{first:?}");
        let _ = pump(&mut v, RepoView::on_lag);
        let at = v.model.latest();
        let handle = v.session.as_ref().unwrap().handle.clone();
        assert_eq!(at, handle.latest().generation, "synced after start-up");
        let _ = v.on_lag();
        assert_eq!(v.model.latest(), at, "up to date: nothing changes");
        let git = v.session.as_ref().unwrap().git.clone();
        handle.refresh(&git).unwrap();
        let newest = handle.refresh(&git).unwrap().unwrap();
        assert_eq!(newest, at + 2);
        assert_eq!(v.model.latest(), at, "the model has not seen it");
        let repo = v.session.as_ref().unwrap().handle.id();
        for generation in 0..2048 {
            bus.publish(Event::RepoChanged { repo, generation });
        }
        let lag = rx.try_recv();
        assert!(
            matches!(lag, Err(TryRecvError::Lagged(n)) if n > 0),
            "{lag:?}"
        );
        let _ = pump(&mut v, RepoView::on_lag);
        assert_eq!(v.model.latest(), at + 2);
    }

    pub(super) fn wheel<'a>(el: impl Fn() -> Element<'a, Msg>) -> Vec<Msg> {
        let mut out = Vec::new();
        for h in [340.0, 260.0, 120.0, 80.0] {
            for y in [h - 12.0, h / 2.0] {
                out.extend(crate::testing::scroll(
                    el(),
                    iced::Size::new(400.0, h),
                    iced::Point::new(150.0, y),
                ));
            }
        }
        out
    }

    #[test]
    fn every_list_reports_its_scroll_to_the_view() {
        let mut m = loaded();
        m.sessions = (0..40)
            .map(|i| sessions::SessionRow {
                at: i,
                ..sessions::tests::fake()[0].clone()
            })
            .collect();
        let mut b = (**m.branches.get().unwrap()).clone();
        b.cards = std::iter::repeat_n(b.cards[0].clone(), 12).collect();
        b.orphans = std::iter::repeat_n(b.orphans[0].clone(), 12).collect();
        m.branches = model::Gen::default();
        m.update(model::Msg::Branches(1, Ok(Arc::new(b))));
        let (mut v, _rt) = view_with(m);
        let mut seen = Vec::new();
        v.model.tabs.open(Tab::History);
        seen.extend(wheel(|| v.history_tab(Look::DEFAULT)));
        v.model.tabs.close(&Tab::History);
        seen.extend(wheel(|| main(&v)));
        seen.extend(wheel(|| v.sessions(Look::DEFAULT)));
        seen.extend(wheel(|| v.orphans_section(Look::DEFAULT)));
        v.model.branches = model::Gen::default();
        seen.extend(crate::testing::scroll(
            v.changes(Look::DEFAULT),
            iced::Size::new(400.0, 240.0),
            iced::Point::new(150.0, 200.0),
        ));
        let lists: std::collections::HashSet<String> = seen
            .iter()
            .filter_map(|m| match m {
                Msg::Scrolled(l, _) => Some(format!("{l:?}")),
                _ => None,
            })
            .collect();
        for l in ["History", "Diff", "Sessions", "Tree", "Orphans"] {
            assert!(lists.contains(l), "{l}: {lists:?}");
        }
        for m in seen {
            let _ = v.update(m);
        }
        assert!(v.history_list.offset() > 0.0 && v.diff_list.offset() > 0.0);
    }

    #[test]
    fn conflicted_rows_get_the_red_tint_and_long_lists_scroll() {
        let snap = Arc::new(model::fixtures::snap());
        let mut m = RepoModel::default();
        m.update(model::Msg::Opened {
            snapshot: snap.clone(),
            policy: None,
            watch_error: None,
        });
        let g = snap.generation;
        m.update(model::Msg::Tree(
            g,
            Arc::new(model::tree_doc(
                &snap,
                &std::collections::HashSet::new(),
                model::Layout::Tree,
            )),
        ));
        let (mut v, _rt) = view_with(m);
        let entry = |name: String| mono_git::read::DirEntry {
            name,
            dir: false,
            ignored: false,
            lossy: false,
        };
        let mut entries: Vec<_> = (0..30).map(|i| entry(format!("f{i:02}.txt"))).collect();
        entries.push(entry("c.txt".into()));
        listed(&mut v, "", entries);
        {
            let mut ui = simulator(v.changes(Look::DEFAULT));
            assert!(ui.find("c.txt").is_ok());
            assert!(ui.snapshot(&iced::Theme::Dark).is_ok());
        }
        v.model.workspace = WorkspaceTab::Explorer;
        assert!(
            simulator(v.explorer_view(Look::DEFAULT))
                .find("c.txt")
                .is_ok()
        );
        let seen = wheel(|| v.explorer_view(Look::DEFAULT));
        assert!(
            seen.iter()
                .any(|m| matches!(m, Msg::Scrolled(List::Explorer, _)))
        );
        let text: Vec<String> = (0..60).map(|i| format!("line {i}")).collect();
        let _ = g;
        open_doc(&mut v, "f00.txt", &text.join("\n"));
        let seen = wheel(|| main(&v));
        assert!(
            seen.iter().any(|m| matches!(
                m,
                Msg::Model(model::Msg::Edit {
                    input: model::EditorInput {
                        input: model::Input::Scroll { .. },
                        ..
                    },
                    ..
                })
            )),
            "{seen:?}"
        );
        for m in seen {
            let _ = v.update(m);
        }
        assert!(v.model.editors.view(0, "f00.txt").top > 0);
        assert!(simulator(main(&v)).find("f00.txt").is_ok());
    }

    pub(super) fn open_doc(v: &mut RepoView, rel: &str, text: &str) {
        v.model.tabs.open(Tab::File(rel.into()));
        v.model.editors.docs.insert(
            rel.into(),
            model::Doc::Open(Box::new(crate::testing::editor_model(rel, text))),
        );
    }

    #[test]
    fn a_short_file_opened_after_a_scrolled_long_one_starts_at_its_top() {
        const CHAT: &str = include_str!("../../../../../tests/fixtures/ui/mono-chat.html");
        let mut long = String::new();
        for i in 0..300 {
            use std::fmt::Write as _;
            let _ = writeln!(long, "line {i}");
        }
        let (mut v, _rt) = view_with(loaded());
        open_doc(&mut v, "long.md", &long);
        let scroll = model::EditorInput {
            input: model::Input::Scroll { top: 250, left: 0 },
            rows: 30,
            cols: 80,
        };
        let _ = v.apply(model::Msg::Edit {
            group: 0,
            rel: "long.md".into(),
            input: scroll,
        });
        assert_eq!(v.model.editors.view(0, "long.md").top, 250);
        open_doc(&mut v, "mono-chat.html", CHAT);
        assert_eq!(v.model.editors.view(0, "mono-chat.html").top, 0);
        let mut ui = simulator(main(&v));
        assert!(ui.find("mono-chat.html").is_ok(), "the breadcrumb's file");
        assert_eq!(v.top(), 0, "the palette acts on the line in view");
    }

    #[test]
    fn notes_pairs_questions_and_the_picker_draw() {
        use model::fixtures::{CACHED, doc as diff_doc};
        let mut m = loaded();
        let cached = diff_doc(unstaged_key(), CACHED, diff::HunkOp::Stage);
        m.update(model::Msg::Diff(1, unstaged_key(), Ok(cached)));
        let (mut v, _rt) = view_with(m);
        let doc = v.model.diff.get().unwrap().clone();
        let rows = doc.rows(Mode::Mirror);
        let note = rows
            .iter()
            .position(|r| matches!(r, diff::Row::Note(_)))
            .unwrap();
        let _: Task<Msg> = v.diff_list.scroll_to_row(note, rows.len());
        {
            let mut ui = simulator(main(&v));
            assert!(ui.find("binary file, not shown").is_ok());
            assert!(ui.snapshot(&iced::Theme::Dark).is_ok());
        }
        v.model.diff_tabs.default = Mode::Stacked;
        let _: Task<Msg> = v.diff_list.scroll_to_row(0, doc.len(Mode::Stacked));
        assert!(simulator(main(&v)).snapshot(&iced::Theme::Dark).is_ok());
        let gone = DiffKey::Path {
            section: Section::Staged,
            path: "nowhere.rs".into(),
        };
        assert!(
            simulator(v.diff_tab(Look::DEFAULT, &gone))
                .find("no longer changed in this snapshot")
                .is_ok()
        );
    }

    #[test]
    fn the_push_question_answers_with_the_frame_generation() {
        let mut m = loaded();
        let mut p = m.policy();
        p.default_branch = "feat/x".into();
        p.direct_commits_allowed = true;
        m.update(model::Msg::Branches(
            1,
            Ok(Arc::new(model::BranchDoc {
                policy: p,
                ..(**m.branches.get().unwrap()).clone()
            })),
        ));
        m.update(model::Msg::Primary {
            generation: 1,
            act: model::Primary::Push,
        });
        let (v, _rt) = view_with(m);
        let msgs = click(v.changes(Look::DEFAULT), "Cancel");
        assert!(
            matches!(
                msgs.as_slice(),
                [model::Msg::ConfirmPush {
                    generation: 1,
                    yes: false
                }]
            ),
            "{msgs:?}"
        );
        let msgs = click(v.changes(Look::DEFAULT), "OK");
        assert!(matches!(
            msgs.as_slice(),
            [model::Msg::ConfirmPush { yes: true, .. }]
        ));
        assert!(
            simulator(v.changes(Look::DEFAULT))
                .find("Push to default branch \"feat/x\"?")
                .is_ok()
        );
    }

    #[test]
    fn the_commit_and_push_question_on_the_default_branch_answers_with_its_generation() {
        let mut m = loaded();
        let g = m.latest() + 1;
        let snap = mono_git::state::Snapshot {
            generation: g,
            behind: 0,
            ..(*m.snapshot.clone().unwrap()).clone()
        };
        m.update(model::Msg::Changed(Arc::new(snap)));
        let mut p = m.policy();
        p.default_branch = "feat/x".into();
        p.direct_commits_allowed = true;
        m.update(model::Msg::Branches(
            g,
            Ok(Arc::new(model::BranchDoc {
                policy: p,
                ..(**m.branches.get().unwrap()).clone()
            })),
        ));
        m.update(model::Msg::MessageEdited("Fix it".into()));
        m.update(model::Msg::ChangesMenu {
            target: model::ChangesTarget::Commit,
            at: (0.0, 0.0),
        });
        assert!(
            m.update(model::Msg::ChangesPick(model::ChangesAct::CommitPush))
                .is_empty()
        );
        let (v, _rt) = view_with(m);
        assert!(
            simulator(v.changes(Look::DEFAULT))
                .find("Push to default branch \"feat/x\"?")
                .is_ok()
        );
        let msgs = click(v.changes(Look::DEFAULT), "Cancel");
        assert!(
            matches!(
                msgs.as_slice(),
                [model::Msg::ConfirmCommit { generation, yes: false }] if *generation == g
            ),
            "{msgs:?}"
        );
        let msgs = click(v.changes(Look::DEFAULT), "OK");
        assert!(
            matches!(
                msgs.as_slice(),
                [model::Msg::ConfirmCommit { generation, yes: true }] if *generation == g
            ),
            "{msgs:?}"
        );
    }

    #[test]
    fn an_edge_press_without_a_repository_ends_its_read() {
        use model::fixtures::{GAPS, doc as diff_doc};
        let mut m = loaded();
        let gaps = diff_doc(unstaged_key(), GAPS, diff::HunkOp::Stage);
        m.update(model::Msg::Diff(1, unstaged_key(), Ok(gaps)));
        let (mut v, _rt) = view_with(m);
        let press = model::DiffMsg::Expand {
            generation: 1,
            revision: 0,
            file: 0,
            hunk: 0,
            side: diff::Side::Top,
        };
        let _ = v.apply(model::Msg::DiffView(press));
        assert!(!v.model.diff_tabs.expanding, "not stuck in flight");
        assert_eq!(v.model.errors.len(), 1, "the lost read is a card");
    }

    #[test]
    fn stage_hunk_button_stages_that_hunk() {
        let (v, _rt) = view_with(loaded());
        let msgs = click(main(&v), "Stage hunk");
        assert!(
            matches!(msgs.as_slice(), [model::Msg::Hunk(0, 0, 0)]),
            "{msgs:?}"
        );
    }

    #[test]
    fn a_change_opens_in_the_editor_from_its_card() {
        let (v, _rt) = view_with(loaded());
        let open = crate::testing::ph(crate::icons::ui::Ui::ArrowSquareOut);
        let msgs = click(main(&v), &open);
        assert!(
            matches!(
                msgs.as_slice(),
                [model::Msg::DiffView(model::DiffMsg::OpenFile {
                    file: 0,
                    ..
                })]
            ),
            "{msgs:?}"
        );
    }

    #[test]
    fn the_mirror_is_the_default_and_shows_both_sides() {
        let (v, _rt) = view_with(loaded());
        assert_eq!(v.model.mode(), Mode::Mirror);
        let mut ui = simulator(main(&v));
        assert!(ui.find("letters.txt").is_ok());
        let stage = crate::testing::ph(crate::icons::ui::Ui::PlusCircle);
        assert!(ui.find(stage.as_str()).is_ok(), "the card's Stage file");
        assert!(ui.find("Stage file").is_err(), "named by its tooltip only");
        assert!(ui.find("+1").is_ok() && ui.find("−1").is_ok());
        assert!(ui.snapshot(&iced::Theme::Dark).is_ok());
    }

    #[test]
    fn clicking_a_commit_selects_it_in_the_history() {
        let (v, _rt) = view_with(loaded());
        let msgs = click(v.history_tab(Look::DEFAULT), "ahead of origin");
        let head = log_doc().commits[0].id.clone();
        assert!(
            matches!(
                msgs.as_slice(),
                [model::Msg::History(model::HistoryMsg::Select(id))] if *id == head
            ),
            "{msgs:?}"
        );
    }

    #[test]
    fn dismissing_an_error_card() {
        let mut m = loaded();
        m.update(model::Msg::OpDone(Err(ErrorCard::git(
            "Stage failed",
            &mono_git::run::GitError::NotFound,
        ))));
        let (v, _rt) = view_with(m);
        let msgs = click(main(&v), "dismiss");
        assert!(
            matches!(msgs.as_slice(), [model::Msg::Dismiss(0)]),
            "{msgs:?}"
        );
    }

    #[test]
    fn status_and_placeholders() {
        fn left(v: &RepoView) -> iced_test::Simulator<'_, Msg> {
            simulator(iced::widget::Row::with_children(
                v.status_left(Look::DEFAULT),
            ))
        }
        let (v, _rt) = view_with(loaded());
        let mut ui = left(&v);
        assert!(ui.find("feat/x").is_ok() && ui.find("↑2 ↓1").is_ok());
        assert!(ui.find("repo r ·").is_err() && ui.find("gen 1").is_err());
        let (empty, _rt2) = view_with(RepoModel::default());
        assert!(left(&empty).find("opening…").is_ok());
        assert!(
            simulator(empty.changes(Look::DEFAULT))
                .find("reading status…")
                .is_ok()
        );
        assert!(
            simulator(empty.detail(Look::DEFAULT))
                .find("task, file and commit details arrive later")
                .is_ok()
        );
        let mut failed = RepoModel::default();
        failed.update(model::Msg::OpenFailed(ErrorCard::plain("x", "y")));
        let (failed, _rt3) = view_with(failed);
        assert!(left(&failed).find("not a repository").is_ok());
        assert!(
            simulator(failed.detail(Look::DEFAULT))
                .find("no repository")
                .is_ok()
        );
        assert!(
            simulator(empty.history_tab(Look::DEFAULT))
                .find("reading log…")
                .is_ok()
        );
    }

    #[test]
    fn a_project_without_a_repository_says_so_in_every_git_pane() {
        let mut m = RepoModel::default();
        let snap = Arc::new(mono_git::state::Snapshot::no_repo(1));
        let fx = m.update(model::Msg::Opened {
            snapshot: snap,
            policy: None,
            watch_error: None,
        });
        assert!(
            !fx.iter()
                .any(|e| matches!(e, Effect::LoadLog(..) | Effect::LoadBranches(..))),
            "{fx:?}"
        );
        assert!(m.no_repo());
        let (v, _rt) = view_with(m);
        let says = |e: Element<'_, Msg>| simulator(e).find(model::NO_REPO).is_ok();
        assert!(says(v.changes(Look::DEFAULT)), "Changes");
        assert!(says(v.history_tab(Look::DEFAULT)), "History");
        assert!(
            simulator(v.changes(Look::DEFAULT))
                .find("No repository")
                .is_ok(),
            "the panel names it"
        );
    }

    #[test]
    fn without_a_repository_the_branch_chip_asks_git_for_nothing() {
        let mut m = RepoModel::default();
        m.update(model::Msg::Opened {
            snapshot: Arc::new(mono_git::state::Snapshot::no_repo(1)),
            policy: None,
            watch_error: None,
        });
        let fx = m.update(model::Msg::Pop(model::PopMsg::Toggle));
        assert!(fx.is_empty(), "{fx:?}");
        assert!(m.popover().is_none(), "nothing opened");
        let fx = m.update(model::Msg::Opened {
            snapshot: Arc::new(mono_git::state::Snapshot::no_repo(2)),
            policy: None,
            watch_error: None,
        });
        assert!(
            !fx.iter().any(|e| matches!(e, Effect::LoadStashes(_))),
            "{:?}",
            model::fixtures::kinds(&fx)
        );
    }

    #[test]
    fn clean_tree_says_so() {
        let mut m = RepoModel::default();
        let mut clean = (*at(1)).clone();
        clean.staged.clear();
        clean.unstaged.clear();
        clean.untracked.clear();
        let clean = Arc::new(clean);
        m.update(model::Msg::Opened {
            snapshot: clean.clone(),
            policy: None,
            watch_error: None,
        });
        m.update(model::Msg::Tree(
            1,
            Arc::new(model::tree_doc(
                &clean,
                &std::collections::HashSet::new(),
                model::Layout::Tree,
            )),
        ));
        m.update(model::Msg::Branches(1, Ok(branch_doc(false))));
        let (v, _rt) = view_with(m);
        assert!(
            simulator(v.changes(Look::DEFAULT))
                .find("working tree clean")
                .is_ok()
        );
        assert!(simulator(main(&v)).find(empty::WORDMARK).is_ok());
    }

    #[test]
    fn scroll_reports_and_actions() {
        let (mut v, _rt) = view_with(loaded());
        let _ = v.relayout();
        let _ = v.restore();
        let _ = v.effect(Effect::RevealHistory(0, 50));
        assert_eq!(v.top(), 0);
        assert!(v.available(RepoAction::StageHunk));
        let before = v.model.mode();
        let _ = v.perform(RepoAction::ToggleDiffMode);
        assert_eq!(v.model.mode(), before.other());
        let _ = v.update(model::Msg::Select(unstaged_key()).into());
        assert_eq!(v.id(), v.id);
    }

    fn listed(v: &mut RepoView, dir: &str, entries: Vec<mono_git::read::DirEntry>) {
        let g = v.model.latest();
        let fx = v.model.update(model::Msg::Listed(
            g,
            0,
            dir.into(),
            Ok(Some(Arc::new(entries))),
        ));
        for e in fx {
            if let Effect::LayoutExplorer(input) = e {
                let doc = model::layout(&input);
                v.model.update(model::Msg::ExplorerLaid(g, Arc::new(doc)));
            }
        }
    }

    #[test]
    fn bus_events_need_an_open_session_and_a_newer_generation() {
        let (mut v, _rt) = view_with(loaded());
        let _ = v.boot();
        let repo = mono_core::domain::RepoId::new();
        let _ = v.on_bus(&Event::RepoChanged {
            repo,
            generation: 9,
        });
        let _ = v.on_bus(&Event::TaskChanged(mono_core::domain::TaskId::new()));
        assert_eq!(v.model.latest(), 1, "no session: nothing is fetched");
        let _ = v.update(Msg::Started(Err(ErrorCard::plain("Cannot open", "x"))));
        assert!(v.model.start_failed);
    }

    #[test]
    fn rendering_draws_the_history_diff_and_detail_pane() {
        let (v, _rt) = view_with(loaded());
        for el in [
            v.history_tab(Look::DEFAULT),
            main(&v),
            v.detail(Look::DEFAULT),
            v.changes(Look::DEFAULT),
            v.workspace(Look::DEFAULT),
        ] {
            let mut ui = simulator(el);
            assert!(ui.snapshot(&iced::Theme::Dark).is_ok());
        }
    }

    #[test]
    fn a_superseded_tree_is_drawn_but_not_clickable() {
        let mut m = loaded();
        m.update(model::Msg::Changed(at(2)));
        let (v, _rt) = view_with(m);
        let mut ui = simulator(v.changes(Look::DEFAULT));
        ui.click("a.rs").unwrap();
        let acts = ui.into_messages().filter(|m| matches!(m, Msg::Model(_)));
        assert_eq!(acts.count(), 0);
    }

    #[test]
    fn the_sync_count_pulls_when_behind_and_fetches_otherwise() {
        fn row(v: &RepoView) -> Element<'_, Msg> {
            iced::widget::row(v.status_left(Look::DEFAULT)).into()
        }
        let (mut v, _rt) = view_with(loaded());
        let sent = click(row(&v), "↑2 ↓1");
        assert!(
            matches!(
                sent.as_slice(),
                [model::Msg::Primary {
                    act: model::Primary::Pull,
                    ..
                }]
            ),
            "{sent:?}"
        );
        let fx = v.model.update(sent[0].clone());
        assert!(
            fx.iter().any(|e| matches!(
                e,
                model::Effect::PanelOp(_, _, mono_git::ops::OpRequest::Pull { .. })
            )),
            "the press runs the pull"
        );
        let mut m = loaded();
        if let Some(s) = m.snapshot.as_mut() {
            std::sync::Arc::make_mut(s).behind = 0;
        }
        let (v, _rt) = view_with(m);
        let sent = click(row(&v), "↑2 ↓0");
        assert!(
            matches!(
                sent.as_slice(),
                [model::Msg::Primary {
                    act: model::Primary::Fetch,
                    ..
                }]
            ),
            "nothing to pull: a fetch looks again, {sent:?}"
        );
    }

    fn right_press(v: &RepoView, label: &str) -> Vec<Msg> {
        let mut ui = simulator(v.changes(Look::DEFAULT));
        let at = ui.find(label).unwrap();
        let p = iced_test::selector::Bounded::visible_bounds(&at)
            .unwrap()
            .center();
        ui.point_at(p);
        ui.simulate([iced::Event::Mouse(iced::mouse::Event::ButtonPressed(
            iced::mouse::Button::Right,
        ))]);
        ui.into_messages().collect()
    }

    #[test]
    fn the_changes_row_menu_opens_only_on_a_live_tree() {
        let (v, _rt) = view_with(loaded());
        let live = right_press(&v, "a.rs");
        assert!(
            live.iter().any(|m| matches!(
                m,
                Msg::Model(model::Msg::ChangesMenu {
                    target: model::ChangesTarget::Row { path, .. },
                    ..
                }) if path == "src/a.rs"
            )),
            "{live:?}"
        );
        let mut m = loaded();
        m.update(model::Msg::Changed(at(2)));
        let (v, _rt) = view_with(m);
        let acts: Vec<Msg> = right_press(&v, "a.rs")
            .into_iter()
            .filter(|m| matches!(m, Msg::Model(_)))
            .collect();
        assert!(acts.is_empty(), "a superseded tree: {acts:?}");
    }

    #[test]
    fn a_failed_diff_is_shown_in_the_pane() {
        let mut m = loaded();
        m.update(model::Msg::Select(DiffKey::Path {
            section: Section::Staged,
            path: "src/a.rs".into(),
        }));
        m.update(model::Msg::Diff(
            1,
            DiffKey::Path {
                section: Section::Staged,
                path: "src/a.rs".into(),
            },
            Err(ErrorCard::plain("Cannot read the diff", "boom")),
        ));
        let (v, _rt) = view_with(m);
        let mut ui = simulator(main(&v));
        assert!(ui.find("boom").is_ok());
        assert!(ui.find("reading diff…").is_err());
    }

    use mono_git::state::{Conflict, ConflictKind, HeadState, Op};

    pub(super) fn view_at(
        head: HeadState,
        conflicted: bool,
    ) -> (RepoView, tokio::runtime::Runtime) {
        let mut s = (*at(1)).clone();
        s.head = head;
        if conflicted {
            s.conflicted = vec![
                Conflict {
                    path: "c.txt".into(),
                    kind: ConflictKind::BothModified,
                },
                Conflict {
                    path: "d.txt".into(),
                    kind: ConflictKind::DeletedByThem,
                },
            ];
        }
        let mut m = RepoModel::default();
        m.update(model::Msg::Opened {
            snapshot: Arc::new(s),
            policy: None,
            watch_error: None,
        });
        view_with(m)
    }

    pub(super) fn on(name: &str) -> HeadState {
        HeadState::OnBranch { name: name.into() }
    }

    pub(super) fn rebasing() -> HeadState {
        HeadState::Rebasing {
            onto: "c0ffee".into(),
            head_name: Some("feat/x".into()),
            step: Some(2),
            total: Some(5),
        }
    }

    fn type_text(v: &mut RepoView, text: &str) {
        for c in text.chars() {
            let edit = text_editor::Action::Edit(text_editor::Edit::Insert(c));
            let _ = v.update(Msg::Editor(edit));
        }
    }

    #[test]
    fn commit_button_is_disabled_until_there_is_a_message() {
        let (mut v, _rt) = view_at(on("feat/x"), false);
        let mut ui = simulator(v.changes(Look::DEFAULT));
        assert!(
            ui.find("message is empty").is_ok(),
            "a grey Commit says why"
        );
        ui.click("Commit").unwrap();
        assert_eq!(
            ui.into_messages().count(),
            0,
            "a blocked button sends nothing"
        );

        type_text(&mut v, "Fix it");
        assert_eq!(v.model.message(), "Fix it");
        let mut ui = simulator(v.changes(Look::DEFAULT));
        assert!(ui.find("message is empty").is_err());
        ui.click("Commit").unwrap();
        let msgs: Vec<_> = ui.into_messages().collect();
        assert!(
            matches!(
                msgs.as_slice(),
                [Msg::Model(model::Msg::Panel {
                    generation: 1,
                    act: model::PanelAct::Op(Op::Commit)
                })]
            ),
            "{msgs:?}"
        );
    }

    #[test]
    fn cursor_moves_do_not_edit_the_draft() {
        let (mut v, _rt) = view_at(on("feat/x"), false);
        type_text(&mut v, "ab");
        let _ = v.update(Msg::Editor(text_editor::Action::Move(
            text_editor::Motion::Left,
        )));
        assert_eq!(v.model.message(), "ab");
    }

    #[test]
    fn a_commit_empties_the_box_and_a_failure_keeps_it() {
        let (mut v, _rt) = view_at(on("feat/x"), false);
        type_text(&mut v, "Fix it");
        let press = model::Msg::Panel {
            generation: 1,
            act: model::PanelAct::Op(Op::Commit),
        };
        let _ = v.update(press.clone().into());
        let _ = v.update(
            model::Msg::PanelEnd(model::OpEnd::Failed(ErrorCard::plain(
                "Commit failed",
                "hook",
            )))
            .into(),
        );
        assert_eq!(v.message.text().trim(), "Fix it");
        let _ = v.update(press.into());
        let _ = v.update(model::Msg::PanelEnd(model::OpEnd::Done).into());
        assert_eq!(v.model.message(), "");
        assert_eq!(v.message.text().trim(), "");
        assert!(simulator(v.changes(Look::DEFAULT)).find("running…").is_ok());
    }

    #[test]
    fn the_default_branch_panel_is_greyed_with_a_link_to_the_setting() {
        let (v, _rt) = view_at(on("main"), false);
        let mut ui = simulator(v.changes(Look::DEFAULT));
        assert!(ui.find("default branch is read-only here").is_ok());
        assert!(
            ui.find("Commit").is_err(),
            "no button, not even a disabled one"
        );
        ui.click("repo setting").unwrap();
        let msgs: Vec<_> = ui.into_messages().collect();
        assert!(
            matches!(msgs.as_slice(), [Msg::OpenRepoSettings]),
            "{msgs:?}"
        );
    }

    #[test]
    fn every_explanation_fits_the_narrowest_workspace_pane_at_every_font_size() {
        use crate::layout::WORKSPACE_MIN;
        use mono_core::settings::{Kind, Setting};
        let Kind::Number { max, .. } = Setting::UiFontSize.kind() else {
            panic!("the UI font size is a number");
        };
        let inner = WORKSPACE_MIN - 2.0 * theme::MAX_PAD - 2.0;
        let texts = [
            "default branch is read-only here",
            "nothing staged",
            "commits made here belong to no branch",
            "resolve 2 conflicted file(s) and stage them to continue",
        ];
        for ui in [Look::DEFAULT.ui, f32::from(max)] {
            let look = Look {
                ui,
                ..Look::DEFAULT
            };
            for text in texts {
                let e = model::Explain {
                    text: text.into(),
                    link: Some(model::Link::RepoSetting),
                };
                let mut sim = iced_test::Simulator::with_size(
                    crate::testing::settings(),
                    iced::Size::new(inner, 2000.0),
                    panel::explain(look, &e),
                );
                let t = sim.find(text).unwrap().bounds();
                let link = sim.find("repo setting").unwrap().bounds();
                assert!(
                    t.width <= inner + 0.5,
                    "{text:?} at {ui}: {t:?} wider than {inner}"
                );
                assert!(
                    link.y >= t.y + t.height - 0.5,
                    "{text:?} at {ui}: link under the text"
                );
                if text.starts_with("default branch") && ui == Look::DEFAULT.ui {
                    assert!(t.height < 1.5 * look.row_h(), "wrapped mid-phrase: {t:?}");
                }
            }
        }
    }

    #[test]
    fn nothing_staged_is_explained_under_a_grey_commit() {
        let (mut v, _rt) = view_at(on("feat/x"), false);
        let mut s = (**v.model.snapshot.as_ref().unwrap()).clone();
        s.generation = 2;
        s.staged.clear();
        let _ = v.update(model::Msg::Changed(Arc::new(s)).into());
        let mut ui = simulator(v.changes(Look::DEFAULT));
        assert!(ui.find("nothing staged").is_ok());
        ui.click("Commit").unwrap();
        let acts = ui.into_messages().filter(|m| matches!(m, Msg::Model(_)));
        assert_eq!(acts.count(), 0);
    }

    #[test]
    fn rebase_panel_shows_the_step_the_conflicts_and_the_way_out() {
        let (v, _rt) = view_at(rebasing(), true);
        let mut ui = simulator(v.changes(Look::DEFAULT));
        assert!(ui.find("Rebasing feat/x").is_ok());
        assert!(ui.find("step 2/5 onto c0ffee").is_ok());
        assert!(ui.find("Conflicted (2)").is_ok());
        assert!(ui.find("both modified").is_ok());
        assert!(ui.find("deleted by them").is_ok());
    }

    #[test]
    fn a_long_conflict_list_scrolls_in_the_panel() {
        let (mut v, _rt) = view_at(rebasing(), true);
        let mut s = (**v.model.snapshot.as_ref().unwrap()).clone();
        s.generation = 2;
        s.conflicted = (0..20)
            .map(|i| Conflict {
                path: format!("c{i:02}.txt"),
                kind: ConflictKind::BothModified,
            })
            .collect();
        let _ = v.update(model::Msg::Changed(Arc::new(s)).into());
        let seen = crate::testing::scroll(
            v.changes(Look::DEFAULT),
            iced::Size::new(400.0, 700.0),
            iced::Point::new(100.0, 160.0),
        );
        assert!(
            seen.iter()
                .any(|m| matches!(m, Msg::Scrolled(List::Conflicts, _))),
            "{}",
            seen.len()
        );
    }

    #[test]
    fn rebase_panel_without_conflicts_continues_skips_and_aborts() {
        for (label, op) in [
            ("Continue", Op::RebaseContinue),
            ("Skip", Op::RebaseSkip),
            ("Abort rebase", Op::RebaseAbort),
        ] {
            let (v, _rt) = view_at(rebasing(), false);
            let msgs = click(v.changes(Look::DEFAULT), label);
            assert!(
                matches!(
                    msgs.as_slice(),
                    [model::Msg::Panel { generation: 1, act: model::PanelAct::Op(o) }] if *o == op
                ),
                "{label}: {msgs:?}"
            );
        }
    }

    #[test]
    fn with_conflicts_there_is_no_continue_only_skip_and_abort() {
        let (v, _rt) = view_at(rebasing(), true);
        let mut ui = simulator(v.changes(Look::DEFAULT));
        assert!(ui.find("Continue").is_err());
        assert!(ui.find("Skip").is_ok() && ui.find("Abort rebase").is_ok());
        assert!(
            ui.find("resolve 2 conflicted file(s) and stage them to continue")
                .is_ok()
        );
    }

    #[test]
    fn clicking_a_conflicted_file_selects_it_and_resolved_stages_it() {
        let (v, _rt) = view_at(rebasing(), true);
        let msgs = click(v.changes(Look::DEFAULT), "c.txt");
        assert!(
            matches!(
                msgs.as_slice(),
                [model::Msg::Select(DiffKey::Path { section: Section::Conflicted, path })] if path == "c.txt"
            ),
            "{msgs:?}"
        );
        let mut ui = simulator(v.changes(Look::DEFAULT));
        let first = ui.find("resolved").unwrap();
        let _ = first;
        ui.click("resolved").unwrap();
        let msgs: Vec<_> = ui.into_messages().collect();
        assert!(
            matches!(
                msgs.as_slice(),
                [Msg::Model(model::Msg::Panel { generation: 1, act: model::PanelAct::Stage(p) })] if p == "c.txt"
            ),
            "{msgs:?}"
        );
    }

    #[test]
    fn a_running_panel_cannot_be_pressed_and_says_so() {
        let (mut v, _rt) = view_at(rebasing(), true);
        let _ = v.update(
            model::Msg::Panel {
                generation: 1,
                act: model::PanelAct::Op(Op::RebaseAbort),
            }
            .into(),
        );
        let mut ui = simulator(v.changes(Look::DEFAULT));
        assert!(ui.find("running…").is_ok());
        ui.click("Skip").unwrap();
        ui.click("resolved").unwrap();
        assert_eq!(ui.into_messages().count(), 0);
    }

    #[test]
    fn the_notice_is_shown_in_the_panel() {
        let (mut v, _rt) = view_at(rebasing(), false);
        let _ = v.update(
            model::Msg::Panel {
                generation: 9,
                act: model::PanelAct::Op(Op::RebaseAbort),
            }
            .into(),
        );
        assert!(
            simulator(v.changes(Look::DEFAULT))
                .find("state changed, refreshed")
                .is_ok()
        );
    }

    #[test]
    fn merge_other_and_detached_panels_offer_their_way_out() {
        let merging = HeadState::Merging {
            into: "main".into(),
        };
        let (v, _rt) = view_at(merging, false);
        let mut ui = simulator(v.changes(Look::DEFAULT));
        assert!(ui.find("Merging").is_ok() && ui.find("into main").is_ok());
        assert!(ui.find("Continue").is_ok() && ui.find("Abort merge").is_ok());
        let msgs = click(v.changes(Look::DEFAULT), "Abort merge");
        assert!(
            matches!(
                msgs.as_slice(),
                [model::Msg::Panel {
                    act: model::PanelAct::Op(Op::MergeAbort),
                    ..
                }]
            ),
            "{msgs:?}"
        );
        for (head, title, button) in [
            (HeadState::Applying, "Applying patches (am)", "Abort am"),
            (
                HeadState::CherryPicking,
                "Cherry-picking",
                "Abort cherry-pick",
            ),
            (HeadState::Reverting, "Reverting", "Abort revert"),
            (HeadState::Bisecting, "Bisecting", "Reset bisect"),
        ] {
            let (v, _rt) = view_at(head, true);
            let mut ui = simulator(v.changes(Look::DEFAULT));
            assert!(ui.find(title).is_ok(), "{title}");
            assert!(ui.find(button).is_ok(), "{button}");
            assert!(ui.find("Conflicted (2)").is_ok());
            assert!(ui.find("Skip").is_err() && ui.find("Continue").is_err());
        }
        let (v, _rt) = view_at(
            HeadState::Detached {
                commit: "c0ffee1234567".into(),
            },
            false,
        );
        let mut ui = simulator(v.changes(Look::DEFAULT));
        assert!(ui.find("Detached HEAD").is_ok());
        assert!(ui.find("commits made here belong to no branch").is_ok());
        ui.click("Create branch for task").unwrap();
    }

    #[test]
    fn creating_a_branch_for_a_task_points_to_the_board() {
        let (mut v, _rt) = view_at(
            HeadState::Detached {
                commit: "c0ffee1234567".into(),
            },
            false,
        );
        let _ = v.update(
            model::Msg::Panel {
                generation: 1,
                act: model::PanelAct::Op(Op::CreateBranchForTask),
            }
            .into(),
        );
        assert!(v.model.notice().unwrap().contains("Board"));
    }

    #[test]
    fn every_panel_renders() {
        for (head, conflicted) in [
            (on("feat/x"), false),
            (on("main"), false),
            (rebasing(), true),
            (
                HeadState::Merging {
                    into: "main".into(),
                },
                true,
            ),
            (HeadState::Applying, true),
            (
                HeadState::Detached {
                    commit: "c0ffee".into(),
                },
                false,
            ),
        ] {
            let (v, _rt) = view_at(head, conflicted);
            assert!(
                simulator(v.changes(Look::DEFAULT))
                    .snapshot(&iced::Theme::Dark)
                    .is_ok()
            );
        }
    }

    #[test]
    fn the_panel_replaces_the_placeholder_and_focus_is_safe_everywhere() {
        let (mut v, _rt) = view_at(on("feat/x"), false);
        v.model.workspace = WorkspaceTab::Explorer;
        let _ = v.focus_panel();
        assert_eq!(v.model.workspace, WorkspaceTab::Changes);
        assert!(simulator(v.changes(Look::DEFAULT)).find("Commit").is_ok());
        let (mut v, _rt) = view_at(rebasing(), false);
        let _ = v.focus_panel();
        let (mut empty, _rt) = view_with(RepoModel::default());
        let _ = empty.focus_panel();
        assert!(
            simulator(empty.changes(Look::DEFAULT))
                .find("reading status…")
                .is_ok()
        );
        assert!(matches!(v.update(Msg::OpenRepoSettings).units(), 0));
    }

    #[test]
    fn the_preview_fixture_parses_into_every_block_kind() {
        let text = include_str!("../../../../../tests/fixtures/ui/preview.md");
        let doc = model::parse_markdown(text);
        let mut kinds: Vec<&str> = doc.blocks.iter().map(model::Block::kind).collect();
        kinds.sort_unstable();
        kinds.dedup();
        assert_eq!(
            kinds,
            [
                "bullets",
                "code",
                "heading",
                "numbered",
                "paragraph",
                "quote",
                "rule",
                "table"
            ]
        );
    }

    #[test]
    fn closing_a_profile_closes_only_its_agent_tabs() {
        let (v, _rt) = view_with_model(RepoModel::default());
        let fake = mono_agents::harness::fake::FakeHarness::replay(Vec::new());
        let env = crate::views::session::SessionEnv::default();
        let mut v = v.with_sessions(Arc::new(fake), env);
        let agent = |v: &mut RepoView, profile: &str| {
            let _ = v.session_page.model.start_agent("fake", false);
            let id = v.session_page.model.active.expect("the new tab");
            if let Some(session::model::Tab {
                kind: session::model::Kind::Agent(a),
                ..
            }) = v.session_page.model.tabs.iter_mut().find(|t| t.id == id)
            {
                a.profile = Some(profile.into());
            }
            id
        };
        let work = agent(&mut v, "Work");
        let personal = agent(&mut v, "Personal");
        let _ = v.close_profile("Work");
        let left: Vec<_> = v.session_page.model.tabs.iter().map(|t| t.id).collect();
        assert!(!left.contains(&work), "Work's session closed");
        assert_eq!(left, [personal], "Personal's session lives on");
    }
}
