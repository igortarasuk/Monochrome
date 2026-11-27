use std::path::PathBuf;
use std::sync::Arc;

use mono_agents::audit::{Detail, Filters, Hit, Kind, Traffic};
use mono_core::domain::{RepoId, SessionId};
use mono_core::redact::{Action, Match, Rule, Scope as RuleScope};
use time::{OffsetDateTime, UtcOffset};

use super::doc::{self, Doc, Docs};
use super::rules::{self, RulesPage};
use super::shape::{Block, Change, RuleHit, Section, pattern_of};
use super::trace::Trace;

pub(crate) type Traced = Result<(String, Trace), String>;

pub(crate) const READ: u32 = mono_agents::audit::store::HITS_MAX;
pub(crate) const KEPT: usize = 5000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Since {
    Today,
    Week,
    #[default]
    All,
}

impl Since {
    pub(crate) const ALL: [Since; 3] = [Since::Today, Since::Week, Since::All];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Since::Today => "Today",
            Since::Week => "7 days",
            Since::All => "All",
        }
    }

    pub(crate) fn bound(self, now: OffsetDateTime, offset: UtcOffset) -> Option<String> {
        let local = now.to_offset(offset);
        let start = match self {
            Since::Today => local.replace_time(time::Time::MIDNIGHT),
            Since::Week => local - time::Duration::days(7),
            Since::All => return None,
        };
        start
            .format(&time::format_description::well_known::Rfc3339)
            .ok()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Actor {
    #[default]
    Any,
    Agent,
    Engineer,
}

impl Actor {
    pub(crate) const ALL: [Actor; 3] = [Actor::Any, Actor::Agent, Actor::Engineer];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Actor::Any => "Anyone",
            Actor::Agent => "Agent",
            Actor::Engineer => "Engineer",
        }
    }

    fn stored(self) -> Option<&'static str> {
        match self {
            Actor::Any => None,
            Actor::Agent => Some("agent"),
            Actor::Engineer => Some("engineer"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Outcome {
    #[default]
    Any,
    Allowed,
    Denied,
    Exit,
    Error,
}

impl Outcome {
    pub(crate) const ALL: [Outcome; 5] = [
        Outcome::Any,
        Outcome::Allowed,
        Outcome::Denied,
        Outcome::Exit,
        Outcome::Error,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Outcome::Any => "Any",
            Outcome::Allowed => "Allowed",
            Outcome::Denied => "Denied",
            Outcome::Exit => "Exited",
            Outcome::Error => "Error",
        }
    }

    fn stored(self) -> Option<&'static str> {
        match self {
            Outcome::Any => None,
            Outcome::Allowed => Some("allowed"),
            Outcome::Denied => Some("denied"),
            Outcome::Exit => Some("exit"),
            Outcome::Error => Some("error"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Project {
    pub(crate) id: RepoId,
    pub(crate) name: String,
    pub(crate) root: PathBuf,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Query {
    pub(crate) section: Section,
    pub(crate) text: String,
    pub(crate) session: String,
    pub(crate) repo: Option<RepoId>,
    pub(crate) kind: Option<Kind>,
    pub(crate) actor: Actor,
    pub(crate) outcome: Outcome,
    pub(crate) since: Since,
    pub(crate) has_hits: bool,
    pub(crate) path: Option<String>,
}

impl Query {
    pub(crate) fn filters(&self, now: OffsetDateTime, offset: UtcOffset) -> Filters {
        let session = self.session.trim();
        let kinds = match self.kind {
            Some(_) => Vec::new(),
            None => self
                .section
                .every()
                .into_iter()
                .map(|k| k.as_str().to_owned())
                .collect(),
        };
        Filters {
            session: (!session.is_empty()).then(|| session.to_owned()),
            repo: self.repo.map(|r| r.0.to_string()),
            kind: self.kind.map(|k| k.as_str().to_owned()),
            kinds,
            parent: None,
            tool_use_id: None,
            has_hits: self.has_hits,
            actor: self.actor.stored().map(str::to_owned),
            outcome: self.outcome.stored().map(str::to_owned),
            after: None,
            ascending: false,
            since: self.since.bound(now, offset),
            until: None,
            limit: Some(READ),
        }
    }

    pub(crate) fn traffic_session(&self) -> Option<&str> {
        let s = self.session.trim();
        (self.section == Section::Gateway && !s.is_empty()).then_some(s)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CommitLine {
    pub(crate) id: String,
    pub(crate) subject: String,
    pub(crate) of_file: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum Pane {
    Top,
    Sent,
    Changed,
    Answer,
    Log,
}

impl Pane {
    pub(crate) const ALL: [Pane; 5] = [
        Pane::Top,
        Pane::Sent,
        Pane::Changed,
        Pane::Answer,
        Pane::Log,
    ];

    pub(crate) fn ix(self) -> usize {
        match self {
            Pane::Top => 0,
            Pane::Sent => 1,
            Pane::Changed => 2,
            Pane::Answer => 3,
            Pane::Log => 4,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WhyLink {
    pub(crate) response: i64,
    pub(crate) inferred: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Facts {
    pub(crate) section: Section,
    pub(crate) top: Block,
    pub(crate) sent: Block,
    pub(crate) changed: Vec<Change>,
    pub(crate) answer: Block,
    pub(crate) log: Vec<RuleHit>,
    pub(crate) why: Option<WhyLink>,
    pub(crate) tools: Vec<std::ops::Range<usize>>,
    pub(crate) docs: Arc<Docs>,
}

impl Facts {
    pub(crate) fn shaped(mut self) -> Self {
        let gateway = self.section == Section::Gateway;
        let sent = if gateway {
            doc::body_doc(&self.sent)
        } else {
            doc::text_doc(&self.sent)
        };
        let json = gateway && sent.note.is_none() && !sent.rows.is_empty();
        let answer = if gateway {
            doc::answer_doc(&self.answer, &self.tools)
        } else {
            doc::text_doc(&self.answer)
        };
        let changed = doc::changed_doc(&sent, json, &self.changed);
        self.docs = Arc::new(Docs([
            doc::text_doc(&self.top),
            sent,
            changed,
            answer,
            doc::log_doc(&self.log),
        ]));
        self
    }

    pub(crate) fn doc(&self, pane: Pane) -> &Doc {
        &self.docs.0[pane.ix()]
    }

    pub(crate) fn text_of(&self, pane: Pane, ix: usize) -> Option<String> {
        if pane == Pane::Log {
            return self.log.get(ix).map(|h| h.excerpt.clone());
        }
        let row = self.doc(pane).rows.get(ix)?;
        match row.gutter {
            doc::Gutter::Gap => None,
            _ if row.end.is_some() => None,
            _ => Some(row.picked().to_owned()),
        }
    }

    pub(crate) fn texts(&self) -> Vec<Arc<str>> {
        [&self.top, &self.sent, &self.answer]
            .into_iter()
            .filter(|b| !b.text.is_empty())
            .map(|b| b.text.clone())
            .collect()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Matching {
    #[default]
    Pattern,
    Literal,
    Secret,
}

impl Matching {
    pub(crate) const ALL: [Matching; 3] = [Matching::Pattern, Matching::Literal, Matching::Secret];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Matching::Pattern => "Pattern",
            Matching::Literal => "Literal",
            Matching::Secret => "Vault secret",
        }
    }
}

pub(crate) const SCOPES: [RuleScope; 3] = [RuleScope::Session, RuleScope::Project, RuleScope::All];

pub(crate) fn scope_label(s: RuleScope) -> &'static str {
    match s {
        RuleScope::Session => "Session",
        RuleScope::Project => "Project",
        RuleScope::All => "All",
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Draft {
    pub(crate) text: String,
    pub(crate) matching: Matching,
    pub(crate) pattern: String,
    pub(crate) secret: String,
    pub(crate) action: Action,
    pub(crate) scope: RuleScope,
    ticket: u64,
    pub(crate) preview: Option<Result<usize, String>>,
    pub(crate) saving: bool,
    pub(crate) saved: Option<Result<String, String>>,
}

impl Draft {
    pub(crate) fn new(text: String, project: bool) -> Self {
        Self {
            pattern: pattern_of(&text),
            text,
            scope: if project {
                RuleScope::Project
            } else {
                RuleScope::All
            },
            ..Self::default()
        }
    }

    pub(crate) fn rule(&self) -> Result<Rule, String> {
        let matcher = match self.matching {
            Matching::Pattern if self.pattern.trim().is_empty() => {
                return Err("type a pattern".into());
            }
            Matching::Pattern => Match::Pattern(self.pattern.clone()),
            Matching::Literal if self.scope != RuleScope::Session => {
                return Err("a literal is a secret: keep it for the session, \
                     or name its vault entry"
                    .into());
            }
            Matching::Literal if self.text.is_empty() => return Err("pick some text".into()),
            Matching::Literal => Match::Literal(self.text.clone()),
            Matching::Secret if self.secret.trim().is_empty() => {
                return Err("name a vault entry".into());
            }
            Matching::Secret if self.action == Action::Allow => {
                return Err(super::rules::NO_SECRET_ALLOW.into());
            }
            Matching::Secret => Match::Secret(self.secret.trim().to_owned()),
        };
        let mut rule = Rule::new("draft", matcher);
        rule.action = self.action;
        rule.scope = self.scope;
        Ok(rule)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    Session(String),
    Repo(RepoId),
    Global,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Effect {
    Query {
        generation: u64,
        query: Query,
    },
    Live {
        generation: u64,
        query: Query,
        after: i64,
    },
    Detail {
        generation: u64,
        id: i64,
    },
    Facts {
        generation: u64,
        id: i64,
    },
    Commit {
        generation: u64,
        id: i64,
        root: PathBuf,
        path: Option<String>,
        at: String,
    },
    Traffic {
        generation: u64,
        session: String,
    },
    Trace {
        generation: u64,
        session: String,
    },
    Upstream,
    Preview {
        id: i64,
        ticket: u64,
        rule: Rule,
        texts: Vec<Arc<str>>,
    },
    SaveRule {
        id: i64,
        ticket: u64,
        target: Target,
        rule: Rule,
    },
    Rules(rules::Effect),
    Settle(u64),
    End,
    Act(Act),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Act {
    Session { repo: RepoId, id: SessionId },
    Copy(String),
}

#[derive(Clone, Debug)]
pub(crate) enum Msg {
    Opened,
    Closed,
    Section(Section),
    Text(String),
    Session(String),
    Picks(Result<Vec<SessionPick>, String>),
    Repo(Option<RepoId>),
    Kind(Option<Kind>),
    Actor(Actor),
    Outcome(Outcome),
    Since(Since),
    HasHits,
    ClearPath,
    Why(String),
    Settled(u64),
    Read {
        generation: u64,
        result: Result<Vec<Hit>, String>,
    },
    Arrived,
    Lived {
        generation: u64,
        result: Result<Vec<Hit>, String>,
    },
    Follow,
    Scrolled {
        offset: f32,
        max: f32,
    },
    Press(i64),
    Detailed {
        generation: u64,
        id: i64,
        result: Result<Option<Box<Detail>>, String>,
    },
    Facted {
        generation: u64,
        id: i64,
        result: Result<Box<Facts>, String>,
    },
    Committed {
        generation: u64,
        id: i64,
        result: Result<Option<CommitLine>, String>,
    },
    Trafficked {
        generation: u64,
        result: Result<Traffic, String>,
    },
    Traced {
        generation: u64,
        result: Traced,
    },
    Upstream(Option<String>),
    Pick(Pane, usize),
    Fold {
        id: i64,
        pane: Pane,
        row: usize,
    },
    Expand {
        id: i64,
        pane: Pane,
    },
    Shrink,
    Escape,
    MakeRule,
    CloseRule,
    RuleText(String),
    RuleMatching(Matching),
    RulePattern(String),
    RuleSecret(String),
    RuleAction(Action),
    RuleScope(RuleScope),
    Previewed {
        id: i64,
        ticket: u64,
        result: Result<usize, String>,
    },
    SaveRule,
    RuleSaved {
        id: i64,
        ticket: u64,
        result: Result<String, String>,
    },
    OpenWhy,
    OpenSession,
    CopyCommit,
    CloseDetail,
    Rules(rules::Msg),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Selected {
    pub(crate) id: i64,
    pub(crate) generation: u64,
    pub(crate) detail: Option<Result<Detail, String>>,
    pub(crate) commit: Option<Result<Option<CommitLine>, String>>,
    pub(crate) facts: Option<Result<Facts, String>>,
    pub(crate) picked: Option<(Pane, usize)>,
    pub(crate) draft: Option<Draft>,
    pub(crate) folded: [std::collections::BTreeSet<usize>; 5],
    pub(crate) folds: u64,
    pub(crate) full: Option<Pane>,
}

impl Selected {
    fn new(id: i64, generation: u64, commit: Option<Result<Option<CommitLine>, String>>) -> Self {
        Self {
            id,
            generation,
            detail: None,
            commit,
            facts: None,
            picked: None,
            draft: None,
            folded: Default::default(),
            folds: 0,
            full: None,
        }
    }

    pub(crate) fn facts(&self) -> Option<&Facts> {
        self.facts.as_ref().and_then(|f| f.as_ref().ok())
    }

    pub(crate) fn picked_text(&self) -> Option<String> {
        let (pane, ix) = self.picked?;
        self.facts()?.text_of(pane, ix)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SessionPick {
    pub(crate) id: String,
    pub(crate) label: String,
    pub(crate) profile: Option<String>,
}

impl SessionPick {
    pub(crate) fn new(
        id: &str,
        named: Option<&mono_core::store::sessions::Named>,
        when: Option<&str>,
    ) -> Self {
        let short: String = id.chars().take(8).collect();
        let mut parts: Vec<String> = Vec::new();
        if let Some(t) = named
            .and_then(|n| n.title.as_deref())
            .map(str::trim)
            .filter(|t| !t.is_empty())
        {
            parts.push(t.chars().take(TITLE_CHARS).collect());
        }
        if let Some(r) = named.and_then(|n| n.repo.clone()) {
            parts.push(r);
        }
        parts.extend(when.map(str::to_owned));
        parts.push(short);
        Self {
            id: id.to_owned(),
            label: parts.join(" · "),
            profile: named.and_then(|n| n.profile_dir.clone()),
        }
    }
}

impl std::fmt::Display for SessionPick {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label)
    }
}

const TITLE_CHARS: usize = 40;
pub(crate) const ALL_SESSIONS: &str = "All sessions";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Fold {
    pub(crate) status: Option<String>,
    pub(crate) back: Option<u64>,
    pub(crate) masks: usize,
}

pub(crate) fn fold(rows: &[Hit]) -> (Vec<Hit>, std::collections::HashMap<i64, Fold>) {
    use std::collections::{HashMap, HashSet};
    let requests: HashSet<i64> = rows
        .iter()
        .filter(|h| h.kind == Kind::Request.as_str())
        .map(|h| h.id)
        .collect();
    let mut folds: HashMap<i64, Fold> = HashMap::new();
    let mut shown = Vec::with_capacity(rows.len());
    for h in rows {
        let under = h.parent.filter(|p| requests.contains(p));
        let response = h.kind == Kind::Response.as_str();
        let redaction = h.kind == Kind::Redaction.as_str();
        match under {
            Some(p) if response => {
                let f = folds.entry(p).or_default();
                if f.status.is_none() {
                    f.status = Some(h.outcome.replace("status:", ""));
                    f.back = h.wire_bytes;
                }
            }
            Some(p) if redaction => folds.entry(p).or_default().masks += 1,
            _ => shown.push(h.clone()),
        }
    }
    (shown, folds)
}

#[derive(Debug)]
pub(crate) struct AuditModel {
    query: Query,
    generation: u64,
    rows: Vec<Hit>,
    shown: Vec<Hit>,
    folds: std::collections::HashMap<i64, Fold>,
    picks: Vec<SessionPick>,
    who: Option<String>,
    rows_gen: u64,
    error: Option<String>,
    reading: bool,
    live: bool,
    again: bool,
    open: bool,
    follow: bool,
    last_offset: f32,
    selected: Option<Selected>,
    projects: Vec<Project>,
    domain: Option<String>,
    asked_upstream: bool,
    traffic: Option<(u64, Result<Traffic, String>)>,
    trace: Option<(u64, Traced)>,
    tracing: bool,
    trace_again: bool,
    rules: RulesPage,
}

impl Default for AuditModel {
    fn default() -> Self {
        Self {
            query: Query::default(),
            generation: 0,
            rows: Vec::new(),
            shown: Vec::new(),
            folds: std::collections::HashMap::new(),
            picks: Vec::new(),
            who: None,
            rows_gen: 0,
            error: None,
            reading: false,
            live: false,
            again: false,
            open: false,
            follow: true,
            last_offset: 0.0,
            selected: None,
            projects: Vec::new(),
            domain: None,
            asked_upstream: false,
            traffic: None,
            trace: None,
            tracing: false,
            trace_again: false,
            rules: RulesPage::default(),
        }
    }
}

impl AuditModel {
    pub(crate) fn query(&self) -> &Query {
        &self.query
    }

    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    pub(crate) fn rows(&self) -> &[Hit] {
        if self.rows_gen == self.generation {
            &self.shown
        } else {
            &[]
        }
    }

    pub(crate) fn fold_of(&self, id: i64) -> Option<&Fold> {
        self.folds.get(&id)
    }

    fn refold(&mut self) {
        let (mut shown, folds) = fold(&self.rows);
        let foreign: std::collections::HashSet<&str> = self
            .picks
            .iter()
            .filter(|p| !self.own(p))
            .map(|p| p.id.as_str())
            .collect();
        shown.retain(|h| !foreign.contains(h.session.as_str()));
        self.shown = shown;
        self.folds = folds;
    }

    fn own(&self, p: &SessionPick) -> bool {
        match (&self.who, &p.profile) {
            (Some(w), Some(p)) => w == p,
            _ => true,
        }
    }

    pub(crate) fn picks(&self) -> Vec<&SessionPick> {
        self.picks.iter().filter(|p| self.own(p)).collect()
    }

    pub(crate) fn set_picks(&mut self, picks: Vec<SessionPick>) {
        self.picks = picks;
        self.refold();
    }

    pub(crate) fn set_who(&mut self, who: Option<String>) {
        if self.who != who {
            self.who = who;
            self.refold();
        }
    }

    pub(crate) fn reading(&self) -> bool {
        self.rows_gen != self.generation || self.reading
    }

    pub(crate) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub(crate) fn following(&self) -> bool {
        self.follow
    }

    pub(crate) fn selected(&self) -> Option<&Selected> {
        self.selected
            .as_ref()
            .filter(|s| s.generation == self.generation)
    }

    fn selected_mut(&mut self) -> Option<&mut Selected> {
        let generation = self.generation;
        self.selected
            .as_mut()
            .filter(|s| s.generation == generation)
    }

    pub(crate) fn projects(&self) -> &[Project] {
        &self.projects
    }

    pub(crate) fn set_projects(&mut self, projects: Vec<Project>) {
        self.projects = projects;
    }

    pub(crate) fn project_name(&self, repo: Option<&str>) -> Option<&str> {
        self.project_of(repo).map(|p| p.name.as_str())
    }

    fn project_of(&self, repo: Option<&str>) -> Option<&Project> {
        let repo = repo?;
        self.projects.iter().find(|p| p.id.0.to_string() == repo)
    }

    pub(crate) fn domain(&self) -> Option<&str> {
        self.domain.as_deref()
    }

    pub(crate) fn traffic(&self) -> Option<&Result<Traffic, String>> {
        self.traffic
            .as_ref()
            .filter(|(g, _)| *g == self.generation)
            .map(|(_, t)| t)
    }

    pub(crate) fn trace(&self) -> Option<&Traced> {
        self.trace
            .as_ref()
            .filter(|(g, _)| *g == self.generation)
            .map(|(_, t)| t)
    }

    pub(crate) fn rules(&self) -> &RulesPage {
        &self.rules
    }

    fn restart(&mut self) -> Vec<Effect> {
        self.bump();
        self.reads()
    }

    fn reads(&mut self) -> Vec<Effect> {
        match self.query.section {
            Section::Rules => return Vec::new(),
            Section::Timeline => {
                self.tracing = true;
                self.trace_again = false;
                return vec![self.trace_effect()];
            }
            Section::Gateway | Section::Command => {}
        }
        let mut fx = vec![self.read()];
        if let Some(s) = self.query.traffic_session() {
            fx.push(Effect::Traffic {
                generation: self.generation,
                session: s.to_owned(),
            });
        }
        fx
    }

    fn bump(&mut self) {
        self.generation += 1;
        self.selected = None;
        self.error = None;
        self.again = false;
        self.last_offset = 0.0;
        self.follow = true;
    }

    fn read(&mut self) -> Effect {
        self.reading = true;
        Effect::Query {
            generation: self.generation,
            query: self.query.clone(),
        }
    }

    fn newest(&self) -> Option<i64> {
        if self.rows_gen != self.generation {
            return None;
        }
        self.rows.iter().map(|h| h.id).max()
    }

    pub(crate) fn update(&mut self, msg: Msg) -> Vec<Effect> {
        match msg {
            Msg::Opened => self.opened(),
            Msg::Closed => {
                self.open = false;
                Vec::new()
            }
            Msg::Section(s) => self.section(s),
            Msg::Text(t) => {
                self.query.text = t;
                self.settle()
            }
            Msg::Picks(r) => {
                if let Ok(p) = r {
                    self.set_picks(p);
                }
                Vec::new()
            }
            Msg::Session(t) => {
                self.query.session = t;
                self.settle()
            }
            Msg::Repo(r) => self.set(|q| q.repo = r),
            Msg::Kind(k) => self.set(|q| q.kind = k),
            Msg::Actor(a) => self.set(|q| q.actor = a),
            Msg::Outcome(o) => self.set(|q| q.outcome = o),
            Msg::Since(s) => self.set(|q| q.since = s),
            Msg::HasHits => self.set(|q| q.has_hits = !q.has_hits),
            Msg::ClearPath => self.set(|q| q.path = None),
            Msg::Why(path) => {
                self.query = Query {
                    path: Some(path),
                    ..Query::default()
                };
                self.open = true;
                self.restart()
            }
            Msg::Settled(ticket) if ticket == self.generation => self.reads(),
            Msg::Settled(_) => Vec::new(),
            Msg::Read { generation, result } => self.read_done(generation, result),
            Msg::Arrived => self.arrived(),
            Msg::Lived { generation, result } => self.lived(generation, result),
            Msg::Follow => {
                self.follow = !self.follow;
                if self.follow {
                    vec![Effect::End]
                } else {
                    Vec::new()
                }
            }
            Msg::Scrolled { offset, max } => {
                let away = offset > 1.0 && offset <= max;
                if self.follow && away && offset > self.last_offset + 0.5 {
                    self.follow = false;
                }
                self.last_offset = offset;
                Vec::new()
            }
            Msg::Press(id) => self.press(id),
            Msg::Detailed {
                generation,
                id,
                result,
            } => {
                if let Some(s) = self.mine(generation, id) {
                    let r = result
                        .and_then(|d| d.map(|b| *b).ok_or_else(|| "the event is gone".to_owned()));
                    s.detail = Some(r);
                }
                Vec::new()
            }
            Msg::Facted {
                generation,
                id,
                result,
            } => {
                if let Some(s) = self.mine(generation, id) {
                    s.facts = Some(result.map(|b| *b));
                }
                Vec::new()
            }
            Msg::Committed {
                generation,
                id,
                result,
            } => {
                if let Some(s) = self.mine(generation, id) {
                    s.commit = Some(result);
                }
                Vec::new()
            }
            Msg::Traced { generation, result } => {
                if generation != self.generation {
                    return Vec::new();
                }
                self.trace = Some((generation, result));
                self.tracing = false;
                if std::mem::take(&mut self.trace_again) {
                    self.tracing = true;
                    return vec![self.trace_effect()];
                }
                Vec::new()
            }
            Msg::Trafficked { generation, result } => {
                if generation == self.generation {
                    self.traffic = Some((generation, result));
                }
                Vec::new()
            }
            Msg::Upstream(host) => {
                self.domain = host;
                Vec::new()
            }
            Msg::Pick(pane, ix) => self.pick(pane, ix),
            Msg::Fold { id, pane, row } => {
                if let Some(s) = self.selected_mut().filter(|s| s.id == id) {
                    let set = &mut s.folded[pane.ix()];
                    if !set.remove(&row) {
                        set.insert(row);
                    }
                    s.folds += 1;
                }
                Vec::new()
            }
            Msg::Expand { id, pane } => {
                if let Some(s) = self.selected_mut().filter(|s| s.id == id) {
                    s.full = Some(pane);
                }
                Vec::new()
            }
            Msg::Shrink | Msg::Escape => {
                if let Some(s) = self.selected_mut() {
                    s.full = None;
                }
                Vec::new()
            }
            Msg::MakeRule => self.make_rule(),
            Msg::CloseRule => {
                if let Some(s) = self.selected_mut() {
                    s.draft = None;
                }
                Vec::new()
            }
            Msg::RuleText(t) => self.draft(|d| {
                d.pattern = pattern_of(&t);
                d.text = t;
            }),
            Msg::RuleMatching(m) => self.draft(|d| d.matching = m),
            Msg::RulePattern(p) => self.draft(|d| d.pattern = p),
            Msg::RuleSecret(n) => self.draft(|d| d.secret = n),
            Msg::RuleAction(a) => self.draft(|d| d.action = a),
            Msg::RuleScope(s) => self.draft(|d| d.scope = s),
            Msg::Previewed { id, ticket, result } => {
                if let Some(d) = self.draft_of(id, ticket) {
                    d.preview = Some(result);
                }
                Vec::new()
            }
            Msg::SaveRule => self.save_rule(),
            Msg::RuleSaved { id, ticket, result } => {
                if result.is_ok() {
                    self.rules.stale();
                }
                if let Some(d) = self.draft_of(id, ticket) {
                    d.saving = false;
                    d.saved = Some(result);
                }
                Vec::new()
            }
            Msg::OpenWhy => self.open_why(),
            Msg::OpenSession => self.open_session(),
            Msg::CopyCommit => match self.selected().and_then(|s| s.commit.as_ref()) {
                Some(Ok(Some(c))) => vec![Effect::Act(Act::Copy(c.id.clone()))],
                _ => Vec::new(),
            },
            Msg::CloseDetail => {
                self.selected = None;
                Vec::new()
            }
            Msg::Rules(m) => self
                .rules
                .update(m)
                .into_iter()
                .map(Effect::Rules)
                .collect(),
        }
    }

    fn opened(&mut self) -> Vec<Effect> {
        let fresh = self.open && self.rows_gen == self.generation;
        self.open = true;
        let mut fx = Vec::new();
        if !self.asked_upstream {
            self.asked_upstream = true;
            fx.push(Effect::Upstream);
        }
        if self.query.section == Section::Rules {
            fx.extend(self.rules.open().into_iter().map(Effect::Rules));
        } else if !fresh {
            fx.extend(self.restart());
        }
        fx
    }

    fn section(&mut self, s: Section) -> Vec<Effect> {
        if s == self.query.section {
            return Vec::new();
        }
        self.query.section = s;
        self.query.kind = None;
        self.query.path = None;
        let mut fx = self.restart();
        if s == Section::Rules {
            fx.extend(self.rules.open().into_iter().map(Effect::Rules));
        }
        fx
    }

    fn mine(&mut self, generation: u64, id: i64) -> Option<&mut Selected> {
        self.selected
            .as_mut()
            .filter(|s| s.generation == generation && s.id == id)
    }

    fn set(&mut self, change: impl FnOnce(&mut Query)) -> Vec<Effect> {
        let before = self.query.clone();
        change(&mut self.query);
        if self.query == before {
            return Vec::new();
        }
        self.restart()
    }

    fn settle(&mut self) -> Vec<Effect> {
        self.bump();
        vec![Effect::Settle(self.generation)]
    }

    fn read_done(&mut self, generation: u64, result: Result<Vec<Hit>, String>) -> Vec<Effect> {
        if generation != self.generation {
            return Vec::new();
        }
        self.reading = false;
        self.rows_gen = generation;
        match result {
            Ok(hits) => {
                self.rows = hits;
                self.error = None;
            }
            Err(e) => {
                self.rows.clear();
                self.error = Some(e);
            }
        }
        self.refold();
        let mut fx = Vec::new();
        if self.again {
            self.again = false;
            fx.extend(self.arrived());
        }
        if self.follow {
            fx.push(Effect::End);
        }
        fx
    }

    fn trace_effect(&self) -> Effect {
        Effect::Trace {
            generation: self.generation,
            session: self.query.session.trim().to_owned(),
        }
    }

    fn arrived(&mut self) -> Vec<Effect> {
        if !self.open || self.query.section == Section::Rules {
            return Vec::new();
        }
        if self.query.section == Section::Timeline {
            if self.tracing {
                self.trace_again = true;
                return Vec::new();
            }
            self.tracing = true;
            return vec![self.trace_effect()];
        }
        if self.live || self.reading() {
            self.again = true;
            return Vec::new();
        }
        self.live = true;
        vec![Effect::Live {
            generation: self.generation,
            query: self.query.clone(),
            after: self.newest().unwrap_or(0),
        }]
    }

    fn lived(&mut self, generation: u64, result: Result<Vec<Hit>, String>) -> Vec<Effect> {
        self.live = false;
        let mut fx = Vec::new();
        if generation == self.generation {
            match result {
                Ok(hits) => fx.extend(self.merge(hits)),
                Err(e) => self.error = Some(e),
            }
        }
        if self.again && !self.reading() {
            self.again = false;
            fx.extend(self.arrived());
        }
        fx
    }

    fn merge(&mut self, mut hits: Vec<Hit>) -> Vec<Effect> {
        let newest = self.newest().unwrap_or(0);
        hits.retain(|h| h.id > newest);
        if hits.is_empty() {
            return Vec::new();
        }
        hits.append(&mut self.rows);
        self.rows = hits;
        self.rows.truncate(KEPT);
        self.refold();
        if self.follow {
            vec![Effect::End]
        } else {
            Vec::new()
        }
    }

    fn press_step(&mut self, id: i64) -> Vec<Effect> {
        let known =
            matches!(self.trace(), Some(Ok((_, t))) if t.steps.iter().any(|s| s.event == id));
        if !known {
            return Vec::new();
        }
        let generation = self.generation;
        self.selected = Some(Selected::new(id, generation, Some(Ok(None))));
        vec![
            Effect::Detail { generation, id },
            Effect::Facts { generation, id },
        ]
    }

    fn press(&mut self, id: i64) -> Vec<Effect> {
        let Some(hit) = self.rows().iter().find(|h| h.id == id) else {
            return self.press_step(id);
        };
        let (id, at, repo) = (hit.id, hit.at.clone(), hit.repo.clone());
        let file = (hit.kind == Kind::FileWrite.as_str()).then(|| hit.subject.clone());
        let root = self.project_of(repo.as_deref()).map(|p| p.root.clone());
        let path = file.filter(|f| {
            root.as_ref()
                .is_some_and(|r| std::path::Path::new(f).starts_with(r))
        });
        let generation = self.generation;
        let commit = root.is_none().then_some(Ok(None));
        self.selected = Some(Selected::new(id, generation, commit));
        let mut fx = vec![
            Effect::Detail { generation, id },
            Effect::Facts { generation, id },
        ];
        if let Some(root) = root {
            fx.push(Effect::Commit {
                generation,
                id,
                root,
                path,
                at,
            });
        }
        fx
    }

    fn select(&mut self, id: i64) -> Vec<Effect> {
        let generation = self.generation;
        self.selected = Some(Selected::new(id, generation, Some(Ok(None))));
        vec![
            Effect::Detail { generation, id },
            Effect::Facts { generation, id },
        ]
    }

    fn open_why(&mut self) -> Vec<Effect> {
        let Some(response) = self
            .selected()
            .and_then(Selected::facts)
            .and_then(|f| f.why.as_ref())
            .map(|w| w.response)
        else {
            return Vec::new();
        };
        let mut fx = self.section(Section::Gateway);
        fx.extend(self.select(response));
        fx
    }

    fn pick(&mut self, pane: Pane, ix: usize) -> Vec<Effect> {
        let Some(s) = self.selected_mut() else {
            return Vec::new();
        };
        s.picked = Some((pane, ix));
        match (s.picked_text(), s.draft.is_some()) {
            (Some(text), true) => self.draft(|d| {
                d.pattern = pattern_of(&text);
                d.text = text;
            }),
            _ => Vec::new(),
        }
    }

    fn make_rule(&mut self) -> Vec<Effect> {
        let repo = self
            .selected()
            .and_then(|s| s.detail.as_ref())
            .and_then(|d| d.as_ref().ok())
            .and_then(|d| d.hit.repo.clone());
        let project = self.project_of(repo.as_deref()).is_some();
        let Some(s) = self.selected_mut() else {
            return Vec::new();
        };
        let text = s.picked_text().unwrap_or_default();
        s.draft = Some(Draft::new(text, project));
        self.draft(|_| {})
    }

    fn draft(&mut self, change: impl FnOnce(&mut Draft)) -> Vec<Effect> {
        let Some(s) = self.selected_mut() else {
            return Vec::new();
        };
        let texts = s.facts().map(Facts::texts).unwrap_or_default();
        let id = s.id;
        let Some(d) = s.draft.as_mut() else {
            return Vec::new();
        };
        change(d);
        d.ticket += 1;
        d.saved = None;
        match d.rule() {
            Ok(rule) => {
                d.preview = None;
                vec![Effect::Preview {
                    id,
                    ticket: d.ticket,
                    rule,
                    texts,
                }]
            }
            Err(e) => {
                d.preview = Some(Err(e));
                Vec::new()
            }
        }
    }

    fn draft_of(&mut self, id: i64, ticket: u64) -> Option<&mut Draft> {
        self.selected_mut()
            .filter(|s| s.id == id)?
            .draft
            .as_mut()
            .filter(|d| d.ticket == ticket)
    }

    pub(crate) fn target(&self) -> Result<Target, String> {
        let s = self.selected().ok_or("nothing is selected")?;
        let d = s.draft.as_ref().ok_or("no rule is drafted")?;
        let hit = match &s.detail {
            Some(Ok(d)) => &d.hit,
            _ => return Err("the event is still being read".into()),
        };
        match d.scope {
            RuleScope::Session => Ok(Target::Session(hit.session.clone())),
            RuleScope::Project => self
                .project_of(hit.repo.as_deref())
                .map(|p| Target::Repo(p.id))
                .ok_or_else(|| "this event has no known project".into()),
            RuleScope::All => Ok(Target::Global),
        }
    }

    fn save_rule(&mut self) -> Vec<Effect> {
        let target = self.target();
        let Some(s) = self.selected_mut() else {
            return Vec::new();
        };
        let id = s.id;
        let Some(d) = s.draft.as_mut().filter(|d| !d.saving) else {
            return Vec::new();
        };
        let rule = match target.and_then(|t| d.rule().map(|r| (t, r))) {
            Ok(pair) => pair,
            Err(e) => {
                d.saved = Some(Err(e));
                return Vec::new();
            }
        };
        d.saving = true;
        vec![Effect::SaveRule {
            id,
            ticket: d.ticket,
            target: rule.0,
            rule: rule.1,
        }]
    }

    fn open_session(&self) -> Vec<Effect> {
        let Some(Ok(d)) = self.selected().and_then(|s| s.detail.as_ref()) else {
            return Vec::new();
        };
        let id = SessionId::parse(&d.hit.session);
        match (self.project_of(d.hit.repo.as_deref()), id) {
            (Some(p), Some(id)) => vec![Effect::Act(Act::Session { repo: p.id, id })],
            _ => Vec::new(),
        }
    }

    pub(crate) fn session_linked(&self) -> bool {
        !self.open_session().is_empty()
    }
}

pub(crate) fn when(at: &str, offset: UtcOffset) -> String {
    let Ok(t) = OffsetDateTime::parse(at, &time::format_description::well_known::Rfc3339) else {
        return at.to_owned();
    };
    let t = t.to_offset(offset);
    format!(
        "{:02}-{:02} {:02}:{:02}:{:02}",
        u8::from(t.month()),
        t.day(),
        t.hour(),
        t.minute(),
        t.second()
    )
}

pub(crate) fn outcome_tone(outcome: &str) -> u32 {
    use crate::theme;
    match outcome {
        "denied" | "error" => theme::REMOVED,
        o if o.starts_with("exit:") && o != "exit:0" => theme::MODIFIED,
        _ => theme::TEXT_MUTED,
    }
}

pub(crate) fn meta_parts(hit: &Hit, project: Option<&str>, offset: UtcOffset) -> Vec<String> {
    let session = hit.session.chars().take(8).collect::<String>();
    let mut parts = vec![hit.kind.clone(), hit.actor.clone()];
    if let Some(p) = project.or(hit.repo.as_deref()) {
        parts.push(p.to_owned());
    }
    parts.push(session);
    parts.push(when(&hit.at, offset));
    parts
}

pub(crate) fn traffic_line(t: &Traffic) -> String {
    use super::shape::size_text;
    format!(
        "{} requests · {} out · {} in · {} hits · {} refused",
        t.requests,
        size_text(t.bytes_out),
        size_text(t.bytes_in),
        t.hits,
        t.denials
    )
}

pub(crate) const LINE_MAX: usize = 1000;

pub(crate) fn line_ranges(text: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = 0;
    let push = |a: usize, b: usize, out: &mut Vec<(usize, usize)>| {
        let mut from = a;
        while b - from > LINE_MAX {
            let mut end = from + LINE_MAX;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            out.push((from, end));
            from = end;
        }
        out.push((from, b));
    };
    for (i, c) in text.char_indices() {
        if c == '\n' {
            push(start, i, &mut out);
            start = i + 1;
        }
    }
    if start < text.len() || out.is_empty() {
        push(start, text.len(), &mut out);
    }
    out
}

#[cfg(test)]
mod tests;
