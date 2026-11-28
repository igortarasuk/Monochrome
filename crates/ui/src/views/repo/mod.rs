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
pub(crate) mod empty;
mod explorer_view;
pub(crate) mod file;
mod follow;
mod follow_act;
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
pub(crate) mod sessions;
mod sessions_tab;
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
use mono_core::settings::Checkout;

use self::diff::DiffKey;
use self::jobs::{Session, SessionRef};
use self::model::{Effect, ErrorCard, RepoAction, RepoModel, WorkspaceTab};
use crate::icons::ui::Ui;
use crate::kit;
use crate::pool::{Lane, Pool};
use crate::tabs::{Tab, TabIcon};
use crate::theme::{self, Look, color};
use crate::views::session::{self, SessionEnv, SessionView};
use crate::widgets::editor::Editor;
use crate::widgets::virtual_list::VirtualList;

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
const SESSIONS_GAP: f32 = 8.0;
const SESSION_SEARCH: &str = "repo-sessions-search";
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
    pub(crate) wiring: crate::wiring::AgentWiring,
    clip: Option<crate::widgets::clip::Open<clip::EditorAt>>,
    diff_clip: Option<crate::widgets::clip::Open<Option<String>>>,
    diff_all: u64,
}

#[derive(Clone)]
struct LintWiring {
    cache: Arc<mono_core::diagnostics::DiagnosticsCache>,
    cancel: Arc<std::sync::atomic::AtomicBool>,
}

const NO_SESSION: &str = "No session to ask: open the session whose changes these are";

fn generate_with(
    job: &session::agent::ForkJob,
    kind: model::Generate,
    default: &str,
) -> Result<model::Generated, String> {
    use mono_agents::git_text;
    match kind {
        model::Generate::Commit => {
            session::agent::with_fork(job, "commit", git_text::fork_commit_message)?
                .map(model::Generated::Commit)
        }
        model::Generate::Mr => {
            session::agent::with_fork(job, "mr", |spec| git_text::fork_mr_text(spec, default))?
                .map(|(title, body)| model::Generated::Mr { title, body })
        }
    }
}

fn page_ctx<'a>(
    pool: &'a Pool,
    path: &'a std::path::Path,
    repo: Option<&'a Arc<Session>>,
    db: Option<&std::path::Path>,
    wiring: &crate::wiring::AgentWiring,
    m: &RepoModel,
    snapshot: Option<Arc<mono_git::state::Snapshot>>,
) -> session::Ctx<'a> {
    session::Ctx {
        pool,
        root: repo.map_or(path, |s| s.root.as_path()),
        repo: repo.cloned(),
        snapshot: snapshot.or_else(|| m.snapshot.clone()),
        store_dir: db
            .and_then(std::path::Path::parent)
            .map(std::path::Path::to_owned),
        db: db.map(std::path::Path::to_owned),
        gate: wiring.gate.clone(),
        dirty_buffers: m.editors.any_dirty(),
    }
}

fn died<T>() -> Result<T, ErrorCard> {
    Err(ErrorCard::died())
}

/// The jobs every snapshot reruns, each keyed by the snapshot generation. A newer snapshot
/// supersedes the older job of the same lane that has not started.
#[derive(Default)]
struct Lanes {
    tree: Lane,
    log: Lane,
    diff: Lane,
    numstat: Lane,
    committed: Lane,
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
    ) -> Self {
        let launch_env = LaunchEnv::from_env();
        let search_path = std::env::var_os("PATH");
        let session_env = SessionEnv {
            shell: launch_env.shell.clone(),
            path: search_path.clone(),
            home: launch_env.home.clone(),
            mcp_command: launch_env.exe.clone(),
        };
        let wiring = crate::wiring::current();
        let harness = start::harness(&wiring, launch_env.exe.as_deref());
        let term_page =
            SessionView::new(&name, session_env.clone(), harness.clone()).for_terminal();
        let session_page = SessionView::new(&name, session_env, harness);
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
        self.term_page = SessionView::new(&self.name, env.clone(), harness.clone()).for_terminal();
        self.session_page = SessionView::new(&self.name, env, harness);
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
            self.read_forge()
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

    fn read_forge(&self) -> Task<Msg> {
        let runners = self.runners.clone();
        self.with_session(
            move |s| mono_agents::forge::reachable(&s.git, &s.root, &runners),
            |r| model::Msg::ForgeRead(r.unwrap_or(true)).into(),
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

    fn with_session<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Session) -> T + Send + 'static,
        done: impl FnOnce(Option<T>) -> Msg + Send + 'static,
    ) -> Task<Msg> {
        match self.session.clone() {
            Some(s) => job(&self.pool, move || f(&s), done),
            None => Task::none(),
        }
    }

    fn with_session_in<T: Send + 'static>(
        &self,
        lane: &Lane,
        key: u64,
        f: impl FnOnce(&Session) -> T + Send + 'static,
        done: impl FnOnce(Option<T>) -> Msg + Send + 'static,
    ) -> Task<Msg> {
        match self.session.clone() {
            Some(s) => self.pool.task_in(lane, key, move || f(&s), done),
            None => Task::none(),
        }
    }

    fn lint_scan(&self, ask: model::LintAsk) -> Task<Msg> {
        let ended = |end: Option<Box<model::LintEnd>>| -> Msg { model::Msg::LintDone(end).into() };
        let (Some(wiring), Some(session)) = (self.lint.clone(), self.session.clone()) else {
            return Task::done(ended(None));
        };
        let scan = jobs::LintJob {
            repo: self.id,
            vulns: ask.vulns,
            scope: ask.scope,
            seq: ask.seq,
            stamps: self.lint_stamps.clone(),
            bus: self.bus.clone(),
            cache: wiring.cache,
            cancel: wiring.cancel,
            runner: self.lint_runner.clone(),
            path: self.search_path.clone().unwrap_or_default(),
            home: self
                .launch_env
                .home
                .as_ref()
                .map(|h| h.to_string_lossy().into_owned()),
        };
        job(
            &self.pool,
            move || jobs::run_lint(&session, &scan),
            move |r| ended(r.map(Box::new)),
        )
    }

    fn effect(&mut self, e: Effect) -> Task<Msg> {
        use model::Msg as M;
        match e {
            Effect::LoadTree(snap, collapsed, layout) => {
                let g = snap.generation;
                self.pool.task_in(
                    &self.lanes.tree,
                    g,
                    move || model::tree_doc(&snap, &collapsed, layout),
                    move |t| match t {
                        Some(t) => M::Tree(g, Arc::new(t)).into(),
                        None => M::OpDone(Err(ErrorCard::died())).into(),
                    },
                )
            }
            Effect::Refold(g, doc, collapsed) => job(
                &self.pool,
                move || model::refold(&doc, &collapsed),
                move |t| match t {
                    Some(t) => M::Tree(g, Arc::new(t)).into(),
                    None => M::OpDone(Err(ErrorCard::died())).into(),
                },
            ),
            Effect::LoadLog(g, scope) => self.with_session_in(
                &self.lanes.log,
                g,
                move |s| jobs::log(s, scope).map(Arc::new),
                move |r| M::Log(g, r.unwrap_or_else(died)).into(),
            ),
            Effect::LoadBranches(snap, read) => {
                let g = snap.generation;
                let layer = snap.clone();
                let committed = self.with_session_in(
                    &self.lanes.committed,
                    g,
                    move |s| jobs::committed(s, &layer),
                    move |r| M::Committed(g, r.flatten()).into(),
                );
                let branches = self.with_session(
                    move |s| {
                        jobs::branches(s, &snap).map(|mut doc| {
                            doc.read = read;
                            Arc::new(doc)
                        })
                    },
                    move |r| M::Branches(g, r.unwrap_or_else(died)).into(),
                );
                Task::batch([committed, branches])
            }
            Effect::ReadPolicy => self.with_session(jobs::read_policy, |r| match r {
                Some(p) => M::PolicyRead(p).into(),
                None => M::Branches(u64::MAX, Err(ErrorCard::died())).into(),
            }),
            Effect::LoadDiff(g, key) => {
                let k = key.clone();
                self.with_session_in(
                    &self.lanes.diff,
                    g,
                    move |s| jobs::diff(s, &k).map(Arc::new),
                    move |r| M::Diff(g, key, r.unwrap_or_else(died)).into(),
                )
            }
            Effect::Op(snap, policy, req) => self.with_session(
                move |s| jobs::op(s, &snap, &policy, req),
                move |r| M::OpDone(r.unwrap_or_else(died)).into(),
            ),
            Effect::PanelOp(snap, policy, req) => self.with_session(
                move |s| jobs::panel_op(s, &snap, &policy, req),
                move |r| {
                    M::PanelEnd(r.unwrap_or_else(|| model::OpEnd::Failed(ErrorCard::died()))).into()
                },
            ),
            Effect::Resolve(snap) => self.resolve(snap),
            Effect::HunkPatch {
                snapshot,
                policy,
                doc,
                file,
                hunk,
            } => self.with_session(
                move |s| jobs::hunk(s, &snapshot, &policy, &doc, file, hunk),
                move |r| M::OpDone(r.unwrap_or_else(died)).into(),
            ),
            Effect::Copy(rel) => match &self.session {
                Some(s) if rel.is_empty() => iced::clipboard::write(s.root.display().to_string()),
                Some(s) => iced::clipboard::write(s.root.join(rel).display().to_string()),
                None => Task::none(),
            },
            Effect::CopyText(text) => iced::clipboard::write(text),
            Effect::ShowIgnored(show) => Task::done(M::ShowIgnored(show).into()),
            Effect::Why(rel) => match &self.session {
                Some(s) => Task::done(Msg::Why(s.root.join(rel).display().to_string())),
                None => Task::none(),
            },
            Effect::Fs(op) => {
                let asked = op.clone();
                let now = time::OffsetDateTime::now_utc().to_offset(self.offset);
                let (data_home, home) = (
                    self.launch_env.data_home.clone(),
                    self.launch_env.home.clone(),
                );
                self.with_session(
                    move |s| {
                        let place = jobs::trash_place(data_home.as_deref(), home.as_deref(), now);
                        jobs::run_fs(&s.root, &s.git, &op, &place)
                    },
                    move |r| {
                        let r = r.unwrap_or(Err(model::explorer_ops::FsError::Died));
                        M::FsDone(asked, r).into()
                    },
                )
            }
            Effect::OpenTerminal(rel) => self.open_terminal_at(&rel),
            Effect::OpenPath(rel) => match &self.session {
                Some(s) => {
                    let target = if rel.is_empty() {
                        s.root.clone()
                    } else {
                        s.root.join(rel)
                    };
                    let path = self.search_path.clone();
                    job(
                        &self.pool,
                        move || {
                            jobs::open_url(&target.display().to_string(), path.as_deref()).map(drop)
                        },
                        |r| M::UrlOpened(r.unwrap_or(Err("the open job died".into()))).into(),
                    )
                }
                None => Task::none(),
            },
            Effect::ScrollDiff(row, n) => {
                let extra = self
                    .model
                    .shown()
                    .map(|s| self.diff_extras(&s))
                    .unwrap_or_default();
                self.diff_list.scroll_to_sparse(row, n, &extra)
            }
            Effect::RevealHistory(ix, n) => self.history_list.reveal(ix, n),
            Effect::LoadDetail(id) => {
                let asked = id.clone();
                self.with_session(
                    move |s| jobs::commit_detail(s, &asked).map(Arc::new),
                    move |r| {
                        let r = r.unwrap_or_else(died);
                        M::History(model::HistoryMsg::Detail(id, r)).into()
                    },
                )
            }
            Effect::FilterLog(work) => {
                let (seq, generation) = (work.seq, work.generation);
                job(
                    &self.pool,
                    move || model::history_filter(&work.log, &work.query, work.case),
                    move |rows| {
                        let rows = Arc::new(rows.unwrap_or_default());
                        M::History(model::HistoryMsg::Filtered {
                            seq,
                            generation,
                            rows,
                        })
                        .into()
                    },
                )
            }
            Effect::ListDir(g, seq, rel) => {
                let r2 = rel.clone();
                self.with_session(
                    move |s| jobs::list_dir(s, &r2).map(|d| d.map(Arc::new)),
                    move |r| M::Listed(g, seq, rel, r.unwrap_or_else(died)).into(),
                )
            }
            Effect::LayoutExplorer(input) => {
                let g = input.generation;
                job(
                    &self.pool,
                    move || model::layout(&input),
                    move |d| match d {
                        Some(d) => M::ExplorerLaid(g, Arc::new(d)).into(),
                        None => M::OpDone(Err(ErrorCard::died())).into(),
                    },
                )
            }
            Effect::IgnoreRules(g, dir, names) => {
                let d2 = dir.clone();
                self.with_session(
                    move |s| jobs::ignore_rules(s, &d2, &names),
                    move |r| M::IgnoreRules(g, dir, r.unwrap_or_default()).into(),
                )
            }
            Effect::LoadDoc(rel) => {
                let r2 = rel.clone();
                self.with_session(
                    move |s| jobs::open_doc(s, &r2),
                    move |r| model::opened_msg(rel, r).into(),
                )
            }
            Effect::KeepPdfs(keep) => {
                self.with_session(move |s| jobs::keep_pdfs(s, &keep), Msg::PdfsKept)
            }
            Effect::OpenPdf(rel) => {
                let r2 = rel.clone();
                self.with_session(
                    move |s| jobs::open_pdf(s, &r2),
                    move |r| {
                        let r = r.unwrap_or_else(|| Err("the job was lost".into()));
                        M::PdfOpened(rel, r).into()
                    },
                )
            }
            Effect::DrawPdf { rel, page, scale } => {
                let r2 = rel.clone();
                self.with_session(
                    move |s| jobs::draw_pdf(s, &r2, page, scale),
                    move |r| {
                        let r = r.unwrap_or_else(|| Err("the job was lost".into()));
                        M::PdfDrawn(rel, page, scale, r).into()
                    },
                )
            }
            Effect::AllocPdf { rel, page, handle } => {
                let id = handle.id();
                iced_runtime::image::allocate(handle).map(move |r| {
                    let r = r.map_err(|e| e.to_string());
                    M::PdfAllocated(rel.clone(), page, id, r).into()
                })
            }
            Effect::LoadStep(rel, loader) => match loader.take() {
                Some(loader) => job(
                    &self.pool,
                    move || loader.next(),
                    move |r| model::step_msg(rel, r).into(),
                ),
                None => Task::none(),
            },
            Effect::ReadBase(g, rel) => {
                let r2 = rel.clone();
                match self.worktree_file(&rel) {
                    Some((wt, inner)) => self.with_session(
                        move |s| jobs::worktree_head_text(s, &wt, &inner),
                        move |r| M::Base(g, rel, r.flatten()).into(),
                    ),
                    None => self.with_session(
                        move |s| jobs::head_text(s, &r2),
                        move |r| M::Base(g, rel, r.flatten()).into(),
                    ),
                }
            }
            Effect::Parse(rel, work) => job(
                &self.pool,
                move || work.run(),
                move |p| match p {
                    Some(p) => M::Parsed(rel, Arc::new(p)).into(),
                    None => M::JobLost(rel).into(),
                },
            ),
            Effect::Hunks(rel, work) => job(
                &self.pool,
                move || work.run(),
                move |d| match d {
                    Some(d) => M::HunksDone(rel, Arc::new(d)).into(),
                    None => M::JobLost(rel).into(),
                },
            ),
            Effect::Minimap(rel, work) => job(
                &self.pool,
                move || work.run(),
                move |d| match d {
                    Some(d) => M::MinimapDone(rel, Arc::new(d)).into(),
                    None => M::JobLost(rel).into(),
                },
            ),
            Effect::Blame(work) => {
                let (rel, seq) = (work.rel.clone(), work.seq);
                self.with_session(
                    move |s| {
                        (
                            jobs::blame(s, &work.rel, work.known.as_ref()),
                            jobs::now_unix(),
                        )
                    },
                    move |r| {
                        let lost = || (model::BlameOut::Failed("lost".into()), 0);
                        let (out, now_unix) = r.unwrap_or_else(lost);
                        M::Blamed {
                            rel,
                            seq,
                            now_unix,
                            out: Arc::new(out),
                        }
                        .into()
                    },
                )
            }
            Effect::CommitMessage(oid) => {
                let asked = oid.clone();
                self.with_session(
                    move |s| jobs::commit_message(s, &asked),
                    move |text| {
                        M::CommitMessage {
                            oid,
                            text: text.flatten(),
                        }
                        .into()
                    },
                )
            }
            Effect::SaveLayout(splits) => match self.db.clone() {
                Some(db) => {
                    self.layout_seq += 1;
                    let (seq, gate, id) = (self.layout_seq, self.layout_gate.clone(), self.id);
                    job(
                        &self.pool,
                        move || jobs::write_layout(&db, id, &splits, seq, &gate),
                        |r| {
                            Msg::LayoutSaved(
                                r.unwrap_or_else(|| Err("the layout writer stopped".into())),
                            )
                        },
                    )
                }
                None => Task::none(),
            },
            Effect::Save(rel, work) => {
                let lost = work.lost();
                let Some(root) = self.session.as_ref().map(|s| s.root.clone()) else {
                    return Task::done(M::Saved(rel, lost).into());
                };
                let path = root.join(&rel);
                job(
                    &self.pool,
                    move || work.run(&path),
                    move |r| M::Saved(rel, r.unwrap_or(lost)).into(),
                )
            }
            Effect::Numstat(g) => {
                self.with_session_in(&self.lanes.numstat, g, jobs::numstat, move |r| {
                    M::Dirty(g, r.flatten()).into()
                })
            }
            Effect::ReadCommitted(g, rel, spec) => match (self.worktree_file(&rel), spec) {
                (Some((wt, inner)), _) => self.with_session(
                    move |s| jobs::session_text(s, &wt, &inner),
                    move |r| M::CommittedBase(g, rel, r.flatten()).into(),
                ),
                (None, Some(spec)) => self.with_session(
                    move |s| jobs::committed_text(s, &spec),
                    move |r| M::CommittedBase(g, rel, r.flatten()).into(),
                ),
                (None, None) => Task::done(M::CommittedBase(g, rel, None).into()),
            },
            Effect::Find(group, rel, work) => job(
                &self.pool,
                move || work.run(),
                move |f| match f {
                    Some(f) => M::Found {
                        group,
                        rel,
                        found: Arc::new(f),
                    }
                    .into(),
                    None => M::FindLost(group).into(),
                },
            ),
            Effect::Check(rel, work) => {
                let Some(root) = self.session.as_ref().map(|s| s.root.clone()) else {
                    return Task::none();
                };
                let path = root.join(&rel);
                job(
                    &self.pool,
                    move || work.run(&path),
                    move |c| match c {
                        Some(c) => M::Checked(rel, Arc::new(c)).into(),
                        None => M::JobLost(rel).into(),
                    },
                )
            }
            Effect::PushMr(work) => {
                let runners = self.runners.clone();
                self.with_session(
                    move |s| jobs::push_mr(s, &runners, &work),
                    |r| {
                        let died = model::MrEnd {
                            end: model::OpEnd::Failed(ErrorCard::died()),
                            created: None,
                        };
                        M::MrEnd(Box::new(r.unwrap_or(died))).into()
                    },
                )
            }
            Effect::Lint(ask) => self.lint_scan(ask),
            Effect::Review(fx) => self.review_effect(fx),
            Effect::Generate(kind) => self.generate_task(None, kind, Msg::Model),
            Effect::OpenUrl(url) => {
                let path = self.search_path.clone();
                job(
                    &self.pool,
                    move || jobs::open_url(&url, path.as_deref()).map(drop),
                    |r| M::UrlOpened(r.unwrap_or(Err("the link job died".into()))).into(),
                )
            }
            Effect::Attach {
                generation: _,
                branch,
                task,
            } => self.with_session(
                move |s| jobs::attach(s, &branch, task),
                |r| M::Attached(r.unwrap_or_else(died)).into(),
            ),
            Effect::Focus(model::Focus::Bar(group, kind)) => {
                iced::widget::operation::focus(chrome::field_id(group, kind))
            }
            Effect::Focus(model::Focus::Editor(group)) => {
                iced::widget::operation::focus(editor_id(group))
            }
            Effect::Focus(model::Focus::Prompt) => iced::widget::operation::focus(PROMPT_ID),
            Effect::Focus(model::Focus::DiffFind) => {
                iced::widget::operation::focus(diff_view::FIND_ID)
            }
            Effect::Focus(model::Focus::Comment) => {
                iced::widget::operation::focus(comments_view::COMMENT_ID)
            }
            Effect::Expand {
                doc,
                file,
                hunk,
                side,
            } => {
                let base = doc.clone();
                if self.session.is_none() {
                    let out = Err(ErrorCard::died());
                    return self.apply(M::DiffView(model::DiffMsg::Expanded { base, out }));
                }
                self.with_session(
                    move |s| jobs::expand(s, &doc, file, hunk, side).map(Arc::new),
                    move |r| {
                        let out = r.unwrap_or_else(died);
                        M::DiffView(model::DiffMsg::Expanded { base, out }).into()
                    },
                )
            }
            Effect::DiffFind { doc, query, seq } => job(
                &self.pool,
                move || diff::search(&doc, &query, seq),
                move |h| match h {
                    Some(h) => M::DiffView(model::DiffMsg::Found(Arc::new(h))).into(),
                    None => M::OpDone(Err(ErrorCard::died())).into(),
                },
            ),
            Effect::Focus(model::Focus::Popover) => {
                iced::widget::operation::focus(branch_view::BOX_ID)
            }
            Effect::ListFiles(g) => {
                let stamp = self.search_stamp;
                let tree = self.follow.as_ref().map(|f| f.target.path.clone());
                self.with_session(
                    move |s| jobs::list_files_in(s, tree.as_deref()),
                    move |r| {
                        let r = r.unwrap_or_else(|| Err("the file list job stopped".into()));
                        Msg::Scoped(stamp, Box::new(M::Search(model::SearchMsg::Listed(g, r))))
                    },
                )
            }
            Effect::Search(work) => {
                let (seq, generation) = (work.seq, work.generation);
                self.with_session(
                    move |s| jobs::run_search(&s.root, &work),
                    move |r| {
                        let out = r.unwrap_or_else(|| Err("the search job stopped".into()));
                        let out = out.map(Arc::new);
                        M::Search(model::SearchMsg::Done {
                            seq,
                            generation,
                            out,
                        })
                        .into()
                    },
                )
            }
            Effect::ReadContext(work) => {
                let (seq, generation, path) = (work.seq, work.generation, work.path.clone());
                self.with_session(
                    move |s| jobs::search_context(&s.root, &work),
                    move |r| {
                        let (lines, total) = r.flatten().unwrap_or_default();
                        M::Search(model::SearchMsg::Context {
                            seq,
                            generation,
                            path,
                            lines,
                            total,
                        })
                        .into()
                    },
                )
            }
            Effect::Replace(work) => self.with_session(
                move |s| jobs::search_replace(s, &work),
                |r| match r {
                    Some((out, wait_for)) => {
                        M::Search(model::SearchMsg::Replaced { out, wait_for }).into()
                    }
                    None => M::Search(model::SearchMsg::Lost).into(),
                },
            ),
            Effect::RevealSearch(row) => {
                let n = self.model.search.rows().len();
                self.search_list.reveal(row, n)
            }
            Effect::Rank(work) => {
                let (seq, generation, files) = (work.seq, work.generation, work.files.clone());
                job(
                    &self.pool,
                    move || model::rank(&work.query, &work.files, &work.recent),
                    move |order| match order {
                        Some(order) => M::Finder(model::FinderMsg::Ranked {
                            seq,
                            generation,
                            files,
                            order: Arc::new(order),
                        })
                        .into(),
                        None => M::Finder(model::FinderMsg::Lost).into(),
                    },
                )
            }
            Effect::RevealFinder(ix, n) => self.finder_list.reveal(ix, n),
            Effect::PreviewParse(work) => {
                let (rel, version) = (work.rel.clone(), work.version);
                job(
                    &self.pool,
                    move || work.run(),
                    move |doc| {
                        let doc = doc.map(Arc::new);
                        M::Preview(model::PreviewMsg::Parsed { rel, version, doc }).into()
                    },
                )
            }
            Effect::PreviewCheck { rel, target } => {
                let t2 = target.clone();
                self.with_session(
                    move |s| s.root.join(&t2).is_file(),
                    move |file| {
                        let file = file.unwrap_or(false);
                        M::Preview(model::PreviewMsg::Checked { rel, target, file }).into()
                    },
                )
            }
            Effect::Focus(model::Focus::Search(field)) => {
                iced::widget::operation::focus(search_view::field_id(field))
            }
            Effect::Focus(model::Focus::Finder) => {
                self.finder_opened += 1;
                let top = self.finder_list.set_source(self.finder_opened);
                top.chain(iced::widget::operation::focus(search_view::FINDER_BOX_ID))
            }
            Effect::LoadStashes(g) => self.with_session(
                |s| jobs::stashes(s).map(Arc::new),
                move |r| M::Pop(model::PopMsg::Stashes(g, r.unwrap_or_else(died))).into(),
            ),
            Effect::StashStat(oid) => {
                let asked = oid.clone();
                self.with_session(
                    move |s| jobs::stash_stat(s, &asked),
                    move |r| M::Pop(model::PopMsg::Stat(oid, r.unwrap_or_else(died))).into(),
                )
            }
            Effect::Stash(job) => {
                let verb = job.verb();
                self.with_session(
                    move |s| jobs::run_stash(s, &job),
                    move |r| {
                        let lost = model::OpEnd::Failed(ErrorCard::died());
                        let end = r.unwrap_or(model::StashEnd::Ended(lost, None));
                        M::Pop(model::PopMsg::StashDone(verb, end)).into()
                    },
                )
            }
        }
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

    fn session_msg(&mut self, m: session::Msg) -> Task<Msg> {
        let done = self.with_session_ctx(None, |page, ctx| page.update(m, ctx));
        Task::batch([done, self.follow_sync()])
    }

    fn with_session_ctx(
        &mut self,
        snapshot: Option<Arc<mono_git::state::Snapshot>>,
        f: impl FnOnce(&mut SessionView, &session::Ctx<'_>) -> Task<session::Msg>,
    ) -> Task<Msg> {
        let ctx = page_ctx(
            &self.pool,
            &self.path,
            self.session.as_ref(),
            self.db.as_deref(),
            &self.wiring,
            &self.model,
            snapshot,
        );
        f(&mut self.session_page, &ctx).map(Msg::Session)
    }

    pub(super) fn generate_task(
        &self,
        tab: Option<session::model::TabId>,
        kind: model::Generate,
        back: impl FnOnce(model::Msg) -> Msg + Send + 'static,
    ) -> Task<Msg> {
        let ctx = page_ctx(
            &self.pool,
            &self.path,
            self.session.as_ref(),
            self.db.as_deref(),
            &self.wiring,
            &self.model,
            None,
        );
        let fork = tab
            .or(self.session_page.model.active)
            .and_then(|t| self.session_page.fork_job(t, &ctx));
        let Some(fork) = fork else {
            let why = Err(NO_SESSION.to_owned());
            return Task::done(back(model::Msg::Generated(kind, why)));
        };
        let default = self.model.policy().default_branch;
        job(
            &self.pool,
            move || generate_with(&fork, kind, &default),
            move |r: Option<Result<model::Generated, String>>| {
                let r = r.unwrap_or_else(|| Err("the job died".into()));
                back(model::Msg::Generated(kind, r))
            },
        )
    }

    fn resolve(&mut self, snapshot: Arc<mono_git::state::Snapshot>) -> Task<Msg> {
        self.model.tabs.open(Tab::Session);
        let shown = self.apply(model::Msg::FocusTab(Tab::Session));
        if let Some(live) = self.session_page.model.resolve_live() {
            return Task::batch([shown, self.session_msg(session::Msg::Select(live))]);
        }
        let started = self.with_session_ctx(Some(snapshot), SessionView::resolve);
        Task::batch([shown, started])
    }

    pub(crate) fn show_ci(&mut self) -> Task<Msg> {
        if self.model.ci_open() {
            return Task::none();
        }
        self.apply(model::Msg::ToggleCi)
    }

    pub(crate) fn show_session(&mut self, tab: session::model::TabId) -> Task<Msg> {
        self.model.tabs.open(Tab::Session);
        let shown = self.apply(model::Msg::FocusTab(Tab::Session));
        Task::batch([shown, self.session_msg(session::Msg::Select(tab))])
    }

    pub(crate) fn send_to_agent(
        &mut self,
        title: String,
        prompt: String,
        checkout: Checkout,
    ) -> Task<Msg> {
        self.model.tabs.open(Tab::Session);
        let shown = self.apply(model::Msg::FocusTab(Tab::Session));
        let handed = Some(checkout);
        if self.model.snapshot.is_none() {
            let parked = self
                .session_page
                .park(title, &prompt, (None, handed))
                .map(Msg::Session);
            return Task::batch([shown, parked]);
        }
        let started = self.with_session_ctx(None, move |s, ctx| {
            s.start_handed(ctx, title, &prompt, checkout)
        });
        Task::batch([shown, started])
    }

    pub(super) fn unpark(&mut self) -> Task<Msg> {
        if self.model.snapshot.is_none() {
            return Task::none();
        }
        self.with_session_ctx(None, SessionView::unpark)
    }

    pub(crate) fn send_mono(
        &mut self,
        title: String,
        mono: crate::views::monos::start::MonoStart,
    ) -> Task<Msg> {
        self.model.tabs.open(Tab::Session);
        let shown = self.apply(model::Msg::FocusTab(Tab::Session));
        if self.model.snapshot.is_none() {
            let parked = self
                .session_page
                .park(title, "", (Some(mono), None))
                .map(Msg::Session);
            return Task::batch([shown, parked]);
        }
        let started = self.with_session_ctx(None, move |s, ctx| s.start_mono(ctx, title, mono));
        Task::batch([shown, started])
    }

    pub(crate) fn new_terminal(&mut self) -> Task<Msg> {
        self.model.tabs.open(Tab::Session);
        let shown = self.apply(model::Msg::FocusTab(Tab::Session));
        Task::batch([shown, self.session_msg(session::Msg::NewShell)])
    }

    pub(crate) fn session_shown(&self) -> bool {
        self.model.tabs.active() == Some(&Tab::Session)
    }

    pub(crate) fn session_zoomed(&self) -> bool {
        (self.term.open && self.term_page.zoomed())
            || (self.session_shown() && self.session_page.zoomed())
    }

    pub(crate) fn terminal_keys(&self) -> bool {
        self.bottom_keys() || (self.session_shown() && self.session_page.terminal_focused())
    }

    pub(crate) fn session_close(&mut self) -> Option<Task<Msg>> {
        if !self.session_shown() {
            return None;
        }
        let tab = self.session_page.model.active?;
        Some(self.session_msg(session::Msg::Close(tab)))
    }

    pub(crate) fn session_zoomable(&self) -> bool {
        self.bottom_keys() || (self.session_shown() && !self.session_page.model.tabs.is_empty())
    }

    pub(crate) fn session_zoom(&mut self) -> Option<Task<Msg>> {
        if self.bottom_keys() || (self.term.open && self.term_page.zoomed()) {
            return Some(self.term_msg(session::Msg::Zoom, None));
        }
        if !self.session_shown() || self.session_page.model.tabs.is_empty() {
            return None;
        }
        Some(self.session_msg(session::Msg::Zoom))
    }

    pub(crate) fn session_tab(&self, l: Look) -> Element<'_, Msg> {
        use model::PanelKind;
        if self.term.open && self.term_page.zoomed() {
            return self.terminal_pane(l);
        }
        let page = self.session_page.view(l).map(Msg::Session);
        if !self.session_page.model.resolving() {
            return page;
        }
        let Some(state) = self.model.panel().filter(|p| {
            matches!(
                p.kind,
                PanelKind::Rebase | PanelKind::Merge | PanelKind::Pick
            )
        }) else {
            return page;
        };
        let ctx = panel::Ctx {
            state: &state,
            notice: self.model.notice(),
            conflicts: &self.conflict_list,
            resolving: self.session_page.model.resolve_live().is_some(),
        };
        let mut col = column![panel::header(l, &ctx)].spacing(theme::MAX_PAD / 2.0);
        if let Some(b) = panel::buttons(l, &ctx) {
            col = col.push(b);
        }
        column![col, page]
            .spacing(theme::MAX_PAD)
            .height(Length::Fill)
            .into()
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

    pub(crate) fn workspace(&self, l: Look) -> Element<'_, Msg> {
        let current = self.model.workspace;
        let options = current == WorkspaceTab::Explorer;
        let tabs = iced::widget::responsive(move |size| {
            let titles = WorkspaceTab::ALL.map(WorkspaceTab::title);
            let room = size.width + kit::tabs::GAP;
            let labels = fitted_labels(l, &titles, room, kit::tabs::EXTRA);
            kit::tabs::pill_tabs(
                l,
                WorkspaceTab::ALL
                    .iter()
                    .zip(labels)
                    .map(|(t, label)| (label, *t == current, model::Msg::Workspace(*t).into())),
            )
        });
        let mut header = row![container(tabs).width(Length::Fill).clip(true)]
            .height(Length::Fill)
            .align_y(iced::alignment::Vertical::Center);
        if options {
            let ignored = self.model.explorer.show_ignored;
            header = header.push(kit::button::small_toggle(
                l,
                ignored_glyph(ignored),
                IGNORED_TIP.into(),
                ignored,
                model::Msg::ToggleIgnored.into(),
            ));
            let graph = model::Msg::History(model::HistoryMsg::Open { head: false });
            header = header.push(kit::button::small_tool(
                l,
                Ui::GitCommit,
                GRAPH_TIP.into(),
                Some(graph.into()),
            ));
        }
        if current == WorkspaceTab::Sessions {
            let new = Some(Msg::Start(start::Msg::New));
            header = header.push(kit::button::small_tool(l, Ui::Plus, NEW_TIP.into(), new));
        }
        let header = container(header)
            .width(Length::Fill)
            .height(l.header())
            .padding([0.0, HEADER_PAD]);
        let body = match current {
            WorkspaceTab::Sessions => self.sessions(l),
            WorkspaceTab::Explorer => match &self.follow {
                Some(f) => self.follow_files(l, f),
                None => self.explorer_view(l),
            },
            WorkspaceTab::Changes => match &self.follow {
                Some(f) => self.follow_changes(l, f),
                None => self.changes(l),
            },
        };
        column![
            header,
            container(body)
                .height(Length::Fill)
                .width(Length::Fill)
                .padding(BODY_PAD)
        ]
        .height(Length::Fill)
        .into()
    }

    fn sessions(&self, l: Look) -> Element<'_, Msg> {
        iced::widget::responsive(move |size| {
            let mut col = column![].spacing(SESSIONS_GAP);
            if let Some(card) = start::card_view(l, &self.start, size.width) {
                col = col.push(card.map(Msg::Start));
            }
            if let Some(n) = start::notice_view(l, &self.start) {
                col = col.push(n.map(Msg::Start));
            }
            col.push(self.session_search(l))
                .push(self.session_rows(l))
                .into()
        })
        .into()
    }

    fn session_search(&self, l: Look) -> Element<'_, Msg> {
        let input = kit::input::input(
            l,
            SESSION_SEARCH,
            Some(Ui::MagnifyingGlass),
            "Search sessions",
            &self.model.session_query,
            |q| model::Msg::SessionQuery(q).into(),
        );
        let on = !self.start.filter.is_empty();
        let funnel = kit::button::icon_menu_on(l, Ui::Funnel, on, |p| {
            Msg::Start(start::Msg::Chip(start::Chip::Filter, (p.x, p.y)))
        });
        row![container(input).width(Length::Fill), funnel]
            .spacing(kit::row::GAP)
            .align_y(iced::alignment::Vertical::Center)
            .into()
    }

    fn session_rows(&self, l: Look) -> Element<'_, Msg> {
        let m = &self.model;
        let hits = sessions::filter(&m.sessions, &m.session_query, &self.start.filter);
        let page = m.tabs.active() == Some(&Tab::Session);
        let shown = self.session_page.model.active.filter(|_| page);
        let remote = &self.start.loaded.remote;
        let empty = if m.sessions.is_empty() {
            Some("no sessions yet")
        } else if hits.is_empty() {
            Some("no match")
        } else {
            None
        };
        let picks = &self.start.remote;
        let face = self.session_page.model.face;
        let mut others = remote::shown(remote, &self.start.loaded.places);
        let who = self.window_identity();
        others
            .rows
            .retain(|(r, _)| start::is_mine(&self.start.loaded, who.as_deref(), &r.tenant));
        let on = |a: remote::Act| Msg::Start(start::Msg::Remote(a));
        if let Some(say) = empty {
            return column![faint(l, say)]
                .push(remote::view(l, &others, (picks, face), on))
                .into();
        }
        let n = hits.len();
        let tail = (!others.rows.is_empty()).then(|| (n, remote::height(l, &others, picks)));
        iced::widget::responsive(move |size| {
            let extra: Vec<(usize, f32)> = tail.into_iter().collect();
            self.session_list.view_sparse(
                n + extra.len(),
                &extra,
                |ix, _| {
                    if ix == n {
                        return remote::view(l, &others, (picks, face), on)
                            .unwrap_or_else(|| iced::widget::space().into());
                    }
                    let r = &m.sessions[hits[ix]];
                    let press = Msg::Start(start::Msg::Row(r.key));
                    let drop = match r.key {
                        start::RowKey::Stored(id) => Some(Msg::Start(start::Msg::Drop(id))),
                        start::RowKey::Tab(_) => None,
                    };
                    let on = matches!(r.key, start::RowKey::Tab(id) if Some(id) == shown);
                    sessions::row_view(l, r, size.width, on, press, drop)
                },
                |v| Msg::Scrolled(List::Sessions, v),
            )
        })
        .into()
    }

    pub(crate) fn primary(&mut self, act: model::Primary) -> Task<Msg> {
        let generation = self.model.latest();
        self.apply(model::Msg::Primary { generation, act })
    }

    pub(crate) fn group_view(
        &self,
        l: Look,
        group: u32,
        keys: bool,
        backdrop: &empty::Backdrop<'_>,
    ) -> Element<'_, Msg> {
        let m = &self.model;
        let focused = group == m.tabs.focus_group();
        let mut col = column![].spacing(theme::MAX_PAD).height(Length::Fill);
        if focused {
            for (ix, e) in m.errors.iter().enumerate() {
                col = col.push(error_card(l, Some(ix), e));
            }
        }
        let tab = m.tabs.layout().group(group).and_then(|g| g.active_tab());
        let body = match tab {
            Some(Tab::File(rel)) => self.file_pane(l, group, rel, keys && focused),
            Some(Tab::Diff(key)) if focused || m.selection.as_ref() == Some(key) => {
                self.diff_tab(l, key)
            }
            Some(Tab::Diff(_)) => faint(l, "press the tab to show this diff"),
            Some(Tab::Search) => self.search_tab(l),
            Some(Tab::History) => self.history_tab(l),
            Some(Tab::Session) => self.session_tab(l),
            Some(Tab::Preview(rel)) => self.preview_tab(l, group, rel),
            Some(Tab::Page(_)) | None if m.snapshot.is_none() => match backdrop.picture {
                Some(pix) => iced::widget::stack![pix.cover(BACKGROUND_ALPHA), faint(l, "")].into(),
                None => faint(l, ""),
            },
            Some(Tab::Page(_)) | None => self.empty_state(l, group, backdrop),
        };
        mouse_area(col.push(body))
            .on_press(model::Msg::Split(model::SplitAct::FocusGroup(group)).into())
            .into()
    }

    fn empty_state(&self, l: Look, group: u32, backdrop: &empty::Backdrop<'_>) -> Element<'_, Msg> {
        let rows = empty::rows();
        if let Some(pix) = backdrop.picture {
            let front = empty::view(l, rows, None);
            return iced::widget::stack![pix.cover(BACKGROUND_ALPHA), front].into();
        }
        let sessions: Vec<String> = self
            .start
            .loaded
            .stored
            .iter()
            .take(plexus::LABELS)
            .map(|s| empty::session_label(s.listed.id))
            .collect();
        let plexus = plexus::Plexus {
            look: l,
            seed: empty::seed(self.id, group),
            block: iced::Size::ZERO,
            labels: empty::labels(l, backdrop.projects, &sessions),
            live: backdrop.focused,
        };
        empty::view(l, rows, Some(plexus))
    }

    pub(crate) fn detail(&self, l: Look) -> Element<'_, Msg> {
        faint(
            l,
            if self.model.start_failed {
                "no repository"
            } else {
                "task, file and commit details arrive later"
            },
        )
    }

    fn diff_tab(&self, l: Look, key: &DiffKey) -> Element<'_, Msg> {
        let m = &self.model;
        if m.selection.as_ref() == Some(key) {
            return self.diff_pane(l);
        }
        let gone = match key {
            DiffKey::Path { section, path } => m
                .snapshot
                .as_ref()
                .is_some_and(|s| !model::in_snapshot(s, *section, path)),
            DiffKey::Commit(_)
            | DiffKey::CommitFile { .. }
            | DiffKey::Session(_)
            | DiffKey::Changes => false,
        };
        faint(
            l,
            if gone {
                "no longer changed in this snapshot"
            } else {
                "reading diff…"
            },
        )
    }

    fn pdf_pane<'a>(&'a self, l: Look, rel: &str, open: &'a model::PdfOpen) -> Element<'a, Msg> {
        let heights = open.heights();
        let seen = crate::widgets::virtual_list::sized_range(
            self.pdf_list.offset(),
            self.pdf_list.height(),
            &heights,
        );
        let zoom = |step: i8| Msg::from(model::Msg::PdfZoom(rel.to_owned(), step));
        let shown = seen.start.min(open.sizes.len().saturating_sub(1)) + 1;
        let muted = |t: String| l.text(t).size(l.meta()).color(color(theme::TEXT_MUTED));
        let out = (open.zoom > model::MIN_ZOOM).then(|| zoom(-1));
        let into = (open.zoom < model::MAX_ZOOM).then(|| zoom(1));
        let mut bar = row![
            muted(format!("Page {shown} of {}", open.sizes.len())),
            iced::widget::space::horizontal(),
            kit::button::icon_button_maybe(l, Ui::Minus, false, out),
            muted(zoom_label(open.zoom)),
            kit::button::icon_button_maybe(l, Ui::Plus, false, into),
            kit::button::text_button(l, kit::button::Kind::Ghost, FIT, Some(zoom(0))),
        ]
        .spacing(kit::row::GAP)
        .align_y(iced::alignment::Vertical::Center);
        if let Some(why) = &open.error {
            bar = bar.push(
                l.text(why.clone())
                    .size(l.meta())
                    .color(color(theme::ERROR)),
            );
        }
        let list = self.pdf_list.view_sized(
            &heights,
            |ix| pdf_page_row(l, open, ix),
            |p| Msg::Scrolled(List::Pdf, p),
        );
        column![bar, list]
            .spacing(kit::row::GAP)
            .padding(HEADER_PAD)
            .into()
    }

    fn binary_pane(
        &self,
        l: Look,
        rel: &str,
        b: mono_core::editor::load::Binary,
    ) -> Element<'_, Msg> {
        let Some(state) = self.model.editors.pdfs.get(rel) else {
            return faint(l, &model::binary_notice(rel, b));
        };
        match state {
            model::PdfDoc::Opening => faint(l, "reading the document…"),
            model::PdfDoc::Failed(why) => faint(l, &format!("{rel}: {why}")),
            model::PdfDoc::Open(open) => self.pdf_pane(l, rel, open),
        }
    }

    fn file_pane(&self, l: Look, group: u32, rel: &str, keys: bool) -> Element<'_, Msg> {
        let m = &self.model;
        let model = match m.editors.docs.get(rel) {
            Some(model::Doc::Open(d)) => d.as_ref(),
            Some(model::Doc::Failed(e)) => return error_card(l, None, e),
            Some(model::Doc::Binary(b)) => return self.binary_pane(l, rel, *b),
            Some(model::Doc::Loading { .. }) | None => return faint(l, "reading file…"),
        };
        let tail = if model.loading().is_some() {
            Some("read-only while loading".to_owned())
        } else {
            model
                .read_only()
                .then(|| "read-only: not valid in its encoding".to_owned())
        };
        let view = m.editors.view(group, rel);
        let path = rel.to_owned();
        let mut h = std::hash::DefaultHasher::new();
        std::hash::Hash::hash(&(group, rel), &mut h);
        let bar = m.editors.bars.get(&group);
        let matches: &[std::ops::Range<usize>] = match bar.and_then(|b| b.drawn(rel)) {
            Some(f) if bar.is_some_and(|b| b.kind != model::BarKind::GoTo) => {
                let text = model.doc().text();
                let lines = view.shown(model);
                let n = text.len_lines();
                let from = text.line_to_char(lines.start.min(n - 1));
                let to = text.line_to_char(lines.end.min(n - 1));
                let a = f.matches.partition_point(|r| r.end < from);
                let b = f.matches.partition_point(|r| r.start <= to);
                &f.matches[a..b.max(a)]
            }
            _ => &[],
        };
        let editor = Editor::new(
            editor_id(group),
            model,
            (view.top, view.left),
            l,
            std::hash::Hasher::finish(&h),
            move |input| {
                model::Msg::Edit {
                    group,
                    rel: path.clone(),
                    input,
                }
                .into()
            },
        )
        .matches(matches)
        .wrap(view.wrap, view.sub)
        .blame(m.inline_blame_of(group, rel, self.offset))
        .lint(m.lint_marks_shown(rel))
        .scrollbar(!l.minimap)
        .active(keys);
        let icon = self.file_icon(rel);
        let symbols = model.symbols().map_or_else(Vec::new, |s| {
            s.path.iter().map(model::symbol_label).collect()
        });
        let stale = model
            .symbols()
            .is_some_and(|s| s.version != model.version());
        let parts = chrome::parts(chrome::crumbs(&self.name, rel), symbols, stale);
        let owner = Some((group, rel.to_owned()));
        let mut col = column![chrome::breadcrumb(l, parts, icon, tail, owner)]
            .spacing(4)
            .height(Length::Fill);
        if let Some(b) = chrome::external_bar(l, rel, model.external()) {
            col = col.push(b);
        }
        if let Some(b) = bar {
            col = col.push(chrome::bar(l, group, rel, b, model));
        }
        let editor = Element::from(editor);
        let body = if model::is_markdown(rel) {
            preview_view::float(editor, preview_view::toggle(l, rel, group, false))
        } else {
            editor
        };
        if !l.minimap {
            return col.push(body).into();
        }
        let lint = m.lint_marks_shown(rel);
        let lint_key = m.problems_generation() * 2 + u64::from(lint.is_empty());
        let map = minimap_of(l, (group, rel), model, view, (lint, lint_key));
        col.push(row![body, map]).into()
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

fn minimap_of<'a>(
    l: Look,
    (group, rel): (u32, &str),
    doc: &'a mono_core::editor::EditorModel,
    view: model::EditorView,
    (lint, lint_key): (&'a [model::LineMark], u64),
) -> Element<'a, Msg> {
    use crate::widgets::minimap::{self, Feed, Minimap};
    let (rows, version) = doc
        .minimap()
        .map_or((&[][..], 0), |mm| (mm.rows.as_slice(), mm.version));
    let (hv, hg) = doc.hunks_key();
    let feed = Feed {
        rows,
        version,
        hunks: doc.hunks(),
        committed: doc.committed_hunks(),
        lint,
        marks: (hv, hg, lint_key),
        committed_key: doc.committed_key(),
    };
    let path = rel.to_owned();
    let total = doc.doc().text().len_lines();
    let visible = view.shown(doc).len();
    let on_scroll = move |top| -> Msg {
        let input = if view.wrap {
            model::Input::ScrollRows { top, sub: 0 }
        } else {
            model::Input::Scroll {
                top,
                left: view.left,
            }
        };
        model::Msg::Edit {
            group,
            rel: path.clone(),
            input: model::EditorInput {
                input,
                rows: view.rows,
                cols: view.cols,
            },
        }
        .into()
    };
    let map = Minimap::new(l, feed, (total, view.top, visible), on_scroll);
    let hairline = crate::kit::line::vline(l);
    let canvas = iced::widget::canvas(map)
        .width(minimap::WIDTH)
        .height(Length::Fill);
    row![hairline, container(canvas).id(minimap::id())].into()
}

pub(crate) fn editor_id(group: u32) -> iced::widget::Id {
    iced::widget::Id::from(format!("editor-{group}"))
}

const BACKGROUND_ALPHA: f32 = 0.16;

fn faint<'a>(l: Look, s: &str) -> Element<'a, Msg> {
    l.text(s.to_owned()).color(color(theme::TEXT_FAINT)).into()
}

fn zoom_label(zoom: f32) -> String {
    format!("{}%", (zoom * 100.0).round())
}

const FIT: &str = "Fit";

fn pdf_page_row<'a>(l: Look, open: &model::PdfOpen, ix: usize) -> Element<'a, Msg> {
    let h = (open.heights().get(ix).copied().unwrap_or(0.0) - model::PAGE_GAP).max(1.0);
    let w = open
        .sizes
        .get(ix)
        .map_or(1.0, |s| s.w * open.scale(ix))
        .max(1.0);
    let page: Element<'a, Msg> = match open.drawn.get(&ix) {
        Some(drawn) => iced::widget::image(drawn.handle.clone())
            .content_fit(iced::ContentFit::Contain)
            .width(Length::Fixed(w))
            .height(Length::Fixed(h))
            .into(),
        None => container(iced::widget::space::vertical())
            .width(Length::Fixed(w))
            .height(Length::Fixed(h))
            .style(move |_| iced::widget::container::background(color(l.surface())))
            .into(),
    };
    container(page)
        .center_x(Length::Fill)
        .padding(iced::Padding::ZERO.bottom(model::PAGE_GAP))
        .into()
}

const HEADER_PAD: f32 = 8.0;
const NEW_TIP: &str = "New session";
const IGNORED_TIP: &str = "Show Ignored Files";

fn ignored_glyph(shown: bool) -> Ui {
    if shown { Ui::Eye } else { Ui::EyeSlash }
}
const GRAPH_TIP: &str = "Commit Graph";
const BODY_PAD: f32 = 4.0;
fn fitted_labels(l: Look, labels: &[&str], room: f32, extra: f32) -> Vec<String> {
    crate::layout::fit_row(labels, room, extra, &|t| chrome::ui_width(t, l.ui))
}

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
    use std::fmt::Write as _;

    mod frames;

    use super::diff::Mode;
    use super::model::fixtures::{at, branch_doc, loaded, log_doc, unstaged_key};
    use super::model::{Section, TreeId};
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

    fn click(el: Element<'_, Msg>, label: &str) -> Vec<model::Msg> {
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
    fn effects_that_need_a_session_do_nothing_without_one() {
        let (mut v, _rt) = view_with(loaded());
        assert!(v.session.is_none());
        for e in [
            Effect::Copy(String::new()),
            Effect::Copy("src/a.rs".into()),
            Effect::Why("src/a.rs".into()),
            Effect::OpenPath("src/a.rs".into()),
        ] {
            let name = format!("{e:?}");
            assert_eq!(v.effect(e).units(), 0, "{name} queued work");
        }
    }

    #[test]
    fn copying_text_and_focusing_the_diff_find_field_queue_a_widget_action() {
        let (mut v, _rt) = view_with(loaded());
        let copy = v.effect(Effect::CopyText("acme-oid".into()));
        assert!(copy.units() > 0, "a clipboard write was queued");
        let focus = v.effect(Effect::Focus(model::Focus::DiffFind));
        assert!(focus.units() > 0, "the find field is focused");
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
    fn a_diff_tab_waits_names_a_vanished_change_and_a_background_one_asks_for_a_press() {
        let (v, _rt) = view_with(loaded());
        let waiting = DiffKey::Commit("0123456789abcdef".into());
        let mut ui = simulator(v.diff_tab(Look::DEFAULT, &waiting));
        assert!(ui.find("reading diff…").is_ok());
        let gone = DiffKey::Path {
            section: Section::Unstaged,
            path: "src/gone.rs".into(),
        };
        let mut ui = simulator(v.diff_tab(Look::DEFAULT, &gone));
        assert!(ui.find("no longer changed in this snapshot").is_ok());
        let (mut v, _rt) = view_with(loaded());
        v.model.tabs.open(Tab::Diff(waiting));
        v.model.tabs.act(crate::tabs::SplitAct::Split(
            mono_core::layout::splits::Axis::Row,
        ));
        let right = v.model.tabs.focus_group();
        v.model.tabs.act(crate::tabs::SplitAct::Focus(
            mono_core::layout::splits::Dir::Left,
        ));
        assert_ne!(v.model.tabs.focus_group(), right);
        let behind = right;
        let backdrop = empty::Backdrop::PLAIN;
        let mut ui = simulator(v.group_view(Look::DEFAULT, behind, false, &backdrop));
        assert!(ui.find("press the tab to show this diff").is_ok());
    }

    #[test]
    fn a_file_that_failed_to_open_shows_its_card_in_the_tab() {
        let (mut v, _rt) = view_with(loaded());
        v.model.tabs.open(Tab::File("a.rs".into()));
        v.model.editors.docs.insert(
            "a.rs".into(),
            model::Doc::Failed(ErrorCard::plain("Cannot open a.rs", "acme: no access")),
        );
        let mut ui = simulator(main(&v));
        assert!(ui.find("Cannot open a.rs").is_ok());
        assert!(ui.find("acme: no access").is_ok());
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
    fn a_diff_search_and_an_explorer_layout_lost_with_the_pool_end_in_the_died_card() {
        let (mut v, rt) = view_with(loaded());
        let mut m = loaded();
        m.workspace = model::WorkspaceTab::Explorer;
        let listed = m.update(model::Msg::Listed(
            1,
            0,
            String::new(),
            Ok(Some(Arc::new(Vec::new()))),
        ));
        let layout = listed
            .into_iter()
            .find(|e| matches!(e, Effect::LayoutExplorer(_)))
            .expect("a listing asks for its layout");
        let doc = Arc::new(diff::build(
            DiffKey::Commit("0123456789abcdef".into()),
            None,
            Vec::new(),
            diff::HunkOp::None,
            diff::LONG_LINE,
        ));
        let search = Effect::DiffFind {
            doc,
            query: "x".into(),
            seq: 1,
        };
        rt.shutdown_background();
        for e in [layout, search] {
            let name = format!("{e:?}");
            let seen = super::tests::pump(&mut v, |v| v.effect(e));
            let died = |m: &Msg| matches!(m, Msg::Model(model::Msg::OpDone(Err(c))) if *c == ErrorCard::died());
            assert!(seen.iter().any(died), "{name}: {seen:?}");
        }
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
        );
        pump(&mut v, |v| v.boot());
        (v, rt)
    }

    #[test]
    fn the_pool_runs_file_detail_filter_message_and_diff_effects_to_their_messages() {
        let dir = crate::testing::temp_repo();
        let pdf = include_bytes!("../../../../../tests/fixtures/pdf/shapes.pdf");
        crate::testing::put(dir.path().join("repo/report.pdf"), pdf);
        let (v, _rt) = real_view(dir.path());
        let mut v = v.with_search_path("/nonexistent-mono-path".into());
        let log = v.model.log.get().unwrap().clone();
        let head = log.commits[0].id.clone();
        let doc = Arc::new(diff::build(
            DiffKey::Commit(head.clone()),
            None,
            Vec::new(),
            diff::HunkOp::None,
            diff::LONG_LINE,
        ));
        let effects = vec![
            Effect::Fs(model::explorer_ops::FsOp::NewFile {
                dir: String::new(),
                name: "made.txt".into(),
            }),
            Effect::OpenPath(String::new()),
            Effect::LoadDetail(head.clone()),
            Effect::FilterLog(Box::new(model::FilterJob {
                log,
                generation: 1,
                query: "x".into(),
                case: false,
                seq: 1,
            })),
            Effect::CommitMessage(head),
            Effect::Expand {
                doc: doc.clone(),
                file: 0,
                hunk: 0,
                side: diff::Side::Top,
            },
            Effect::DiffFind {
                doc,
                query: "x".into(),
                seq: 1,
            },
            Effect::OpenPdf("report.pdf".into()),
            Effect::DrawPdf {
                rel: "report.pdf".into(),
                page: 0,
                scale: 0.2,
            },
            Effect::KeepPdfs(std::collections::HashSet::new()),
        ];
        for e in effects {
            let name = format!("{e:?}");
            let seen = pump(&mut v, |v| v.effect(e));
            assert!(!seen.is_empty(), "{name} answered nothing");
        }
        assert!(dir.path().join("repo/made.txt").is_file());
    }

    #[test]
    fn opening_a_path_inside_the_project_reports_the_opener_that_was_not_found() {
        let dir = crate::testing::temp_repo();
        let (v, _rt) = real_view(dir.path());
        let mut v = v.with_search_path("/nonexistent-mono-path".into());
        let seen = pump(&mut v, |v| v.effect(Effect::OpenPath("src/lib.rs".into())));
        assert!(
            seen.iter()
                .any(|m| matches!(m, Msg::Model(model::Msg::UrlOpened(Err(_))))),
            "{seen:?}"
        );
    }

    #[test]
    fn a_pool_that_is_gone_ends_every_job_with_its_own_words() {
        let dir = crate::testing::temp_repo();
        let (mut v, rt) = real_view(dir.path());
        rt.shutdown_background();
        let blame = model::BlameJob {
            rel: "a.txt".into(),
            seq: 1,
            known: None,
        };
        let search = model::SearchJob {
            seq: 1,
            generation: 1,
            files: Arc::new(Vec::new()),
            fields: model::Fields::default(),
            cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        };
        let effects = vec![
            Effect::ListFiles(1),
            Effect::Search(Box::new(search)),
            Effect::Blame(blame),
            Effect::OpenPdf("report.pdf".into()),
            Effect::DrawPdf {
                rel: "report.pdf".into(),
                page: 0,
                scale: 0.2,
            },
        ];
        let mut said = String::new();
        for e in effects {
            let seen = pump(&mut v, |v| v.effect(e));
            let _ = write!(said, "{seen:?}");
        }
        for words in [
            "the file list job stopped",
            "the search job stopped",
            "lost",
            "the job was lost",
        ] {
            assert!(said.contains(words), "{words} in {said}");
        }
        let gone = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let dead = gone.handle().clone();
        drop(gone);
        let mut fresh = RepoView::new(
            RepoId::new(),
            "r".into(),
            dir.path().join("repo"),
            None,
            Pool::new(dead),
            Bus::new(),
        );
        let seen = pump(&mut fresh, |v| v.boot());
        assert!(
            seen.iter().any(|m| matches!(m, Msg::Started(Err(_)))),
            "{seen:?}"
        );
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

    #[test]
    fn a_real_repository_runs_every_effect() {
        let dir = crate::testing::temp_repo();
        let (mut v, _rt) = real_view(dir.path());
        let m = &v.model;
        assert!(m.latest() >= 1 && !m.start_failed, "{:?}", m.errors);
        assert!(m.tree.get().is_some() && m.log.get().is_some() && m.branches.get().is_some());
        assert!(m.dirty_lines().is_some(), "numstat ran");
        assert!(m.explorer.doc.get().is_some(), "root listed and laid out");
        let g = m.latest();
        let seen = pump(&mut v, |v| {
            v.effect(Effect::IgnoreRules(
                g,
                String::new(),
                vec![("new.txt".into(), false)],
            ))
        });
        assert!(
            seen.iter()
                .any(|m| matches!(m, Msg::Model(model::Msg::IgnoreRules(..))))
        );
        let m = &v.model;
        let log = m.log.get().unwrap().clone();
        let tag = log::ChipKind::Tag;
        assert!(log.refs.iter().flatten().any(|c| c.kind == tag));
        let key = DiffKey::Path {
            section: Section::Unstaged,
            path: "a.txt".into(),
        };
        let seen = pump(&mut v, |v| v.apply(model::Msg::Select(key.clone())));
        let _ = seen;
        assert!(v.model.diff_shown() && v.model.diff.get().is_some());
        let toggle = model::Msg::Toggle(TreeId::Section(model::Group::Changes));
        pump(&mut v, |v| v.apply(toggle));
        let seen = pump(&mut v, |v| v.apply(model::Msg::PolicyChanged));
        assert!(
            seen.iter()
                .any(|m| matches!(m, Msg::Model(model::Msg::PolicyRead(_))))
        );
        pump(&mut v, |v| v.apply(model::Msg::ExpandDir("src".into())));
        assert!(v.model.explorer.listings.contains_key("src"));
        pump(&mut v, |v| {
            v.apply(model::Msg::OpenFile("README.md".into()))
        });
        assert!(
            v.model.editors.model("README.md").is_some(),
            "opened in the editor"
        );
        pump(&mut v, |v| v.perform(RepoAction::CopyPath));
        pump(&mut v, |v| {
            v.apply(model::Msg::FocusTab(Tab::Diff(key.clone())))
        });
        pump(&mut v, |v| v.perform(RepoAction::ToggleDiffMode));
        let seen = pump(&mut v, |v| v.apply(model::Msg::Hunk(0, 0, 0)));
        assert!(
            seen.iter()
                .any(|m| matches!(m, Msg::Model(model::Msg::OpDone(Ok(()))))),
            "{seen:?}"
        );
        let seen = pump(&mut v, |v| v.perform(RepoAction::Stage));
        assert!(
            seen.iter()
                .all(|m| !matches!(m, Msg::Model(model::Msg::OpDone(Err(_))))),
            "{seen:?}"
        );
        assert!(
            seen.iter()
                .any(|m| matches!(m, Msg::Model(model::Msg::PanelEnd(_)))),
            "{seen:?}"
        );
        let (repo, generation) = {
            let s = v.session.as_ref().unwrap();
            (s.handle.id(), s.handle.latest().generation)
        };
        pump(&mut v, |v| {
            v.on_bus(&Event::RepoChanged { repo, generation })
        });
        let latest = v.model.latest();
        let seen = pump(&mut v, |v| v.primary(model::Primary::Fetch));
        assert!(
            seen.iter()
                .any(|m| matches!(m, Msg::Model(model::Msg::PanelEnd(_))))
        );
        assert!(v.model.latest() >= latest);
        assert!(v.model.errors.is_empty(), "{:?}", v.model.errors);
    }

    #[test]
    fn find_and_a_disk_check_run_in_the_pool_of_a_real_repository() {
        let dir = crate::testing::temp_repo();
        let (mut v, _rt) = real_view(dir.path());
        pump(&mut v, |v| v.apply(model::Msg::OpenAt("a.txt".into(), 1)));
        let bar = |act| model::Msg::Bar { group: 0, act };
        pump(&mut v, |v| {
            v.apply(bar(model::BarAct::Open(model::BarKind::Find)))
        });
        let seen = pump(&mut v, |v| v.apply(bar(model::BarAct::Query("e".into()))));
        assert!(
            seen.iter()
                .any(|m| matches!(m, Msg::Model(model::Msg::Found { .. }))),
            "{seen:?}"
        );
        let found = v.model.editors.bars[&0].drawn("a.txt").unwrap();
        assert_eq!(found.matches.len(), 3, "one, three, the e of three");
        pump(&mut v, |v| v.apply(bar(model::BarAct::Close)));
        crate::testing::put(dir.path().join("repo/a.txt"), "changed\n");
        let snap = v.session.as_ref().unwrap().handle.latest();
        let mut next = (*snap).clone();
        next.generation = v.model.latest() + 1;
        let seen = pump(&mut v, |v| v.apply(model::Msg::Changed(Arc::new(next))));
        assert!(
            seen.iter()
                .any(|m| matches!(m, Msg::Model(model::Msg::Checked(..)))),
            "{seen:?}"
        );
        let doc = v.model.editors.model("a.txt").unwrap();
        assert_eq!(doc.doc().text().to_string(), "changed\n");
        assert_eq!(v.file_icon("a.txt"), crate::icons::Icon::File);
        assert_eq!(v.name(), "repo");
    }

    #[test]
    fn a_real_file_is_edited_saved_marked_against_head_and_its_layout_restored() {
        let dir = crate::testing::temp_repo();
        let (mut v, _rt) = real_view(dir.path());
        let seen = pump(&mut v, |v| v.apply(model::Msg::OpenAt("a.txt".into(), 2)));
        assert!(
            seen.iter()
                .any(|m| matches!(m, Msg::Model(model::Msg::Base(..))))
        );
        let doc = v.model.editors.model("a.txt").expect("opened");
        assert_eq!(doc.doc().line_col(doc.doc().selection().head), (1, 0));
        assert!(!doc.hunks().is_empty(), "the change bars arrived");
        let edit = |input| model::Msg::Edit {
            group: 0,
            rel: "a.txt".into(),
            input: model::EditorInput {
                input,
                rows: 20,
                cols: 80,
            },
        };
        pump(&mut v, |v| {
            v.apply(edit(model::Input::Command(
                mono_core::editor::Command::Type("Z".into()),
            )))
        });
        let seen = pump(&mut v, |v| v.apply(edit(model::Input::Save)));
        assert!(
            seen.iter()
                .any(|m| matches!(m, Msg::Model(model::Msg::Saved(..)))),
            "{seen:?}"
        );
        assert_eq!(
            crate::testing::read(dir.path().join("repo/a.txt")).as_deref(),
            Some("one\nZ2\nthree\nfour\n")
        );
        assert!(!v.model.editors.model("a.txt").unwrap().is_dirty());
        let seen = pump(&mut v, |v| {
            v.split(model::SplitAct::Split(mono_core::layout::splits::Axis::Row))
        });
        assert!(
            seen.iter().any(|m| matches!(m, Msg::LayoutSaved(Ok(())))),
            "{seen:?}"
        );
        let id = v.id();
        let mut again = RepoView::new(
            id,
            "repo".into(),
            dir.path().join("repo"),
            Some(dir.path().join("m.db")),
            v.pool.clone(),
            Bus::new(),
        );
        pump(&mut again, |v| v.boot());
        assert_eq!(again.model.tabs.layout().groups().len(), 2);
        assert!(
            again.model.editors.model("a.txt").is_some(),
            "its file is opened"
        );
        let _ = v.update(Msg::LayoutSaved(Err("disk full".into())));
    }

    #[test]
    fn jobs_that_never_report_back_become_cards() {
        let dir = crate::testing::temp_repo();
        let (mut v, rt) = real_view(dir.path());
        rt.shutdown_background();
        let key = DiffKey::Path {
            section: Section::Unstaged,
            path: "a.txt".into(),
        };
        let mut seen = Vec::new();
        for msg in [
            model::Msg::Select(key),
            model::Msg::Toggle(TreeId::Section(model::Group::Changes)),
            model::Msg::PolicyChanged,
            model::Msg::OpenFile("README.md".into()),
            model::Msg::Action {
                action: RepoAction::CopyPath,
                top: 0,
            },
        ] {
            let t = v.apply(msg);
            seen.extend(crate::testing::drain(t));
        }
        let snap = v.model.snapshot.clone().unwrap();
        for e in [
            Effect::LoadTree(
                snap.clone(),
                std::collections::HashSet::new(),
                model::Layout::Tree,
            ),
            Effect::LoadLog(1, mono_git::read::RefScope::Standard),
            Effect::LoadBranches(snap.clone(), 1),
            Effect::Op(
                snap.clone(),
                v.model.policy(),
                mono_git::ops::OpRequest::Fetch,
            ),
            Effect::PanelOp(snap, v.model.policy(), mono_git::ops::OpRequest::Fetch),
            Effect::ListDir(1, 1, String::new()),
            Effect::Numstat(1),
        ] {
            let t = v.effect(e);
            seen.extend(crate::testing::drain(t));
        }
        let mut doc = crate::testing::editor_model("a.rs", "fn a() {}\n");
        doc.command(mono_core::editor::Command::Type("x".into()));
        let parse = doc.parse_job(0..10).unwrap();
        doc.set_base(1, Some(String::new()));
        let hunks = doc.hunk_job().unwrap();
        let save = doc
            .save_job(mono_core::settings::TrailingNewline::Keep)
            .unwrap();
        for e in [
            Effect::Save("a.rs".into(), save.unwrap()),
            Effect::Parse("a.rs".into(), parse),
            Effect::Hunks("a.rs".into(), hunks),
            Effect::SaveLayout(Box::default()),
        ] {
            seen.extend(crate::testing::drain(v.effect(e)));
        }
        assert!(
            seen.iter()
                .any(|m| matches!(m, Msg::Model(model::Msg::Saved(..)))),
            "{seen:?}"
        );
        assert!(seen.len() >= 10, "{seen:?}");
        for m in seen {
            let _ = v.update(m);
        }
        assert!(!v.model.errors.is_empty());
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

    fn sized(ui: f32) -> Look {
        Look {
            ui,
            mono: ui + 1.0,
            ..Look::DEFAULT
        }
    }

    #[test]
    fn the_tab_row_fits_the_pane_at_its_minimum_with_either_font() {
        let tabs = WorkspaceTab::ALL.map(WorkspaceTab::title);
        let tab_room =
            |l: Look| crate::layout::WORKSPACE_MIN - 2.0 * HEADER_PAD - l.chip() + kit::tabs::GAP;
        let extra = kit::tabs::EXTRA;
        for ui in [13.0, 16.0] {
            let l = sized(ui);
            let room = tab_room(l);
            let used =
                |t: &[String]| -> f32 { t.iter().map(|s| chrome::ui_width(s, ui) + extra).sum() };
            let whole: Vec<String> = tabs.iter().map(|s| (*s).to_owned()).collect();
            let fit = fitted_labels(l, &tabs, room, extra);
            assert!(used(&fit) <= room, "{ui} px {tabs:?}: {fit:?}");
            assert_eq!(fit.len(), tabs.len(), "no label is dropped");
            if used(&whole) > room {
                assert!(fit.last().unwrap().ends_with('…'), "{ui} px: {fit:?}");
                assert_eq!(fit[0], tabs[0], "the first label stays whole");
            }
        }
        let whole: f32 = tabs
            .iter()
            .map(|t| chrome::ui_width(t, 16.0) + kit::tabs::EXTRA)
            .sum();
        let room = tab_room(sized(16.0));
        assert!(whole > room, "the case this guards: {whole} > {room}");
    }

    #[test]
    fn the_workspace_tabs_are_drawn_cut_not_wrapped_in_a_minimum_pane() {
        let (mut v, _rt) = view_with(loaded());
        v.model.workspace = WorkspaceTab::Explorer;
        let size = iced::Size::new(crate::layout::WORKSPACE_MIN, 600.0);
        let l = sized(16.0);
        let mut ui =
            iced_test::Simulator::with_size(crate::testing::settings(), size, v.workspace(l));
        assert!(ui.find("Sessions").is_ok(), "the first tab stays whole");
        assert!(ui.find("Changes").is_err(), "the last is cut");
        drop(ui);
        let wide = iced::Size::new(900.0, 600.0);
        let mut ui =
            iced_test::Simulator::with_size(crate::testing::settings(), wide, v.workspace(l));
        for t in ["Sessions", "Explorer", "Changes"] {
            assert!(ui.find(t).is_ok(), "{t}");
        }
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

    fn open_doc(v: &mut RepoView, rel: &str, text: &str) {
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
    fn the_sparkle_asks_for_a_message_and_without_a_session_says_why_in_the_card() {
        let (mut v, _rt) = view_with(loaded());
        let spark = crate::testing::ph(crate::icons::ui::Ui::Sparkle);
        let msgs = click(v.changes(Look::DEFAULT), &spark);
        assert!(
            matches!(
                msgs.as_slice(),
                [model::Msg::Generate(model::Generate::Commit)]
            ),
            "{msgs:?}"
        );
        let t = v.update(Msg::Model(model::Msg::Generate(model::Generate::Commit)));
        for m in crate::testing::drain(t) {
            let _ = v.update(m);
        }
        assert_eq!(
            v.model.generate_note(model::Generate::Commit),
            Some(NO_SESSION)
        );
        assert_eq!(v.model.generating(), None);
        assert!(simulator(v.changes(Look::DEFAULT)).find(NO_SESSION).is_ok());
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
    fn other_devices_follow_the_own_rows_and_scroll_with_them() {
        use mono_core::store::shares::RemoteSession;
        let (mut v, _rt) = view_with(loaded());
        let one = |s: &str, state: &str| RemoteSession {
            tenant: "personal:dev".into(),
            session: s.into(),
            origin: Some("dev · desktop-19c2".into()),
            state: state.into(),
            at: "2026-11-14T14:02:00Z".into(),
        };
        let remote = vec![one("9b2d0c11", "ended"), one("4f7e3a90", "live")];
        let personal = mono_agents::harness::profiles::Profile {
            name: "Personal".into(),
            config_dir: "/home/u/.claude-personal".into(),
            git: None,
        };
        v.session_page.choose(crate::views::session::Launch {
            profile: Some(personal.clone()),
            profiles: vec![personal],
            ..crate::views::session::Launch::default()
        });
        let _ = v.set_window_profile(Some("Personal".into()));
        v.start.loaded = std::sync::Arc::new(start::Loaded {
            remote: remote.clone(),
            tenants: vec![("personal:dev".into(), "/home/u/.claude-personal".into())],
            ..(*v.start.loaded).clone()
        });
        let l = Look::DEFAULT;
        assert!(
            simulator(v.sessions(l)).find(remote::HEAD).is_ok(),
            "no own rows"
        );
        v.model.sessions = sessions::tests::fake();
        {
            let mut ui = simulator(v.sessions(l));
            let last = ui.find("Fix the login").unwrap().bounds();
            let head = ui.find(remote::HEAD).unwrap().bounds();
            let gap = head.y - last.y;
            assert!(
                gap > 0.0 && gap < kit::row::row3(l) + remote::head_h(l),
                "{gap}"
            );
            assert!(ui.find("session 4f7e3a90").is_ok());
        }
        let many: Vec<_> = (0..40)
            .map(|i| sessions::SessionRow {
                title: format!("old session {i}"),
                ..sessions::tests::fake()[0].clone()
            })
            .collect();
        v.model.sessions = many;
        let size = iced::Size::new(400.0, 600.0);
        let mut ui =
            iced_test::Simulator::with_size(crate::testing::settings(), size, v.sessions(l));
        let head = ui.find(remote::HEAD).map(|h| h.bounds().y).ok();
        assert!(
            head.is_none_or(|y| y >= size.height),
            "below the own rows, out of view until scrolled: {head:?}"
        );
        let picks = remote::Picks::default();
        let others = remote::shown(&remote, &remote::Placed::Unread);
        let face = v.session_page.model.face;
        let el = container(remote::view(l, &others, (&picks, face), |a| a).unwrap()).id("remote");
        let mut ui = simulator(el);
        let b = ui.find(iced::widget::Id::new("remote")).unwrap().bounds();
        assert!(
            (b.height - remote::height(l, &others, &picks)).abs() < 0.5,
            "{b:?}"
        );
    }

    #[test]
    fn sessions_tab_lists_newest_first_and_searches() {
        let (mut v, _rt) = view_with(loaded());
        assert!(
            simulator(v.sessions(Look::DEFAULT))
                .find("no sessions yet")
                .is_ok()
        );
        v.model.sessions = sessions::tests::fake();
        let l = Look::DEFAULT;
        let mut ui = simulator(v.sessions(l));
        let order = ["Write the README", "Review graph", "Fix the login"];
        let ys: Vec<f32> = order
            .iter()
            .map(|t| ui.find(*t).unwrap_or_else(|_| panic!("{t}")).bounds().y)
            .collect();
        for w in ys.windows(2) {
            assert!((w[1] - w[0] - kit::row::row3(l)).abs() < 0.5, "{ys:?}");
        }
        let feet = ["acme", "acme/feat/graph", "acme/ENG-1-login"];
        for (foot, y) in feet.iter().zip(&ys) {
            let m = ui.find(*foot).unwrap_or_else(|_| panic!("{foot}")).bounds();
            assert!(m.y > *y && m.y < y + kit::row::row3(l), "{foot} under");
        }
        let search = ui
            .find(iced::widget::Id::new(SESSION_SEARCH))
            .unwrap()
            .bounds();
        assert!((search.height - l.ctrl()).abs() < 0.5, "{search:?}");
        assert!(search.y + search.height <= ys[0], "{search:?}");
        assert!(ui.find("Start agent").is_err() && ui.find("Start").is_err());
        assert!(ui.find("Working…").is_err());
        ui.click("Search sessions").unwrap();
        ui.typewrite("graph");
        let msgs: Vec<_> = ui.into_messages().collect();
        assert!(
            msgs.iter()
                .any(|m| matches!(m, Msg::Model(model::Msg::SessionQuery(q)) if q == "g")),
            "{msgs:?}"
        );
        let _ = v.update(model::Msg::SessionQuery("graph".into()).into());
        {
            let mut ui = simulator(v.sessions(Look::DEFAULT));
            assert!(ui.find("Review graph").is_ok());
            assert!(ui.find("Fix the login").is_err());
        }
        let _ = v.update(model::Msg::SessionQuery("zzz".into()).into());
        assert!(
            simulator(v.sessions(Look::DEFAULT))
                .find("no match")
                .is_ok()
        );
    }

    #[test]
    fn the_plus_opens_the_card_whose_start_starts_and_esc_closes_it() {
        let (mut v, _rt) = view_with(loaded());
        v.model.workspace = WorkspaceTab::Sessions;
        let l = Look::DEFAULT;
        let plus = crate::testing::ph(Ui::Plus);
        let mut ui = simulator(v.workspace(l));
        assert!(ui.find(crate::testing::ph(Ui::Funnel).as_str()).is_ok());
        ui.click(plus.as_str()).unwrap();
        let msgs: Vec<Msg> = ui.into_messages().collect();
        assert!(
            matches!(msgs.as_slice(), [Msg::Start(start::Msg::New)]),
            "{msgs:?}"
        );
        for m in msgs {
            let _ = v.update(m);
        }
        assert!(v.start.card.is_some(), "the + opens the card");
        let mut ui = simulator(v.sessions(l));
        for chip in ["model —", "Own worktree"] {
            assert!(ui.find(chip).is_ok(), "{chip} in the card");
        }
        ui.click("Start").unwrap();
        let msgs: Vec<Msg> = ui.into_messages().collect();
        assert!(
            matches!(msgs.as_slice(), [Msg::Start(start::Msg::Press)]),
            "the same start message: {msgs:?}"
        );
        let _ = v.apply(model::Msg::Escape);
        assert!(v.start.card.is_none(), "Esc cancels");
        assert!(!v.start_escape(), "nothing left to close");
        v.model.workspace = WorkspaceTab::Explorer;
        let mut ui = simulator(v.workspace(l));
        assert!(ui.find(plus.as_str()).is_err(), "Sessions only");
    }

    #[test]
    fn clicking_a_group_folds_it() {
        let (v, _rt) = view_with(loaded());
        let msgs = click(v.changes(Look::DEFAULT), "CHANGES");
        assert!(
            matches!(
                msgs.as_slice(),
                [model::Msg::Toggle(TreeId::Section(model::Group::Changes))]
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
    fn a_file_that_would_not_survive_a_save_says_it_is_read_only() {
        let (mut v, _rt) = view_with(loaded());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("f");
        crate::testing::put(&path, b"\xEF\xBB\xBFa\xFF");
        let lossy = mono_core::editor::EditorModel::load(&path, "a.txt").unwrap();
        v.model.tabs.open(Tab::File("a.txt".into()));
        let doc = model::Doc::Open(Box::new(lossy));
        v.model.editors.docs.insert("a.txt".into(), doc);
        let mut ui = simulator(main(&v));
        assert!(ui.find("read-only: not valid in its encoding").is_ok());
    }

    #[test]
    fn a_file_pane_draws_its_chrome_and_its_editor_sends_input() {
        let (mut v, _rt) = view_with(loaded());
        open_doc(&mut v, "a.txt", "bus x bus\n");
        let _ = v.apply(model::Msg::Bar {
            group: 0,
            act: model::BarAct::Open(model::BarKind::Find),
        });
        let fx = v.model.update(model::Msg::Bar {
            group: 0,
            act: model::BarAct::Query("bus".into()),
        });
        for e in fx {
            if let Effect::Find(group, rel, job) = e {
                let found = Arc::new(job.run());
                v.model.update(model::Msg::Found { group, rel, found });
            }
        }
        let mut ui = iced_test::Simulator::with_size(
            crate::testing::settings(),
            iced::Size::new(900.0, 400.0),
            main(&v),
        );
        assert!(ui.snapshot(&iced::Theme::Dark).is_ok());
        assert!(ui.find("2 matches").is_ok() && ui.find("a.txt").is_ok());
        ui.point_at(iced::Point::new(200.0, 200.0));
        ui.simulate([
            iced::Event::Mouse(iced::mouse::Event::ButtonPressed(iced::mouse::Button::Left)),
            iced::Event::Mouse(iced::mouse::Event::ButtonReleased(
                iced::mouse::Button::Left,
            )),
        ]);
        ui.typewrite("z");
        let edits = ui
            .into_messages()
            .filter(|m| matches!(m, Msg::Model(model::Msg::Edit { .. })))
            .count();
        assert!(edits >= 2, "{edits}");
        let _ = v.apply(model::Msg::Edit {
            group: 0,
            rel: "a.txt".into(),
            input: model::EditorInput {
                input: model::Input::Command(mono_core::editor::Command::Type("q".into())),
                rows: 10,
                cols: 40,
            },
        });
        let _ = v.apply(model::Msg::CloseTab(Tab::File("a.txt".into())));
        let mut ui = crate::testing::simulator(v.ask_view(Look::DEFAULT).unwrap());
        assert!(ui.snapshot(&iced::Theme::Dark).is_ok());
        ui.click("Cancel").unwrap();
        for m in ui.into_messages() {
            let _ = v.update(m);
        }
        assert!(v.model.ask.is_none());
        let _ = v.apply(model::Msg::Segment(model::Segment::Indent));
        let mut ui = crate::testing::simulator(v.menu_view(Look::DEFAULT).unwrap());
        assert!(ui.snapshot(&iced::Theme::Dark).is_ok());
        ui.click("Tabs").unwrap();
        for m in ui.into_messages() {
            let _ = v.update(m);
        }
        assert_eq!(
            v.model.editors.model("a.txt").unwrap().indent(),
            mono_core::editor::text::Indent::Tabs
        );
    }

    #[test]
    fn a_press_on_the_minimap_scrolls_the_editor_beside_it() {
        let mut long = String::new();
        for i in 0..400 {
            let _ = writeln!(long, "line {i}");
        }
        let (mut v, _rt) = view_with(loaded());
        open_doc(&mut v, "long.txt", &long);
        let mut ui = iced_test::Simulator::with_size(
            crate::testing::settings(),
            iced::Size::new(900.0, 400.0),
            main(&v),
        );
        ui.point_at(iced::Point::new(880.0, 300.0));
        let press =
            iced::Event::Mouse(iced::mouse::Event::ButtonPressed(iced::mouse::Button::Left));
        let _ = ui.simulate([press]);
        let scrolls = ui
            .into_messages()
            .filter(|m| {
                matches!(
                    m,
                    Msg::Model(model::Msg::Edit {
                        input: model::EditorInput {
                            input: model::Input::Scroll { .. } | model::Input::ScrollRows { .. },
                            ..
                        },
                        ..
                    })
                )
            })
            .count();
        assert_eq!(scrolls, 1, "the minimap scrolled the editor");
    }

    #[test]
    fn a_file_with_mixed_line_endings_says_so() {
        let (mut v, _rt) = view_with(loaded());
        open_doc(&mut v, "m.txt", "a\r\nb\r\nc\n");
        let right = iced::widget::Row::with_children(v.status_right(Look::DEFAULT));
        let mut ui = crate::testing::simulator(right);
        assert!(ui.find("Mixed").is_ok());
        assert!(v.menu_view(Look::DEFAULT).is_none() && v.ask_view(Look::DEFAULT).is_none());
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
    fn a_background_is_drawn_behind_the_empty_state_and_only_there() {
        let mut m = RepoModel::default();
        m.update(model::Msg::Opened {
            snapshot: at(1),
            policy: None,
            watch_error: None,
        });
        let (v, _rt) = view_with(m);
        let hint = empty::WORDMARK;
        let pix = Arc::new(crate::widgets::pixmap::Pixmap::glyph(
            &crate::glyphs::folder(),
            theme::TEXT_MUTED,
        ));
        let group = v.model.tabs.focus_group();
        let picture = empty::Backdrop {
            picture: Some(&pix),
            ..empty::Backdrop::PLAIN
        };
        let mut ui = simulator(v.group_view(Look::DEFAULT, group, true, &picture));
        assert!(ui.find(hint).is_ok(), "the hint stays readable on it");
        assert!(ui.snapshot(&Look::DEFAULT.iced_theme()).is_ok());
        assert!(
            simulator(v.group_view(Look::DEFAULT, group, true, &empty::Backdrop::PLAIN))
                .find(hint)
                .is_ok()
        );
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

    fn view_at(head: HeadState, conflicted: bool) -> (RepoView, tokio::runtime::Runtime) {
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

    fn on(name: &str) -> HeadState {
        HeadState::OnBranch { name: name.into() }
    }

    fn rebasing() -> HeadState {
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

    fn with_fake_sessions(v: RepoView) -> RepoView {
        let fake = mono_agents::harness::fake::FakeHarness::replay(Vec::new());
        v.with_sessions(Arc::new(fake), SessionEnv::default())
    }

    #[test]
    fn resolve_with_agent_opens_the_session_page_with_the_ways_out() {
        for head in [rebasing(), HeadState::Merging { into: "dev".into() }] {
            let (v, _rt) = view_at(head, true);
            let mut v = with_fake_sessions(v);
            let msgs = click(v.changes(Look::DEFAULT), "Resolve with agent");
            assert!(matches!(
                msgs.as_slice(),
                [model::Msg::Panel {
                    generation: 1,
                    act: model::PanelAct::Resolve
                }]
            ));
            for m in msgs {
                let _ = v.apply(m);
            }
            assert_eq!(v.model.tabs.active(), Some(&Tab::Session));
            let page = &v.session_page.model;
            assert!(page.resolving());
            let id = page.active.unwrap();
            assert!(matches!(
                &page.agent(id).unwrap().state,
                session::model::RunState::Failed(w) if w.contains("not open")
            ));
            let mut ui = simulator(main(&v));
            let mut all = Vec::new();
            let _ = ui.find(|c: iced_test::selector::Candidate<'_>| {
                if let iced_test::selector::Candidate::Text { content, .. } = c {
                    all.push(content.to_owned());
                }
                None::<iced_test::selector::Target>
            });
            assert!(
                !all.iter().any(|t| t == "Resolve with agent"),
                "not on the page"
            );
            assert!(all.iter().any(|t| t.starts_with("Abort")), "{all:?}");
        }
    }

    #[test]
    fn a_second_resolve_press_shows_the_live_session() {
        let (v, _rt) = view_at(rebasing(), true);
        let mut v = with_fake_sessions(v);
        let agents = |v: &RepoView| {
            v.session_page
                .model
                .tabs
                .iter()
                .filter(|t| matches!(t.kind, session::model::Kind::Agent(_)))
                .count()
        };
        let press = model::Msg::Panel {
            generation: 1,
            act: model::PanelAct::Resolve,
        };
        let _ = v.apply(press.clone());
        assert_eq!(v.session_page.model.resolve_live(), None);
        let _ = v.apply(press.clone());
        assert_eq!(agents(&v), 2);
        let _ = v.session_page.model.start_agent("fake", true);
        let live = v.session_page.model.resolve_live().unwrap();
        let _ = v.update(Msg::Session(session::Msg::NewShell));
        let _ = v.apply(press);
        assert_eq!(agents(&v), 3, "no new session");
        assert_eq!(v.session_page.model.active, Some(live));
        let msgs = click(v.changes(Look::DEFAULT), "Resolve with agent");
        assert!(msgs.is_empty(), "the button is greyed");
    }

    #[test]
    fn a_running_panel_offers_no_resolve_press() {
        let (mut v, _rt) = view_at(rebasing(), false);
        let _ = v.apply(model::Msg::Panel {
            generation: 1,
            act: model::PanelAct::Op(Op::RebaseSkip),
        });
        let msgs = click(v.changes(Look::DEFAULT), "Resolve with agent");
        assert!(msgs.is_empty());
        let (v, _rt) = view_at(on("feat"), false);
        assert!(
            simulator(v.changes(Look::DEFAULT))
                .find("Resolve with agent")
                .is_err()
        );
    }

    #[test]
    fn a_new_terminal_opens_the_page_and_ctrl_w_closes_its_tab() {
        let (v, _rt) = view_with(loaded());
        let mut v = with_fake_sessions(v);
        assert!(v.session_close().is_none());
        assert!(v.session_zoom().is_none());
        let _ = v.new_terminal();
        assert_eq!(v.model.tabs.active(), Some(&Tab::Session));
        assert!(v.session_zoomable());
        assert!(simulator(main(&v)).find("SHELL is not set").is_ok());
        let _ = v.session_zoom().unwrap();
        assert!(v.session_zoomed());
        let tab = v.session_page.model.active.unwrap();
        assert!(!v.terminal_keys(), "a failed shell has no grid");
        let frame = Arc::new(session::grid::GridSnap::default());
        let _ = v.update(Msg::Session(session::Msg::Frame(tab, frame)));
        assert!(v.terminal_keys());
        let _ = v.session_close().unwrap();
        assert!(v.session_page.model.tabs.is_empty());
        assert!(!v.session_zoomed());
        assert!(v.session_close().is_none());
        v.rename("renamed".into());
        let _ = v.new_terminal();
        let t = &v.session_page.model.tabs[0];
        assert_eq!(t.title, "renamed — shell");
        v.follow(Look::DEFAULT);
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

#[cfg(test)]
mod pdf_tests {
    use super::model::fixtures::{land, loaded};
    use super::model::{Msg as M, PdfDoc};
    use super::tests::{click_main, main, view_with_model as view_with};
    use super::*;

    fn drawn() -> Arc<crate::pdf::Page> {
        Arc::new(crate::pdf::Page {
            w: 2,
            h: 2,
            rgba: [220, 20, 20, 255].repeat(4),
        })
    }

    fn a4(n: usize) -> Vec<crate::pdf::Size> {
        vec![crate::pdf::Size { w: 595.0, h: 842.0 }; n]
    }

    fn open_of(v: &RepoView) -> &model::PdfOpen {
        match v.model.editors.pdfs.get("doc.pdf") {
            Some(PdfDoc::Open(o)) => o,
            other => panic!("not open: {other:?}"),
        }
    }

    fn open_pdf(v: &mut RepoView, n: usize) {
        v.model.update(M::OpenAt("doc.pdf".into(), 1));
        let b = mono_core::editor::load::Binary {
            size: 1024,
            kind: mono_core::editor::text::BinaryKind::Pdf,
        };
        v.model.update(M::DocBinary("doc.pdf".into(), b));
        v.model.update(M::PdfOpened("doc.pdf".into(), Ok(a4(n))));
    }

    #[test]
    fn a_pdf_tab_shows_the_page_in_view_and_the_zoom() {
        let (mut v, _rt) = view_with(loaded());
        v.model.update(M::OpenAt("doc.pdf".into(), 1));
        let b = mono_core::editor::load::Binary {
            size: 1024,
            kind: mono_core::editor::text::BinaryKind::Pdf,
        };
        v.model.update(M::DocBinary("doc.pdf".into(), b));
        {
            let mut ui = crate::testing::simulator(main(&v));
            assert!(ui.find("reading the document…").is_ok());
        }
        v.model.update(M::PdfOpened("doc.pdf".into(), Ok(a4(3))));
        {
            let mut ui = crate::testing::simulator(main(&v));
            assert!(ui.find("Page 1 of 3").is_ok());
            assert!(ui.find("100%").is_ok());
            assert!(ui.find(FIT).is_ok());
        }
        v.model.update(M::PdfWanted {
            rel: "doc.pdf".into(),
            width: 500.0,
            offset: 0.0,
            height: 800.0,
        });
        let scale = match v.model.editors.pdfs.get("doc.pdf") {
            Some(PdfDoc::Open(o)) => o.scale(0),
            other => panic!("not open: {other:?}"),
        };
        land(
            &mut v.model,
            M::PdfDrawn("doc.pdf".into(), 0, scale, Ok(drawn())),
        );
        let mut ui = crate::testing::simulator(main(&v));
        assert!(ui.find("Page 1 of 3").is_ok());
    }

    #[test]
    fn the_zoom_controls_ask_the_model_and_stop_at_the_bounds() {
        let (mut v, _rt) = view_with(loaded());
        open_pdf(&mut v, 2);
        let got = click_main(&v, &crate::testing::ph(Ui::Plus));
        assert!(
            matches!(&got[..], [M::PdfZoom(rel, 1)] if rel == "doc.pdf"),
            "{got:?}"
        );
        let out = click_main(&v, &crate::testing::ph(Ui::Minus));
        assert!(matches!(&out[..], [M::PdfZoom(_, -1)]), "{out:?}");
        for _ in 0..20 {
            v.model.update(M::PdfZoom("doc.pdf".into(), 1));
        }
        {
            let mut ui = crate::testing::simulator(main(&v));
            assert!(ui.find(zoom_label(model::MAX_ZOOM).as_str()).is_ok());
        }
        let at_max = click_main(&v, &crate::testing::ph(Ui::Plus));
        assert!(
            !at_max.iter().any(|m| matches!(m, M::PdfZoom(..))),
            "the way in at the largest zoom: {at_max:?}"
        );
        assert_eq!(zoom_label(1.0), "100%");
    }

    #[test]
    fn the_pane_draws_the_pages_it_has_and_keeps_room_for_the_rest() {
        let (mut v, _rt) = view_with(loaded());
        open_pdf(&mut v, 4);
        let fx = v.sync_sources();
        drop(fx);
        v.model.update(M::PdfWanted {
            rel: "doc.pdf".into(),
            width: 500.0,
            offset: 0.0,
            height: 800.0,
        });
        let open = match v.model.editors.pdfs.get("doc.pdf") {
            Some(PdfDoc::Open(o)) => o,
            other => panic!("not open: {other:?}"),
        };
        let (scale, heights) = (open.scale(0), open.heights());
        assert_eq!(heights.len(), 4);
        land(
            &mut v.model,
            M::PdfDrawn("doc.pdf".into(), 0, scale, Ok(drawn())),
        );
        let open = open_of(&v);
        assert!(open.drawn.contains_key(&0) && !open.drawn.contains_key(&3));
        assert!((open.heights()[0] - open.heights()[3]).abs() < 1e-3);
        assert_eq!(open.heights(), heights, "the rows did not move");
        let mut shown = crate::testing::simulator(main(&v));
        assert!(shown.find("Page 1 of 4").is_ok());
        drop(shown);
        let seen = super::tests::wheel(|| v.pdf_pane(Look::DEFAULT, "doc.pdf", open_of(&v)));
        assert!(
            seen.iter()
                .any(|m| matches!(m, Msg::Scrolled(List::Pdf, _))),
            "{seen:?}"
        );
        let far = crate::widgets::virtual_list::Port {
            offset: 2000.0,
            height: 800.0,
            width: 524.0,
            content: 4000.0,
        };
        let _ = v.update(Msg::Scrolled(List::Pdf, far));
        let open = open_of(&v);
        assert!(
            (2..4).all(|ix| open.asked.contains(&ix) || open.drawn.contains_key(&ix)),
            "the pages in view are drawn: asked {:?}",
            open.asked
        );
        land(
            &mut v.model,
            M::PdfDrawn("doc.pdf".into(), 1, scale, Err("page 2 is damaged".into())),
        );
        let mut ui = crate::testing::simulator(main(&v));
        assert!(ui.find("page 2 is damaged").is_ok());
    }

    #[test]
    fn closing_the_tab_tells_the_pool_which_documents_it_may_let_go() {
        let (mut v, _rt) = view_with(loaded());
        open_pdf(&mut v, 2);
        let seen = super::tests::pump(&mut v, |v| {
            v.apply(M::CloseTab(crate::tabs::Tab::File("doc.pdf".into())))
        });
        assert!(v.model.editors.pdfs.is_empty(), "{seen:?}");
        let kept = super::tests::pump(&mut v, |v| v.update(Msg::PdfsKept(Some(0))));
        assert!(kept.is_empty(), "{kept:?}");
    }

    #[test]
    fn a_pdf_that_cannot_be_read_says_why_and_another_binary_keeps_its_notice() {
        let (mut v, _rt) = view_with(loaded());
        open_pdf(&mut v, 1);
        v.model
            .update(M::PdfOpened("doc.pdf".into(), Err("damaged PDF".into())));
        assert!(matches!(
            v.model.editors.pdfs.get("doc.pdf"),
            Some(PdfDoc::Failed(_))
        ));
        let mut ui = crate::testing::simulator(main(&v));
        assert!(ui.find("doc.pdf: damaged PDF").is_ok());
        drop(ui);
        let (mut v, _rt) = view_with(loaded());
        v.model.update(M::OpenAt("a.bin".into(), 1));
        let b = mono_core::editor::load::Binary {
            size: 2048,
            kind: mono_core::editor::text::BinaryKind::Elf,
        };
        v.model.update(M::DocBinary("a.bin".into(), b));
        let mut ui = crate::testing::simulator(main(&v));
        let notice = "a.bin: ELF executable, 2.0 KiB: not shown as text";
        assert!(ui.find(notice).is_ok(), "the notice is kept");
    }

    #[test]
    fn the_projects_face_reaches_its_tabs_and_its_session_rows() {
        use crate::kit::avatar::{Animal, Face, State};
        let (mut v, _rt) = view_with(loaded());
        let _ = v.session_page.model.start_agent("claude", false);
        let face = Face {
            animal: Animal::Rat,
            plate: Some(theme::LANES[2]),
        };
        v.set_face(face);
        assert_eq!(v.session_page.model.face, face, "the tabs wear it");
        v.refresh_rows();
        let live: Vec<_> = v.model.sessions.iter().collect();
        assert!(!live.is_empty(), "the started tab is a row");
        assert!(live.iter().all(|r| r.face == face), "{live:?}");
        assert!(live.iter().all(|r| r.avatar == State::Working));
        v.set_face(face);
        assert_eq!(v.session_page.model.face, face);
    }
}
