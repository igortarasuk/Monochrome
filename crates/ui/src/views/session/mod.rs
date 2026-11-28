pub(crate) mod agent;
mod archive;
pub(crate) mod cache;
pub(crate) mod choice;
pub(crate) mod clip_menu;
pub(crate) mod gate;
pub(crate) mod grid;
pub(crate) mod guard;
pub(crate) mod model;
pub(crate) mod resolve;
mod select;
pub(crate) mod slash;
pub(crate) mod term;
mod term_view;
pub(crate) mod transcript;
pub(crate) mod view;

pub(crate) use view::state_word;

#[cfg(test)]
pub(crate) use view::COMPOSER_ID;
#[cfg(test)]
pub(crate) use view::{ALLOW, ALWAYS, SKIP};

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use crate::widgets::virtual_list::{self, Port};
use iced::Task;
use iced::widget::text_editor;
use mono_agents::harness::models::ModelChoices;
use mono_agents::harness::{Attachment, Harness, Profile, Replayed};
use mono_agents::policy::Gatekeeper;
use mono_agents::session_checkout::Retired;
use mono_core::domain::SessionId;
use mono_core::layout::splits::Axis;
use mono_core::settings::Checkout;
use mono_git::state::Snapshot;

use self::agent::{AgentLink, AgentSpec, Answer, Opened, Out, Started};
use self::grid::{Cells, GridSnap};
use self::model::{Effect, Focus, Header, SessionModel, TabId};
use self::term::ShellSpec;
use self::transcript::Laid;
use crate::clipboard;
use crate::pool::Pool;
use crate::theme::Look;
use crate::views::repo::jobs;
use crate::widgets::virtual_list::VirtualList;

pub(crate) const TRANSCRIPT_LIST: &str = "session-transcript";
pub(crate) const TERMINAL_LIST: &str = "terminal-pane-transcript";
const SPLIT_LIST: &str = "session-transcript-split";
const TERMINAL_SPLIT_LIST: &str = "terminal-pane-transcript-split";
const BYPASS: &str = "bypassPermissions";
const START_CELLS: Cells = Cells { cols: 80, rows: 24 };
const SCAN_LOST: &str = "The secret scan was lost; nothing was sent.";

pub(crate) struct Shared<T>(Arc<Mutex<Option<T>>>);

impl<T> Shared<T> {
    pub(crate) fn new(value: T) -> Self {
        Self(Arc::new(Mutex::new(Some(value))))
    }

    pub(crate) fn take(&self) -> Option<T> {
        self.0.try_lock().ok()?.take()
    }
}

impl<T> Clone for Shared<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> std::fmt::Debug for Shared<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Shared")
    }
}

pub(crate) const QUEUE_WAIT: std::time::Duration = std::time::Duration::from_secs(3);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Refused {
    pub(crate) tab: TabId,
    pub(crate) text: String,
    pub(crate) lines: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RefusedAct {
    FirstLine,
    Run,
    Copy,
    Dismiss,
}

const JOB_LOST: &str = "the job was dropped";

#[derive(Clone, Debug)]
pub(crate) enum Msg {
    NewShell,
    Lead,
    LeadClose,
    HideDock,
    ShellStarted(TabId, Result<Shared<term::Started>, String>),
    Frame(TabId, Arc<GridSnap>),
    FramesEnded(TabId),
    Key(TabId, Vec<u8>),
    Scroll(TabId, model::Scrolled),
    Resize(TabId, Cells),
    Copy(String),
    SendText(String),
    ShellPaste(TabId),
    ShellPasted(TabId, Option<String>),
    Refused(RefusedAct),
    PasteTimeout(TabId),
    SaveNote(TabId),
    NoteSaved(TabId, Result<String, String>),
    Focus(Focus),
    Blur(TabId),
    Select(TabId),
    MouseCapture(TabId),
    Close(TabId),
    Split(Axis),
    Unsplit,
    Zoom,
    AgentStarted(TabId, u64, Result<Shared<Started>, agent::Failed>, Instant),
    EnvAnswer(TabId, u64, Answer),
    Abandoned,
    Agent(TabId, u64, u64, Instant, Out),
    Permit(TabId, u64, String, bool),
    Answer(TabId, u64, String, String),
    Pick(TabId, String),
    Typed(TabId, String),
    GateNoticeClose,
    Toggle(TabId, usize),
    ToggleRun(TabId, usize),
    Laid(TabId, u64, Arc<Laid>),
    Gated(
        TabId,
        Vec<String>,
        Result<Vec<(String, Option<transcript::Gate>)>, String>,
        model::Lookup,
    ),
    Scrolled(TabId, Port),
    ToEnd(TabId),
    Composer(TabId, text_editor::Action),
    Send(TabId),
    Guarded(TabId, String, guard::Scanned),
    BranchChecked(
        TabId,
        String,
        Result<mono_agents::session_branch::Outcome, String>,
    ),
    GuardStore(TabId),
    GuardStored(TabId, Result<Vec<String>, String>),
    GuardMasked(TabId),
    GuardCancel(TabId),
    GuardLost(TabId),
    Stop(TabId),
    Interrupt(TabId),
    ForceSend(TabId),
    Escape(TabId),
    StopCommand(TabId, usize),
    CheckCommand(TabId, usize),
    CommandChecked(
        TabId,
        usize,
        Result<(u32, mono_agents::harness::watch::Verdict), String>,
    ),
    CommandStopped(TabId, Result<(), String>),
    Finished(Result<bool, String>),
    Learned(
        TabId,
        Result<Option<crate::views::memory::model::PassRow>, String>,
    ),
    UndoPass(TabId, usize),
    PassUndone(TabId, usize, Result<String, String>),
    Retired(SessionId, Result<Retired, String>),
    Review(TabId),
    SecondOpinion(TabId),
    OpenAudit(String),
    Knob(TabId, choice::Knob, (f32, f32)),
    Slash(TabId, slash::Act),
    Paste(TabId),
    Pasted(TabId, Result<Option<Box<clipboard::Pasted>>, String>),
    PasteText(TabId, Option<String>),
    Unpaste(TabId),
    UnpasteOne(TabId, usize),
    ShotSend(TabId),
    Menu(crate::widgets::menu::Msg<choice::Pick>),
    ClipOpen(crate::widgets::clip::Open<clip_menu::Pick>),
    Clip(crate::widgets::menu::Msg<crate::widgets::clip::Act>),
    SelectAll(clip_menu::ClipOn),
    Cached(TabId, Option<Box<mono_agents::audit::CacheState>>),
    LeasesLost(Vec<(String, String)>),
    CacheResume(TabId),
    CacheFresh(TabId),
}

struct Decision {
    allowed: bool,
    delivered: bool,
    tool: String,
    summary: String,
    input: String,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct SessionEnv {
    pub(crate) shell: Option<PathBuf>,
    pub(crate) path: Option<OsString>,
    pub(crate) home: Option<OsString>,
    pub(crate) mcp_command: Option<PathBuf>,
}

pub(crate) const REMOVED_HOW: &str =
    "pick another on the Start card or restore it in Settings → Agents";

pub(crate) fn shell_name(shell: Option<&std::path::Path>) -> String {
    shell
        .and_then(|p| p.file_name())
        .map_or_else(|| "shell".to_owned(), |n| n.to_string_lossy().into_owned())
}

fn fresh_title(fresh: bool, task: Option<&str>, branch: Option<&str>) -> Option<String> {
    if !fresh {
        return None;
    }
    task.map(ToOwned::to_owned)
        .or_else(|| branch.map(|b| crate::views::repo::start::title(Some(b))))
}

fn end_task(
    ctx: &Ctx<'_>,
    recorder: mono_agents::harness::Recorder,
    model: Option<String>,
    outcome: &'static str,
    before: impl FnOnce() + Send + 'static,
) -> Task<Msg> {
    let (repo, db) = (ctx.repo.clone(), ctx.db.clone());
    ctx.pool.task(
        move || {
            before();
            let end = |s: &mono_core::store::Store| {
                agent::end_row(s, &recorder, model.as_deref(), outcome)
            };
            let open = repo.filter(|r| jobs::with_store(r, |_| ()).is_some());
            match (open, db) {
                (Some(r), _) => jobs::with_store(&r, end).unwrap_or(Ok(false)),
                (None, Some(db)) => match jobs::open_store_at(&db) {
                    Some(s) => end(&s),
                    None => Err("the store cannot be opened".into()),
                },
                (None, None) => Err("no store to end the session row in".into()),
            }
        },
        |r| Msg::Finished(r.unwrap_or_else(|| Err("the job was lost".into()))),
    )
}

pub(crate) struct Ctx<'a> {
    pub(crate) pool: &'a Pool,
    pub(crate) root: &'a std::path::Path,
    pub(crate) repo: Option<Arc<jobs::Session>>,
    pub(crate) snapshot: Option<Arc<Snapshot>>,
    pub(crate) store_dir: Option<PathBuf>,
    pub(crate) db: Option<PathBuf>,
    pub(crate) gate: Option<Arc<Gatekeeper>>,
    pub(crate) dirty_buffers: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Launch {
    pub(crate) model: Option<String>,
    pub(crate) profile: Option<Profile>,
    pub(crate) checkout: Checkout,
    pub(crate) mode: Option<String>,
    pub(crate) effort: Option<String>,
    pub(crate) profiles: Vec<Profile>,
    pub(crate) bypass: bool,
}

impl Launch {
    pub(crate) fn profile_name(&self) -> Option<&str> {
        self.profile.as_ref().map(|p| p.name.as_str())
    }

    pub(crate) fn profile_of(&self, name: Option<&str>) -> Option<Profile> {
        let name = name?;
        self.profiles.iter().find(|p| p.name == name).cloned()
    }

    pub(crate) fn set_profile(&mut self, name: Option<&str>) {
        self.profile = self.profile_of(name);
    }

    pub(crate) fn choice(&self) -> choice::Choice {
        choice::Choice {
            model: self.model.clone(),
            mode: self.mode.clone(),
            effort: self.effort.clone(),
        }
    }

    pub(crate) fn set(&mut self, knob: choice::Knob, value: Option<String>) {
        match knob {
            choice::Knob::Model => self.model = value,
            choice::Knob::Mode => self.mode = value,
            choice::Knob::Effort => self.effort = value,
        }
    }
}

pub(crate) struct SessionView {
    pub(crate) model: SessionModel,
    env: SessionEnv,
    harness: Arc<dyn Harness>,
    launch: Launch,
    list: VirtualList,
    split_list: VirtualList,
    composers: HashMap<TabId, text_editor::Content>,
    guards: guard::Guards,
    choices: Option<Result<ModelChoices, String>>,
    menu: Option<choice::Open>,
    slash: Option<slash::Suggest>,
    shots: HashMap<TabId, Vec<clipboard::Pasted>>,
    unsent: HashMap<TabId, (String, Vec<clipboard::Pasted>)>,
    checking: std::collections::HashSet<TabId>,
    /// What the composer held when a branch check began: the text and the
    /// pictures that belong to the message being checked.
    submitted: HashMap<TabId, (Option<String>, Vec<clipboard::Pasted>)>,
    checked: std::collections::HashSet<TabId>,
    leads: HashMap<TabId, String>,
    warned: std::collections::HashSet<TabId>,
    asking: Option<TabId>,
    cache_asking: Option<TabId>,
    cache_ok: HashMap<TabId, time::OffsetDateTime>,
    pins: HashMap<TabId, Option<f32>>,
    follow: bool,
    cells: Cells,
    look: Look,
    copied: Option<(TabId, usize, String)>,
    fills: Vec<(choice::Knob, String)>,
    proposed: choice::Choice,
    mono_next: Option<crate::views::monos::start::MonoStart>,
    handed: Option<Checkout>,
    parked: Option<(TabId, Parked)>,
    queued: HashMap<TabId, String>,
    pub(crate) refused: Option<Refused>,
    clip: Option<crate::widgets::clip::Open<clip_menu::Pick>>,
    all: (TabId, u64),
    window: Option<String>,
    crowded: HashMap<TabId, String>,
}

impl SessionView {
    pub(crate) fn new(project: &str, env: SessionEnv, harness: Arc<dyn Harness>) -> Self {
        let shell = shell_name(env.shell.as_deref());
        Self {
            model: SessionModel::new(project, &shell),
            env,
            harness,
            launch: Launch::default(),
            list: VirtualList::token(TRANSCRIPT_LIST, transcript::pitch).tracking_width(),
            split_list: VirtualList::token(SPLIT_LIST, transcript::pitch).tracking_width(),
            composers: HashMap::new(),
            guards: guard::Guards::default(),
            choices: None,
            menu: None,
            slash: None,
            shots: HashMap::new(),
            unsent: HashMap::new(),
            checking: std::collections::HashSet::new(),
            submitted: HashMap::new(),
            checked: std::collections::HashSet::new(),
            leads: HashMap::new(),
            warned: std::collections::HashSet::new(),
            asking: None,
            cache_asking: None,
            cache_ok: HashMap::new(),
            pins: HashMap::new(),
            follow: true,
            cells: START_CELLS,
            look: Look::DEFAULT,
            copied: None,
            fills: Vec::new(),
            proposed: choice::Choice::default(),
            mono_next: None,
            handed: None,
            parked: None,
            queued: HashMap::new(),
            refused: None,
            clip: None,
            all: (0, 0),
            window: None,
            crowded: HashMap::new(),
        }
    }

    pub(crate) fn for_terminal(mut self) -> Self {
        self.list = VirtualList::token(TERMINAL_LIST, transcript::pitch).tracking_width();
        self.split_list =
            VirtualList::token(TERMINAL_SPLIT_LIST, transcript::pitch).tracking_width();
        self
    }

    fn save_note(&mut self, id: TabId, ctx: &Ctx<'_>) -> Task<Msg> {
        let copied = self.copied.take();
        let Some(a) = self.model.agent(id) else {
            return Task::none();
        };
        let text = copied
            .filter(|(t, len, _)| *t == id && *len == a.transcript.input().0.len())
            .map(|(_, _, text)| text)
            .or_else(|| crate::views::notes::jobs::last_answer(&a.transcript.input().0))
            .unwrap_or_default();
        let repo = ctx
            .repo
            .as_ref()
            .and_then(|r| r.repo_row.as_ref())
            .map(|r| r.id);
        let (session, db) = (a.session, ctx.db.clone());
        ctx.pool.task(
            move || crate::views::notes::jobs::capture(db.as_deref(), repo, session, &text),
            move |r| Msg::NoteSaved(id, r.unwrap_or_else(|| Err("the job was lost".into()))),
        )
    }

    fn copied_now(&self, text: String) -> Option<(TabId, usize, String)> {
        let t = self.model.active_tab()?;
        let tab = self.model.agent(t.id);
        let len = tab.map_or(0, |a| a.transcript.input().0.len());
        Some((t.id, len, text))
    }

    pub(crate) fn follow(&mut self, look: Look) {
        self.look = look;
        self.list.follow(look);
        self.split_list.follow(look);
        if let Some(s) = &mut self.slash {
            s.follow(look);
        }
    }

    #[cfg(test)]
    pub(crate) fn transcript_at(&self) -> (f32, bool) {
        (self.list.offset(), self.follow)
    }

    pub(crate) fn composer_text(&self, id: model::TabId) -> Option<String> {
        self.composers.get(&id).map(text_editor::Content::text)
    }

    #[cfg(test)]
    pub(crate) fn seat_agent(
        &mut self,
        header: Header,
        profile: Option<&str>,
        events: Vec<mono_agents::harness::SessionEvent>,
    ) -> TabId {
        let Effect::StartAgent { id, .. } = self.model.start_agent(self.harness.name(), false)
        else {
            unreachable!("start_agent starts an agent")
        };
        self.composers.insert(id, text_editor::Content::new());
        let profile = profile.map(|name| Profile {
            name: name.to_owned(),
            config_dir: std::path::PathBuf::from("/srv/cfg"),
            git: None,
        });
        self.model.set_profile(id, profile);
        let run = self.model.agent_ready(id, AgentLink::new().0, header, None);
        let run = run.expect("a new tab is starting");
        let at = Instant::now();
        for (seq, e) in (1..).zip(events) {
            let mut fx = self.model.agent_out(id, run, seq, at, Out::Event(e));
            while let Some(Effect::Layout(j)) = fx.pop() {
                let laid = transcript::layout(&j.entries, &j.open, j.cols);
                fx = self.model.laid(id, j.rev, Arc::new(laid));
            }
        }
        id
    }

    pub(crate) fn path_env(&self) -> OsString {
        self.env.path.clone().unwrap_or_default()
    }

    pub(crate) fn choose(&mut self, launch: Launch) {
        let read = launch.choice();
        for k in choice::Knob::ALL {
            if read.get(k).is_some() {
                self.proposed.set(k, None);
            }
        }
        self.launch = launch;
        if let Some(w) = self.window.clone() {
            self.launch.set_profile(Some(&w));
        }
    }

    pub(crate) fn window_name(&self) -> Option<&str> {
        self.window.as_deref()
    }

    pub(crate) fn profile_names(&self) -> Vec<String> {
        self.launch
            .profiles
            .iter()
            .map(|p| p.name.clone())
            .collect()
    }

    pub(crate) fn profile_named(
        &self,
        name: &str,
    ) -> Option<mono_agents::harness::profiles::Profile> {
        self.launch
            .profiles
            .iter()
            .find(|p| p.name == name)
            .cloned()
    }

    pub(crate) fn window_launch_profile(&self) -> Option<mono_agents::harness::profiles::Profile> {
        let name = self
            .window
            .as_deref()
            .or_else(|| self.launch.profile_name())?;
        self.profile_named(name)
    }

    pub(crate) fn default_profile(&self) -> Option<&str> {
        self.launch.profile_name()
    }

    pub(crate) fn live_by_profile(&self) -> Vec<crate::views::projects::profile_bar::Live> {
        let face = self.model.face;
        self.model
            .tabs
            .iter()
            .filter_map(|t| match &t.kind {
                model::Kind::Agent(a) if a.avatar_state().moves() => {
                    Some((a.profile.clone(), a.avatar_state(), face))
                }
                _ => None,
            })
            .collect()
    }

    pub(crate) fn profiles_shown(&self) -> bool {
        !self.launch.profiles.is_empty()
    }

    pub(crate) fn window_profile(&self) -> Option<&str> {
        self.window.as_deref().filter(|_| self.profiles_shown())
    }

    pub(crate) fn set_window(&mut self, name: Option<String>) {
        self.window = name;
        let w = self.window.clone();
        self.launch.set_profile(w.as_deref());
        let active = self
            .model
            .active
            .filter(|id| self.model.tab(*id).is_some_and(|t| self.shows(t)));
        if active.is_none() {
            self.model.active = self.model.tabs.iter().find(|t| self.shows(t)).map(|t| t.id);
        }
    }

    pub(crate) fn shows_id(&self, id: TabId) -> bool {
        self.model.tab(id).is_none_or(|t| self.shows(t))
    }

    pub(crate) fn shows(&self, t: &model::Tab) -> bool {
        match (&t.kind, self.window_profile()) {
            (model::Kind::Agent(a), Some(w)) => same_profile(a.profile.as_deref(), w),
            _ => true,
        }
    }

    fn first_values(&mut self, id: TabId, run: u64, e: &mono_agents::harness::SessionEvent) {
        let mono_agents::harness::SessionEvent::Started { model, mode, .. } = e else {
            return;
        };
        let Some(a) = self.model.agent(id).filter(|a| a.run_no() == run) else {
            return;
        };
        let open = [choice::Knob::Model, choice::Knob::Mode].map(|k| (k, a.unasked(k)));
        crate::wiring::current().note_model(model);
        for ((k, unasked), v) in open.into_iter().zip([model, mode]) {
            let bypass = k == choice::Knob::Mode && v == BYPASS;
            let known = self.launch.choice().get(k).is_some() || self.proposed.get(k).is_some();
            if !unasked || bypass || v.is_empty() || known {
                continue;
            }
            let v = choice::canon(k, v).to_owned();
            self.proposed.set(k, Some(v.clone()));
            self.fills.push((k, v));
        }
    }

    pub(crate) fn unpropose(&mut self, knobs: impl IntoIterator<Item = choice::Knob>) {
        for k in knobs {
            self.proposed.set(k, None);
        }
    }

    pub(crate) fn take_fills(&mut self) -> Vec<(choice::Knob, String)> {
        std::mem::take(&mut self.fills)
    }

    pub(crate) fn set_choices(&mut self, choices: Result<ModelChoices, String>) {
        self.choices = Some(choices);
    }

    fn toggle_menu(&mut self, id: TabId, chip: choice::Chip, at: (f32, f32)) {
        let same = self
            .menu
            .as_ref()
            .is_some_and(|o| o.tab == id && o.chip == chip);
        self.menu = (!same).then(|| choice::Open {
            tab: id,
            chip,
            at,
            nav: crate::widgets::menu::Nav::default(),
        });
    }

    fn menu_msg(&mut self, m: crate::widgets::menu::Msg<choice::Pick>) -> Vec<Effect> {
        use crate::widgets::menu::Msg as M;
        match m {
            M::Act(choice::Pick::Set(knob, value)) => {
                if let Some(o) = self.menu.take() {
                    self.model.choose(o.tab, knob, value);
                }
            }
            M::Act(choice::Pick::Project(knob, value)) => {
                self.menu = None;
                self.launch.set(knob, value);
            }
            M::Act(choice::Pick::Nothing) => {}
            M::Hover(path) | M::Open(path) => {
                if let Some(o) = &mut self.menu {
                    o.nav.hover(&path);
                }
            }
            M::Dismiss => self.menu = None,
        }
        Vec::new()
    }

    fn menu_items(&self) -> Option<Vec<crate::widgets::menu::Item<choice::Pick, ()>>> {
        let o = self.menu.as_ref().filter(|o| self.model.shown(o.tab))?;
        let a = self.model.agent(o.tab)?;
        let choice::Chip::Knob(knob) = o.chip;
        let project = self.launch.choice();
        let shown = choice::shown(knob, &a.choice, &a.reported, &project);
        let chosen = shown.value.as_deref();
        let bypass = self.launch.bypass;
        Some(choice::items(knob, chosen, self.choices.as_ref(), bypass))
    }

    pub(crate) fn menu_view(&self, l: Look) -> Option<iced::Element<'_, Msg>> {
        use crate::widgets::menu::{self, Placement};
        let o = self.menu.as_ref()?;
        let items = self.menu_items()?;
        let at = Placement::At(iced::Point::new(o.at.0, o.at.1));
        Some(menu::view_plain(l, items, o.nav.clone(), at).map(Msg::Menu))
    }

    pub(crate) fn start_fresh(
        &mut self,
        ctx: &Ctx<'_>,
        title: String,
        branch: Option<String>,
    ) -> Result<Task<Msg>, &'static str> {
        let before = self.model.active;
        let model = self.launch.model.clone();
        let fx = self.model.start_fresh(title, branch, model)?;
        if let model::Effect::StartAgent { id, .. } = &fx {
            self.composers.insert(*id, text_editor::Content::new());
        }
        let started = self.effect(fx, ctx);
        let source = self.shown_after(before);
        Ok(Task::batch([started, source]))
    }

    pub(crate) fn open_stored(
        &mut self,
        ctx: &Ctx<'_>,
        title: String,
        session: SessionId,
        replayed: Vec<Replayed>,
        origin: model::Origin,
    ) -> Task<Msg> {
        let before = self.model.active;
        let existed = self.model.tab_of(session).is_some();
        let fx = self.model.open_stored(title, session, replayed, origin);
        if let Some(id) = self.model.active {
            self.composers.entry(id).or_default();
            let own = self.model.agent(id).is_some_and(|a| a.picked);
            if !existed && !own {
                let ran = self.model.agent(id).and_then(|a| a.header.model.clone());
                let choice = choice::Choice {
                    model: ran.or_else(|| self.launch.model.clone()),
                    ..self.launch.choice()
                };
                self.model.set_choice(id, choice);
            }
        }
        let laid = Task::batch(fx.into_iter().map(|e| self.effect(e, ctx)));
        let source = self.shown_after(before);
        Task::batch([laid, source])
    }

    pub(crate) fn resolve(&mut self, ctx: &Ctx<'_>) -> Task<Msg> {
        let before = self.model.active;
        let fx = self.model.start_agent(self.harness.name(), true);
        if let model::Effect::StartAgent { id, .. } = &fx {
            self.composers.insert(*id, text_editor::Content::new());
        }
        let started = self.effect(fx, ctx);
        let source = self.shown_after(before);
        Task::batch([started, source])
    }

    pub(crate) fn start_mono(
        &mut self,
        ctx: &Ctx<'_>,
        title: String,
        mono: crate::views::monos::start::MonoStart,
    ) -> Task<Msg> {
        self.mono_next = Some(mono);
        let started = self.start_prompted(ctx, title, "");
        self.mono_next = None;
        started
    }

    pub(crate) fn start_handed(
        &mut self,
        ctx: &Ctx<'_>,
        title: String,
        prompt: &str,
        checkout: Checkout,
    ) -> Task<Msg> {
        self.handed = Some(checkout);
        let started = self.start_prompted(ctx, title, prompt);
        self.handed = None;
        started
    }

    pub(crate) fn start_prompted(
        &mut self,
        ctx: &Ctx<'_>,
        title: String,
        prompt: &str,
    ) -> Task<Msg> {
        let before = self.model.active;
        let fx = self.model.start_titled(title, false);
        if let model::Effect::StartAgent { id, .. } = &fx {
            self.composers.insert(*id, at_end(prompt));
        }
        let started = self.effect(fx, ctx);
        let source = self.shown_after(before);
        Task::batch([started, source])
    }

    pub(crate) fn park(&mut self, title: String, prompt: &str, how: Parked) -> Task<Msg> {
        let before = self.model.active;
        if let model::Effect::StartAgent { id, .. } = self.model.start_titled(title, false) {
            self.composers.insert(id, at_end(prompt));
            self.parked = Some((id, how));
        }
        self.shown_after(before)
    }

    pub(crate) fn unpark(&mut self, ctx: &Ctx<'_>) -> Task<Msg> {
        let Some((id, (mono, handed))) = self.parked.take() else {
            return Task::none();
        };
        if self.model.agent(id).is_none() {
            return Task::none();
        }
        self.mono_next = mono;
        self.handed = handed;
        let started = self.effect(model::Effect::StartAgent { id, resolve: false }, ctx);
        self.mono_next = None;
        self.handed = None;
        started
    }

    pub(crate) fn unpark_failed(&mut self, why: String) {
        if let Some((id, _)) = self.parked.take() {
            self.model.agent_failed(id, why);
        }
    }

    pub(crate) fn put_prompt(&mut self, id: TabId, block: &str) {
        let content = self.composers.entry(id).or_default();
        let had = content.text();
        let text = if had.trim().is_empty() {
            block.to_owned()
        } else {
            format!("{}\n\n{block}", had.trim_end())
        };
        *content = at_end(&text);
        self.model.set_focus(Focus::Composer);
    }

    pub(crate) fn update(&mut self, msg: Msg, ctx: &Ctx<'_>) -> Task<Msg> {
        let before = self.model.active;
        let done = self.apply(msg, ctx);
        let source = self.shown_after(before);
        Task::batch([done, source])
    }

    fn shown_after(&mut self, before: Option<TabId>) -> Task<Msg> {
        if self.model.active == before {
            return Task::none();
        }
        if let Some(old) = before.filter(|id| self.model.tab(*id).is_some()) {
            let at = (!self.follow).then(|| self.list.offset());
            self.pins.insert(old, at);
        }
        self.land()
    }

    fn land(&mut self) -> Task<Msg> {
        let Some(id) = self.model.active else {
            return Task::none();
        };
        let at = self.pins.get(&id).copied().flatten();
        self.follow = at.is_none();
        self.show(id, at)
    }

    fn show(&mut self, id: TabId, at: Option<f32>) -> Task<Msg> {
        let empty = Laid::default();
        let laid = self.model.agent(id).map_or(&empty, |a| &*a.laid);
        let extra = transcript::extra_at(self.look, laid);
        let rows = laid.rows.len();
        self.list.show_source_sparse(id, at, rows, &extra)
    }

    pub(crate) fn restore(&mut self) -> Task<Msg> {
        if let Some(id) = self.model.active {
            let at = (!self.follow).then(|| self.list.offset());
            self.pins.insert(id, at);
        }
        self.land()
    }

    fn keep_place(&mut self, id: TabId, old: &Laid) -> Task<Msg> {
        if self.model.active != Some(id) {
            return Task::none();
        }
        let Some(a) = self.model.agent(id) else {
            return Task::none();
        };
        if self.follow {
            return self.show(id, None);
        }
        let h = self.list.row_height().max(1.0);
        let offset = self.list.offset();
        let (was, now) = (
            transcript::extra_at(self.look, old),
            transcript::extra_at(self.look, &a.laid),
        );
        let (was, now) = (
            virtual_list::Sparse::new(h, &was),
            virtual_list::Sparse::new(h, &now),
        );
        let top = was.range(offset, 0.0, old.rows.len()).start;
        let Some(row) = old.anchor(top).and_then(|at| a.laid.row_of(at)) else {
            return Task::none();
        };
        let moved = now.top(row) + offset - was.top(top);
        if (moved - offset).abs() < 0.5 {
            return Task::none();
        }
        self.show(id, Some(moved))
    }

    fn in_split(&self, id: TabId) -> bool {
        self.model.active != Some(id) && self.model.split.is_some_and(|(_, o)| o == id)
    }

    pub(crate) fn list_of(&self, id: TabId) -> &VirtualList {
        if self.in_split(id) {
            &self.split_list
        } else {
            &self.list
        }
    }

    pub(crate) fn offers_end(&self, id: TabId) -> bool {
        self.model.active == Some(id) && !self.follow && !self.in_split(id)
    }

    fn jump_to_end(&mut self, id: TabId) -> Task<Msg> {
        if !self.offers_end(id) {
            return Task::none();
        }
        self.follow = true;
        self.show(id, None)
    }

    fn follows(&self, port: Port) -> bool {
        let half = self.list.row_height() / 2.0;
        let end = port.offset + port.height >= port.content - half;
        end || (self.follow && port.offset >= self.list.offset().min(port.content) - half)
    }

    fn guard_send(&mut self, id: TabId, ctx: &Ctx<'_>) -> Task<Msg> {
        let Some(text) = self.composer_text(id) else {
            return Task::none();
        };
        if let Some(answer) = self.own_command(id, &text, ctx) {
            return answer;
        }
        if self.checking.contains(&id) {
            return Task::none();
        }
        let open = self.model.agent(id).is_some_and(model::AgentTab::sendable);
        let shot = !self.shots_of(id).is_empty();
        if (text.trim().is_empty() && !shot) || !open {
            return Task::none();
        }
        if shot && !self.warned.contains(&id) {
            self.asking = Some(id);
            return Task::none();
        }
        if let Some(at) = self.expired_cache(id)
            && self.cache_ok.get(&id) != Some(&at)
        {
            self.cache_asking = Some(id);
            return Task::none();
        }
        if !self.guards.scan(id, &text) {
            return Task::none();
        }
        let gate = ctx.gate.clone();
        let session = self
            .model
            .agent(id)
            .and_then(|a| a.session)
            .map(|s| s.0.to_string());
        ctx.pool.task(
            {
                let text = text.clone();
                move || guard::sent(gate.as_deref(), session.as_deref(), &text)
            },
            move |s| s.map_or(Msg::GuardLost(id), |s| Msg::Guarded(id, text, s)),
        )
    }

    fn resuggest(&mut self, id: TabId) {
        let text = self.composer_text(id).unwrap_or_default();
        let Some(query) = slash::typed(&text) else {
            self.slash = None;
            return;
        };
        if let Some(s) = self.slash.as_mut().filter(|s| s.tab == id) {
            if !s.retype(query) {
                self.slash = None;
            }
            return;
        }
        let names = self
            .model
            .agent(id)
            .map(|a| a.commands.clone())
            .unwrap_or_default();
        self.slash = slash::Suggest::open(id, names, query);
        if let Some(s) = &mut self.slash {
            s.follow(self.look);
        }
    }

    fn slash_msg(&mut self, id: TabId, act: slash::Act) -> Task<Msg> {
        fn mine(v: &mut Option<slash::Suggest>, id: TabId) -> Option<&mut slash::Suggest> {
            v.as_mut().filter(|s| s.tab == id)
        }
        match act {
            slash::Act::Move(delta) => {
                if let Some(s) = mine(&mut self.slash, id) {
                    return s.move_selection(delta);
                }
            }
            slash::Act::Scrolled(port) => {
                if let Some(s) = mine(&mut self.slash, id) {
                    s.scrolled(port);
                }
            }
            slash::Act::Close => {
                if mine(&mut self.slash, id).is_some() {
                    self.slash = None;
                }
            }
            slash::Act::Pick(ix) => {
                if let Some(s) = mine(&mut self.slash, id) {
                    s.select(ix);
                }
                self.take_command(id);
            }
            slash::Act::Accept => self.take_command(id),
        }
        Task::none()
    }

    fn take_command(&mut self, id: TabId) {
        if self.slash.as_ref().is_none_or(|s| s.tab != id) {
            return;
        }
        let Some(s) = self.slash.take() else { return };
        self.composers
            .insert(id, at_end(&format!("/{} ", s.selected())));
    }

    fn paste(id: TabId, ctx: &Ctx<'_>) -> Task<Msg> {
        ctx.pool.task(
            || clipboard::image().map(|p| p.map(Box::new)),
            move |r| {
                Msg::Pasted(
                    id,
                    r.unwrap_or_else(|| Err("the paste job was lost".into())),
                )
            },
        )
    }

    fn pasted(
        &mut self,
        id: TabId,
        got: Result<Option<Box<clipboard::Pasted>>, String>,
        ctx: &Ctx<'_>,
    ) -> Task<Msg> {
        match got {
            Ok(Some(shot)) => {
                self.shots.entry(id).or_default().push(*shot);
                Task::none()
            }
            Ok(None) => iced::clipboard::read().map(move |t| Msg::PasteText(id, t)),
            Err(why) => {
                let fx = self.model.note(id, why);
                Task::batch(fx.into_iter().map(|e| self.effect(e, ctx)))
            }
        }
    }

    pub(crate) fn shots_of(&self, id: TabId) -> &[clipboard::Pasted] {
        self.shots.get(&id).map_or(&[], Vec::as_slice)
    }

    fn expired_cache(&self, id: TabId) -> Option<time::OffsetDateTime> {
        let c = self.model.agent(id)?.cache.as_ref()?;
        cache::expired_at(c, time::OffsetDateTime::now_utc())
    }

    pub(crate) fn asking_cache(&self, id: TabId) -> Option<&mono_agents::audit::CacheState> {
        if self.cache_asking != Some(id) {
            return None;
        }
        self.model.agent(id)?.cache.as_ref()
    }

    fn cache_fresh(&mut self, id: TabId, ctx: &Ctx<'_>) -> Task<Msg> {
        self.cache_asking = None;
        let draft = self.composer_text(id).unwrap_or_default();
        let title = self
            .model
            .tab(id)
            .map_or_else(String::new, |t| t.title.clone());
        self.composers.insert(id, text_editor::Content::new());
        self.start_prompted(ctx, title, &draft)
    }

    pub(crate) fn asking_image(&self, id: TabId) -> bool {
        self.asking == Some(id)
    }

    fn own_command(&mut self, id: TabId, text: &str, ctx: &Ctx<'_>) -> Option<Task<Msg>> {
        let line = text.trim().strip_prefix('/')?;
        let (name, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let task = match name {
            "model" => self.model_command(id, rest.trim(), ctx),
            "clear" => self.clear_command(id, ctx),
            _ => return None,
        };
        Some(task)
    }

    fn model_command(&mut self, id: TabId, name: &str, ctx: &Ctx<'_>) -> Task<Msg> {
        let named: Vec<String> = match &self.choices {
            Some(Ok(c)) => c.aliases.clone(),
            _ => Vec::new(),
        };
        let offer = if named.is_empty() {
            String::new()
        } else {
            format!(" The harness names {}.", named.join(", "))
        };
        let note = if name.is_empty() {
            let now = self
                .model
                .agent(id)
                .and_then(model::AgentTab::model_name)
                .unwrap_or("not known until the harness starts");
            format!("Model: {now}.{offer}")
        } else if !named.is_empty() && !named.iter().any(|k| k == name) {
            format!("No model named {name}.{offer}")
        } else {
            self.model
                .choose(id, choice::Knob::Model, Some(name.to_owned()));
            format!("Model {name}, from the next message.")
        };
        self.answered(id, note, ctx)
    }

    fn clear_command(&mut self, id: TabId, ctx: &Ctx<'_>) -> Task<Msg> {
        let started = self.model.start_agent(self.harness.name(), false);
        let note = self.answered(id, "Cleared: a new session took over.".to_owned(), ctx);
        Task::batch([note, self.effect(started, ctx)])
    }

    fn answered(&mut self, id: TabId, note: String, ctx: &Ctx<'_>) -> Task<Msg> {
        self.composers.insert(id, text_editor::Content::new());
        self.slash = None;
        let fx = self.model.note(id, note);
        Task::batch(fx.into_iter().map(|e| self.effect(e, ctx)))
    }

    fn dispatch(&mut self, id: TabId, text: &str, ctx: &Ctx<'_>) -> Task<Msg> {
        let shots = self.shots_of(id).to_vec();
        self.dispatch_with(id, text, shots, true, ctx)
    }

    /// Sends `text` with `shots`. `clear` empties the composer; a send that
    /// outlived an edit passes false and keeps what was typed since.
    fn dispatch_with(
        &mut self,
        id: TabId,
        text: &str,
        shots: Vec<clipboard::Pasted>,
        clear: bool,
        ctx: &Ctx<'_>,
    ) -> Task<Msg> {
        let images: Vec<Attachment> = shots
            .iter()
            .map(|s| Attachment {
                media_type: "image/png".to_owned(),
                bytes: s.png.clone(),
            })
            .collect();
        if !self.checked.remove(&id)
            && let Some(task) = self.start_check(id, text, ctx)
        {
            return task;
        }
        let lead = self.leads.get(&id).cloned();
        let sent = match &lead {
            Some(l) => self.model.send_led(id, Some(l), text, images.clone()),
            None => self.model.send(id, text, images.clone()),
        };
        let Some(fx) = sent else {
            return Task::none();
        };
        self.leads.remove(&id);
        let mut later = self.shots.remove(&id).unwrap_or_default();
        for sent in &shots {
            if let Some(at) = later.iter().position(|p| p == sent) {
                later.remove(at);
            }
        }
        if !later.is_empty() {
            self.shots.insert(id, later);
        }
        self.unsent.insert(id, (text.to_owned(), shots));
        if clear {
            self.composers.insert(id, text_editor::Content::new());
        }
        let note = self.archive_message(id, text, &images, ctx);
        let jobs = Task::batch(fx.into_iter().map(|e| self.effect(e, ctx)));
        Task::batch([note, jobs, self.jump_to_end(id)])
    }

    pub(crate) fn fork_job(&self, id: TabId, ctx: &Ctx<'_>) -> Option<agent::ForkJob> {
        let repo = ctx.repo.clone()?;
        let a = self.model.agent(id)?;
        let cwd = a
            .worktree
            .as_ref()
            .map(|w| w.path.clone())
            .or_else(|| a.cwd.clone())
            .unwrap_or_else(|| ctx.root.to_owned());
        Some(agent::ForkJob {
            harness: self.harness.clone(),
            repo,
            store_dir: ctx.store_dir.clone()?,
            path_env: self.env.path.clone().unwrap_or_default(),
            gate: ctx.gate.clone(),
            session: a.session?,
            conversation: a.resume_id.clone()?,
            cwd,
            model: a.spawn_model.clone().or_else(|| a.header.model.clone()),
            profile: a.launch_profile.clone(),
        })
    }

    fn start_check(&mut self, id: TabId, text: &str, ctx: &Ctx<'_>) -> Option<Task<Msg>> {
        let repo = ctx.repo.clone()?;
        let a = self.model.agent(id).filter(|a| a.sendable())?;
        let branch = a.work_branch().filter(|b| b != "detached")?;
        let in_main = a.worktree.is_none();
        let cwd = a
            .worktree
            .as_ref()
            .map(|w| w.path.clone())
            .or_else(|| a.cwd.clone())
            .unwrap_or_else(|| ctx.root.to_owned());
        let id8 = a
            .session
            .map(|s| {
                let hex = s.0.simple().to_string();
                hex[hex.len() - 8..].to_owned()
            })
            .unwrap_or_default();
        let names = self.fork_job(id, ctx).map(|fork| agent::NameJob {
            fork,
            task: a.about().unwrap_or_else(|| text.to_owned()),
        });
        let (project, git) = (ctx.root.to_owned(), repo.git.clone());
        let default = repo.policy.default_branch.clone();
        let remote = mono_git::base::choose_remote(None, repo.policy.remote.as_deref());
        self.checking.insert(id);
        self.submitted
            .insert(id, (self.composer_text(id), self.shots_of(id).to_vec()));
        let text = text.to_owned();
        Some(ctx.pool.task(
            move || {
                use mono_agents::session_branch as sb;
                let req = sb::Request {
                    cwd: &cwd,
                    project: &project,
                    branch: Some(&branch),
                    default: &default,
                    remote: &remote,
                    in_main,
                };
                let name = || names.as_ref().and_then(agent::fork_name);
                sb::check(&git, sb::memo(), &req, &name, &format!("mc/{id8}"))
            },
            move |r| {
                Msg::BranchChecked(
                    id,
                    text,
                    r.unwrap_or_else(|| Err("the check was lost".into())),
                )
            },
        ))
    }

    fn give_back(&mut self, id: TabId) {
        let Some((text, shots)) = self.unsent.remove(&id) else {
            return;
        };
        let content = self.composers.entry(id).or_default();
        if content.text().trim().is_empty() {
            *content = text_editor::Content::with_text(&text);
        }
        if !shots.is_empty() && self.shots_of(id).is_empty() {
            self.shots.insert(id, shots);
        }
    }

    fn archive_message(
        &self,
        id: TabId,
        text: &str,
        images: &[Attachment],
        ctx: &Ctx<'_>,
    ) -> Task<Msg> {
        let Some(store) = crate::wiring::current().audit else {
            return Task::none();
        };
        let a = self.model.agent(id);
        let audit_ctx = archive::context(
            a.and_then(|a| a.session),
            ctx.repo
                .as_ref()
                .and_then(|r| r.repo_row.as_ref())
                .map(|r| r.id),
            a.and_then(|a| a.cwd.as_deref()),
            ctx.root,
        );
        let entry = mono_agents::audit::sources::engineer_message_with(&audit_ctx, text, images);
        ctx.pool.task(
            move || {
                if let Err(e) = store.append(entry) {
                    tracing::warn!("engineer message not archived: {e}");
                }
            },
            |_| Msg::Finished(Ok(true)),
        )
    }

    fn archive_decision(&self, id: TabId, d: &Decision, ctx: &Ctx<'_>) -> Task<Msg> {
        let Some(store) = crate::wiring::current().audit else {
            return Task::none();
        };
        let a = self.model.agent(id);
        let audit_ctx = archive::context(
            a.and_then(|a| a.session),
            ctx.repo
                .as_ref()
                .and_then(|r| r.repo_row.as_ref())
                .map(|r| r.id),
            a.and_then(|a| a.cwd.as_deref()),
            ctx.root,
        );
        let entry = mono_agents::audit::sources::engineer_permission(
            &audit_ctx,
            d.allowed,
            d.delivered,
            &d.tool,
            &d.summary,
            &d.input,
        );
        ctx.pool.task(
            move || {
                if let Err(e) = store.append(entry) {
                    tracing::warn!("permission answer not archived: {e}");
                }
            },
            |_| Msg::Finished(Ok(true)),
        )
    }

    fn apply(&mut self, msg: Msg, ctx: &Ctx<'_>) -> Task<Msg> {
        let fx = match msg {
            Msg::NewShell => vec![self.model.new_shell()],
            Msg::Lead | Msg::LeadClose | Msg::HideDock | Msg::OpenAudit(_) => {
                return Task::none();
            }
            Msg::ShellStarted(id, r) => return self.shell_started(id, r),
            Msg::Frame(id, f) => {
                self.deliver(id, &f);
                self.model.frame(id, f)
            }
            Msg::FramesEnded(id) => self.model.frames_ended(id),
            Msg::Key(id, bytes) => {
                self.model.key(id, bytes);
                Vec::new()
            }
            Msg::Scroll(id, by) => {
                self.model.scroll(id, by);
                Vec::new()
            }
            Msg::Resize(id, cells) => {
                self.cells = cells;
                self.model.resize(id, cells);
                Vec::new()
            }
            Msg::Copy(text) => {
                self.copied = self.copied_now(text.clone());
                SessionModel::copy(text)
            }
            Msg::SendText(text) => {
                self.paste_into_shell(&text);
                Vec::new()
            }
            Msg::ShellPaste(id) => {
                return iced::clipboard::read().map(move |t| Msg::ShellPasted(id, t));
            }
            Msg::ShellPasted(id, text) => {
                let bracketed = self.model.paste_target_of(id);
                if let (Some(text), Some(b)) = (text, bracketed) {
                    self.offer(id, text, b);
                }
                Vec::new()
            }
            Msg::Refused(act) => return self.refused_act(act),
            Msg::PasteTimeout(id) => {
                if let Some(text) = self.queued.remove(&id) {
                    self.offer(id, text, false);
                }
                Vec::new()
            }
            Msg::SaveNote(id) => return self.save_note(id, ctx),
            Msg::NoteSaved(id, r) => {
                let said = r.unwrap_or_else(|e| format!("Not saved to notes: {e}"));
                self.model.note(id, said)
            }
            Msg::Focus(f) => {
                self.model.set_focus(f);
                Vec::new()
            }
            Msg::Blur(id) => {
                self.model.blur(id);
                Vec::new()
            }
            Msg::Select(id) => {
                self.model.select(id);
                Vec::new()
            }
            Msg::MouseCapture(id) => {
                self.model.toggle_mouse(id);
                Vec::new()
            }
            Msg::Close(id) => {
                self.queued.remove(&id);
                self.refused = self.refused.take().filter(|r| r.tab != id);
                self.composers.remove(&id);
                self.guards.cancel(id);
                self.pins.remove(&id);
                self.cache_ok.remove(&id);
                self.cache_asking = self.cache_asking.filter(|t| *t != id);
                self.model.close(id)
            }
            Msg::Split(axis) => {
                self.split_list.forget_width();
                let fx = self.model.split(axis);
                let jobs = Task::batch(fx.into_iter().map(|e| self.effect(e, ctx)));
                return Task::batch([jobs, self.restore()]);
            }
            Msg::Unsplit => {
                self.model.unsplit();
                return self.restore();
            }
            Msg::Zoom => {
                self.model.zoom();
                return self.restore();
            }
            Msg::AgentStarted(id, launch, r, at) => {
                return self.agent_started(id, launch, r, at, ctx);
            }
            Msg::EnvAnswer(id, seq, answer) => self.model.answer(id, seq, answer),
            Msg::Agent(id, run, seq, at, out) => {
                if let Out::Event(e) = &out {
                    self.first_values(id, run, e);
                }
                let sent = match &out {
                    Out::Sent(Ok(())) => Some(true),
                    Out::Sent(Err(_)) => Some(false),
                    _ => None,
                };
                let fx = self.model.agent_out(id, run, seq, at, out);
                match sent {
                    Some(true) => drop(self.unsent.remove(&id)),
                    Some(false) => self.give_back(id),
                    None => {}
                }
                fx
            }
            Msg::Permit(id, run, request_id, allowed) => {
                let now = Instant::now();
                self.model.permit(id, run, &request_id, allowed, now)
            }
            Msg::Answer(id, run, request_id, answer) => {
                self.model
                    .answer_card(id, run, &request_id, &answer, Instant::now())
            }
            Msg::Pick(id, label) => {
                self.model.pick(id, label);
                Vec::new()
            }
            Msg::Typed(id, text) => {
                self.model.type_answer(id, text);
                Vec::new()
            }
            Msg::GateNoticeClose => {
                self.model.gate_notice = None;
                Vec::new()
            }
            Msg::Toggle(id, entry) => self.model.toggle(id, entry),
            Msg::ToggleRun(id, first) => self.model.toggle_run(id, first),
            Msg::Gated(id, ids, found, lookup) => self.model.gated(id, &ids, found, lookup),
            Msg::Laid(id, rev, laid) => {
                let old = self.model.agent(id).map(|a| a.laid.clone());
                let fx = self.model.laid(id, rev, laid);
                let end = old.map_or_else(Task::none, |old| self.keep_place(id, &old));
                let jobs = Task::batch(fx.into_iter().map(|e| self.effect(e, ctx)));
                return Task::batch([jobs, end]);
            }
            Msg::Scrolled(id, v) if self.in_split(id) => {
                self.split_list.scrolled(v);
                let cols = view::columns(self.look, v.width);
                let fx = self.model.cols(id, cols);
                return Task::batch(fx.into_iter().map(|e| self.effect(e, ctx)));
            }
            Msg::Scrolled(id, v) => {
                let shown = self.model.active == Some(id);
                if shown {
                    self.follow = self.follows(v);
                }
                self.list.scrolled(v);
                let cols = view::columns(self.look, v.width);
                let fx = self.model.cols(id, cols);
                let jobs = Task::batch(fx.into_iter().map(|e| self.effect(e, ctx)));
                let half = self.list.row_height() / 2.0;
                if shown && self.follow && v.offset + v.height < v.content - half {
                    return Task::batch([jobs, self.show(id, None)]);
                }
                return jobs;
            }
            Msg::ToEnd(id) => return self.jump_to_end(id),
            Msg::Composer(id, action) => {
                self.composers.entry(id).or_default().perform(action);
                self.resuggest(id);
                Vec::new()
            }
            Msg::Slash(id, act) => return self.slash_msg(id, act),
            Msg::Paste(id) => return Self::paste(id, ctx),
            Msg::Pasted(id, got) => return self.pasted(id, got, ctx),
            Msg::PasteText(id, text) => {
                if let Some(text) = text.filter(|t| !t.is_empty()) {
                    let paste = text_editor::Action::Edit(text_editor::Edit::Paste(Arc::new(text)));
                    self.composers.entry(id).or_default().perform(paste);
                    self.resuggest(id);
                }
                Vec::new()
            }
            Msg::Unpaste(id) => {
                self.shots.remove(&id);
                self.asking = self.asking.filter(|t| *t != id);
                Vec::new()
            }
            Msg::UnpasteOne(id, ix) => {
                let left = self.shots.get_mut(&id).map_or(0, |s| {
                    if ix < s.len() {
                        s.remove(ix);
                    }
                    s.len()
                });
                if left == 0 {
                    self.shots.remove(&id);
                    self.asking = self.asking.filter(|t| *t != id);
                }
                Vec::new()
            }
            Msg::Cached(id, c) => {
                self.model.set_cache(id, c.map(|c| *c));
                Vec::new()
            }
            Msg::CacheResume(id) => {
                self.cache_asking = None;
                if let Some(at) = self.expired_cache(id) {
                    self.cache_ok.insert(id, at);
                }
                return self.guard_send(id, ctx);
            }
            Msg::CacheFresh(id) => return self.cache_fresh(id, ctx),
            Msg::LeasesLost(lost) => {
                let fx: Vec<_> = lost
                    .iter()
                    .flat_map(|(s, why)| self.model.lose(s, why))
                    .collect();
                return Task::batch(fx.into_iter().map(|e| self.effect(e, ctx)));
            }
            Msg::ShotSend(id) => {
                self.warned.insert(id);
                self.asking = None;
                return self.guard_send(id, ctx);
            }
            Msg::Send(id) => {
                let empty = self.composer_text(id).is_none_or(|t| t.trim().is_empty())
                    && self.shots_of(id).is_empty();
                if empty && let Some(fx) = self.model.push_queued(id) {
                    return Task::batch(fx.into_iter().map(|e| self.effect(e, ctx)));
                }
                return self.guard_send(id, ctx);
            }
            Msg::BranchChecked(id, text, r) => {
                self.checking.remove(&id);
                let (lead, fx) = self.model.branch_outcome(id, &r);
                let mut tasks: Vec<Task<Msg>> =
                    fx.into_iter().map(|e| self.effect(e, ctx)).collect();
                if let Some(l) = lead {
                    self.leads.insert(id, l);
                }
                self.checked.insert(id);
                let (typed, shots) = self.submitted.remove(&id).unzip();
                let shots = shots.unwrap_or_default();
                let clear = typed.is_none_or(|t| self.composer_text(id) == t);
                tasks.push(self.dispatch_with(id, &text, shots, clear, ctx));
                self.checked.remove(&id);
                return Task::batch(tasks);
            }
            Msg::Guarded(id, text, s) => match self.guards.scanned(id, &text, s) {
                Some(clean) if self.composer_text(id).as_deref() == Some(text.as_str()) => {
                    return self.dispatch(id, &clean, ctx);
                }
                _ => Vec::new(),
            },
            Msg::GuardStore(id) => {
                let (Some(values), Some(gate)) = (self.guards.store(id), ctx.gate.clone()) else {
                    return Task::none();
                };
                let session = self
                    .model
                    .agent(id)
                    .and_then(|a| a.session)
                    .map(|s| s.0.to_string());
                return ctx.pool.task(
                    move || gate.store_composer_secrets(session.as_deref(), &values),
                    move |r| {
                        Msg::GuardStored(id, r.unwrap_or_else(|| Err("the job was lost".into())))
                    },
                );
            }
            Msg::GuardStored(id, names) => match self.guards.stored(id, names) {
                Some(text) => return self.dispatch(id, &text, ctx),
                None => Vec::new(),
            },
            Msg::GuardMasked(id) => match self.guards.send_masked(id) {
                Some(text) => return self.dispatch(id, &text, ctx),
                None => Vec::new(),
            },
            Msg::GuardCancel(id) => {
                self.guards.cancel(id);
                Vec::new()
            }
            Msg::GuardLost(id) => {
                self.guards.cancel(id);
                self.model.note(id, SCAN_LOST.to_owned())
            }
            Msg::Stop(id) => self.model.stop(id),
            Msg::Interrupt(id) => self.model.interrupt(id),
            Msg::Escape(id) => {
                if self.guards.get(id).is_some() {
                    self.guards.cancel(id);
                    Vec::new()
                } else {
                    self.model.interrupt(id)
                }
            }
            Msg::StopCommand(id, entry) => return self.stop_command(id, entry, None, ctx),
            Msg::CheckCommand(id, entry) => return self.check_command(id, entry, ctx),
            Msg::CommandChecked(id, entry, r) => return self.command_checked(id, entry, r, ctx),
            Msg::CommandStopped(id, r) => match r {
                Ok(()) => Vec::new(),
                Err(why) => self.model.note(id, format!("Stop: {why}")),
            },
            Msg::ForceSend(id) => {
                let fx = self.model.interrupt(id);
                let mut tasks: Vec<Task<Msg>> =
                    fx.into_iter().map(|e| self.effect(e, ctx)).collect();
                tasks.push(self.guard_send(id, ctx));
                return Task::batch(tasks);
            }
            Msg::Learned(id, r) => {
                crate::wiring::index_vectors();
                crate::wiring::publish_team();
                match r {
                    Ok(pass) => self.model.learned(id, pass),
                    Err(e) => {
                        tracing::warn!("memory pass failed: {e}");
                        Vec::new()
                    }
                }
            }
            Msg::UndoPass(id, entry) => self.model.undo_pass(id, entry),
            Msg::PassUndone(id, entry, r) => self.model.pass_undone(id, entry, r),
            Msg::Finished(r) => {
                if let Err(e) = r {
                    tracing::warn!("session row not ended: {e}");
                }
                Vec::new()
            }
            Msg::Review(_) | Msg::Abandoned => Vec::new(),
            Msg::SecondOpinion(id) => match self.model.second_opinion(id) {
                Ok((fork, fx)) => {
                    self.composers.insert(fork, text_editor::Content::new());
                    fx
                }
                Err(why) => self.model.note(id, why.to_owned()),
            },
            Msg::Knob(id, knob, at) => {
                self.toggle_menu(id, choice::Chip::Knob(knob), at);
                Vec::new()
            }
            Msg::Menu(m) => self.menu_msg(m),
            Msg::ClipOpen(o) => {
                self.clip = Some(o);
                Vec::new()
            }
            Msg::Clip(m) => return self.clip_msg(m),
            Msg::SelectAll(on) => {
                self.select_all(on);
                Vec::new()
            }
            Msg::Retired(_, r) => {
                match r {
                    Ok(Retired::Kept(why)) => tracing::info!("worktree kept: {why}"),
                    Ok(Retired::Removed) => {}
                    Err(e) => tracing::warn!("worktree not retired: {e}"),
                }
                Vec::new()
            }
        };
        Task::batch(fx.into_iter().map(|e| self.effect(e, ctx)))
    }

    fn shell_started(&mut self, id: TabId, r: Result<Shared<term::Started>, String>) -> Task<Msg> {
        let started = match r.map(|s| s.take()) {
            Ok(Some(s)) => s,
            Ok(None) => return Task::none(),
            Err(e) => {
                self.model.shell_failed(id, e);
                return Task::none();
            }
        };
        let term::Started { handle, frames } = started;
        if !self.model.shell_ready(id, Arc::new(handle)) {
            return Task::none();
        }
        Task::run(term::frames(frames), move |f| Msg::Frame(id, f))
            .chain(Task::done(Msg::FramesEnded(id)))
    }

    fn agent_started(
        &mut self,
        id: TabId,
        launch: u64,
        r: Result<Shared<Started>, agent::Failed>,
        at: Instant,
        ctx: &Ctx<'_>,
    ) -> Task<Msg> {
        // A start the user stopped and then began again is superseded: its
        // session is torn down and its failure says nothing about the new one.
        let stale = self.model.superseded(id, launch);
        let opened = match r.map(|s| s.take()) {
            Ok(Some(Started::Opened(o))) => *o,
            Ok(Some(Started::Asked(p))) if stale => {
                return self.effect(Effect::Abandon(p), ctx);
            }
            Err(_) if stale => return Task::none(),
            Ok(Some(Started::Asked(p))) => {
                let fx = self.model.agent_asked(id, p);
                return Task::batch(fx.into_iter().map(|e| self.effect(e, ctx)));
            }
            Ok(None) => return Task::none(),
            Err(e) if e.cause == agent::Cause::WorktreeDeleted => {
                let fx = self.model.read_only(id);
                self.give_back(id);
                return Task::batch(fx.into_iter().map(|e| self.effect(e, ctx)));
            }
            Err(e) if e.cause == agent::Cause::Refused => {
                self.model.agent_refused(id, e.text);
                self.give_back(id);
                return Task::none();
            }
            Err(e) => {
                self.model.agent_failed(id, e.text);
                self.give_back(id);
                return Task::none();
            }
        };
        self.unsent.remove(&id);
        let Opened {
            session,
            recorder,
            task,
            workstream,
            opening,
            worktree,
            notices,
            notes,
            cwd,
        } = opened;
        let fresh = self.model.agent(id).is_some_and(|a| a.fresh);
        let own = worktree.as_ref().and_then(|w| w.branch.as_deref());
        if let Some(title) = fresh_title(fresh, task.as_deref(), own) {
            self.model.retitle(id, title);
        }
        if let Some(text) = opening
            && let Some(c) = self.composers.get_mut(&id)
            && c.text().trim().is_empty()
        {
            *c = text_editor::Content::with_text(&text);
        }
        let header = Header {
            task,
            workstream: workstream.or_else(|| own.map(str::to_owned)),
            started: Some(at),
            last: Some(at),
            ..Header::default()
        };
        let (link, rx) = AgentLink::new();
        let kept = recorder.clone();
        let ready = if stale {
            None
        } else {
            self.model.agent_ready(id, link, header, recorder)
        };
        let Some(run) = ready else {
            let (repo, gate) = (ctx.repo.clone(), ctx.gate.clone());
            let gone = move || {
                drop(session);
                if let (Some(r), Some(w)) = (repo, worktree) {
                    let _ = agent::retire(&r, gate.as_deref(), &w);
                }
            };
            return match kept {
                Some(r) => end_task(ctx, r, None, "closed before it started", gone),
                None => Task::perform(ctx.pool.run(gone), |_| ()).discard(),
            };
        };
        let mut told = Vec::new();
        if let Some(other) = self.crowded.remove(&id) {
            let place = cwd
                .strip_prefix(ctx.root)
                .unwrap_or(&cwd)
                .display()
                .to_string();
            told.extend(self.model.warn(id, crowded_line(&other, &place)));
        }
        self.model.set_cwd(id, cwd);
        if let Some(w) = worktree {
            self.model.set_worktree(id, w);
        }
        told.extend(self.model.notices(id, notices));
        told.extend(self.model.cache_read(id));
        for text in notes {
            told.extend(self.model.note(id, text));
        }
        let told = Task::batch(told.into_iter().map(|e| self.effect(e, ctx)));
        self.model.set_pid(id, session.pid());
        let pool = ctx.pool.clone();
        let drive = Task::run(agent::drive(session, rx, pool), move |(seq, at, out)| {
            Msg::Agent(id, run, seq, at, out)
        });
        Task::batch([told, drive])
    }

    fn shell_spec(&self, root: &std::path::Path, cells: Cells) -> Result<ShellSpec, String> {
        let program = self
            .env
            .shell
            .clone()
            .ok_or_else(|| "SHELL is not set".to_owned())?;
        let mut env = vec![("TERM".to_owned(), "xterm-256color".to_owned())];
        for (k, v) in [("PATH", &self.env.path), ("HOME", &self.env.home)] {
            if let Some(v) = v {
                env.push((k.to_owned(), v.to_string_lossy().into_owned()));
            }
        }
        env.push(("SHELL".to_owned(), program.to_string_lossy().into_owned()));
        Ok(ShellSpec {
            program,
            args: Vec::new(),
            cwd: root.to_owned(),
            env,
            cells,
            cell: term_view::cell(self.look),
        })
    }

    fn open_task(ctx: &Ctx<'_>, id: TabId, launch: u64, spec: AgentSpec) -> Task<Msg> {
        ctx.pool.task(
            move || (agent::open(spec).map(Shared::new), Instant::now()),
            move |r| {
                let (r, at) =
                    r.unwrap_or_else(|| (Err("the session job was lost".into()), Instant::now()));
                Msg::AgentStarted(id, launch, r, at)
            },
        )
    }

    fn continue_agent(
        &mut self,
        ctx: &Ctx<'_>,
        id: TabId,
        text: String,
        images: Vec<Attachment>,
    ) -> Task<Msg> {
        let gone = self.model.agent(id).and_then(|a| {
            let name = a.profile.as_deref();
            choice::is_removed(&self.launch.profiles, name).then(|| name.map(str::to_owned))
        });
        if let Some(name) = gone.flatten() {
            let why = format!(
                "profile {name} was removed; restore it in Settings → Agents or start a new session"
            );
            self.model.agent_failed(id, why);
            return Task::none();
        }
        let (Some(repo), Some(snapshot)) = (ctx.repo.clone(), ctx.snapshot.clone()) else {
            self.model
                .agent_failed(id, "the repository is not open yet".into());
            return Task::none();
        };
        let Some(a) = self.model.agent(id) else {
            return Task::none();
        };
        let Some(conversation) = a.resume_id.clone() else {
            let why = "the harness never named this conversation".into();
            self.model.agent_failed(id, why);
            return Task::none();
        };
        let Ok(cwd) = a.resume_cwd(ctx.root) else {
            let fx = self.model.read_only(id);
            return Task::batch(fx.into_iter().map(|e| self.effect(e, ctx)));
        };
        let resume = agent::Continue {
            conversation,
            session: a.session,
            cwd,
            text,
            fork: a.fork,
        };
        let profile = a.launch_profile.clone();
        let choice = self.model.spawning(id);
        let spec = AgentSpec {
            harness: self.harness.clone(),
            repo,
            snapshot,
            resolve: false,
            send_opening: true,
            title: self
                .model
                .tab(id)
                .map(|t| t.title.clone())
                .unwrap_or_default(),
            model: choice.model,
            mode: choice.mode,
            effort: choice.effort,
            profile,
            store_dir: ctx.store_dir.clone(),
            path_env: self.env.path.clone().unwrap_or_default(),
            mcp_command: self.env.mcp_command.clone(),
            now: time::OffsetDateTime::now_utc(),
            checkout: Checkout::Current,
            from_default: false,
            gate: ctx.gate.clone(),
            main_busy: None,
            live: self.model.live_sessions(),
            resume: Some(resume),
            mono: None,
            images,
        };
        Self::open_task(ctx, id, self.model.launch_of(id), spec)
    }

    fn start_effect(&mut self, ctx: &Ctx<'_>, id: TabId, resolve: bool) -> Task<Msg> {
        let launch = crate::views::monos::start::launch(&self.launch, self.mono_next.as_ref());
        self.model.set_choice(id, launch.choice());
        let name = launch.profile_name();
        let removed = choice::is_removed(&launch.profiles, name);
        if let Some(n) = name.filter(|_| removed) {
            let why = format!("profile {n} was removed; {REMOVED_HOW}");
            self.model.agent_failed(id, why);
            return Task::none();
        }
        let (Some(repo), Some(snapshot)) = (ctx.repo.clone(), ctx.snapshot.clone()) else {
            self.model
                .agent_failed(id, "the repository is not open yet".into());
            return Task::none();
        };
        if launch.profile.is_none() {
            let why = mono_agents::harness::profiles::NO_PROFILE.to_owned();
            self.model.agent_failed(id, why);
            return Task::none();
        }
        let tracked = snapshot.tracked();
        let handed = self.handed.take();
        let wanted = handed.unwrap_or(self.launch.checkout);
        let fresh = self.model.agent(id).is_some_and(|a| a.fresh);
        let title = self.model.tab(id).map(|t| t.title.clone());
        let profile = launch.profile.clone();
        self.model.set_profile(id, profile.clone());
        let mine = profile.as_ref().map_or("", |p| p.name.as_str());
        let crowded = (wanted == Checkout::Current && tracked && !resolve)
            .then(|| self.model.profile_in(ctx.root))
            .flatten()
            .filter(|p| !same_profile(Some(p), mine));
        if let Some(p) = &crowded {
            self.crowded.insert(id, p.clone());
        }
        let choice = self.model.spawning(id);
        let spec = AgentSpec {
            harness: self.harness.clone(),
            repo,
            snapshot,
            resolve,
            send_opening: !fresh,
            title: title.unwrap_or_default(),
            model: choice.model,
            mode: choice.mode,
            effort: choice.effort,
            profile,
            store_dir: ctx.store_dir.clone(),
            path_env: self.env.path.clone().unwrap_or_default(),
            mcp_command: self.env.mcp_command.clone(),
            now: time::OffsetDateTime::now_utc(),
            checkout: if crowded.is_some() {
                Checkout::Worktree
            } else if resolve || !tracked {
                Checkout::Current
            } else {
                wanted
            },
            from_default: handed == Some(Checkout::Worktree) && tracked && !resolve,
            gate: ctx.gate.clone(),
            main_busy: self.main_busy(ctx),
            live: self.model.live_sessions(),
            resume: None,
            images: Vec::new(),
            mono: self.mono_next.take(),
        };
        Self::open_task(ctx, id, self.model.launch_of(id), spec)
    }

    fn main_busy(&self, ctx: &Ctx<'_>) -> Option<String> {
        if ctx.dirty_buffers {
            return Some("an editor has unsaved changes".to_owned());
        }
        self.model
            .runs_in(ctx.root)
            .then(|| "a session runs in the main checkout".to_owned())
    }

    fn effect(&mut self, e: Effect, ctx: &Ctx<'_>) -> Task<Msg> {
        match e {
            Effect::StartShell(id) => {
                let spec = match self.shell_spec(ctx.root, self.cells) {
                    Ok(s) => s,
                    Err(why) => {
                        self.model.shell_failed(id, why);
                        return Task::none();
                    }
                };
                ctx.pool.task(
                    move || term::start(&spec, id).map(Shared::new),
                    move |r| {
                        let r = r.unwrap_or_else(|| Err("the terminal job was lost".into()));
                        Msg::ShellStarted(id, r)
                    },
                )
            }
            Effect::StartAgent { id, resolve } => self.start_effect(ctx, id, resolve),
            Effect::Continue { id, text, images } => {
                let task = self.continue_agent(ctx, id, text, images);
                let failed = self.model.agent(id).is_some_and(|a| {
                    matches!(
                        a.state,
                        model::RunState::Failed(_) | model::RunState::Refused(_)
                    )
                });
                if failed {
                    self.give_back(id);
                }
                task
            }
            Effect::Resume { id, paused, answer } => {
                let launch = self.model.launch_of(id);
                ctx.pool.task(
                    move || {
                        (
                            agent::resume(paused, answer).map(Shared::new),
                            Instant::now(),
                        )
                    },
                    move |r| {
                        let (r, at) = r.unwrap_or_else(|| {
                            (Err("the session job was lost".into()), Instant::now())
                        });
                        Msg::AgentStarted(id, launch, r, at)
                    },
                )
            }
            Effect::Abandon(paused) => ctx.pool.task(
                move || {
                    let why = "closed before it started".to_owned();
                    drop(agent::abandon(&paused, "closed before it started", why));
                },
                |_| Msg::Abandoned,
            ),
            Effect::Layout(job) => {
                let fit = transcript::prose::Fit::of(self.look);
                ctx.pool.task(
                    move || {
                        let laid =
                            transcript::layout_fit(&job.entries, &job.open, job.cols, Some(fit));
                        (job.id, job.rev, Arc::new(laid))
                    },
                    |r| match r {
                        Some((id, rev, laid)) => Msg::Laid(id, rev, laid),
                        None => Msg::Finished(Err("a layout job was lost".into())),
                    },
                )
            }
            Effect::Copy(text) => iced::clipboard::write(text),
            Effect::Finish {
                recorder,
                choice,
                model,
                outcome,
            } => {
                let stored = recorder.clone();
                end_task(ctx, recorder, model, outcome, move || {
                    if let Err(e) = stored.append_picks(&choice.picks()) {
                        tracing::warn!("session picks not stored: {:?}", e.kind());
                    }
                })
            }
            Effect::Decided {
                id,
                allowed,
                delivered,
                tool,
                summary,
                input,
            } => {
                let d = Decision {
                    allowed,
                    delivered,
                    tool,
                    summary,
                    input,
                };
                self.archive_decision(id, &d, ctx)
            }
            Effect::Cache { id, session } => {
                let Some(store) = crate::wiring::current().audit else {
                    return Task::none();
                };
                let pool = ctx.pool.clone();
                Task::perform(
                    async move {
                        pool.sleep(model::GATE_WAIT).await;
                        pool.run(move || store.cache(&session).ok().flatten()).await
                    },
                    move |c| Msg::Cached(id, c.flatten().map(Box::new)),
                )
            }
            Effect::Gateway {
                id,
                session,
                request_ids,
                lookup,
            } => {
                let Some(store) = crate::wiring::current().audit else {
                    let why = transcript::gate::NO_ARCHIVE.to_owned();
                    return Task::done(Msg::Gated(id, request_ids, Err(why), lookup));
                };
                let wait = (lookup == model::Lookup::TurnEnd).then_some(model::GATE_WAIT);
                let pool = ctx.pool.clone();
                let ids = request_ids.clone();
                Task::perform(
                    async move {
                        if let Some(d) = wait {
                            pool.sleep(d).await;
                        }
                        pool.run(move || transcript::gate::read(&store, &session, &ids))
                            .await
                    },
                    move |found| {
                        let found =
                            found.unwrap_or_else(|| Err(transcript::gate::STOPPED.to_owned()));
                        Msg::Gated(id, request_ids, found, lookup)
                    },
                )
            }
            Effect::Record { recorder, picks } => ctx.pool.task(
                move || {
                    if let Err(e) = recorder.append_picks(&picks) {
                        tracing::warn!("session picks not stored: {:?}", e.kind());
                    }
                },
                |_| Msg::Finished(Ok(true)),
            ),
            Effect::Learn(l) => {
                let (Some(repo), Some(store_dir)) = (ctx.repo.clone(), ctx.store_dir.clone())
                else {
                    tracing::warn!("memory pass skipped: no repository or store");
                    return Task::none();
                };
                let tab = l.tab;
                let job = agent::LearnJob {
                    harness: self.harness.clone(),
                    repo,
                    store_dir,
                    path_env: self.env.path.clone().unwrap_or_default(),
                    gate: ctx.gate.clone(),
                    learn: l,
                };
                ctx.pool.task(
                    move || {
                        let r = agent::learn(&job);
                        if let Some(w) = &job.learn.then_retire
                            && let Err(e) = agent::retire(&job.repo, job.gate.as_deref(), w)
                        {
                            tracing::warn!("worktree {} kept: {e}", w.path.display());
                        }
                        r
                    },
                    move |r| Msg::Learned(tab, r.unwrap_or_else(|| Err("the job was lost".into()))),
                )
            }
            Effect::UndoPass { id, entry, pass } => {
                let (db, repo) = (
                    ctx.db.clone(),
                    ctx.repo
                        .as_ref()
                        .and_then(|r| r.repo_row.as_ref())
                        .map(|r| r.id),
                );
                let Some(repo) = repo else {
                    return Task::done(Msg::PassUndone(id, entry, Err("no project".into())));
                };
                ctx.pool.task(
                    move || crate::views::memory::jobs::undo(db.as_deref(), repo, pass),
                    move |r| {
                        Msg::PassUndone(
                            id,
                            entry,
                            r.unwrap_or_else(|| Err("the job was lost".into())),
                        )
                    },
                )
            }
            Effect::Retire(w) => {
                let (Some(repo), gate) = (ctx.repo.clone(), ctx.gate.clone()) else {
                    tracing::warn!("worktree {} kept: no repository", w.path.display());
                    return Task::none();
                };
                let id = w.session;
                ctx.pool.task(
                    move || agent::retire(&repo, gate.as_deref(), &w),
                    move |r| Msg::Retired(id, r.unwrap_or_else(|| Err("the job was lost".into()))),
                )
            }
        }
    }

    pub(crate) fn end_all(&self) -> Vec<Arc<term::Ended>> {
        self.model
            .shells()
            .into_iter()
            .map(|h| {
                h.kill();
                h.ended()
            })
            .collect()
    }

    pub(crate) fn paste_into_shell(&mut self, text: &str) -> bool {
        let Some((id, bracketed)) = self.model.paste_target() else {
            return false;
        };
        self.model.select(id);
        self.model.set_focus(Focus::Terminal(id));
        self.offer(id, text.to_owned(), bracketed);
        true
    }

    fn offer(&mut self, id: TabId, text: String, bracketed: bool) {
        match grid::paste(&text, bracketed) {
            grid::Paste::Send(bytes) => self.model.key(id, bytes),
            grid::Paste::Refuse(lines) => {
                self.refused = Some(Refused {
                    tab: id,
                    text,
                    lines,
                });
            }
        }
    }

    fn refused_act(&mut self, act: RefusedAct) -> Task<Msg> {
        let Some(r) = self.refused.take() else {
            return Task::none();
        };
        match act {
            RefusedAct::FirstLine => self.model.key(r.tab, grid::first_line_bytes(&r.text)),
            RefusedAct::Run => self.model.key(r.tab, grid::run_bytes(&r.text)),
            RefusedAct::Copy => return iced::clipboard::write(r.text),
            RefusedAct::Dismiss => {}
        }
        Task::none()
    }

    fn stop_command(
        &mut self,
        id: TabId,
        entry: usize,
        found: Option<(u32, String)>,
        ctx: &Ctx<'_>,
    ) -> Task<Msg> {
        let Some((agent, command)) = self.model.running_command(id, entry) else {
            return Task::none();
        };
        let (known, told) = match found {
            Some((group, reason)) => (Some(group), model::stopped_by_check(&command, &reason)),
            None => (None, model::stopped_by_owner(&command)),
        };
        let fx = self.model.tell_agent(id, &told);
        let mut tasks: Vec<Task<Msg>> = fx.into_iter().map(|e| self.effect(e, ctx)).collect();
        tasks.push(ctx.pool.task(
            move || {
                use mono_agents::harness::watch;
                let group = match known {
                    Some(g) => g,
                    None => {
                        watch::find(agent, &command, &watch::all())
                            .ok_or("the command has ended already")?
                            .pgid
                    }
                };
                watch::stop(agent, group)
            },
            move |r| Msg::CommandStopped(id, r.unwrap_or_else(|| Err(JOB_LOST.into()))),
        ));
        Task::batch(tasks)
    }

    fn check_command(&mut self, id: TabId, entry: usize, ctx: &Ctx<'_>) -> Task<Msg> {
        let Some(c) = self.model.command_check(id, entry) else {
            let fx = self
                .model
                .note(id, "Check: this session cannot be copied yet".to_owned());
            return Task::batch(fx.into_iter().map(|e| self.effect(e, ctx)));
        };
        let path = self.env.path.clone().unwrap_or_default();
        let fx = self.model.note(id, model::CHECKING_NOTE.to_owned());
        let mut tasks: Vec<Task<Msg>> = fx.into_iter().map(|e| self.effect(e, ctx)).collect();
        tasks.push(ctx.pool.task(
            move || {
                use mono_agents::harness::{claude, watch};
                let runner = claude::one_shot(&path, &c.config_dir)
                    .ok_or("claude is not on PATH or the profile has no absolute directory")?;
                let (pgid, tree) = watch::look(c.pid, &c.command)?;
                let verdict = watch::ask(&watch::Check {
                    runner: &runner,
                    cwd: &c.cwd,
                    conversation: &c.conversation,
                    model: c.model.as_deref(),
                    command: &c.command,
                    tree: &tree,
                })?;
                Ok((pgid, verdict))
            },
            move |r| Msg::CommandChecked(id, entry, r.unwrap_or_else(|| Err(JOB_LOST.into()))),
        ));
        Task::batch(tasks)
    }

    fn command_checked(
        &mut self,
        id: TabId,
        entry: usize,
        r: Result<(u32, mono_agents::harness::watch::Verdict), String>,
        ctx: &Ctx<'_>,
    ) -> Task<Msg> {
        let fx = match r {
            Err(why) => self.model.note(id, format!("Check failed: {why}")),
            Ok((_, v)) if !v.stuck => self
                .model
                .note(id, format!("Check: working — {}", v.reason)),
            Ok((pgid, v)) => {
                let fx = self.model.note(
                    id,
                    format!("Check: stuck — {} Stopping the command.", v.reason),
                );
                let mut tasks: Vec<Task<Msg>> =
                    fx.into_iter().map(|e| self.effect(e, ctx)).collect();
                tasks.push(self.stop_command(id, entry, Some((pgid, v.reason)), ctx));
                return Task::batch(tasks);
            }
        };
        Task::batch(fx.into_iter().map(|e| self.effect(e, ctx)))
    }

    pub(crate) fn paste_when_ready(&mut self, text: String, pool: &Pool) -> Task<Msg> {
        let Some(id) = self.model.active else {
            return Task::none();
        };
        self.queued.insert(id, text);
        Task::perform(pool.sleep(QUEUE_WAIT), move |()| Msg::PasteTimeout(id))
    }

    fn deliver(&mut self, id: TabId, f: &GridSnap) {
        let ready = |t: &String| f.bracketed || !t.contains(['\n', '\r']);
        if self.queued.get(&id).is_some_and(ready)
            && let Some(t) = self.queued.remove(&id)
        {
            self.offer(id, t, f.bracketed);
        }
    }

    pub(crate) fn zoomed(&self) -> bool {
        self.model.zoomed
    }

    pub(crate) fn terminal_focused(&self) -> bool {
        self.model.focused_shell().is_some()
    }
}

pub(crate) type Parked = (
    Option<crate::views::monos::start::MonoStart>,
    Option<Checkout>,
);

pub(crate) fn crowded_line(other: &str, place: &str) -> String {
    format!("main checkout has a live {other} session; started in worktree {place}")
}

fn at_end(text: &str) -> text_editor::Content {
    let mut content = text_editor::Content::with_text(text);
    content.perform(text_editor::Action::Move(text_editor::Motion::DocumentEnd));
    content
}

pub(crate) fn same_profile(tab: Option<&str>, window: &str) -> bool {
    tab.map(str::trim) == Some(window.trim())
}

#[cfg(test)]
mod tests;
