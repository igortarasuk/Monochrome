use std::fmt::Write as _;
use std::time::Duration;

use crate::clipboard::Cleared;

use mono_agents::secrets::{
    Catalog, Deliver, Delivery, Edit, EnvUse, Key, New, Place, Record, Revealed, Source, VaultState,
};
use mono_core::domain::{RepoId, SecretApproval, SecretAudit};
use mono_core::redact::Masked;
use mono_core::settings::{Branches, EnvKind, Scope};
use mono_core::zone::LocalZone;
use time::OffsetDateTime;

pub(crate) const CLEAR_AFTER: Duration = Duration::from_secs(30);
pub(crate) const STALE: &str = "The list changed underneath: look again";
pub(crate) const ENV_HINT: &str = "for non-critical values the agent may read: endpoints, flags";
pub(crate) const ENV_NOTE: &str =
    "delivered in the environment — the agent can read and transform it";
pub(crate) const SHELL_TOGGLE: &str = "Allow shells in secret_run argv";
pub(crate) const EVERY_PROFILE: &str = "Every profile";
pub(crate) const PROFILE_HINT: &str = "Off: only sessions of this window's profile see it";
pub(crate) const SHELL_WARN: &str = "a shell can transform the value past the mask";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Project {
    pub(crate) id: RepoId,
    pub(crate) name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Way {
    Env,
    Broker,
    File,
}

impl Way {
    pub(crate) const ALL: [Way; 3] = [Way::Broker, Way::File, Way::Env];

    pub(crate) fn word(self) -> &'static str {
        match self {
            Way::Env => "env",
            Way::Broker => "broker",
            Way::File => "file",
        }
    }

    pub(crate) fn of(d: Delivery) -> Option<Way> {
        match d {
            Delivery::Env => Some(Way::Env),
            Delivery::Broker => Some(Way::Broker),
            Delivery::File => Some(Way::File),
            Delivery::App => None,
        }
    }

    pub(crate) fn hint(way: Option<Way>) -> Option<&'static str> {
        (way == Some(Way::Env)).then_some(ENV_HINT)
    }

    pub(crate) fn deliver(self, kind: EnvKind) -> Deliver {
        match self {
            Way::Env => Deliver::Env {
                kind,
                branches: Branches::default_only(),
            },
            Way::Broker => Deliver::Broker,
            Way::File => Deliver::File,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tone {
    Info,
    Error,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Notice {
    pub(crate) tone: Tone,
    pub(crate) text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum After {
    Nothing,
    Created(String),
    Renamed(String),
    Valued,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Op {
    SetValue,
    Rename,
    AskDelete,
    ConfirmDelete,
    CancelDelete,
    Approval(SecretApproval),
    Way(Way),
    Place(Option<RepoId>),
    Kind {
        scope: Scope,
        var: String,
        kind: EnvKind,
    },
    Branches {
        scope: Scope,
        var: String,
        any: bool,
    },
    MoveToVault,
    SaveNote,
    AllowShell(bool),
    EveryProfile(bool),
}

#[derive(Clone, Debug)]
pub(crate) enum Msg {
    Opened,
    Read {
        generation: u64,
        result: Result<Catalog, String>,
    },
    History {
        generation: u64,
        key: Key,
        result: Result<Vec<SecretAudit>, String>,
    },
    Select(Key),
    CloseDetail,
    HoldDown,
    HoldUp,
    Revealed {
        ticket: u64,
        key: Key,
        result: Result<Revealed, String>,
    },
    Copy,
    Copied {
        key: Key,
        name: String,
        result: Result<Revealed, String>,
    },
    ClearDue(Revealed),
    Cleared(Cleared),
    Value(Masked),
    RenameText(String),
    NoteText(String),
    Edit(Op),
    Edited {
        after: After,
        result: Result<String, String>,
    },
    NewOpen,
    NewCancel,
    NewName(String),
    NewValue(Masked),
    NewNote(String),
    NewPlace(Option<RepoId>),
    NewEveryProfile(bool),
    NewApproval(SecretApproval),
    NewWay(Way),
    NewKind(EnvKind),
    NewCreate,
    Dismiss,
    FilterProject(Option<RepoId>),
    FilterText(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Filter {
    pub(crate) project: Option<RepoId>,
    pub(crate) text: String,
}

impl Filter {
    pub(crate) fn passes(&self, r: &Record) -> bool {
        let text = self.text.trim().to_lowercase();
        let named = text.is_empty()
            || mono_core::domain::secret_logical(&r.name)
                .to_lowercase()
                .contains(&text);
        let placed = match (self.project, &r.place) {
            (None, _) | (Some(_), Place::Global) => true,
            (Some(id), Place::Repos(ids)) => ids.contains(&id),
        };
        named && placed
    }
}

#[derive(Clone, Debug)]
pub(crate) enum Effect {
    Read { generation: u64 },
    History { generation: u64, key: Key },
    Reveal { ticket: u64, key: Key },
    Copy { key: Key, name: String },
    Apply { edit: Edit, after: After },
    Write(Revealed),
    ClearLater(Revealed),
    ClearIfOurs(Revealed),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Draft {
    pub(crate) value: Masked,
    pub(crate) rename: String,
    pub(crate) note: String,
    pub(crate) confirm_delete: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NewForm {
    pub(crate) name: String,
    pub(crate) value: Masked,
    pub(crate) note: String,
    pub(crate) place: Place,
    pub(crate) every_profile: bool,
    pub(crate) approval: SecretApproval,
    pub(crate) way: Way,
    pub(crate) kind: EnvKind,
}

impl Default for NewForm {
    fn default() -> Self {
        Self {
            name: String::new(),
            value: Masked::default(),
            note: String::new(),
            place: Place::Global,
            every_profile: false,
            approval: SecretApproval::AlwaysAsk,
            way: Way::Broker,
            kind: EnvKind::Masked,
        }
    }
}

impl NewForm {
    pub(crate) fn ready(&self) -> bool {
        !self.name.trim().is_empty() && !self.value.is_empty()
    }

    pub(crate) fn edit(&self, who: Option<&str>) -> Edit {
        Edit::Create(New {
            name: self.name.trim().to_owned(),
            value: self.value.clone(),
            place: self.place.clone(),
            approval: self.approval,
            deliver: self.way.deliver(self.kind),
            note: self.note.trim().to_owned(),
            profile: if self.every_profile {
                None
            } else {
                who.map(str::to_owned)
            },
        })
    }
}

pub(crate) fn toggled(place: &Place, id: Option<RepoId>) -> Place {
    let Some(id) = id else {
        return Place::Global;
    };
    let mut ids = match place {
        Place::Global => Vec::new(),
        Place::Repos(r) => r.clone(),
    };
    if let Some(at) = ids.iter().position(|x| *x == id) {
        ids.remove(at);
    } else {
        ids.push(id);
    }
    if ids.is_empty() {
        Place::Global
    } else {
        Place::Repos(ids)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Caps {
    pub(crate) value: bool,
    pub(crate) set_value: bool,
    pub(crate) rename: bool,
    pub(crate) delete: bool,
    pub(crate) approval: bool,
    pub(crate) delivery: bool,
    pub(crate) place: bool,
    pub(crate) move_to_vault: bool,
    pub(crate) env: bool,
}

impl Caps {
    pub(crate) fn of(r: &Record, vault: &VaultState) -> Caps {
        let open = matches!(vault, VaultState::Open);
        match &r.source {
            _ if r.is_app() => Caps {
                value: open && stored(r),
                ..Caps::default()
            },
            Source::Invalid { .. } => Caps {
                delete: true,
                ..Caps::default()
            },
            Source::Plain { .. } => Caps {
                set_value: true,
                rename: true,
                delete: true,
                place: true,
                move_to_vault: open,
                ..Caps::default()
            },
            Source::Vault { .. } => Caps {
                value: open && stored(r),
                set_value: open,
                rename: open,
                delete: open,
                approval: open,
                delivery: open,
                place: open,
                env: open,
                move_to_vault: false,
            },
        }
    }
}

fn stored(r: &Record) -> bool {
    r.source == Source::Vault { stored: Some(true) }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Row {
    pub(crate) key: Key,
    pub(crate) name: String,
    pub(crate) place: String,
    pub(crate) delivery: &'static str,
    pub(crate) approval: Option<&'static str>,
    pub(crate) missing: bool,
    pub(crate) last_used: Option<String>,
    pub(crate) selected: bool,
}

pub(crate) fn place_label(place: &Place, projects: &[Project]) -> String {
    match place {
        Place::Global => "Global".to_owned(),
        Place::Repos(ids) => ids
            .iter()
            .map(|id| project_name(*id, projects))
            .collect::<Vec<_>>()
            .join(", "),
    }
}

pub(crate) fn scope_label(scope: &Scope, projects: &[Project]) -> String {
    match scope {
        Scope::Global => "Global".to_owned(),
        Scope::Repo(id) => project_name(*id, projects),
    }
}

fn project_name(id: RepoId, projects: &[Project]) -> String {
    projects.iter().find(|p| p.id == id).map_or_else(
        || id.0.simple().to_string().chars().take(8).collect(),
        |p| p.name.clone(),
    )
}

pub(crate) fn stamp(at: OffsetDateTime, zone: &LocalZone) -> String {
    let t = zone.to_local(at);
    format!(
        "{:02}-{:02} {:02}:{:02}",
        u8::from(t.month()),
        t.day(),
        t.hour(),
        t.minute()
    )
}

#[cfg(test)]
pub(crate) fn rows(
    c: &Catalog,
    projects: &[Project],
    selected: Option<&Key>,
    zone: &LocalZone,
) -> Vec<Row> {
    rows_where(c, projects, selected, zone, &Filter::default())
}

pub(crate) fn rows_where(
    c: &Catalog,
    projects: &[Project],
    selected: Option<&Key>,
    zone: &LocalZone,
    filter: &Filter,
) -> Vec<Row> {
    c.records
        .iter()
        .filter(|r| filter.passes(r))
        .map(|r| Row {
            key: r.key.clone(),
            name: mono_core::domain::secret_logical(&r.name).to_owned(),
            place: place_label(&r.place, projects),
            delivery: r.delivery.word(),
            approval: r.approval.map(mono_agents::secrets::approval_word),
            missing: r.missing(),
            last_used: r.last_used.map(|t| stamp(t, zone)),
            selected: selected == Some(&r.key),
        })
        .collect()
}

pub(crate) fn history_line(a: &SecretAudit, zone: &LocalZone) -> String {
    use mono_core::domain::SecretAction as A;
    let what = match a.action {
        A::Run => "run",
        A::Reveal => "reveal",
        A::Denied => "denied",
        A::Copy => "copy",
        A::Env => "session variable",
        A::Policy => "policy",
    };
    let mut line = format!("{} · {what}", stamp(a.at, zone));
    if let Some(code) = a.exit_code {
        let _ = write!(line, " · exit {code}");
    }
    if let Some(why) = &a.reason {
        let _ = write!(line, " · {why}");
    }
    if let Some(argv) = &a.argv {
        let _ = write!(line, " · {argv}");
    }
    line
}

#[derive(Debug, Default)]
pub(crate) struct Trail {
    key: Option<Key>,
    generation: u64,
    pub(crate) rows: Option<Result<Vec<SecretAudit>, String>>,
}

#[derive(Debug, Default)]
pub(crate) struct SecretsModel {
    projects: Vec<Project>,
    filter: Filter,
    who: Option<String>,
    catalog: Option<Result<Catalog, String>>,
    generation: u64,
    loaded: Option<u64>,
    selected: Option<Key>,
    reselect: Option<String>,
    trail: Trail,
    draft: Draft,
    new: Option<NewForm>,
    holding: Option<u64>,
    shown: Option<Revealed>,
    /// Copied values whose delayed clear has not fired yet.
    armed: Vec<Revealed>,
    ticket: u64,
    notice: Option<Notice>,
}

impl Trail {
    pub(crate) fn key(&self) -> Option<&Key> {
        self.key.as_ref()
    }

    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }
}

impl SecretsModel {
    /// The copied values still waiting for their delayed clear; the caller
    /// clears them now, as the delayed task will not outlive the app.
    pub(crate) fn take_armed(&mut self) -> Vec<Revealed> {
        std::mem::take(&mut self.armed)
    }

    pub(crate) fn set_projects(&mut self, projects: Vec<Project>) {
        self.projects = projects;
    }

    pub(crate) fn projects(&self) -> &[Project] {
        &self.projects
    }

    pub(crate) fn set_who(&mut self, who: Option<String>) -> bool {
        let changed = self.who != who;
        self.who = who;
        changed
    }

    pub(crate) fn filter(&self) -> &Filter {
        &self.filter
    }

    pub(crate) fn who(&self) -> Option<&str> {
        self.who.as_deref()
    }

    pub(crate) fn catalog(&self) -> Option<&Result<Catalog, String>> {
        self.catalog.as_ref()
    }

    pub(crate) fn fresh(&self) -> bool {
        self.loaded == Some(self.generation)
    }

    pub(crate) fn reading(&self) -> bool {
        !self.fresh()
    }

    pub(crate) fn record(&self) -> Option<&Record> {
        let key = self.selected.as_ref()?;
        self.catalog
            .as_ref()?
            .as_ref()
            .ok()?
            .records
            .iter()
            .find(|r| &r.key == key)
    }

    pub(crate) fn vault(&self) -> Option<&VaultState> {
        self.catalog.as_ref()?.as_ref().ok().map(|c| &c.vault)
    }

    pub(crate) fn caps(&self) -> Caps {
        match (self.record(), self.vault()) {
            (Some(r), Some(v)) => Caps::of(r, v),
            _ => Caps::default(),
        }
    }

    pub(crate) fn selected(&self) -> Option<&Key> {
        self.selected.as_ref()
    }

    pub(crate) fn trail(&self) -> &Trail {
        &self.trail
    }

    pub(crate) fn draft(&self) -> &Draft {
        &self.draft
    }

    pub(crate) fn new_form(&self) -> Option<&NewForm> {
        self.new.as_ref()
    }

    pub(crate) fn notice(&self) -> Option<&Notice> {
        self.notice.as_ref()
    }

    pub(crate) fn shown(&self) -> Option<&Revealed> {
        self.shown.as_ref()
    }

    pub(crate) fn holding(&self) -> bool {
        self.holding.is_some() || self.shown.is_some()
    }

    fn say(&mut self, tone: Tone, text: impl Into<String>) {
        self.notice = Some(Notice {
            tone,
            text: text.into(),
        });
    }

    fn read(&mut self) -> Effect {
        self.generation += 1;
        Effect::Read {
            generation: self.generation,
        }
    }

    fn drop_value(&mut self) {
        self.holding = None;
        self.shown = None;
        self.ticket += 1;
    }

    fn read_trail(&mut self) -> Option<Effect> {
        let key = self.selected.clone()?;
        self.trail.generation += 1;
        self.trail.key = Some(key.clone());
        Some(Effect::History {
            generation: self.trail.generation,
            key,
        })
    }

    fn pick(&mut self, key: Option<Key>) -> Vec<Effect> {
        self.drop_value();
        self.selected = key;
        self.draft = Draft {
            rename: self
                .record()
                .map(|r| mono_core::domain::secret_logical(&r.name).to_owned())
                .unwrap_or_default(),
            note: self.record().map(|r| r.note.clone()).unwrap_or_default(),
            ..Draft::default()
        };
        self.trail.rows = None;
        self.trail.key = None;
        self.read_trail().into_iter().collect()
    }

    pub(crate) fn update(&mut self, msg: Msg) -> Vec<Effect> {
        match msg {
            Msg::Opened => vec![self.read()],
            Msg::Read { generation, result } => self.on_read(generation, result),
            Msg::History {
                generation,
                key,
                result,
            } => {
                if generation == self.trail.generation && self.trail.key.as_ref() == Some(&key) {
                    self.trail.rows = Some(result);
                }
                Vec::new()
            }
            Msg::Select(key) => {
                self.new = None;
                if self.selected.as_ref() == Some(&key) {
                    return Vec::new();
                }
                self.pick(Some(key))
            }
            Msg::CloseDetail => {
                self.new = None;
                self.pick(None)
            }
            Msg::HoldDown => self.hold(),
            Msg::HoldUp => {
                if self.holding() {
                    self.drop_value();
                }
                Vec::new()
            }
            Msg::Revealed {
                ticket,
                key,
                result,
            } => self.on_revealed(ticket, &key, result),
            Msg::Copy => self.copy(),
            Msg::Copied { key, name, result } => self.on_copied(&key, &name, result),
            Msg::ClearDue(v) => {
                self.armed.retain(|a| a.expose() != v.expose());
                vec![Effect::ClearIfOurs(v)]
            }
            Msg::Cleared(done) => {
                match done {
                    Cleared::Wiped => self.say(Tone::Info, "Clipboard cleared"),
                    Cleared::Replaced => {}
                    Cleared::Failed(why) => self.say(
                        Tone::Error,
                        format!("Clipboard not cleared ({why}): clear it by hand"),
                    ),
                }
                Vec::new()
            }
            Msg::Value(v) => {
                self.draft.value = v;
                Vec::new()
            }
            Msg::RenameText(t) => {
                self.draft.rename = t;
                Vec::new()
            }
            Msg::NoteText(t) => {
                self.draft.note = t;
                Vec::new()
            }
            Msg::Edit(op) => self.edit(op),
            Msg::Edited { after, result } => self.on_edited(&after, result),
            Msg::NewOpen => {
                let fresh = self.pick(None);
                self.new = Some(NewForm::default());
                fresh
            }
            Msg::NewCancel => {
                self.new = None;
                Vec::new()
            }
            Msg::NewName(t) => self.form(|f| f.name = t),
            Msg::NewValue(v) => self.form(|f| f.value = v),
            Msg::NewNote(t) => self.form(|f| f.note = t),
            Msg::NewPlace(p) => self.form(|f| f.place = toggled(&f.place, p)),
            Msg::NewEveryProfile(on) => self.form(|f| f.every_profile = on),
            Msg::FilterProject(p) => {
                self.filter.project = p;
                Vec::new()
            }
            Msg::FilterText(t) => {
                self.filter.text = t;
                Vec::new()
            }
            Msg::NewApproval(a) => self.form(|f| f.approval = a),
            Msg::NewWay(w) => self.form(|f| f.way = w),
            Msg::NewKind(k) => self.form(|f| f.kind = k),
            Msg::NewCreate => self.create(),
            Msg::Dismiss => {
                self.notice = None;
                Vec::new()
            }
        }
    }

    fn form(&mut self, f: impl FnOnce(&mut NewForm)) -> Vec<Effect> {
        if let Some(form) = &mut self.new {
            f(form);
        }
        Vec::new()
    }

    fn on_read(&mut self, generation: u64, result: Result<Catalog, String>) -> Vec<Effect> {
        if generation != self.generation {
            return Vec::new();
        }
        self.loaded = Some(generation);
        if let Err(e) = &result {
            self.say(Tone::Error, e.clone());
        }
        let who = self.who.clone();
        let result = result.map(|mut c| {
            c.records.retain(|r| {
                who.is_none()
                    || mono_agents::broker::of_profile(r.profile.as_deref(), who.as_deref())
            });
            c
        });
        self.catalog = Some(result);
        if let Some(name) = self.reselect.take() {
            let key = self
                .catalog
                .as_ref()
                .and_then(|c| c.as_ref().ok())
                .and_then(|c| {
                    c.records
                        .iter()
                        .find(|r| {
                            r.name == name || mono_core::domain::secret_logical(&r.name) == name
                        })
                        .map(|r| r.key.clone())
                });
            if key.is_some() {
                return self.pick(key);
            }
        }
        if self.selected.is_some() && self.record().is_none() {
            return self.pick(None);
        }
        Vec::new()
    }

    fn live(&mut self) -> bool {
        if self.fresh() {
            return true;
        }
        self.say(Tone::Error, STALE);
        false
    }

    fn hold(&mut self) -> Vec<Effect> {
        let Some(key) = self.selected.clone() else {
            return Vec::new();
        };
        if !self.live() {
            return Vec::new();
        }
        if !self.caps().value {
            self.say(Tone::Error, "There is no value to reveal");
            return Vec::new();
        }
        self.drop_value();
        self.holding = Some(self.ticket);
        vec![Effect::Reveal {
            ticket: self.ticket,
            key,
        }]
    }

    fn on_revealed(
        &mut self,
        ticket: u64,
        key: &Key,
        result: Result<Revealed, String>,
    ) -> Vec<Effect> {
        let trail = (self.selected.as_ref() == Some(key))
            .then(|| self.read_trail())
            .flatten();
        if self.holding == Some(ticket) {
            match result {
                Ok(v) => self.shown = Some(v),
                Err(e) => {
                    self.holding = None;
                    self.say(Tone::Error, e);
                }
            }
        }
        trail.into_iter().collect()
    }

    fn copy(&mut self) -> Vec<Effect> {
        let Some(r) = self.record() else {
            return Vec::new();
        };
        let (key, name) = (r.key.clone(), r.name.clone());
        if !self.live() {
            return Vec::new();
        }
        if !self.caps().value {
            self.say(Tone::Error, "There is no value to copy");
            return Vec::new();
        }
        vec![Effect::Copy { key, name }]
    }

    fn on_copied(
        &mut self,
        key: &Key,
        name: &str,
        result: Result<Revealed, String>,
    ) -> Vec<Effect> {
        let trail = (self.selected.as_ref() == Some(key))
            .then(|| self.read_trail())
            .flatten();
        let mut fx = Vec::new();
        match result {
            Ok(v) => {
                self.say(
                    Tone::Info,
                    format!(
                        "{name} copied: the clipboard clears in {} s",
                        CLEAR_AFTER.as_secs()
                    ),
                );
                fx.push(Effect::Write(v.clone()));
                self.armed.push(v.clone());
                fx.push(Effect::ClearLater(v));
            }
            Err(e) => self.say(Tone::Error, e),
        }
        fx.extend(trail);
        fx
    }

    fn edit(&mut self, op: Op) -> Vec<Effect> {
        if op == Op::AskDelete {
            self.draft.confirm_delete = true;
            return Vec::new();
        }
        if op == Op::CancelDelete {
            self.draft.confirm_delete = false;
            return Vec::new();
        }
        let Some(r) = self.record() else {
            return Vec::new();
        };
        let (key, name, caps) = (r.key.clone(), r.name.clone(), self.caps());
        if !self.live() {
            return Vec::new();
        }
        let built = self.build(op, &key, &name, caps);
        match built {
            Ok((edit, after)) => vec![Effect::Apply { edit, after }],
            Err(why) => {
                self.say(Tone::Error, why);
                Vec::new()
            }
        }
    }

    fn build(
        &mut self,
        op: Op,
        key: &Key,
        name: &str,
        caps: Caps,
    ) -> Result<(Edit, After), String> {
        let no = |ok: bool, what: &str| {
            if ok {
                Ok(())
            } else {
                Err(format!("{name}: {what} is not available here"))
            }
        };
        let key = key.clone();
        match op {
            Op::SetValue => {
                no(caps.set_value, "replacing the value")?;
                let value = self.draft.value.clone();
                Ok((Edit::SetValue { key, value }, After::Valued))
            }
            Op::Rename => {
                no(caps.rename, "renaming")?;
                let to = self.draft.rename.trim().to_owned();
                Ok((
                    Edit::Rename {
                        key,
                        to: to.clone(),
                    },
                    After::Renamed(to),
                ))
            }
            Op::ConfirmDelete => {
                no(caps.delete, "deleting")?;
                self.draft.confirm_delete = false;
                Ok((Edit::Delete { key }, After::Nothing))
            }
            Op::Approval(approval) => {
                no(caps.approval, "an approval")?;
                Ok((Edit::SetApproval { key, approval }, After::Nothing))
            }
            Op::Way(way) => {
                no(caps.delivery, "a delivery")?;
                Ok((
                    Edit::SetDelivery {
                        key,
                        deliver: way.deliver(EnvKind::Masked),
                    },
                    After::Nothing,
                ))
            }
            Op::Place(id) => {
                no(caps.place, "a place")?;
                let now = self.record().map_or(Place::Global, |r| r.place.clone());
                Ok((
                    Edit::SetPlace {
                        key,
                        place: toggled(&now, id),
                    },
                    After::Nothing,
                ))
            }
            Op::Kind { scope, var, kind } => {
                no(caps.env, "a kind")?;
                Ok((Edit::SetKind { scope, var, kind }, After::Nothing))
            }
            Op::Branches { scope, var, any } => {
                no(caps.env, "branches")?;
                let branches = if any {
                    Branches::Any
                } else {
                    Branches::default_only()
                };
                Ok((
                    Edit::SetBranches {
                        scope,
                        var,
                        branches,
                    },
                    After::Nothing,
                ))
            }
            Op::EveryProfile(every) => {
                no(caps.approval, "a profile")?;
                let profile = if every { None } else { self.who.clone() };
                Ok((Edit::SetProfile { key, profile }, After::Nothing))
            }
            Op::AllowShell(allow) => {
                no(caps.approval, "the shell rule")?;
                Ok((Edit::SetAllowShell { key, allow }, After::Nothing))
            }
            Op::SaveNote => {
                no(caps.approval, "a note")?;
                let note = self.draft.note.trim().to_owned();
                Ok((Edit::SetNote { key, note }, After::Nothing))
            }
            Op::MoveToVault => {
                no(caps.move_to_vault, "moving to the vault")?;
                match key {
                    Key::Plain(scope, var) => {
                        Ok((Edit::MoveToVault { scope, var }, After::Nothing))
                    }
                    _ => Err(format!("{name}: only a plain variable moves to the vault")),
                }
            }
            Op::AskDelete | Op::CancelDelete => Err(format!("{name}: nothing to apply")),
        }
    }

    fn create(&mut self) -> Vec<Effect> {
        let Some(form) = self.new.clone() else {
            return Vec::new();
        };
        if !form.ready() {
            self.say(Tone::Error, "A secret needs a name and a value");
            return Vec::new();
        }
        if !self.live() {
            return Vec::new();
        }
        if !matches!(self.vault(), Some(VaultState::Open)) {
            self.say(Tone::Error, mono_agents::secrets::VAULT_SHUT);
            return Vec::new();
        }
        vec![Effect::Apply {
            after: After::Created(form.name.trim().to_owned()),
            edit: form.edit(self.who.as_deref()),
        }]
    }

    fn on_edited(&mut self, after: &After, result: Result<String, String>) -> Vec<Effect> {
        match result {
            Ok(text) => {
                self.say(Tone::Info, text);
                match after {
                    After::Nothing => {}
                    After::Valued => self.draft.value = Masked::default(),
                    After::Renamed(name) => self.reselect = Some(name.clone()),
                    After::Created(name) => {
                        self.new = None;
                        self.reselect = Some(name.clone());
                    }
                }
            }
            Err(e) => self.say(Tone::Error, e),
        }
        vec![self.read()]
    }
}

pub(crate) fn env_note(d: Delivery) -> Option<&'static str> {
    (d == Delivery::Env).then_some(ENV_NOTE)
}

pub(crate) fn env_line(u: &EnvUse, projects: &[Project]) -> String {
    format!("{} · {}", scope_label(&u.scope, projects), u.var)
}

#[cfg(test)]
mod tests;
