use std::path::{Path, PathBuf};
use std::sync::Arc;

use iced::keyboard::key::Named;
use iced::widget::text::Wrapping;
use iced::widget::text_editor::{self, Binding, KeyPress};
use iced::widget::{column, container, row, space};
use iced::{Element, Length};
use mono_agents::audit::AuditStore;
use mono_agents::harness::claude::{ClaudeHarness, Sandbox, Sandboxed};
use mono_agents::harness::models::ModelChoices;

use mono_agents::harness::{
    Harness, Profile, Replayed, Session, SpawnError, SpawnSpec, profiles, transcript,
};
use mono_agents::policy::Gatekeeper;
use mono_agents::session_checkout as checkout;
pub(crate) use mono_agents::session_checkout::Retired;
use mono_core::domain::{RepoId, SessionId};
use mono_core::settings::{AgentSettings, Checkout, Chosen, Setting, Settings};
use mono_core::store::{Store, sessions};

use super::jobs;
use super::sessions::{Facet, Filter, SessionRow, values};
use crate::icons::ui::{self as icons, Ui};
use crate::kit;
use crate::kit::avatar::{self, Face};
use crate::layout::elide_to;
use crate::theme::{self, Look, color};
use crate::views::repo::chrome::ui_width;
use crate::views::session::choice::Knob;
use crate::views::session::model::{Live, Origin, TabId, describe};
use crate::views::session::{Launch, state_word};
use crate::widgets::menu::{self, Item, Nav, Placement};
use crate::wiring::AgentWiring;

#[derive(Debug)]
pub(crate) struct Unavailable(pub(crate) String);

impl Harness for Unavailable {
    fn name(&self) -> &'static str {
        ClaudeHarness.name()
    }

    fn spawn(&self, _: SpawnSpec<'_>) -> Result<Session, SpawnError> {
        Err(SpawnError::Start {
            harness: ClaudeHarness.name(),
            reason: self.0.clone(),
        })
    }
}

pub(crate) fn sandbox(w: &AgentWiring, exe: Option<&Path>) -> Result<Sandbox, String> {
    let gate = w
        .gate
        .clone()
        .ok_or("the policy gatekeeper is not running")?;
    let monochrome = exe.ok_or("the monochrome binary is not known")?;
    Ok(Sandbox {
        monochrome: monochrome.to_owned(),
        socket: w.socket.clone(),
        gate: Some(gate),
        home: w.home.clone(),
        scan: true,
    })
}

pub(crate) fn harness(w: &AgentWiring, exe: Option<&Path>) -> Arc<dyn Harness> {
    match sandbox(w, exe) {
        Ok(sb) => Arc::new(Sandboxed(sb)),
        Err(why) => Arc::new(Unavailable(why)),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Chip {
    Model,
    Checkout,
    Filter,
    Row(SessionId),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Pick {
    Model(Option<String>),
    Checkout(Checkout),
    Filter(Facet, Option<String>),
    Archived,
    Rename(SessionId),
    Archive(SessionId, bool),
    Delete(SessionId),
    Refresh,
    Nothing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RowKey {
    Tab(TabId),
    Stored(SessionId),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Stored {
    pub(crate) listed: sessions::Listed,
    pub(crate) about: RowAbout,
    pub(crate) age: String,
    pub(crate) audited: Option<u64>,
    pub(crate) worktree: Option<String>,
    pub(crate) kept: Option<checkout::Kept>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct RowAbout {
    pub(crate) text: Option<String>,
    pub(crate) branch: Option<String>,
}

const ABOUT_CAP: u64 = 256 * 1024;

fn row_about(
    l: &sessions::Listed,
    a: Option<&sessions::About>,
    (dir, known): (Option<&Path>, Option<&str>),
) -> RowAbout {
    let own = l.worktree.is_some() || l.removed_worktree.is_some();
    let branch = match a {
        Some(a) if own => a
            .worktree_branch
            .clone()
            .or_else(|| Some("detached".into())),
        _ => l.branch.clone(),
    };
    let sent = match (a, dir, known) {
        (Some(a), _, Some(k)) if a.task.is_none() => vec![k.to_owned()],
        (Some(a), Some(d), None) if a.task.is_none() => {
            let read = transcript::first_sent(d, &a.transcript_path, ABOUT_CAP, 3);
            read.unwrap_or_default()
        }
        _ => Vec::new(),
    };
    let task = a
        .and_then(|a| a.task.clone())
        .map(|t| l.title.clone().unwrap_or(t));
    let text = describe(task.as_deref(), &sent);
    RowAbout { text, branch }
}

impl Loaded {
    pub(crate) fn known(&self) -> std::collections::HashMap<SessionId, String> {
        let found = self.stored.iter();
        found
            .filter_map(|s| Some((s.listed.id, s.about.text.clone()?)))
            .collect()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Loaded {
    pub(crate) profiles: Vec<Profile>,
    pub(crate) chosen: Chosen,
    pub(crate) checkout: Checkout,
    pub(crate) stored: Vec<Stored>,
    pub(crate) remote: Vec<mono_core::store::shares::RemoteSession>,
    pub(crate) places: super::remote::Placed,
    pub(crate) tenants: Vec<(String, String)>,
    pub(crate) error: Option<String>,
}

#[derive(Clone, Debug)]
pub(crate) enum Msg {
    Press,
    New,
    Cancel,
    Prompt(text_editor::Action),
    Chip(Chip, (f32, f32)),
    Menu(menu::Msg<Pick>),
    Models(u64, Result<ModelChoices, String>),
    Loaded(u64, Arc<Loaded>),
    Saved(Save, Result<(), String>),
    Row(RowKey),
    Replayed(SessionId, String, Result<Arc<Vec<Replayed>>, String>),
    Drop(SessionId),
    Dropped(SessionId, Result<Retired, String>),
    RowMenu(SessionId, (f32, f32)),
    RenameEdit(String),
    RenameDone(bool),
    Changed(Result<(), String>),
    DeleteAnswer(bool),
    Deleted(SessionId, Result<Retired, String>),
    Remote(super::remote::Act),
    Continued(String, Result<Arc<mono_sync::control::Continued>, String>),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Open {
    pub(crate) chip: Chip,
    pub(crate) at: (f32, f32),
    pub(crate) nav: Nav,
}

#[derive(Debug, Default)]
pub(crate) struct Card {
    pub(crate) prompt: text_editor::Content,
}

#[derive(Debug, Default)]
pub(crate) struct Start {
    pub(crate) open: Option<Open>,
    pub(crate) card: Option<Card>,
    pub(crate) filter: Filter,
    pub(crate) pending: Option<(TabId, String)>,
    pub(crate) models: Option<Result<ModelChoices, String>>,
    models_seq: u64,
    pub(crate) loaded: Arc<Loaded>,
    load_seq: u64,
    knob_load: u64,
    pub(crate) notice: Option<String>,
    pub(crate) offer_current: bool,
    pub(crate) confirm_drop: Option<(SessionId, checkout::Kept)>,
    pub(crate) remote: super::remote::Picks,
    pub(crate) renaming: Option<(SessionId, String)>,
    pub(crate) deleting: Option<Deleting>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Deleting {
    pub(crate) id: SessionId,
    pub(crate) title: String,
    pub(crate) worktree: Option<PathBuf>,
    pub(crate) kept: Option<checkout::Kept>,
}

pub(crate) const RENAME_ID: &str = "repo-session-rename";
pub(crate) const CLOSE_TAB_FIRST: &str = "Close its tab first";
pub(crate) const STOP_FIRST: &str = "Stop the agent first";

impl Start {
    pub(crate) fn next_load(&mut self) -> u64 {
        self.load_seq += 1;
        self.load_seq
    }

    pub(crate) fn next_knob_load(&mut self) -> u64 {
        self.knob_load = self.next_load();
        self.knob_load
    }

    pub(crate) fn loaded(&mut self, seq: u64, l: Arc<Loaded>) -> bool {
        if seq != self.load_seq {
            return false;
        }
        let listed = |id: &SessionId| l.stored.iter().any(|s| s.listed.id == *id);
        let asked = self.confirm_drop.as_ref().map(|(id, _)| id);
        if seq != self.knob_load || !asked.is_some_and(listed) {
            self.confirm_drop = None;
        }
        self.loaded = l;
        true
    }

    pub(crate) fn next_models(&mut self) -> u64 {
        self.models_seq += 1;
        self.models_seq
    }

    pub(crate) fn models_read(&mut self, seq: u64, r: Result<ModelChoices, String>) -> bool {
        if seq != self.models_seq {
            return false;
        }
        self.models = Some(r);
        true
    }

    pub(crate) fn launch(&self) -> Launch {
        let l = &self.loaded;
        let profile = l
            .chosen
            .profile
            .as_deref()
            .and_then(|n| l.profiles.iter().find(|p| p.name == n))
            .or_else(|| l.profiles.first())
            .cloned();
        Launch {
            model: l.chosen.model.clone(),
            profile,
            checkout: l.checkout,
            mode: l.chosen.mode.clone(),
            effort: l.chosen.effort.clone(),
            profiles: l.profiles.clone(),
            bypass: l.chosen.bypass,
        }
    }

    pub(crate) fn fill(&self, values: Vec<(Knob, String)>) -> Option<Save> {
        let open: Vec<(Knob, String)> = values
            .into_iter()
            .filter(|(k, _)| fillable(&self.loaded.chosen, *k))
            .collect();
        (!open.is_empty()).then_some(Save::Fill(open))
    }

    pub(crate) fn set_knob(&mut self, knob: Knob, value: Option<String>) -> Save {
        let chosen = &mut Arc::make_mut(&mut self.loaded).chosen;
        chosen.unset.retain(|s| *s != setting(knob));
        match knob {
            Knob::Model => {
                chosen.model.clone_from(&value);
                Save::Model(value)
            }
            Knob::Mode => {
                chosen.mode.clone_from(&value);
                Save::Mode(value)
            }
            Knob::Effort => {
                chosen.effort.clone_from(&value);
                Save::Effort(value)
            }
        }
    }

    pub(crate) fn origin(&self, id: SessionId) -> Origin {
        let l = &self.loaded;
        let Some(row) = l.stored.iter().find(|s| s.listed.id == id) else {
            return Origin::default();
        };
        let profile = row.listed.profile.as_deref().map(|n| {
            let stored = l.profiles.iter().find(|p| p.name == n);
            stored.cloned().unwrap_or_else(|| Profile {
                name: n.to_owned(),
                config_dir: PathBuf::new(),
                git: None,
            })
        });
        Origin {
            cwd: row.listed.worktree.clone(),
            gone: row.listed.removed_worktree.clone(),
            profile,
        }
    }

    pub(crate) fn pick(&mut self, p: &Pick) -> Option<Save> {
        let chosen = &mut Arc::make_mut(&mut self.loaded).chosen;
        self.open = None;
        match p {
            Pick::Model(m) => {
                chosen.model.clone_from(m);
                Some(Save::Model(m.clone()))
            }
            Pick::Checkout(c) => {
                Arc::make_mut(&mut self.loaded).checkout = *c;
                self.offer_current = false;
                Some(Save::Checkout(*c))
            }
            Pick::Filter(f, v) => {
                self.filter.set(*f, v.clone());
                None
            }
            Pick::Archived => {
                self.filter.archived = !self.filter.archived;
                None
            }
            Pick::Rename(_)
            | Pick::Archive(..)
            | Pick::Delete(_)
            | Pick::Refresh
            | Pick::Nothing => None,
        }
    }

    pub(crate) fn toggle_card(&mut self) -> bool {
        self.open = None;
        self.card = match self.card.take() {
            Some(_) => None,
            None => Some(Card::default()),
        };
        self.card.is_some()
    }

    pub(crate) fn escape(&mut self) -> bool {
        if self.open.take().is_some()
            || self.renaming.take().is_some()
            || self.deleting.take().is_some()
        {
            return true;
        }
        self.card.take().is_some()
    }

    pub(crate) fn take_prompt(&mut self) -> String {
        let card = self.card.take().unwrap_or_default();
        card.prompt.text().trim().to_owned()
    }

    pub(crate) fn toggle(&mut self, chip: Chip, at: (f32, f32)) {
        self.open = match &self.open {
            Some(o) if o.chip == chip => None,
            _ => Some(Open {
                chip,
                at,
                nav: Nav::default(),
            }),
        };
    }

    pub(crate) fn model_label(&self) -> String {
        let m = self.loaded.chosen.model.clone();
        m.unwrap_or_else(|| NO_MODEL.to_owned())
    }

    pub(crate) fn checkout_label(&self) -> String {
        checkout_word(self.loaded.checkout).to_owned()
    }

    pub(crate) fn items(&self, rows: &[SessionRow]) -> Option<Vec<Item<Pick, ()>>> {
        let open = self.open.as_ref()?;
        Some(match open.chip {
            Chip::Model => self.model_items(),
            Chip::Checkout => self.checkout_items(),
            Chip::Filter => self.filter_items(rows),
            Chip::Row(id) => row_items(id, rows),
        })
    }

    pub(crate) fn ask_delete(&mut self, id: SessionId, rows: &[SessionRow]) {
        let stored = self.loaded.stored.iter().find(|s| s.listed.id == id);
        let title = rows
            .iter()
            .find(|r| r.session == Some(id))
            .map_or_else(|| title(None), |r| r.title.clone());
        self.deleting = Some(Deleting {
            id,
            title,
            worktree: stored.and_then(|s| s.listed.worktree.clone()),
            kept: stored.and_then(|s| s.kept.clone()),
        });
    }

    fn filter_items(&self, rows: &[SessionRow]) -> Vec<Item<Pick, ()>> {
        let archived = Item::act(super::sessions::ARCHIVED_FILTER, Pick::Archived)
            .checked(self.filter.archived);
        [archived, Item::Sep]
            .into_iter()
            .chain(self.facet_items(rows))
            .collect()
    }

    fn facet_items(&self, rows: &[SessionRow]) -> Vec<Item<Pick, ()>> {
        Facet::ALL
            .iter()
            .map(|f| {
                let on = self.filter.get(*f);
                let any = Item::act("Any", Pick::Filter(*f, None)).checked(on.is_none());
                let mut sub = vec![any];
                for v in values(rows, *f) {
                    let checked = on == Some(v.as_str());
                    let pick = Pick::Filter(*f, Some(v.clone()));
                    sub.push(Item::act(v, pick).checked(checked));
                }
                Item::sub(f.title(), sub)
            })
            .collect()
    }

    fn checkout_items(&self) -> Vec<Item<Pick, ()>> {
        [Checkout::Worktree, Checkout::Current]
            .into_iter()
            .map(|c| {
                let on = self.loaded.checkout == c;
                Item::act(checkout_word(c), Pick::Checkout(c)).checked(on)
            })
            .collect()
    }

    fn model_items(&self) -> Vec<Item<Pick, ()>> {
        let chosen = self.loaded.chosen.model.as_deref();
        let mut items = Vec::new();
        match &self.models {
            Some(Ok(c)) => {
                let mut names = c.aliases.clone();
                if let Some(m) = chosen.filter(|m| !names.iter().any(|n| n == m)) {
                    names.push(m.to_owned());
                }
                for n in names {
                    let on = chosen == Some(n.as_str());
                    items.push(Item::act(n.clone(), Pick::Model(Some(n))).checked(on));
                }
            }
            Some(Err(e)) => items.push(Item::act("Models unavailable", Pick::Nothing).disabled(e)),
            None => items.push(Item::act("Reading models…", Pick::Nothing).disabled("")),
        }
        items.push(Item::Sep);
        items.push(Item::act("Refresh models", Pick::Refresh));
        items
    }
}

fn row_items(id: SessionId, rows: &[SessionRow]) -> Vec<Item<Pick, ()>> {
    let row = rows.iter().find(|r| r.session == Some(id));
    let open = row.is_some_and(|r| matches!(r.key, RowKey::Tab(_)));
    let working = row.is_some_and(|r| r.working);
    let archived = row.is_some_and(|r| r.archived);
    let word = if archived { "Unarchive" } else { "Archive" };
    let mut archive = Item::act(word, Pick::Archive(id, !archived));
    let mut delete = Item::act("Delete…", Pick::Delete(id)).danger();
    if working {
        archive = archive.disabled(STOP_FIRST);
        delete = delete.disabled(STOP_FIRST);
    } else if open {
        delete = delete.disabled(CLOSE_TAB_FIRST);
    }
    vec![
        Item::act("Rename", Pick::Rename(id)),
        archive,
        Item::Sep,
        delete,
    ]
}

pub(crate) fn checkout_word(c: Checkout) -> &'static str {
    match c {
        Checkout::Worktree => "Own worktree",
        Checkout::Current => "Current checkout",
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Save {
    Model(Option<String>),
    Mode(Option<String>),
    Effort(Option<String>),
    Checkout(Checkout),
    Fill(Vec<(Knob, String)>),
}

pub(crate) fn save(db: &Path, repo: RepoId, what: &Save) -> Result<(), String> {
    let s = jobs::open_settings_at(db).ok_or("the settings cannot be opened")?;
    let r = match what {
        Save::Model(m) => AgentSettings::choose_model(&s, repo, m.as_deref()),
        Save::Mode(m) => AgentSettings::choose_mode(&s, repo, m.as_deref()),
        Save::Effort(e) => AgentSettings::choose_effort(&s, repo, e.as_deref()),
        Save::Checkout(c) => AgentSettings::choose_checkout(&s, repo, *c),
        Save::Fill(values) => fill(&s, repo, values),
    };
    r.map_err(mono_core::err::text)
}

fn fill(s: &Settings, repo: RepoId, values: &[(Knob, String)]) -> mono_core::settings::Result<()> {
    let chosen = AgentSettings::chosen(s, repo)?;
    for (k, v) in values.iter().filter(|(k, _)| fillable(&chosen, *k)) {
        let v = Some(v.as_str());
        match k {
            Knob::Model => AgentSettings::choose_model(s, repo, v),
            Knob::Mode => AgentSettings::choose_mode(s, repo, v),
            Knob::Effort => AgentSettings::choose_effort(s, repo, v),
        }?;
    }
    Ok(())
}

fn fillable(c: &Chosen, k: Knob) -> bool {
    let value = match k {
        Knob::Model => &c.model,
        Knob::Mode => &c.mode,
        Knob::Effort => &c.effort,
    };
    value.is_none() && !c.is_unset(setting(k))
}

fn setting(k: Knob) -> Setting {
    match k {
        Knob::Model => Setting::AgentModel,
        Knob::Mode => Setting::AgentMode,
        Knob::Effort => Setting::AgentEffort,
    }
}

pub(crate) struct LoadSpec {
    pub(crate) db: Option<PathBuf>,
    pub(crate) repo: Option<RepoId>,
    pub(crate) session: Option<Arc<jobs::Session>>,
    pub(crate) audit: Option<Arc<AuditStore>>,
    pub(crate) gate: Option<Arc<Gatekeeper>>,
    pub(crate) now: i64,
    pub(crate) known: std::collections::HashMap<SessionId, String>,
    pub(crate) sync: Option<PathBuf>,
    pub(crate) home: profiles::Home,
}

type Rows = Vec<(sessions::Listed, Option<sessions::About>)>;

fn stored_rows(spec: &LoadSpec, repo: RepoId) -> Result<Rows, String> {
    let read = |s: &Store| -> Result<Rows, String> {
        let rows = sessions::for_repo(s.conn(), repo).map_err(mono_core::err::text)?;
        let about = |l: &sessions::Listed| sessions::about(s.conn(), l.id).ok().flatten();
        Ok(rows
            .into_iter()
            .map(|l| {
                let a = about(&l);
                (l, a)
            })
            .collect())
    };
    if let Some(r) = spec
        .session
        .as_ref()
        .and_then(|s| jobs::with_store(s, read))
    {
        return r;
    }
    let db = spec.db.as_deref().ok_or("no store")?;
    let store = jobs::open_store_at(db).ok_or("the store cannot be opened")?;
    read(&store)
}

pub(crate) fn load(spec: &LoadSpec) -> Loaded {
    let mut out = Loaded::default();
    let mut errors = Vec::new();
    let settings = spec.db.as_deref().and_then(jobs::open_settings_at);
    let lines = settings
        .as_ref()
        .map(AgentSettings::profiles)
        .transpose()
        .unwrap_or_else(|e| {
            errors.push(format!("profiles: {e}"));
            None
        });
    out.profiles = profiles::from_lines(&lines.unwrap_or_default());
    if let (Some(s), Some(repo)) = (&settings, spec.repo) {
        match AgentSettings::chosen(s, repo) {
            Ok(c) => out.chosen = c,
            Err(e) => errors.push(format!("chosen model: {e}")),
        }
        match AgentSettings::checkout(s, repo) {
            Ok(c) => out.checkout = c,
            Err(e) => errors.push(format!("checkout: {e}")),
        }
    }
    let listed = match spec.repo.map(|r| stored_rows(spec, r)) {
        Some(Ok(l)) => l,
        Some(Err(e)) => {
            errors.push(format!("sessions: {e}"));
            Vec::new()
        }
        None => Vec::new(),
    };
    let dir = spec.db.as_deref().and_then(Path::parent);
    let ended: Vec<String> = listed
        .iter()
        .map(|(l, _)| l)
        .filter(|l| l.ended_at.is_some())
        .map(|l| l.id.0.to_string())
        .collect();
    let counts = match &spec.audit {
        Some(a) => a.tool_events(&ended).unwrap_or_else(|e| {
            errors.push(format!("audit: {e}"));
            std::collections::HashMap::default()
        }),
        None => std::collections::HashMap::default(),
    };
    out.stored = listed
        .into_iter()
        .map(|(l, a)| {
            let known = spec.known.get(&l.id).map(String::as_str);
            let about = row_about(&l, a.as_ref(), (dir, known));
            let key = l.id.0.to_string();
            let audited = l.ended_at.map(|_| counts.get(&key).copied().unwrap_or(0));
            let age = super::model::age(spec.now, l.started_at.unix_timestamp());
            let synced = l.synced_tip.as_deref();
            let read = l
                .worktree
                .as_deref()
                .map(|p| worktree_note(spec, p, synced));
            let (worktree, kept) = read.map_or((None, None), |(n, k)| (Some(n), k));
            Stored {
                listed: l,
                about,
                age,
                audited,
                worktree,
                kept,
            }
        })
        .collect();
    match remote_rows(spec) {
        Ok((r, t)) => (out.remote, out.tenants) = (r, t),
        Err(e) => errors.push(format!("other devices: {e}")),
    }
    out.tenants.extend(own_tenants(spec, &out.profiles));
    if !out.remote.is_empty() {
        out.places = places(spec);
    }
    out.error = (!errors.is_empty()).then(|| errors.join("; "));
    out
}

type Remote = (
    Vec<mono_core::store::shares::RemoteSession>,
    Vec<(String, String)>,
);

pub(crate) fn is_mine(l: &Loaded, who: Option<&str>, tenant: &str) -> bool {
    who.is_some_and(|w| l.tenants.iter().any(|(t, p)| t == tenant && p == w))
}

fn remote_rows(spec: &LoadSpec) -> Result<Remote, String> {
    let read = |s: &Store| -> Result<Remote, String> {
        let text = mono_core::err::text;
        let rows = mono_core::store::shares::remote_sessions(s.conn()).map_err(text)?;
        let tenants = mono_core::store::teams::tenant_profiles(s.conn()).map_err(text)?;
        Ok((rows, tenants))
    };
    if let Some(r) = spec
        .session
        .as_ref()
        .and_then(|s| jobs::with_store(s, read))
    {
        return r;
    }
    let Some(db) = spec.db.as_deref() else {
        return Ok((Vec::new(), Vec::new()));
    };
    let store = jobs::open_store_at(db).ok_or("the store cannot be opened")?;
    read(&store)
}

fn own_tenants(spec: &LoadSpec, all: &[Profile]) -> Vec<(String, String)> {
    let Some(data) = spec.db.as_deref().and_then(Path::parent) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for p in all {
        let Some(who) = profiles::identity(Some(p), &spec.home) else {
            continue;
        };
        let dir = mono_sync::local::dir(data, Some(&who));
        if !mono_sync::local::enrolled(&dir) {
            continue;
        }
        if let Ok((_, id)) = mono_sync::daemon::load(&dir) {
            out.extend(id.tenants.into_iter().map(|t| (t, who.clone())));
        }
    }
    out
}

fn places(spec: &LoadSpec) -> super::remote::Placed {
    use super::remote::Placed;
    let Some(dir) = spec.sync.as_deref() else {
        return Placed::Unread;
    };
    match mono_sync::control::places_here(dir) {
        Ok(list) => Placed::Here {
            places: list.into_iter().collect(),
            mine: project_names(spec),
        },
        Err(e) => Placed::Shut(e.to_string()),
    }
}

fn project_names(spec: &LoadSpec) -> Vec<String> {
    let Some(s) = spec.session.as_ref() else {
        return Vec::new();
    };
    let raw = mono_sync::share::project_of(&s.git, &s.root);
    let rules = spec.repo.and_then(|r| {
        crate::views::memory::jobs::share_rules(spec.db.as_deref(), r, spec.gate.as_deref()).ok()
    });
    let masked = rules.map(|r| {
        let wire = r.apply(&raw, &mono_core::redact::Ctx::wire()).text;
        r.home().mask(&wire)
    });
    let mut out = vec![raw];
    out.extend(masked.filter(|m| !out.contains(m)));
    out
}

fn worktree_note(
    spec: &LoadSpec,
    path: &Path,
    synced: Option<&str>,
) -> (String, Option<checkout::Kept>) {
    let Some((s, repo)) = spec
        .session
        .as_ref()
        .and_then(|s| Some((s, s.repo_row.as_ref()?)))
    else {
        return ("worktree kept".into(), None);
    };
    match checkout::inspect(&s.git, &repo.path, path, &repo.default_branch, synced) {
        Ok(Some(why)) => (format!("worktree kept: {why}"), Some(why)),
        Ok(None) => ("worktree kept".into(), None),
        Err(e) => (format!("worktree unreadable: {e}"), None),
    }
}

pub(crate) fn drop_worktree(
    repo: &jobs::Session,
    gate: Option<&Gatekeeper>,
    id: SessionId,
    path: &Path,
    confirmed: Option<&checkout::Kept>,
) -> Result<Retired, String> {
    let row = repo
        .repo_row
        .as_ref()
        .ok_or("the project is not registered")?;
    let owned = checkout::Owned {
        repo: row.id,
        project: &row.path,
        session: id,
        path,
        default_branch: &row.default_branch,
    };
    let (r, steps) = checkout::drop_worktree(&repo.git, repo, &owned, confirmed);
    if let Some(g) = gate {
        checkout::audit(g, id, &steps);
    }
    r
}

pub(crate) fn delete_session(
    repo: &jobs::Session,
    gate: Option<&Gatekeeper>,
    d: &Deleting,
    store_dir: &Path,
) -> Result<Retired, String> {
    if let Some(path) = &d.worktree {
        let seen = d.kept.as_ref().filter(|k| k.loses_work());
        match drop_worktree(repo, gate, d.id, path, seen)? {
            Retired::Removed | Retired::Kept(checkout::Kept::NotOurs) => {}
            kept @ Retired::Kept(_) => return Ok(kept),
        }
    }
    let forget = |s: &Store| sessions::forget(s.conn(), store_dir, d.id);
    jobs::with_store(repo, forget)
        .ok_or("the store is not open")?
        .map_err(mono_core::err::text)?;
    Ok(Retired::Removed)
}

pub(crate) fn rename(repo: &jobs::Session, id: SessionId, name: &str) -> Result<(), String> {
    let write = |s: &Store| sessions::rename(s.conn(), id, Some(name));
    changed(jobs::with_store(repo, write))
}

pub(crate) fn archive(repo: &jobs::Session, id: SessionId, on: bool) -> Result<(), String> {
    let at = on.then(time::OffsetDateTime::now_utc);
    let write = |s: &Store| sessions::set_archived(s.conn(), id, at);
    changed(jobs::with_store(repo, write))
}

fn changed(r: Option<mono_core::store::Result<bool>>) -> Result<(), String> {
    match r {
        Some(Ok(true)) => Ok(()),
        Some(Ok(false)) => Err("the session row is gone".into()),
        Some(Err(e)) => Err(mono_core::err::text(e)),
        None => Err("the store is not open".into()),
    }
}

pub(crate) fn replay(
    store: &Store,
    store_dir: &Path,
    id: SessionId,
) -> Result<Vec<Replayed>, String> {
    let row = sessions::get(store.conn(), id)
        .map_err(mono_core::err::text)?
        .ok_or("the session row is gone")?;
    let cap = sessions::MAX_TRANSCRIPT;
    transcript::replay(store_dir, &row.transcript_path, cap)
        .map_err(|e| format!("cannot read the transcript: {:?}", e.kind()))
}

pub(crate) fn title(branch: Option<&str>) -> String {
    format!("Session on {}", branch.unwrap_or("a detached HEAD"))
}

fn stored_state(word: &str) -> avatar::State {
    match word {
        "interrupted" | "stopped" => avatar::State::Stopped,
        "failed" => avatar::State::Failed,
        "done" => avatar::State::Idle,
        _ => avatar::State::Ended,
    }
}

fn live_word(t: &Live) -> &'static str {
    if t.question {
        QUESTION_WORD
    } else {
        state_word(Look::DEFAULT, &t.state).0
    }
}

pub(crate) const QUESTION_WORD: &str = "Question";

pub(crate) fn rows(project: &str, live: &[Live], loaded: &Loaded) -> Vec<SessionRow> {
    let placeholder = Face {
        animal: avatar::auto_pick(project),
        plate: None,
    };
    let mut out: Vec<SessionRow> = loaded
        .stored
        .iter()
        .map(|s| {
            let tab = live.iter().find(|t| t.session == Some(s.listed.id));
            let l = &s.listed;
            let model = if l.model.is_empty() {
                tab.and_then(|t| t.model.clone())
            } else {
                Some(l.model.clone())
            };
            let working = tab.is_some_and(|t| t.working);
            let branch = tab
                .and_then(|t| t.branch.clone())
                .or_else(|| s.about.branch.clone())
                .or_else(|| l.branch.clone());
            let state = match tab {
                Some(t) => live_word(t),
                None if l.interrupted => "interrupted",
                None if l.ended_at.is_some() => "ended",
                None => "interrupted",
            };
            SessionRow {
                worktree: s.worktree.clone(),
                synced: l
                    .synced_head
                    .as_deref()
                    .map(|h| format!("synced at {}", super::model::short_id(h))),
                drop: tab.is_none() && s.worktree.is_some(),
                model: model.unwrap_or_else(|| NO_MODEL.into()),
                title: l
                    .name
                    .clone()
                    .or_else(|| s.about.text.clone())
                    .or_else(|| l.title.clone())
                    .unwrap_or_else(|| title(branch.as_deref())),
                project: project.to_owned(),
                branch,
                profile: l
                    .profile
                    .clone()
                    .or_else(|| tab.and_then(|t| t.profile.clone())),
                at: l.started_at.unix_timestamp(),
                age: s.age.clone(),
                state: state.to_owned(),
                working,
                avatar: tab.map_or_else(|| stored_state(state), |t| t.avatar),
                face: tab.map_or(placeholder, |t| t.face),
                key: tab.map_or(RowKey::Stored(l.id), |t| RowKey::Tab(t.tab)),
                audited: s.audited.filter(|_| !working),
                marks: tab
                    .map(|t| super::sessions::marks(&t.knobs))
                    .unwrap_or_default(),
                session: Some(l.id),
                archived: l.archived,
            }
        })
        .collect();
    let stored: Vec<SessionId> = loaded.stored.iter().map(|s| s.listed.id).collect();
    for t in live {
        if t.session.is_some_and(|id| stored.contains(&id)) {
            continue;
        }
        out.push(SessionRow {
            model: t.model.clone().unwrap_or_else(|| NO_MODEL.into()),
            title: t.about.clone().unwrap_or_else(|| t.title.clone()),
            project: project.to_owned(),
            branch: t.branch.clone(),
            profile: t.profile.clone(),
            at: i64::MAX / 2 + i64::try_from(t.tab).unwrap_or(0),
            age: "just now".into(),
            state: live_word(t).to_owned(),
            working: t.working,
            avatar: t.avatar,
            face: t.face,
            key: RowKey::Tab(t.tab),
            audited: None,
            worktree: None,
            synced: None,
            drop: false,
            marks: super::sessions::marks(&t.knobs),
            session: t.session,
            archived: false,
        });
    }
    out
}

const NO_MODEL: &str = "model —";

const CHIP_GAP: f32 = 4.0;

pub(crate) fn chip_rows(l: Look, room: f32, chips: &[(Chip, String)]) -> Vec<Vec<(Chip, String)>> {
    let extra = kit::chip::chip_extra(l, false, true);
    let measure = |t: &str| ui_width(t, l.meta());
    let mut rows: Vec<Vec<(Chip, String)>> = Vec::new();
    let mut used = 0.0;
    for (chip, label) in chips {
        let label = elide_to(label, (room - extra).max(0.0), &measure);
        let w = measure(&label) + extra;
        match rows.last_mut() {
            Some(r) if used + CHIP_GAP + w <= room => {
                used += CHIP_GAP + w;
                r.push((*chip, label));
            }
            _ => {
                used = w;
                rows.push(vec![(*chip, label)]);
            }
        }
    }
    rows
}

pub(crate) const PROMPT_ID: &str = "repo-sessions-prompt";
const PROMPT_ROWS: f32 = 3.0;

pub(crate) fn prompt_keys(kp: KeyPress) -> Option<Binding<Msg>> {
    if !matches!(kp.status, iced::widget::text_editor::Status::Focused { .. }) {
        return None;
    }
    match kp.key {
        iced::keyboard::Key::Named(Named::Escape) => Some(Binding::Custom(Msg::Cancel)),
        iced::keyboard::Key::Named(Named::Enter)
            if kp.modifiers.command() && !kp.modifiers.shift() =>
        {
            Some(Binding::Custom(Msg::Press))
        }
        iced::keyboard::Key::Named(Named::Insert)
            if kp.modifiers == iced::keyboard::Modifiers::SHIFT =>
        {
            Some(Binding::Paste)
        }
        iced::keyboard::Key::Named(Named::Insert)
            if kp.modifiers == iced::keyboard::Modifiers::CTRL =>
        {
            Some(Binding::Copy)
        }
        _ => Binding::from_key_press(kp),
    }
}

pub(crate) fn card_view(l: Look, s: &Start, width: f32) -> Option<Element<'_, Msg>> {
    let card = s.card.as_ref()?;
    let chips = [
        (Chip::Model, s.model_label()),
        (Chip::Checkout, s.checkout_label()),
    ];
    let room = (width - 2.0 * (kit::card::PAD + kit::line::HAIRLINE)).max(0.0);
    let mut col = column![].spacing(CHIP_GAP);
    for line in chip_rows(l, room, &chips) {
        let mut r = row![].spacing(CHIP_GAP).height(l.chip());
        for (chip, label) in line {
            r = r.push(kit::chip::chip_at(l, None, label, true, move |at| {
                Msg::Chip(chip, (at.x, at.y))
            }));
        }
        col = col.push(r);
    }
    let prompt = kit::input::area(l, &card.prompt, PROMPT_HINT, PROMPT_ROWS)
        .id(PROMPT_ID)
        .key_binding(prompt_keys)
        .on_action(Msg::Prompt);
    let start = kit::button::primary(l, "Start", Some(Msg::Press));
    let foot = row![space().width(Length::Fill), start];
    Some(kit::card::card(l, col.push(prompt).push(foot)))
}

const PROMPT_HINT: &str = "Add to the opening message";

pub(crate) fn notice_view(l: Look, s: &Start) -> Option<Element<'_, Msg>> {
    let notice = s.notice.clone().or_else(|| s.loaded.error.clone());
    if notice.is_none() && !s.offer_current {
        return None;
    }
    let mut col = column![].spacing(CHIP_GAP);
    if let Some(n) = notice {
        let icon = icons::view(l, Ui::Warning, icons::small(l));
        col = col.push(
            row![
                icon.color(color(theme::ERROR)),
                column![
                    l.text(n)
                        .size(l.meta())
                        .color(color(theme::ERROR))
                        .wrapping(Wrapping::WordOrGlyph)
                ]
                .width(Length::Fill),
            ]
            .spacing(CHIP_GAP),
        );
    }
    if s.offer_current {
        let pick = Pick::Checkout(Checkout::Current);
        let to = Msg::Menu(menu::Msg::Act(pick));
        col = col.push(kit::button::secondary(
            l,
            checkout_word(Checkout::Current),
            Some(to),
        ));
    }
    Some(container(col).width(Length::Fill).into())
}

pub(crate) fn menu_view<'a>(
    l: Look,
    s: &'a Start,
    rows: &[SessionRow],
) -> Option<Element<'a, Msg>> {
    if let Some(d) = &s.deleting {
        return Some(delete_question(l, d));
    }
    let open = s.open.as_ref()?;
    let items = s.items(rows)?;
    let (x, y) = open.at;
    let at = Placement::At(iced::Point::new(x, y));
    Some(menu::view_plain(l, items, open.nav.clone(), at).map(Msg::Menu))
}

pub(crate) const DELETE_GONE: &str =
    "The conversation, its transcript and its worktree are removed permanently.";

fn delete_question(l: Look, d: &Deleting) -> Element<'_, Msg> {
    use iced::widget::{button, text};
    let line = |t: String, tone| l.text(t).size(l.meta()).color(color(tone));
    let mut col = column![
        l.text(format!("Delete “{}”?", d.title))
            .color(color(l.ink_strong()))
    ]
    .spacing(6);
    if let Some(p) = &d.worktree {
        let path = text(p.display().to_string())
            .size(l.meta())
            .font(theme::mono_font())
            .color(color(l.ink_muted()));
        col = col.push(path);
    }
    col = col.push(line(DELETE_GONE.into(), l.ink_muted()));
    if let Some(k) = d.kept.as_ref().filter(|k| k.loses_work()) {
        col = col.push(line(
            format!("The worktree has {k}; it is lost too."),
            theme::ERROR,
        ));
    }
    let answers = row![
        button(l.text("Delete"))
            .style(button::danger)
            .on_press(Msg::DeleteAnswer(true)),
        button(l.text("Cancel"))
            .style(button::text)
            .on_press(Msg::DeleteAnswer(false)),
    ]
    .spacing(6);
    let card = container(col.push(answers))
        .padding(12)
        .max_width(480)
        .style(crate::widgets::menu::card_style(l));
    iced::widget::opaque(
        container(card)
            .width(Length::Fill)
            .height(Length::Fill)
            .center(Length::Fill),
    )
}

#[cfg(test)]
mod tests;
