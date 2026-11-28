pub(crate) mod agent;
mod archive;
pub(crate) mod cache;
pub(crate) mod choice;
pub(crate) mod clip_menu;
mod commands;
mod composer;
mod effects;
pub(crate) mod gate;
pub(crate) mod grid;
pub(crate) mod guard;
mod launch;
pub(crate) mod model;
mod msg;
mod place;
pub(crate) mod resolve;
mod select;
mod send;
mod shell;
pub(crate) mod slash;
mod tab_state;
pub(crate) mod term;
mod term_view;
pub(crate) mod transcript;
pub(crate) mod view;

#[cfg(test)]
pub(crate) use launch::crowded_line;
pub(crate) use launch::{Launch, Parked};
pub(crate) use msg::{Msg, Refused, RefusedAct};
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

use iced::Task;
use iced::widget::text_editor;
use mono_agents::harness::Harness;
use mono_agents::harness::models::ModelChoices;
use mono_agents::policy::Gatekeeper;
use mono_agents::session_checkout::Retired;
use mono_core::events::Bus;
use mono_core::settings::Checkout;
use mono_git::state::Snapshot;

use self::agent::Out;
use self::grid::Cells;
use self::model::{Effect, SessionModel, TabId};
use crate::pool::Pool;
use crate::theme::Look;
use crate::views::repo::jobs;
use crate::widgets::virtual_list::VirtualList;
use crate::wiring::{AgentWiring, Ties};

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

#[derive(Clone, Debug, Default)]
pub(crate) struct SessionEnv {
    pub(crate) shell: Option<PathBuf>,
    pub(crate) path: Option<OsString>,
    pub(crate) home: Option<OsString>,
    pub(crate) mcp_command: Option<PathBuf>,
}

pub(crate) fn shell_name(shell: Option<&std::path::Path>) -> String {
    shell
        .and_then(|p| p.file_name())
        .map_or_else(|| "shell".to_owned(), |n| n.to_string_lossy().into_owned())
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

pub(crate) struct SessionView {
    pub(crate) model: SessionModel,
    env: SessionEnv,
    harness: Arc<dyn Harness>,
    wiring: AgentWiring,
    bus: Bus,
    launch: Launch,
    list: VirtualList,
    split_list: VirtualList,
    states: HashMap<TabId, tab_state::TabState>,
    guards: guard::Guards,
    choices: Option<Result<ModelChoices, String>>,
    menu: Option<choice::Open>,
    slash: Option<slash::Suggest>,
    asking: Option<TabId>,
    cache_asking: Option<TabId>,
    follow: bool,
    cells: Cells,
    look: Look,
    copied: Option<(TabId, usize, String)>,
    fills: Vec<(choice::Knob, String)>,
    proposed: choice::Choice,
    mono_next: Option<crate::views::monos::start::MonoStart>,
    handed: Option<Checkout>,
    parked: Option<(TabId, Parked)>,
    pub(crate) refused: Option<Refused>,
    clip: Option<crate::widgets::clip::Open<clip_menu::Pick>>,
    all: (TabId, u64),
    window: Option<String>,
}

impl SessionView {
    pub(crate) fn new(
        project: &str,
        env: SessionEnv,
        harness: Arc<dyn Harness>,
        (wiring, bus): (AgentWiring, Bus),
    ) -> Self {
        let shell = shell_name(env.shell.as_deref());
        Self {
            model: SessionModel::new(project, &shell),
            env,
            harness,
            wiring,
            bus,
            launch: Launch::default(),
            list: VirtualList::token(TRANSCRIPT_LIST, transcript::pitch).tracking_width(),
            split_list: VirtualList::token(SPLIT_LIST, transcript::pitch).tracking_width(),
            states: HashMap::new(),
            guards: guard::Guards::default(),
            choices: None,
            menu: None,
            slash: None,
            asking: None,
            cache_asking: None,
            follow: true,
            cells: START_CELLS,
            look: Look::DEFAULT,
            copied: None,
            fills: Vec::new(),
            proposed: choice::Choice::default(),
            mono_next: None,
            handed: None,
            parked: None,
            refused: None,
            clip: None,
            all: (0, 0),
            window: None,
        }
    }

    fn ties(&self, ctx: &Ctx<'_>) -> Ties {
        Ties {
            wiring: self.wiring.clone(),
            bus: self.bus.clone(),
            pool: ctx.pool.clone(),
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

    #[cfg(test)]
    pub(crate) fn seat_agent(
        &mut self,
        header: model::Header,
        profile: Option<&str>,
        events: Vec<mono_agents::harness::SessionEvent>,
    ) -> TabId {
        let Effect::StartAgent { id, .. } = self.model.start_agent(self.harness.name(), false)
        else {
            unreachable!("start_agent starts an agent")
        };
        self.set_composer(id, text_editor::Content::new());
        let profile = profile.map(|name| mono_agents::harness::Profile {
            name: name.to_owned(),
            config_dir: std::path::PathBuf::from("/srv/cfg"),
            git: None,
        });
        self.model.set_profile(id, profile);
        let run = self
            .model
            .agent_ready(id, agent::AgentLink::new().0, header, None);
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
        self.wiring.note_model(model);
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

    pub(crate) fn update(&mut self, msg: Msg, ctx: &Ctx<'_>) -> Task<Msg> {
        let before = self.model.active;
        let done = self.apply(msg, ctx);
        let source = self.shown_after(before);
        Task::batch([done, source])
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
                if let Some(text) = self.states.get_mut(&id).and_then(|s| s.queued.take()) {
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
                self.forget(id);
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
                    Some(true) => {
                        if let Some(s) = self.states.get_mut(&id) {
                            s.unsent = None;
                        }
                    }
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
                self.composer_mut(id).perform(action);
                self.resuggest(id);
                Vec::new()
            }
            Msg::Slash(id, act) => return self.slash_msg(id, act),
            Msg::Paste(id) => return Self::paste(id, ctx),
            Msg::Pasted(id, got) => return self.pasted(id, got, ctx),
            Msg::PasteText(id, text) => {
                if let Some(text) = text.filter(|t| !t.is_empty()) {
                    let paste = text_editor::Action::Edit(text_editor::Edit::Paste(Arc::new(text)));
                    self.composer_mut(id).perform(paste);
                    self.resuggest(id);
                }
                Vec::new()
            }
            Msg::Unpaste(id) => {
                if let Some(s) = self.states.get_mut(&id) {
                    s.shots.clear();
                }
                self.asking = self.asking.filter(|t| *t != id);
                Vec::new()
            }
            Msg::UnpasteOne(id, ix) => {
                let left = self.states.get_mut(&id).map_or(0, |s| {
                    if ix < s.shots.len() {
                        s.shots.remove(ix);
                    }
                    s.shots.len()
                });
                if left == 0 {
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
                    self.state(id).cache_ok = Some(at);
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
                self.state(id).warned = true;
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
                if let Some(s) = self.states.get_mut(&id) {
                    s.checking = false;
                }
                let (lead, fx) = self.model.branch_outcome(id, &r);
                let mut tasks: Vec<Task<Msg>> =
                    fx.into_iter().map(|e| self.effect(e, ctx)).collect();
                if self.model.tab(id).is_some() {
                    let state = self.state(id);
                    if let Some(l) = lead {
                        state.lead = Some(l);
                    }
                    state.checked = true;
                }
                let (typed, shots) = self
                    .states
                    .get_mut(&id)
                    .and_then(|s| s.submitted.take())
                    .unzip();
                let shots = shots.unwrap_or_default();
                let clear = typed.is_none_or(|t| self.composer_text(id) == t);
                tasks.push(self.dispatch_with(id, &text, shots, clear, ctx));
                if let Some(s) = self.states.get_mut(&id) {
                    s.checked = false;
                }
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
                self.ties(ctx).learned();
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
                    self.set_composer(fork, text_editor::Content::new());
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
}

pub(crate) fn same_profile(tab: Option<&str>, window: &str) -> bool {
    tab.map(str::trim) == Some(window.trim())
}

#[cfg(test)]
mod tests;
