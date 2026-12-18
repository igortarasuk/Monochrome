use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;

use mono_agents::harness::scan::Checked;
use mono_core::diagnostics::Tool;
use mono_core::domain::{Repo, RepoId};
use mono_core::settings::{Overview, Parsed, Scope, ScopeKind, Section, Setting};

pub(crate) use mono_core::redact::Masked;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TeamChoice {
    pub key: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Target {
    pub scope: Scope,
    pub setting: Setting,
}

impl Target {
    pub(crate) fn global(setting: Setting) -> Self {
        Self {
            scope: Scope::Global,
            setting,
        }
    }

    pub(super) fn repo(id: RepoId, setting: Setting) -> Self {
        Self {
            scope: Scope::Repo(id),
            setting,
        }
    }

    fn valid(&self) -> bool {
        matches!(
            (self.setting.scope_kind(), &self.scope),
            (ScopeKind::Global, Scope::Global)
                | (ScopeKind::Repo, Scope::Repo(_))
                | (ScopeKind::Both, _)
        )
    }

    fn inherits(&self) -> bool {
        self.setting.scope_kind() == ScopeKind::Both && self.scope != Scope::Global
    }

    fn sort_key(&self) -> (bool, String, Setting) {
        (self.scope == Scope::Global, self.scope.text(), self.setting)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RepoFacts {
    pub branch: Option<String>,
    pub mr: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Facts {
    pub installed: Vec<Tool>,
    pub repos: Vec<(RepoId, RepoFacts)>,
}

const HIDDEN: [Setting; 2] = [Setting::DefaultBranch, Setting::AllowDirectCommits];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Write {
    Set(Parsed),
    Inherit,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Planned {
    pub target: Target,
    pub write: Write,
    pub sent: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Effect {
    Load { job: u64 },
    Save { job: u64, writes: Vec<Planned> },
    SetToken { job: u64, value: Masked },
    ClearToken { job: u64 },
    LoadTeams { seq: u64 },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Msg {
    Opened,
    Loaded {
        job: u64,
        result: Result<Overview, String>,
    },
    Query(String),
    SelectRepo(RepoId),
    ShowNotifications(RepoId),
    ShowRepository(RepoId),
    Edit(Target, String),
    Set(Target, String),
    Commit(Target),
    Closed,
    Saved {
        job: u64,
        results: Vec<Result<(), String>>,
    },
    DismissCard,
    TokenEdit(Masked),
    TokenSet,
    TokenClear,
    TokenDone {
        job: u64,
        result: Result<bool, String>,
    },
    Teams {
        seq: u64,
        result: Result<Vec<TeamChoice>, String>,
    },
    ToggleAdvanced,
    RefreshTeams,
    Scanned {
        seq: u64,
        result: Result<super::jobs::Scan, String>,
    },
    ArmRemove(Option<String>),
    Facts {
        seq: u64,
        facts: Facts,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Card {
    pub title: String,
    pub lines: Vec<String>,
    pub error: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Edit {
    text: String,
    committed: bool,
    save_error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct StoredRepo {
    repo: Repo,
    overrides: HashMap<Setting, String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Stored {
    global: HashMap<Setting, String>,
    secrets: Vec<Setting>,
    repos: Vec<StoredRepo>,
}

impl Stored {
    fn from_overview(o: Overview) -> Self {
        Self {
            global: o.global.into_iter().collect(),
            secrets: o.secrets_set,
            repos: o
                .repos
                .into_iter()
                .map(|r| StoredRepo {
                    repo: r.repo,
                    overrides: r.overrides.into_iter().collect(),
                })
                .collect(),
        }
    }

    fn repo_mut(&mut self, id: RepoId) -> Option<&mut StoredRepo> {
        self.repos.iter_mut().find(|r| r.repo.id == id)
    }

    fn text(&self, t: &Target) -> Option<String> {
        match &t.scope {
            Scope::Global => self.global.get(&t.setting).cloned(),
            Scope::Repo(id) => {
                let r = self.repos.iter().find(|r| r.repo.id == *id)?;
                match t.setting {
                    Setting::DefaultBranch => Some(r.repo.default_branch.clone()),
                    Setting::AllowDirectCommits => Some(r.repo.allow_direct_commits.to_string()),
                    s => r.overrides.get(&s).cloned(),
                }
            }
        }
    }

    fn confirm(&mut self, t: &Target, write: &Write) {
        match (&t.scope, write) {
            (Scope::Global, Write::Set(p)) => {
                self.global.insert(t.setting, p.text());
            }
            (Scope::Global, Write::Inherit) => {}
            (Scope::Repo(id), w) => {
                let Some(r) = self.repo_mut(*id) else { return };
                match (t.setting, w) {
                    (Setting::DefaultBranch, Write::Set(p)) => r.repo.default_branch = p.text(),
                    (Setting::AllowDirectCommits, Write::Set(p)) => {
                        r.repo.allow_direct_commits = p.text() == "true";
                    }
                    (s, Write::Set(p)) => {
                        r.overrides.insert(s, p.text());
                    }
                    (s, Write::Inherit) => {
                        r.overrides.remove(&s);
                    }
                }
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Plan {
    Same,
    Invalid(String),
    Do(Write),
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Busy {
    Load(u64),
    Save(u64, Vec<Planned>),
    Token(u64),
}

impl Busy {
    fn id(&self) -> u64 {
        match self {
            Busy::Load(j) | Busy::Save(j, _) | Busy::Token(j) => *j,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Queued {
    Load,
    SetToken(Masked),
    ClearToken,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Field {
    pub text: String,
    pub inherited: Option<String>,
    pub error: Option<String>,
    pub pending: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SectionRows {
    pub section: Section,
    pub settings: Vec<Setting>,
    pub advanced: Vec<Setting>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RepoRow {
    pub id: RepoId,
    pub name: String,
    pub path: String,
    pub branch: Option<String>,
    pub mr: Option<bool>,
    pub selected: bool,
}

#[derive(Debug, Default)]
pub(crate) struct SettingsModel {
    stored: Option<Stored>,
    edits: HashMap<Target, Edit>,
    busy: Option<Busy>,
    queue: VecDeque<Queued>,
    next_job: u64,
    query: String,
    selected: Option<RepoId>,
    wanted: Option<RepoId>,
    card: Option<Card>,
    token: Masked,
    advanced: bool,
    teams: Vec<TeamChoice>,
    teams_seq: u64,
    teams_due: bool,
    teams_asked: bool,
    scans: Vec<Checked>,
    sessions: Vec<(String, usize)>,
    armed: Option<String>,
    scan_seq: u64,
    scan_due: bool,
    installed: Option<Vec<Tool>>,
    facts: HashMap<RepoId, RepoFacts>,
    facts_seq: u64,
}

fn contains_ci(haystack: &str, needle: &str) -> bool {
    haystack.to_lowercase().contains(&needle.to_lowercase())
}

impl SettingsModel {
    pub(super) fn update(&mut self, msg: Msg) -> Vec<Effect> {
        match msg {
            Msg::Opened => self.enqueue_load(false),
            Msg::Loaded { job, result } => self.loaded(job, result),
            Msg::Query(q) => {
                self.commit_all_except(None);
                self.query = q;
            }
            Msg::SelectRepo(id) => {
                self.commit_all_except(None);
                self.select_known(id);
            }
            Msg::ShowNotifications(id) => {
                self.commit_all_except(None);
                Section::Notifications.title().clone_into(&mut self.query);
                self.wanted = Some(id);
                self.select_known(id);
            }
            Msg::ShowRepository(id) => {
                self.commit_all_except(None);
                Section::Repositories.title().clone_into(&mut self.query);
                self.wanted = Some(id);
                self.select_known(id);
            }
            Msg::Edit(target, text) => {
                self.keep_projects(&target);
                self.edit(target, text, false);
            }
            Msg::Set(target, text) => {
                self.armed = None;
                self.keep_projects(&target);
                self.edit(target, text, true);
            }
            Msg::Commit(target) => {
                if let Some(e) = self.edits.get_mut(&target) {
                    e.committed = true;
                }
            }
            Msg::Closed => self.commit_all_except(None),
            Msg::Saved { job, results } => self.saved(job, &results),
            Msg::DismissCard => self.card = None,
            Msg::TokenEdit(text) => self.token = text,
            Msg::TokenSet => self.request_token(),
            Msg::TokenClear => {
                if !self.queue.contains(&Queued::ClearToken) {
                    self.queue.push_back(Queued::ClearToken);
                }
            }
            Msg::TokenDone { job, result } => self.token_done(job, result),
            Msg::Teams { seq, result } => self.teams_read(seq, result),
            Msg::ToggleAdvanced => self.advanced = !self.advanced,
            Msg::RefreshTeams => self.teams_due |= !self.teams_asked,
            Msg::Scanned { seq, result } => self.scanned(seq, result),
            Msg::ArmRemove(name) => self.armed = name,
            Msg::Facts { seq, facts } => self.facts_read(seq, facts),
        }
        self.pump()
    }

    fn select_known(&mut self, id: RepoId) {
        if self
            .stored
            .as_ref()
            .is_some_and(|s| s.repos.iter().any(|r| r.repo.id == id))
        {
            self.selected = Some(id);
        }
    }

    fn take_busy(&mut self, job: u64, kind: impl Fn(&Busy) -> bool) -> Option<Busy> {
        if self.busy.as_ref().is_some_and(|b| b.id() == job && kind(b)) {
            self.busy.take()
        } else {
            tracing::debug!(
                job,
                "settings result of a job that is not in flight; ignored"
            );
            None
        }
    }

    fn edit(&mut self, target: Target, text: String, committed: bool) {
        if self.stored.is_none() || !target.valid() {
            return;
        }
        self.commit_all_except(Some(&target));
        self.edits.insert(
            target,
            Edit {
                text,
                committed,
                save_error: None,
            },
        );
    }

    fn commit_all_except(&mut self, keep: Option<&Target>) {
        for (t, e) in &mut self.edits {
            if Some(t) != keep {
                e.committed = true;
            }
        }
    }

    fn request_token(&mut self) {
        let typed = std::mem::take(&mut self.token);
        match Setting::LinearToken.parse(typed.expose()) {
            Ok(_) => self.queue.push_back(Queued::SetToken(typed)),
            Err(e) => self.card = Some(error("Linear API token", vec![e])),
        }
    }

    fn token_done(&mut self, job: u64, result: Result<bool, String>) {
        if self
            .take_busy(job, |b| matches!(b, Busy::Token(_)))
            .is_none()
        {
            return;
        }
        match result {
            Ok(set) => {
                if let Some(stored) = self.stored.as_mut() {
                    stored.secrets.retain(|s| *s != Setting::LinearToken);
                    if set {
                        stored.secrets.push(Setting::LinearToken);
                    }
                }
                self.teams_due = true;
            }
            Err(e) => {
                self.card = Some(error("Could not save the token", vec![e]));
            }
        }
    }

    fn teams_read(&mut self, seq: u64, result: Result<Vec<TeamChoice>, String>) {
        if seq != self.teams_seq {
            tracing::debug!(seq, "teams of an older read; ignored");
            return;
        }
        match result {
            Ok(teams) => self.teams = teams,
            Err(e) => {
                tracing::debug!("no teams: {e}");
                self.teams.clear();
            }
        }
    }

    fn scanned(&mut self, seq: u64, result: Result<super::jobs::Scan, String>) {
        if seq != self.scan_seq {
            return;
        }
        match result {
            Ok((scans, sessions)) => (self.scans, self.sessions) = (scans, sessions),
            Err(e) => {
                tracing::warn!("profiles not scanned: {e}");
                self.scans.clear();
                self.sessions.clear();
            }
        }
    }

    fn facts_read(&mut self, seq: u64, facts: Facts) {
        if seq != self.facts_seq {
            return;
        }
        self.installed = Some(facts.installed);
        self.facts = facts.repos.into_iter().collect();
    }

    fn keep_projects(&mut self, target: &Target) {
        let setting = target.setting;
        if target.scope != Scope::Global || !new_projects_only(setting) {
            return;
        }
        let Some(stored) = self.stored.as_ref() else {
            return;
        };
        let now = self.field(&Target::global(setting)).text;
        let now = if now.trim().is_empty() {
            setting.default_text()
        } else {
            now
        };
        let ids: Vec<RepoId> = stored.repos.iter().map(|r| r.repo.id).collect();
        for id in ids {
            let t = Target::repo(id, setting);
            if self.stored_text(&t).is_none() && !self.edits.contains_key(&t) {
                self.edit(t, now.clone(), true);
            }
        }
    }

    fn enqueue_load(&mut self, front: bool) {
        let running = matches!(self.busy, Some(Busy::Load(_)));
        if running || self.queue.contains(&Queued::Load) {
            return;
        }
        if front {
            self.queue.push_front(Queued::Load);
        } else {
            self.queue.push_back(Queued::Load);
        }
    }

    fn loaded(&mut self, job: u64, result: Result<Overview, String>) {
        if self
            .take_busy(job, |b| matches!(b, Busy::Load(_)))
            .is_none()
        {
            return;
        }
        match result {
            Ok(overview) => {
                self.stored = Some(Stored::from_overview(overview));
                self.card = None;
                let done: Vec<Target> = self
                    .edits
                    .iter()
                    .filter(|(t, e)| e.save_error.is_none() && self.plan(t, &e.text) == Plan::Same)
                    .map(|(t, _)| t.clone())
                    .collect();
                for t in done {
                    self.edits.remove(&t);
                }
                let first = self
                    .stored
                    .as_ref()
                    .and_then(|s| s.repos.first())
                    .map(|r| r.repo.id);
                let kept = self.selected.filter(|id| {
                    self.stored
                        .as_ref()
                        .is_some_and(|s| s.repos.iter().any(|r| r.repo.id == *id))
                });
                let wanted = self.wanted.take().filter(|id| {
                    self.stored
                        .as_ref()
                        .is_some_and(|s| s.repos.iter().any(|r| r.repo.id == *id))
                });
                self.selected = wanted.or(kept).or(first);
            }
            Err(e) => self.card = Some(error("Cannot read settings", vec![e])),
        }
    }

    fn saved(&mut self, job: u64, results: &[Result<(), String>]) {
        let Some(Busy::Save(_, writes)) = self.take_busy(job, |b| matches!(b, Busy::Save(..)))
        else {
            return;
        };
        let mut failures = Vec::new();
        for (ix, w) in writes.iter().enumerate() {
            let outcome = results
                .get(ix)
                .cloned()
                .unwrap_or_else(|| Err("no result".into()));
            let current = self.edits.get(&w.target).is_some_and(|e| e.text == w.sent);
            match outcome {
                Ok(()) => {
                    if matches!(
                        w.target.setting,
                        Setting::LinearEndpoint | Setting::LinearKeyFile
                    ) {
                        self.teams_due = true;
                    }
                    if w.target.setting == Setting::AgentProfiles {
                        self.scan_due = true;
                    }
                    if let Some(stored) = self.stored.as_mut() {
                        stored.confirm(&w.target, &w.write);
                    }
                    if current {
                        self.edits.remove(&w.target);
                    }
                }
                Err(e) => {
                    failures.push(format!("{}: {e}", w.target.setting.label()));
                    if current && let Some(edit) = self.edits.get_mut(&w.target) {
                        edit.save_error = Some(e);
                    }
                }
            }
        }
        if !failures.is_empty() {
            self.card = Some(error("Could not save", failures));
        }
    }

    fn pump(&mut self) -> Vec<Effect> {
        let mut fx = Vec::new();
        if self.teams_due && self.stored.is_some() {
            self.teams_due = false;
            self.teams_asked = true;
            self.teams_seq += 1;
            fx.push(Effect::LoadTeams {
                seq: self.teams_seq,
            });
        }
        fx.extend(self.pump_job());
        fx
    }

    fn pump_job(&mut self) -> Vec<Effect> {
        if self.busy.is_some() {
            return vec![];
        }
        let writes = self.dirty();
        if !writes.is_empty() {
            let job = self.new_job();
            self.busy = Some(Busy::Save(job, writes.clone()));
            return vec![Effect::Save { job, writes }];
        }
        let Some(next) = self.queue.pop_front() else {
            return vec![];
        };
        let job = self.new_job();
        match next {
            Queued::SetToken(value) => {
                self.busy = Some(Busy::Token(job));
                vec![Effect::SetToken { job, value }]
            }
            Queued::ClearToken => {
                self.busy = Some(Busy::Token(job));
                vec![Effect::ClearToken { job }]
            }
            Queued::Load => {
                self.busy = Some(Busy::Load(job));
                vec![Effect::Load { job }]
            }
        }
    }

    fn new_job(&mut self) -> u64 {
        self.next_job += 1;
        self.next_job
    }

    fn plan(&self, t: &Target, text: &str) -> Plan {
        let Some(stored) = self.stored.as_ref() else {
            return Plan::Invalid("settings are not loaded".into());
        };
        let current = stored.text(t);
        if t.inherits() && text.trim().is_empty() {
            return if current.is_some() {
                Plan::Do(Write::Inherit)
            } else {
                Plan::Same
            };
        }
        match t.setting.parse(text) {
            Err(e) => Plan::Invalid(e),
            Ok(p) => {
                let same = current.and_then(|c| t.setting.parse(&c).ok()).as_ref() == Some(&p);
                if same {
                    Plan::Same
                } else {
                    Plan::Do(Write::Set(p))
                }
            }
        }
    }

    fn dirty(&self) -> Vec<Planned> {
        let mut edits: Vec<(&Target, &Edit)> = self
            .edits
            .iter()
            .filter(|(_, e)| e.committed && e.save_error.is_none())
            .collect();
        edits.sort_by_key(|(t, _)| t.sort_key());
        edits
            .into_iter()
            .filter_map(|(t, e)| match self.plan(t, &e.text) {
                Plan::Do(write) => Some(Planned {
                    target: t.clone(),
                    write,
                    sent: e.text.clone(),
                }),
                Plan::Same | Plan::Invalid(_) => None,
            })
            .collect()
    }

    pub(super) fn is_loaded(&self) -> bool {
        self.stored.is_some()
    }

    #[cfg(test)]
    pub(super) fn is_idle(&self) -> bool {
        self.busy.is_none() && self.queue.is_empty()
    }

    pub(crate) fn status(&self) -> Option<&'static str> {
        self.busy.as_ref().map(|b| match b {
            Busy::Load(_) => "reading…",
            Busy::Save(..) | Busy::Token(_) => "saving…",
        })
    }

    pub(super) fn card(&self) -> Option<&Card> {
        self.card.as_ref()
    }

    pub(crate) fn query(&self) -> &str {
        &self.query
    }

    pub(super) fn field(&self, t: &Target) -> Field {
        let stored = self.stored.as_ref().and_then(|s| s.text(t));
        let edit = self.edits.get(t);
        let text = match edit {
            Some(e) => e.text.clone(),
            None => stored.unwrap_or_default(),
        };
        let inherited = t.inherits().then(|| {
            self.stored
                .as_ref()
                .and_then(|s| s.text(&Target::global(t.setting)))
                .unwrap_or_else(|| t.setting.default_text())
        });
        let plan = edit.map(|e| self.plan(t, &e.text));
        let error = edit.and_then(|e| e.save_error.clone()).or(match &plan {
            Some(Plan::Invalid(msg)) => Some(msg.clone()),
            _ => None,
        });
        Field {
            text,
            inherited,
            error,
            pending: matches!(plan, Some(Plan::Do(_))),
        }
    }

    fn shown(&self, s: Setting) -> bool {
        s.in_overlay()
            && !HIDDEN.contains(&s)
            && (lint_tool(s).is_none() || self.installed_tool(s))
            && (s != Setting::Glass || crate::glass::PLATFORM)
            && (s != Setting::GlassOpacity || crate::glass::PLATFORM)
            && (s != Setting::LinearTeam
                || self.teams.len() > 1
                || !self.field(&Target::global(s)).text.trim().is_empty())
    }

    pub(crate) fn sections(&self) -> Vec<SectionRows> {
        let q = self.query.trim();
        Section::ALL
            .into_iter()
            .filter_map(|section| {
                let all: Vec<Setting> = Setting::ALL
                    .into_iter()
                    .filter(|s| s.section() == section && lint_tool(*s).is_none() && self.shown(*s))
                    .collect();
                let keep: Vec<Setting> = if q.is_empty() || contains_ci(section.title(), q) {
                    all
                } else {
                    all.into_iter()
                        .filter(|s| contains_ci(s.label(), q))
                        .collect()
                };
                let (advanced, settings): (Vec<Setting>, Vec<Setting>) =
                    keep.into_iter().partition(|s| s.advanced());
                let block = (matches!(
                    section,
                    Section::Monos | Section::Repositories | Section::Sync | Section::Tools
                ) && (q.is_empty() || contains_ci(section.title(), q)))
                    || (section == Section::General
                        && !q.is_empty()
                        && (contains_ci(super::embed::EMBEDDINGS, q)
                            || contains_ci(super::speech::SPEECH, q)));
                (block || !settings.is_empty() || !advanced.is_empty()).then_some(SectionRows {
                    section,
                    settings,
                    advanced,
                })
            })
            .collect()
    }

    pub(super) fn token_set(&self) -> bool {
        self.stored
            .as_ref()
            .is_some_and(|s| s.secrets.contains(&Setting::LinearToken))
    }

    pub(super) fn token_typed(&self) -> &Masked {
        &self.token
    }

    pub(super) fn teams(&self) -> &[TeamChoice] {
        &self.teams
    }

    pub(super) fn next_scan(&mut self) -> u64 {
        self.scan_due = false;
        self.scan_seq += 1;
        self.scan_seq
    }

    pub(super) fn scan_due(&self) -> bool {
        self.scan_due
    }

    pub(super) fn stored_text(&self, t: &Target) -> Option<String> {
        self.stored.as_ref().and_then(|s| s.text(t))
    }

    pub(super) fn sessions_of(&self, name: &str) -> usize {
        self.sessions
            .iter()
            .find(|(n, _)| n == name)
            .map_or(0, |(_, c)| *c)
    }

    pub(super) fn armed(&self) -> Option<&str> {
        self.armed.as_deref()
    }

    pub(super) fn scan(&self, name: &str) -> Option<&Checked> {
        self.scans.iter().find(|c| c.name == name)
    }

    pub(super) fn advanced_open(&self) -> bool {
        let q = self.query.trim();
        self.advanced
            || (!q.is_empty()
                && !Section::ALL.iter().any(|s| contains_ci(s.title(), q))
                && Setting::ALL
                    .into_iter()
                    .any(|s| s.advanced() && contains_ci(s.label(), q)))
    }

    pub(super) fn repo_count(&self) -> usize {
        self.stored.as_ref().map_or(0, |s| s.repos.len())
    }

    pub(super) fn repo_row(&self, ix: usize) -> Option<RepoRow> {
        let r = &self.stored.as_ref()?.repos.get(ix)?.repo;
        let facts = self.facts.get(&r.id);
        Some(RepoRow {
            id: r.id,
            name: r.name.clone(),
            path: r.path.display().to_string(),
            branch: facts.and_then(|f| f.branch.clone()),
            mr: facts.map(|f| f.mr),
            selected: self.selected == Some(r.id),
        })
    }

    pub(super) fn fact_targets(&self) -> Vec<(RepoId, PathBuf, bool)> {
        self.stored.as_ref().map_or_else(Vec::new, |s| {
            s.repos
                .iter()
                .map(|r| (r.repo.id, r.repo.path.clone(), r.repo.allow_direct_commits))
                .collect()
        })
    }

    pub(crate) fn next_facts(&mut self) -> u64 {
        self.facts_seq += 1;
        self.facts_seq
    }

    pub(super) fn lint_settings(&self) -> Vec<Setting> {
        Setting::ALL
            .into_iter()
            .filter(|s| lint_tool(*s).is_some() && self.shown(*s))
            .collect()
    }

    fn installed_tool(&self, s: Setting) -> bool {
        lint_tool(s).is_some_and(|t| self.installed.as_ref().is_some_and(|i| i.contains(&t)))
    }

    pub(super) fn lint_on(&self, t: &Target) -> bool {
        let own = self.field(t).text;
        let own = own.trim();
        if !own.is_empty() {
            return own == "true";
        }
        match t.scope {
            Scope::Global => t.setting.default_text().trim() == "true",
            Scope::Repo(_) => self.lint_on(&Target::global(t.setting)),
        }
    }

    pub(super) fn repo_name(&self, id: RepoId) -> Option<&str> {
        let repos = &self.stored.as_ref()?.repos;
        repos
            .iter()
            .find(|r| r.repo.id == id)
            .map(|r| r.repo.name.as_str())
    }

    pub(super) fn repo_avatar(&self, id: RepoId) -> Option<AvatarChoice> {
        let repo = &self
            .stored
            .as_ref()?
            .repos
            .iter()
            .find(|r| r.repo.id == id)?
            .repo;
        Some(AvatarChoice {
            glyph: repo.meta.glyph.clone(),
            auto_from: repo
                .path
                .file_name()
                .map_or_else(|| repo.name.clone(), |n| n.to_string_lossy().into_owned()),
            colour: repo.meta.colour.clone(),
        })
    }

    pub(crate) fn selected_repo(&self) -> Option<RepoId> {
        self.selected
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct AvatarChoice {
    pub(super) glyph: Option<String>,
    pub(super) auto_from: String,
    pub(super) colour: Option<String>,
}

fn new_projects_only(s: Setting) -> bool {
    matches!(
        s,
        Setting::BranchPattern
            | Setting::NotifyAgentDone
            | Setting::NotifyNeedsInput
            | Setting::NotifyCiFailed
    )
}

pub(super) fn lint_tool(s: Setting) -> Option<Tool> {
    Tool::ALL.into_iter().find(|t| t.setting() == s)
}

fn error(title: &str, lines: Vec<String>) -> Card {
    Card {
        title: title.into(),
        lines,
        error: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mono_core::settings::Settings;
    use mono_core::store::{Store, repos};

    fn repo(path: &str) -> Repo {
        Repo {
            id: RepoId::new(),
            path: path.into(),
            name: path.rsplit('/').next().unwrap().into(),
            default_branch: "main".into(),
            allow_direct_commits: false,
            meta: mono_core::domain::RepoMeta::default(),
        }
    }

    fn overview(rs: &[Repo]) -> Overview {
        let store = Store::open_in_memory().unwrap();
        for r in rs {
            repos::insert(store.conn(), r).unwrap();
        }
        Settings::new(store).overview().unwrap()
    }

    fn loaded(rs: &[Repo]) -> SettingsModel {
        let mut m = SettingsModel::default();
        let [Effect::Load { job }] = m.update(Msg::Opened)[..] else {
            panic!("no load")
        };
        assert!(
            m.update(Msg::Loaded {
                job,
                result: Ok(overview(rs)),
            })
            .is_empty()
        );
        m
    }

    fn theme() -> Target {
        Target::global(Setting::Theme)
    }

    #[test]
    fn an_inherited_field_without_a_global_row_shows_the_default() {
        let r = repo("/src/acme");
        let mut m = SettingsModel::default();
        let [Effect::Load { job }] = m.update(Msg::Opened)[..] else {
            panic!("no load")
        };
        let mut o = overview(std::slice::from_ref(&r));
        o.global.clear();
        m.update(Msg::Loaded { job, result: Ok(o) });
        let f = m.field(&Target::repo(r.id, Setting::BranchPattern));
        assert_eq!(f.inherited, Some(Setting::BranchPattern.default_text()));
    }

    fn edit(m: &mut SettingsModel, t: &Target, text: &str) -> Vec<Effect> {
        m.update(Msg::Set(t.clone(), text.into()))
    }

    fn type_in(m: &mut SettingsModel, t: &Target, text: &str) -> Vec<Effect> {
        m.update(Msg::Edit(t.clone(), text.into()))
    }

    fn save_job(effects: &[Effect]) -> (u64, Vec<Planned>) {
        match effects {
            [Effect::Save { job, writes }] => (*job, writes.clone()),
            other => panic!("expected one save, got {other:?}"),
        }
    }

    fn saved_ok(job: u64, n: usize) -> Msg {
        Msg::Saved {
            job,
            results: vec![Ok(()); n],
        }
    }

    #[test]
    fn opened_asks_for_one_load_at_a_time() {
        let mut m = SettingsModel::default();
        assert_eq!(m.update(Msg::Opened), vec![Effect::Load { job: 1 }]);
        assert_eq!(m.status(), Some("reading…"));
        assert!(m.update(Msg::Opened).is_empty(), "one is already running");
        assert!(!m.is_loaded() && !m.is_idle());
        m.update(Msg::Loaded {
            job: 1,
            result: Ok(overview(&[])),
        });
        assert!(m.is_loaded() && m.is_idle() && m.status().is_none());
        assert_eq!(m.update(Msg::Opened), vec![Effect::Load { job: 2 }]);
    }

    #[test]
    fn loaded_fills_the_fields_with_defaults_and_selects_the_first_repo() {
        let (a, b) = (repo("/src/acme"), repo("/src/beta"));
        let m = loaded(&[b, a.clone()]);
        let f = m.field(&theme());
        assert_eq!(f.text, "graphite");
        assert!(!f.pending && f.error.is_none() && f.inherited.is_none());
        assert_eq!(m.field(&Target::global(Setting::UiFontSize)).text, "13");
        assert_eq!(m.repo_count(), 2);
        assert_eq!(m.selected_repo(), Some(a.id), "the list is ordered by name");
        let row = m.repo_row(0).unwrap();
        assert_eq!(
            (row.name.as_str(), row.branch.as_deref(), row.mr),
            ("acme", None, None),
            "branch and mode wait for the facts read"
        );
        assert!(row.selected && row.path == "/src/acme");
        assert!(!m.repo_row(1).unwrap().selected);
        assert!(m.repo_row(2).is_none());
    }

    #[test]
    fn a_failed_load_shows_a_card_and_keeps_what_was_read() {
        let mut m = SettingsModel::default();
        m.update(Msg::Opened);
        m.update(Msg::Loaded {
            job: 1,
            result: Err("disk full".into()),
        });
        let card = m.card().unwrap();
        assert!(card.error && card.title == "Cannot read settings");
        assert_eq!(card.lines, ["disk full"]);
        assert!(!m.is_loaded());

        let mut ok = loaded(&[]);
        ok.update(Msg::Opened);
        ok.update(Msg::Loaded {
            job: 2,
            result: Err("gone".into()),
        });
        assert!(ok.is_loaded(), "the earlier values stay");
    }

    #[test]
    fn a_result_of_another_job_is_ignored() {
        let mut m = SettingsModel::default();
        m.update(Msg::Opened);
        m.update(Msg::Loaded {
            job: 99,
            result: Ok(overview(&[])),
        });
        assert!(
            !m.is_loaded() && m.status().is_some(),
            "job 1 is still in flight"
        );
        m.update(Msg::Saved {
            job: 1,
            results: vec![],
        });
        assert!(m.status().is_some(), "a save result does not end a load");
    }

    #[test]
    fn query_matches_titles_and_labels_in_any_case() {
        let mut m = loaded(&[]);
        let titles = |m: &SettingsModel| -> Vec<&'static str> {
            m.sections().iter().map(|s| s.section.title()).collect()
        };
        assert_eq!(
            titles(&m),
            [
                "General",
                "Repositories",
                "Git",
                "Notifications",
                "Linear",
                "Agents",
                "Monos",
                "Audit",
                "Sync",
                "Tools"
            ]
        );
        m.update(Msg::Query("  ".into()));
        assert_eq!(
            titles(&m),
            [
                "General",
                "Repositories",
                "Git",
                "Notifications",
                "Linear",
                "Agents",
                "Monos",
                "Audit",
                "Sync",
                "Tools"
            ]
        );
        m.update(Msg::Query("BRANCH".into()));
        assert_eq!(m.query(), "BRANCH");
        assert_eq!(titles(&m), ["Git"], "the default branch is not a field");
        let rows = m.sections();
        assert_eq!(rows[0].settings, [Setting::BranchPattern]);
        m.update(Msg::Query("git".into()));
        let rows = m.sections();
        assert_eq!(titles(&m), ["Git"], "title match; labels of others do not");
        m.update(Msg::Query("key file".into()));
        assert!(m.sections()[0].settings.is_empty());
        assert_eq!(m.sections()[0].advanced, [Setting::LinearKeyFile]);
        m.update(Msg::Query("git".into()));
        assert_eq!(
            rows[0].settings.len(),
            4,
            "a title match shows every setting"
        );
        m.update(Msg::Query("theme".into()));
        assert_eq!(m.sections()[0].settings, [Setting::Theme]);
        m.update(Msg::Query("zzz".into()));
        assert!(m.sections().is_empty());
    }

    #[test]
    fn select_repo_takes_only_a_known_repo() {
        let (a, b) = (repo("/src/acme"), repo("/src/beta"));
        let mut m = loaded(&[a.clone(), b.clone()]);
        m.update(Msg::SelectRepo(b.id));
        assert_eq!(m.selected_repo(), Some(b.id));
        m.update(Msg::SelectRepo(RepoId::new()));
        assert_eq!(m.selected_repo(), Some(b.id));
        assert!(m.repo_row(1).unwrap().selected);
        m.update(Msg::Opened);
        m.update(Msg::Loaded {
            job: 2,
            result: Ok(overview(&[a])),
        });
        assert!(m.selected_repo().is_some());
        assert_ne!(m.selected_repo(), Some(b.id));
    }

    #[test]
    fn a_valid_edit_is_saved_and_confirmed() {
        let mut m = loaded(&[]);
        let fx = edit(&mut m, &theme(), "black");
        let (job, writes) = save_job(&fx);
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].target, theme());
        assert_eq!(
            writes[0].write,
            Write::Set(Setting::Theme.parse("black").unwrap())
        );
        assert_eq!(writes[0].sent, "black");
        assert_eq!(m.status(), Some("saving…"));
        let f = m.field(&theme());
        assert!(f.pending && f.text == "black");
        assert!(m.update(saved_ok(job, 1)).is_empty());
        let f = m.field(&theme());
        assert!(!f.pending && f.text == "black", "stored now says black");
        assert!(m.is_idle());
    }

    #[test]
    fn edits_made_while_a_job_runs_wait_and_then_save_in_order() {
        let mut m = loaded(&[]);
        let (job, _) = save_job(&edit(&mut m, &theme(), "black"));
        assert!(edit(&mut m, &Target::global(Setting::UiFontSize), "15").is_empty());
        assert!(edit(&mut m, &Target::global(Setting::MonoFontSize), "16").is_empty());
        let fx = m.update(saved_ok(job, 1));
        let (job2, writes) = save_job(&fx);
        let order: Vec<Setting> = writes.iter().map(|w| w.target.setting).collect();
        assert_eq!(order, [Setting::UiFontSize, Setting::MonoFontSize]);
        assert!(m.update(saved_ok(job2, 2)).is_empty());
        assert!(m.is_idle());
    }

    #[test]
    fn typing_during_a_save_keeps_the_newer_text() {
        let mut m = loaded(&[]);
        let ui = Target::global(Setting::UiFontSize);
        let (job, _) = save_job(&edit(&mut m, &ui, "9"));
        edit(&mut m, &ui, "15");
        let fx = m.update(saved_ok(job, 1));
        assert_eq!(
            m.field(&ui).text,
            "15",
            "the older save did not overwrite the box"
        );
        let (job2, writes) = save_job(&fx);
        assert_eq!(writes[0].sent, "15");
        m.update(saved_ok(job2, 1));
        assert!(!m.field(&ui).pending);
    }

    #[test]
    fn an_edit_during_a_load_survives_the_load() {
        let mut m = loaded(&[]);
        let [Effect::Load { job }] = m.update(Msg::Opened)[..] else {
            panic!("no load")
        };
        assert!(
            edit(&mut m, &theme(), "black").is_empty(),
            "the load runs first"
        );
        m.update(Msg::Loaded {
            job,
            result: Ok(overview(&[])),
        });
        let fx = m.update(Msg::Opened);
        assert!(fx.is_empty());
        assert_eq!(m.field(&theme()).text, "black");
    }

    #[test]
    fn a_load_never_replaces_a_typed_value_and_the_edit_is_saved_after_it() {
        let mut m = loaded(&[]);
        m.update(Msg::Opened);
        edit(&mut m, &theme(), "black");
        let fx = m.update(Msg::Loaded {
            job: 2,
            result: Ok(overview(&[])),
        });
        let (_, writes) = save_job(&fx);
        assert_eq!(writes[0].sent, "black");
        assert_eq!(m.field(&theme()).text, "black");
    }

    #[test]
    fn an_edit_the_load_already_contains_is_dropped() {
        let mut m = loaded(&[]);
        m.update(Msg::Opened);
        assert!(edit(&mut m, &theme(), "one").is_empty());
        m.update(Msg::Loaded {
            job: 2,
            result: Ok(overview(&[])),
        });
        assert!(!m.field(&theme()).pending);
        assert!(m.is_idle());
    }

    #[test]
    fn an_invalid_edit_is_shown_with_its_reason_and_not_saved() {
        let mut m = loaded(&[]);
        let ui = Target::global(Setting::UiFontSize);
        assert!(edit(&mut m, &ui, "99").is_empty());
        let f = m.field(&ui);
        assert_eq!(f.text, "99");
        assert_eq!(f.error.as_deref(), Some("between 8 and 32"));
        assert!(!f.pending);
        let fx = edit(&mut m, &ui, "16");
        assert_eq!(save_job(&fx).1[0].sent, "16");
        assert!(m.field(&ui).error.is_none());
    }

    #[test]
    fn edits_that_cannot_apply_are_ignored() {
        let mut m = SettingsModel::default();
        assert!(
            edit(&mut m, &theme(), "black").is_empty(),
            "nothing is loaded yet"
        );
        assert_eq!(m.field(&theme()).text, "");
        let mut m = loaded(&[repo("/src/acme")]);
        assert!(edit(&mut m, &Target::global(Setting::DefaultBranch), "x").is_empty());
        let id = m.selected_repo().unwrap();
        assert!(edit(&mut m, &Target::repo(id, Setting::Theme), "black").is_empty());
        assert_eq!(m.field(&theme()).text, "graphite");
    }

    #[test]
    fn a_failed_save_marks_the_field_and_is_not_retried_until_edited() {
        let mut m = loaded(&[]);
        let (job, _) = save_job(&edit(&mut m, &theme(), "black"));
        assert!(
            m.update(Msg::Saved {
                job,
                results: vec![Err("database is locked".into())],
            })
            .is_empty()
        );
        let f = m.field(&theme());
        assert_eq!(f.error.as_deref(), Some("database is locked"));
        assert_eq!(f.text, "black");
        let card = m.card().unwrap();
        assert!(card.error && card.lines == ["Theme: database is locked"]);
        assert!(m.is_idle(), "no retry loop");
        let fx = edit(&mut m, &theme(), "one");
        assert!(fx.is_empty(), "grey equals the stored value");
        let fx = edit(&mut m, &theme(), "black");
        assert_eq!(save_job(&fx).1[0].sent, "black");
    }

    #[test]
    fn a_save_with_a_missing_result_counts_as_failed() {
        let mut m = loaded(&[]);
        let (job, _) = save_job(&edit(&mut m, &theme(), "black"));
        m.update(Msg::Saved {
            job,
            results: vec![],
        });
        assert_eq!(m.field(&theme()).error.as_deref(), Some("no result"));
    }

    #[test]
    fn a_stale_save_result_is_ignored() {
        let mut m = loaded(&[]);
        let (job, _) = save_job(&edit(&mut m, &theme(), "black"));
        m.update(saved_ok(job + 7, 1));
        assert!(m.field(&theme()).pending, "the real job is still running");
        assert_eq!(m.status(), Some("saving…"));
    }

    #[test]
    fn repo_values_save_to_the_repo_and_show_in_its_row() {
        let r = repo("/src/acme");
        let mut m = loaded(std::slice::from_ref(&r));
        let stale = m.next_facts();
        let seq = m.next_facts();
        let facts = |branch: &str, mr: bool| Facts {
            installed: vec![Tool::Tflint],
            repos: vec![(
                r.id,
                RepoFacts {
                    branch: Some(branch.into()),
                    mr,
                },
            )],
        };
        m.update(Msg::Facts {
            seq: stale,
            facts: facts("old", false),
        });
        assert_eq!(
            m.repo_row(0).unwrap().branch,
            None,
            "an older read is dropped"
        );
        m.update(Msg::Facts {
            seq,
            facts: facts("trunk", true),
        });
        let row = m.repo_row(0).unwrap();
        assert_eq!((row.branch.as_deref(), row.mr), (Some("trunk"), Some(true)));
        let fx = edit(&mut m, &Target::repo(r.id, Setting::DefaultBranch), "dev");
        let (job, _) = save_job(&fx);
        m.update(saved_ok(job, 1));
        assert_eq!(
            m.repo_row(0).unwrap().branch.as_deref(),
            Some("trunk"),
            "the row shows git, not the stored field"
        );
        assert!(m.is_idle());
    }

    #[test]
    fn the_repositories_section_has_no_fields_and_the_group_stays_a_repo_target() {
        let rows = loaded(&[]).sections();
        let repos = rows
            .iter()
            .find(|r| r.section == Section::Repositories)
            .unwrap();
        assert!(
            repos.settings.is_empty(),
            "branch, direct commits and linters are not fields here: {:?}",
            repos.settings
        );
    }

    #[test]
    fn a_repo_override_inherits_when_emptied() {
        let r = repo("/src/acme");
        let mut m = loaded(std::slice::from_ref(&r));
        let push = Target::repo(r.id, Setting::BranchPattern);
        assert_eq!(m.field(&push).inherited.as_deref(), Some("{task}-{slug}"));
        assert_eq!(m.field(&push).text, "");
        assert!(
            edit(&mut m, &push, "").is_empty(),
            "nothing to inherit from: no change"
        );
        let fx = edit(&mut m, &push, "x-{slug}");
        let (job, _) = save_job(&fx);
        m.update(saved_ok(job, 1));
        assert_eq!(m.field(&push).text, "x-{slug}");
        let fx = edit(&mut m, &push, " ");
        let (job, writes) = save_job(&fx);
        assert_eq!(writes[0].write, Write::Inherit);
        m.update(saved_ok(job, 1));
        assert_eq!(m.field(&push).text, "");
        assert!(m.is_idle());
        let g = Target::global(Setting::BranchPattern);
        let fx = edit(&mut m, &g, "y-{slug}");
        let (job, writes) = save_job(&fx);
        assert_eq!(writes.len(), 2, "the project keeps its pattern first");
        m.update(saved_ok(job, 2));
        assert_eq!(m.field(&push).inherited.as_deref(), Some("y-{slug}"));
        assert_eq!(m.field(&push).text, "{task}-{slug}");
        assert!(m.is_idle() && m.card().is_none());
    }

    #[test]
    fn typing_saves_nothing_until_submitted_or_left() {
        let mut m = loaded(&[]);
        let ui = Target::global(Setting::UiFontSize);
        let mono = Target::global(Setting::MonoFontSize);
        assert!(type_in(&mut m, &ui, "1").is_empty());
        assert!(type_in(&mut m, &ui, "15").is_empty());
        assert_eq!(m.field(&ui).text, "15");
        assert!(m.is_idle(), "nothing runs while typing");
        let fx = m.update(Msg::Commit(ui.clone()));
        let (job, writes) = save_job(&fx);
        assert_eq!(writes[0].sent, "15");
        m.update(saved_ok(job, 1));
        type_in(&mut m, &ui, "16");
        let fx = type_in(&mut m, &mono, "14");
        let (job, writes) = save_job(&fx);
        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].target, ui);
        assert_eq!(
            m.field(&mono).text,
            "14",
            "the new field is still being typed"
        );
        m.update(saved_ok(job, 1));
        assert!(m.is_idle());
    }

    #[test]
    fn leaving_by_search_selection_or_closing_saves_the_typed_text() {
        let r = repo("/src/acme");
        let ui = Target::global(Setting::UiFontSize);
        let leave: Vec<Msg> = vec![Msg::Query("x".into()), Msg::SelectRepo(r.id), Msg::Closed];
        for msg in leave {
            let mut m = loaded(std::slice::from_ref(&r));
            type_in(&mut m, &ui, "15");
            let fx = m.update(msg.clone());
            assert_eq!(save_job(&fx).1[0].sent, "15", "{msg:?}");
        }
    }

    #[test]
    fn set_edits_and_saves_and_commit_of_nothing_is_harmless() {
        let mut m = loaded(&[]);
        assert!(m.update(Msg::Commit(theme())).is_empty());
        let fx = m.update(Msg::Set(theme(), "black".into()));
        assert_eq!(save_job(&fx).1[0].sent, "black");
        m.update(Msg::Closed);
    }

    #[test]
    fn dismiss_card_clears_it() {
        let mut m = loaded(&[]);
        m.update(Msg::TokenEdit(Masked::new("tok")));
        let [Effect::SetToken { job, .. }] = m.update(Msg::TokenSet)[..] else {
            panic!("no token job")
        };
        m.update(Msg::TokenDone {
            job,
            result: Err("disk full".into()),
        });
        assert!(m.card().is_some());
        m.update(Msg::DismissCard);
        assert!(m.card().is_none());
    }

    #[test]
    fn target_helpers() {
        let id = RepoId::new();
        assert!(Target::global(Setting::Theme).valid());
        assert!(!Target::repo(id, Setting::Theme).valid());
        assert!(!Target::global(Setting::AllowDirectCommits).valid());
        assert!(Target::repo(id, Setting::AllowDirectCommits).valid());
        assert!(Target::global(Setting::BranchPattern).valid());
        assert!(Target::repo(id, Setting::BranchPattern).inherits());
        assert!(!Target::global(Setting::BranchPattern).inherits());
        assert!(!Target::repo(id, Setting::DefaultBranch).inherits());
        let mut m = loaded(&[]);
        assert_eq!(m.field(&Target::global(Setting::Theme)).text, "graphite");
        assert!(m.status().is_none());
        m.update(Msg::Query("x".into()));
        assert_eq!(m.query(), "x");
    }

    #[test]
    fn repo_setting_selects_the_repository_and_filters_to_repositories_even_before_the_read() {
        let (a, b) = (repo("/src/a"), repo("/src/b"));
        let mut m = SettingsModel::default();
        m.update(Msg::Opened);
        m.update(Msg::ShowRepository(b.id));
        assert_eq!(m.query(), "Repositories");
        assert_eq!(m.selected_repo(), None, "nothing read yet");
        m.update(Msg::Loaded {
            job: 1,
            result: Ok(overview(&[a.clone(), b.clone()])),
        });
        assert_eq!(m.selected_repo(), Some(b.id), "not the first repository");
        assert_eq!(m.sections()[0].section, Section::Repositories);
        m.update(Msg::ShowRepository(a.id));
        assert_eq!(m.selected_repo(), Some(a.id), "selects at once once read");
        m.update(Msg::ShowRepository(RepoId::new()));
        assert_eq!(
            m.selected_repo(),
            Some(a.id),
            "an unknown one selects nothing"
        );
    }

    #[test]
    fn notification_settings_select_the_project_and_filter_to_their_section_even_before_the_read() {
        let (a, b) = (repo("/src/a"), repo("/src/b"));
        let mut m = SettingsModel::default();
        m.update(Msg::Opened);
        m.update(Msg::ShowNotifications(b.id));
        assert_eq!(m.query(), "Notifications");
        assert_eq!(m.selected_repo(), None);
        m.update(Msg::Loaded {
            job: 1,
            result: Ok(overview(&[a.clone(), b.clone()])),
        });
        assert_eq!(m.selected_repo(), Some(b.id), "not the first repository");
        assert_eq!(m.repo_name(b.id), Some("b"));
        assert_eq!(m.repo_name(RepoId::new()), None);
        let sections = m.sections();
        assert_eq!(sections.len(), 1);
        assert_eq!(sections[0].section, Section::Notifications);
        assert_eq!(
            sections[0].settings,
            [
                Setting::NotifyAgentDone,
                Setting::NotifyNeedsInput,
                Setting::NotifyCiFailed
            ]
        );
        m.update(Msg::ShowNotifications(a.id));
        assert_eq!(m.selected_repo(), Some(a.id));
        m.update(Msg::ShowNotifications(RepoId::new()));
        assert_eq!(m.selected_repo(), Some(a.id));
        let flag = Target::repo(a.id, Setting::NotifyCiFailed);
        assert!(flag.valid() && flag.inherits());
        assert_eq!(m.field(&flag).inherited.as_deref(), Some("true"));
        let fx = edit(&mut m, &flag, "false");
        let (job, writes) = save_job(&fx);
        assert_eq!(
            writes[0].write,
            Write::Set(Setting::NotifyCiFailed.parse("false").unwrap())
        );
        m.update(saved_ok(job, 1));
        assert_eq!(m.field(&flag).text, "false");
    }

    fn two_teams() -> Vec<TeamChoice> {
        ["ENG", "OPS"]
            .into_iter()
            .map(|k| TeamChoice {
                key: k.into(),
                name: format!("Team {k}"),
            })
            .collect()
    }

    fn linear_rows(m: &SettingsModel) -> SectionRows {
        m.sections()
            .into_iter()
            .find(|s| s.section == Section::Linear)
            .unwrap()
    }

    fn with_team_read() -> (SettingsModel, u64) {
        let mut m = loaded(&[]);
        let fx = m.update(Msg::RefreshTeams);
        let [Effect::LoadTeams { seq }] = fx[..] else {
            panic!("no team read: {fx:?}")
        };
        (m, seq)
    }

    #[test]
    fn the_token_is_typed_masked_sent_once_and_the_box_is_emptied() {
        let mut m = loaded(&[]);
        assert!(!m.token_set());
        m.update(Msg::TokenEdit(Masked::new("lin_api_secret")));
        assert!(!format!("{:?}", m.token_typed()).contains("lin_api_secret"));
        let fx = m.update(Msg::TokenSet);
        let [Effect::SetToken { job, value }] = &fx[..] else {
            panic!("no token job: {fx:?}")
        };
        assert_eq!(value.expose(), "lin_api_secret");
        assert!(
            !format!("{fx:?}").contains("lin_api_secret"),
            "never printed"
        );
        assert!(m.token_typed().is_empty(), "the box is emptied at once");
        assert_eq!(m.status(), Some("saving…"));
        let fx = m.update(Msg::TokenDone {
            job: *job,
            result: Ok(true),
        });
        assert!(m.token_set());
        assert!(matches!(&fx[..], [Effect::LoadTeams { .. }]), "{fx:?}");
        assert!(m.is_idle());
    }

    #[test]
    fn a_bad_token_is_refused_without_echoing_it() {
        let mut m = loaded(&[]);
        for bad in ["", "two words", "tab\tbed"] {
            m.update(Msg::TokenEdit(Masked::new(bad)));
            assert!(m.update(Msg::TokenSet).is_empty(), "{bad:?}");
            let card = m.card().unwrap();
            assert!(card.error && card.title == "Linear API token");
            assert!(
                card.lines
                    .iter()
                    .all(|l| bad.is_empty() || !l.contains(bad))
            );
        }
        assert!(!m.token_set());
    }

    #[test]
    fn clearing_the_token_and_a_failed_write_are_reported() {
        let mut m = loaded(&[]);
        m.update(Msg::TokenEdit(Masked::new("tok")));
        let [Effect::SetToken { job, .. }] = m.update(Msg::TokenSet)[..] else {
            panic!("no token job")
        };
        m.update(Msg::TokenDone {
            job,
            result: Err("disk full".into()),
        });
        assert!(!m.token_set());
        assert_eq!(m.card().unwrap().title, "Could not save the token");
        assert!(m.card().unwrap().lines[0].contains("disk full"));
        let fx = m.update(Msg::TokenDone {
            job: 99,
            result: Ok(true),
        });
        assert!(fx.is_empty() && !m.token_set(), "a job not in flight");
        m.update(Msg::TokenEdit(Masked::new("tok")));
        let [Effect::SetToken { job, .. }] = m.update(Msg::TokenSet)[..] else {
            panic!("no token job")
        };
        m.update(Msg::TokenDone {
            job,
            result: Ok(true),
        });
        let fx = m.update(Msg::TokenClear);
        let [Effect::ClearToken { job }] = fx[..] else {
            panic!("no clear job: {fx:?}")
        };
        m.update(Msg::TokenDone {
            job,
            result: Ok(false),
        });
        assert!(!m.token_set());
    }

    #[test]
    fn a_token_saved_after_a_read_is_known_to_be_set() {
        let store = Store::open_in_memory().unwrap();
        let s = Settings::new(store);
        s.set_secret(Setting::LinearToken, "tok").unwrap();
        let mut m = SettingsModel::default();
        let [Effect::Load { job }] = m.update(Msg::Opened)[..] else {
            panic!("no load")
        };
        m.update(Msg::Loaded {
            job,
            result: Ok(s.overview().unwrap()),
        });
        assert!(m.token_set());
        assert!(
            m.field(&Target::global(Setting::LinearToken))
                .text
                .is_empty()
        );
    }

    #[test]
    fn the_glass_row_shows_on_macos_and_linux() {
        let m = SettingsModel::default();
        let general = m
            .sections()
            .into_iter()
            .find(|s| s.section == Section::General)
            .unwrap();
        let shown = general.settings.contains(&Setting::Glass)
            || general.advanced.contains(&Setting::Glass);
        assert_eq!(shown, crate::glass::PLATFORM);
        assert_eq!(
            crate::glass::PLATFORM,
            cfg!(any(target_os = "macos", target_os = "linux"))
        );
    }

    #[test]
    fn the_team_row_appears_only_with_several_teams() {
        let (mut m, seq) = with_team_read();
        assert!(!linear_rows(&m).settings.contains(&Setting::LinearTeam));
        let one = vec![two_teams().remove(0)];
        m.update(Msg::Teams {
            seq,
            result: Ok(one),
        });
        assert!(!linear_rows(&m).settings.contains(&Setting::LinearTeam));
        m.update(Msg::Teams {
            seq,
            result: Ok(two_teams()),
        });
        assert_eq!(
            linear_rows(&m).settings,
            [Setting::LinearToken, Setting::LinearTeam]
        );
        assert_eq!(m.teams().len(), 2);
        m.update(Msg::Teams {
            seq,
            result: Err("no key".into()),
        });
        assert!(!linear_rows(&m).settings.contains(&Setting::LinearTeam));
    }

    #[test]
    fn an_older_team_read_is_dropped() {
        let (mut m, first) = with_team_read();
        let t = Target::global(Setting::LinearKeyFile);
        let (job, _) = save_job(&edit(&mut m, &t, "/keys/linear"));
        let fx = m.update(saved_ok(job, 1));
        let [Effect::LoadTeams { seq: second }] = fx[..] else {
            panic!("no second read")
        };
        assert!(second > first);
        m.update(Msg::Teams {
            seq: first,
            result: Ok(two_teams()),
        });
        assert!(m.teams().is_empty(), "the older answer is ignored");
        m.update(Msg::Teams {
            seq: second,
            result: Ok(two_teams()),
        });
        assert_eq!(m.teams().len(), 2);
    }

    #[test]
    fn a_new_key_file_or_token_asks_for_the_teams_again() {
        let mut m = loaded(&[]);
        let t = Target::global(Setting::LinearKeyFile);
        let (job, _) = save_job(&edit(&mut m, &t, "/keys/linear"));
        let fx = m.update(saved_ok(job, 1));
        assert!(matches!(&fx[..], [Effect::LoadTeams { .. }]), "{fx:?}");
        let (job, _) = save_job(&edit(&mut m, &Target::global(Setting::Theme), "black"));
        assert!(m.update(saved_ok(job, 1)).is_empty(), "other rows do not");
    }

    #[test]
    fn the_linear_section_has_one_visible_row_and_a_closed_advanced_group() {
        let mut m = loaded(&[]);
        let rows = linear_rows(&m);
        assert_eq!(rows.settings, [Setting::LinearToken]);
        assert_eq!(
            rows.advanced,
            [
                Setting::LinearEndpoint,
                Setting::LinearKeyFile,
                Setting::LinearProjects,
                Setting::LinearRefreshSecs
            ]
        );
        assert!(!m.advanced_open());
        m.update(Msg::ToggleAdvanced);
        assert!(m.advanced_open());
        m.update(Msg::ToggleAdvanced);
        m.update(Msg::Query("linear".into()));
        assert!(!m.advanced_open(), "a title match leaves it closed");
        m.update(Msg::Query("endpoint".into()));
        assert!(m.advanced_open(), "a search for one of its rows opens it");
        let mut all = m
            .sections()
            .into_iter()
            .flat_map(|s| s.settings.into_iter().chain(s.advanced));
        assert!(!all.any(|s| s == Setting::LinearWeekTargetHours));
    }

    #[test]
    fn a_stored_team_keeps_its_row_so_a_wrong_key_can_be_fixed() {
        let mut m = loaded(&[]);
        assert!(!linear_rows(&m).settings.contains(&Setting::LinearTeam));
        let t = Target::global(Setting::LinearTeam);
        let (job, _) = save_job(&edit(&mut m, &t, "OLD"));
        m.update(saved_ok(job, 1));
        assert!(linear_rows(&m).settings.contains(&Setting::LinearTeam));
        assert_eq!(m.teams().len(), 0, "no choice buttons, a text box");
    }

    #[test]
    fn the_teams_are_read_once_until_the_credentials_change() {
        let (mut m, _) = with_team_read();
        assert!(m.update(Msg::RefreshTeams).is_empty(), "a second open");
        let t = Target::global(Setting::LinearKeyFile);
        let (job, _) = save_job(&edit(&mut m, &t, "/keys/linear"));
        let fx = m.update(saved_ok(job, 1));
        assert!(matches!(&fx[..], [Effect::LoadTeams { .. }]));
    }

    fn loaded_with(rs: &[Repo], own: &[(RepoId, Setting, &str)]) -> SettingsModel {
        let store = Store::open_in_memory().unwrap();
        for r in rs {
            repos::insert(store.conn(), r).unwrap();
        }
        let settings = Settings::new(store);
        for (id, s, v) in own {
            settings
                .write(&Scope::Repo(*id), *s, &s.parse(v).unwrap())
                .unwrap();
        }
        let mut m = SettingsModel::default();
        let [Effect::Load { job }] = m.update(Msg::Opened)[..] else {
            panic!("no load")
        };
        m.update(Msg::Loaded {
            job,
            result: Ok(settings.overview().unwrap()),
        });
        m
    }

    fn installed(m: &mut SettingsModel, tools: Vec<Tool>) {
        let seq = m.next_facts();
        m.update(Msg::Facts {
            seq,
            facts: Facts {
                installed: tools,
                repos: Vec::new(),
            },
        });
    }

    #[test]
    fn a_repository_without_its_own_linter_value_starts_with_every_linter_on() {
        let (d, e) = (repo("/src/delta"), repo("/src/echo"));
        let m = loaded_with(
            &[d.clone(), e.clone()],
            &[(e.id, Setting::LintTflint, "false")],
        );
        for tool in Tool::ALL {
            assert!(m.lint_on(&Target::repo(d.id, tool.setting())), "{tool:?}");
        }
        assert!(!m.lint_on(&Target::repo(e.id, Setting::LintTflint)));
        assert!(m.lint_on(&Target::repo(e.id, Setting::LintAnsibleLint)));
    }

    #[test]
    fn typing_a_general_pattern_keeps_the_projects_pattern_once() {
        let r = repo("/src/acme");
        let mut m = loaded_with(std::slice::from_ref(&r), &[]);
        let g = Target::global(Setting::BranchPattern);
        let own = Target::repo(r.id, Setting::BranchPattern);
        let fx = type_in(&mut m, &g, "y");
        let (job, writes) = save_job(&fx);
        assert_eq!(writes.len(), 1, "{writes:?}");
        assert_eq!(writes[0].target, own);
        assert_eq!(
            writes[0].write,
            Write::Set(Setting::BranchPattern.parse("{task}-{slug}").unwrap())
        );
        m.update(saved_ok(job, 1));
        assert!(type_in(&mut m, &g, "y-{slug}").is_empty(), "no second copy");
        let fx = m.update(Msg::Commit(g.clone()));
        let (_, writes) = save_job(&fx);
        assert_eq!(writes.iter().map(|w| &w.target).collect::<Vec<_>>(), [&g]);
        assert_eq!(m.field(&own).text, "{task}-{slug}");
    }

    #[test]
    fn a_project_value_or_another_general_setting_writes_only_itself() {
        let r = repo("/src/acme");
        let mut m = loaded_with(std::slice::from_ref(&r), &[]);
        let flag = Target::repo(r.id, Setting::NotifyCiFailed);
        let (job, writes) = save_job(&edit(&mut m, &flag, "false"));
        assert_eq!(
            writes.iter().map(|w| &w.target).collect::<Vec<_>>(),
            [&flag]
        );
        m.update(saved_ok(job, 1));
        let (_, writes) = save_job(&edit(&mut m, &theme(), "black"));
        assert_eq!(
            writes.iter().map(|w| &w.target).collect::<Vec<_>>(),
            [&theme()]
        );
    }

    #[test]
    fn linters_have_no_general_rows_and_only_when_their_binary_is_found() {
        let r = repo("/src/acme");
        let mut m = loaded(std::slice::from_ref(&r));
        let rows_of = |m: &SettingsModel, sec: Section| -> Vec<Setting> {
            m.sections()
                .into_iter()
                .find(|x| x.section == sec)
                .map(|x| x.settings)
                .unwrap_or_default()
        };
        assert!(m.lint_settings().is_empty(), "nothing before the read");
        installed(&mut m, vec![Tool::Tflint, Tool::GolangciLint]);
        assert!(
            rows_of(&m, Section::General)
                .iter()
                .all(|s| lint_tool(*s).is_none())
        );
        assert!(rows_of(&m, Section::Repositories).is_empty());
        assert_eq!(
            m.lint_settings(),
            [Setting::LintTflint, Setting::LintGolangciLint]
        );
        m.update(Msg::Query("govulncheck".into()));
        assert!(
            m.sections().is_empty(),
            "a missing binary is not found either"
        );
        m.update(Msg::Query("tflint".into()));
        assert!(m.sections().is_empty(), "the table is not a settings row");
        for gone in HIDDEN {
            m.update(Msg::Query(gone.label().into()));
            assert!(
                m.sections().iter().all(|x| !x.settings.contains(&gone)),
                "{gone:?}"
            );
        }
    }
}
