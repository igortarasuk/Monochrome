pub(crate) mod detail;
pub(crate) mod doc;
pub(crate) mod draft;
pub(crate) mod hours;
#[cfg(test)]
pub(crate) mod tests;

use std::sync::Arc;

use mono_agents::linear::flow::PLAN_KEY;
use mono_agents::linear::sprint::Which;
use mono_core::domain::RepoId;
use mono_core::events::WeekPlan;
use mono_core::rules::plan_draft::{
    CONSULTATION_HOURS, Check, Item, consultation_item, sync_items,
};
use mono_core::rules::planning::{agent_prompt, clean_note, parse_log, parse_plan, session_title};
use mono_core::rules::sprint::{SprintIssue, StateKind, add_days, is_done, parse_date};
use mono_core::settings::{Checkout, LinearSettings, Setting};
use mono_core::store::planning::EntryId;
use time::Date;

use self::detail::{
    Body, DetailDoc, Drafts, Failed, Handoff, Op, ProjectChoice, ReplyTo, TimeOp, can_close,
    can_take,
};
use self::doc::SprintDoc;
use self::draft::{Draft, Edit, verdict};
use self::hours::{Figures, HoursDoc};
use crate::views::board::jobs::NO_STORE;
use crate::views::repo::model::Gen;

pub(crate) const TARGET_ID: &str = "calendar-target";

pub(crate) const CLOSING_ID: &str = "calendar-closing";

pub(crate) const COMMENT_ID: &str = "calendar-comment";

pub(crate) const NO_COMMENT: &str = "A closure comment is required";

pub(crate) const PAST_CYCLE: &str = "past cycle";

pub(crate) const STALE: &str = "the calendar changed underneath, look again";

pub(crate) const NO_DONE: &str = "This team has no Done state";

pub(crate) const LAST_LABEL: &str = "Keep at least one label";

pub(crate) const BAD_DUE: &str = "A due date is YYYY-MM-DD";

pub(crate) const TICK: std::time::Duration = std::time::Duration::from_secs(1);
const BACK_SECS: u16 = 10;

pub(crate) const LANDED: &str = "change made, reloading the cycle";

const TAKE_DUE_DAYS: i64 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum CalendarAction {
    PlanWeek,
    Refresh,
}

impl CalendarAction {
    pub(crate) const ALL: [CalendarAction; 2] = [CalendarAction::PlanWeek, CalendarAction::Refresh];

    pub(crate) fn title(self) -> &'static str {
        match self {
            CalendarAction::PlanWeek => "Plan week",
            CalendarAction::Refresh => "Refresh cycle",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Previous,
    Current,
    Next,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Notice {
    pub(crate) text: String,
    pub(crate) error: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Editor {
    Closing,
    Comment,
}

#[derive(Clone, Debug)]
pub(crate) enum Msg {
    Loaded {
        generation: u64,
        which: Which,
        result: Result<Arc<SprintDoc>, String>,
    },
    Action(CalendarAction),
    Visible(bool),
    Tick {
        seq: u64,
        now: time::OffsetDateTime,
    },
    Opened,
    NoStore,
    Step(Step),
    Select(String),
    Copy(String),
    UrlOpened(Result<(), String>),
    OpenInLinear,
    Link(String),
    DueEdited(String),
    DueSubmit,
    StatusPicked(String),
    TakeInWork,
    CloseOpen,
    ClosingEdited(String),
    CloseSubmit,
    CloseCancel,
    LabelAdd(String),
    LabelRemove(String),
    Mutated {
        generation: u64,
        issue: String,
        op: Op,
        result: Result<(), Failed>,
    },
    PlanEdited(String),
    PlanSave,
    PlanReset,
    LogDayEdited(String),
    Quick(f64),
    LogHoursEdited(String),
    LogNoteEdited(String),
    LogSubmit,
    EntryDelete(EntryId),
    HoursLoaded {
        ask: u64,
        result: Result<Arc<HoursDoc>, String>,
    },
    TimeWritten {
        issue: String,
        op: TimeOp,
        result: Result<(), String>,
    },
    DetailLoaded {
        issue: String,
        result: Result<Arc<DetailDoc>, String>,
    },
    ToggleDescription,
    CommentEdited(String),
    CommentSubmit,
    Reply(Option<ReplyTo>),
    ProjectPicked(RepoId),
    PlacePicked(Checkout),
    SendToAgent,
    Sent(Result<(), String>),
    TogglePlan,
    Offered(WeekPlan),
    OfferAnswer(bool),
    AddItem,
    AddSyncs,
    AddConsultations,
    Remove(String),
    Edit {
        key: String,
        edit: Edit,
    },
    Create,
    Created(Result<Vec<CreateRow>, String>),
    TargetOpen,
    TargetEdited(String),
    TargetSubmit,
    TargetSaved {
        generation: u64,
        hours: u16,
        result: Result<(), String>,
    },
    Dismiss,
    Escape,
    Deselect,
}

#[derive(Clone, Debug)]
pub(crate) enum Effect {
    Wait {
        seq: u64,
    },
    Fetch {
        generation: u64,
        which: Which,
    },
    LoadHours {
        ask: u64,
        doc: Arc<SprintDoc>,
    },
    FetchDetail {
        issue: String,
    },
    Mutate {
        generation: u64,
        issue: String,
        op: Op,
    },
    Time {
        issue: String,
        identifier: String,
        op: TimeOp,
    },
    OpenUrl(String),
    Copy(String),
    CreatePlan {
        doc: Arc<SprintDoc>,
        items: Vec<Item>,
        state_id: String,
    },
    SaveTarget {
        generation: u64,
        hours: u16,
    },
    Focus(&'static str),
    Clear(Editor),
    Handoff(Handoff),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CreateRow {
    pub(crate) key: String,
    pub(crate) title: String,
    pub(crate) identifier: Option<String>,
    pub(crate) url: Option<String>,
    pub(crate) skipped: bool,
    pub(crate) error: Option<String>,
}

impl CreateRow {
    pub(crate) fn line(&self) -> String {
        match (&self.identifier, &self.error) {
            (Some(id), _) => match &self.url {
                Some(url) => format!("{id}  {url}"),
                None => id.clone(),
            },
            (None, Some(e)) => format!("{}: {e}", self.title),
            (None, None) if self.skipped => format!("{}: already exists", self.title),
            (None, None) => format!("{}: not created", self.title),
        }
    }
}

#[derive(Debug)]
pub(crate) struct CalendarModel {
    latest: u64,
    pub(crate) doc: Gen<SprintDoc>,
    pub(crate) loading: bool,
    pub(crate) quiet: bool,
    visible: bool,
    back: bool,
    ticker: u64,
    pub(crate) clock: Option<time::OffsetDateTime>,
    pub(crate) shown: Which,
    asked: Which,
    pub(crate) hours: Gen<HoursDoc>,
    hours_ask: u64,
    pub(crate) selected: Option<String>,
    pub(crate) drafts: Drafts,
    pub(crate) body: Body,
    pub(crate) busy: Option<String>,
    pub(crate) time_busy: bool,
    pub(crate) sending: bool,
    pub(crate) projects: Vec<ProjectChoice>,
    pub(crate) project: Option<RepoId>,
    pub(crate) checkout: Checkout,
    pub(crate) plan_open: bool,
    pub(crate) draft: Draft,
    pub(crate) offer: Option<WeekPlan>,
    pub(crate) check: Option<Check>,
    pub(crate) creating: bool,
    pub(crate) results: Vec<CreateRow>,
    pub(crate) notice: Option<Notice>,
    failed_read: Option<u64>,
    pub(crate) target_box: Option<String>,
    target: Option<(u32, u64)>,
}

impl Default for CalendarModel {
    fn default() -> Self {
        Self {
            latest: 0,
            doc: Gen::default(),
            loading: false,
            quiet: false,
            visible: false,
            back: false,
            ticker: 0,
            clock: None,
            shown: Which::Active,
            asked: Which::Active,
            hours: Gen::default(),
            hours_ask: 0,
            selected: None,
            drafts: Drafts::default(),
            body: None,
            busy: None,
            time_busy: false,
            sending: false,
            projects: Vec::new(),
            project: None,
            checkout: Checkout::Worktree,
            plan_open: false,
            draft: Draft::default(),
            offer: None,
            check: None,
            creating: false,
            results: Vec::new(),
            notice: None,
            failed_read: None,
            target_box: None,
            target: None,
        }
    }
}

impl CalendarModel {
    pub(crate) fn live(&self) -> Option<Arc<SprintDoc>> {
        self.doc.live(self.latest).cloned()
    }

    pub(crate) fn selected_issue(&self) -> Option<&SprintIssue> {
        let id = self.selected.as_deref()?;
        self.doc.get()?.issue(id)
    }

    pub(crate) fn figures(&self) -> Option<&Figures> {
        match self.hours.get() {
            Some(h) => Some(&h.figures),
            None => self.doc.get().map(|d| &d.figures),
        }
    }

    pub(crate) fn detail(&self) -> Option<&DetailDoc> {
        let (id, doc) = self.body.as_ref()?;
        (self.selected.as_deref() == Some(id.as_str())).then_some(&**doc)
    }

    pub(crate) fn target(&self) -> u32 {
        self.target
            .map(|(hours, _)| hours)
            .or_else(|| self.doc.get().map(|d| d.settings.target))
            .unwrap_or_else(|| u32::from(LinearSettings::default().week_target_hours))
    }

    pub(crate) fn available(&self, action: CalendarAction) -> bool {
        match action {
            CalendarAction::Refresh => !self.reading(),
            CalendarAction::PlanWeek => true,
        }
    }

    pub(crate) fn number(&self) -> Option<u32> {
        self.doc.get()?.cycle.as_ref().map(|c| c.number)
    }

    pub(crate) fn set_projects(&mut self, mut list: Vec<ProjectChoice>, current: Option<RepoId>) {
        list.sort_by_key(|p| p.name.to_lowercase());
        let has = |id: Option<RepoId>| id.filter(|i| list.iter().any(|p| p.id == *i));
        self.project = has(self.project)
            .or_else(|| has(current))
            .or_else(|| list.first().map(|p| p.id));
        self.projects = list;
    }

    fn say(&mut self, text: impl Into<String>, error: bool) {
        self.failed_read = None;
        self.notice = Some(Notice {
            text: text.into(),
            error,
        });
    }

    pub(crate) fn reading(&self) -> bool {
        self.loading && !self.quiet
    }

    pub(crate) fn age(&self) -> Option<time::Duration> {
        let read = self.doc.get()?.now;
        Some(self.clock.map_or(read, |c| c.max(read)) - read)
    }

    #[cfg(test)]
    pub(crate) fn ticking(&self) -> bool {
        self.visible
    }

    fn visible(&mut self, on: bool) -> Vec<Effect> {
        self.ticker += 1;
        self.visible = on;
        self.back = on;
        if on {
            vec![Effect::Wait { seq: self.ticker }]
        } else {
            Vec::new()
        }
    }

    fn tick(&mut self, seq: u64, now: time::OffsetDateTime) -> Vec<Effect> {
        if seq != self.ticker || !self.visible {
            return Vec::new();
        }
        self.clock = Some(now);
        let mut fx = vec![Effect::Wait { seq }];
        let every = self.doc.get().map_or(0, |d| d.refresh_secs);
        let limit = if self.back {
            every.min(BACK_SECS)
        } else {
            every
        };
        self.back = false;
        let idle = !self.loading
            && self.busy.is_none()
            && !self.time_busy
            && !self.sending
            && !self.creating;
        let due = self
            .age()
            .is_some_and(|a| a >= time::Duration::seconds(i64::from(limit)));
        if every > 0 && idle && due {
            fx.push(self.fetch(self.shown));
            self.quiet = true;
        }
        fx
    }

    fn fetch(&mut self, which: Which) -> Effect {
        self.asked = which;
        self.latest += 1;
        self.loading = true;
        self.quiet = false;
        Effect::Fetch {
            generation: self.latest,
            which,
        }
    }

    fn refresh(&mut self) -> Vec<Effect> {
        vec![self.fetch(self.shown)]
    }

    fn load_hours(&mut self) -> Vec<Effect> {
        let Some(doc) = self.doc.get() else {
            return Vec::new();
        };
        let doc = Arc::clone(doc);
        self.hours_ask += 1;
        vec![Effect::LoadHours {
            ask: self.hours_ask,
            doc,
        }]
    }

    pub(crate) fn ensure(&mut self) -> Vec<Effect> {
        if self.doc.get().is_some() || self.loading {
            Vec::new()
        } else {
            self.refresh()
        }
    }

    fn base_number(&self) -> Option<u32> {
        match self.asked {
            Which::Number(n) => Some(n),
            Which::Active if self.shown == Which::Active => self.number(),
            Which::Active => None,
        }
    }

    fn step(&mut self, step: Step) -> Vec<Effect> {
        let which = match (step, self.base_number()) {
            (Step::Current, _) => Which::Active,
            (Step::Previous, Some(n)) if n > 1 => Which::Number(n - 1),
            (Step::Next, Some(n)) => Which::Number(n + 1),
            _ => {
                self.say("no cycle to step from", true);
                return Vec::new();
            }
        };
        vec![self.fetch(which)]
    }

    fn first_label(&self) -> Option<String> {
        self.doc.get()?.labels.first().map(|l| l.id.clone())
    }

    fn recheck(&mut self) {
        self.check = self.doc.get().map(|d| verdict(d, &self.draft));
    }

    fn open_url(&mut self, url: &str) -> Vec<Effect> {
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            self.say("the issue has no web link", true);
            return Vec::new();
        }
        vec![Effect::OpenUrl(url.to_owned())]
    }

    fn select(&mut self, id: String) -> Vec<Effect> {
        if self.selected.as_deref() == Some(id.as_str()) {
            return Vec::new();
        }
        let Some(doc) = self.doc.get() else {
            return Vec::new();
        };
        self.drafts = Drafts::new(doc.today());
        self.selected = Some(id.clone());
        vec![
            Effect::FetchDetail { issue: id },
            Effect::Clear(Editor::Closing),
            Effect::Clear(Editor::Comment),
        ]
    }

    fn deselect(&mut self) {
        self.selected = None;
        self.drafts = Drafts::default();
        self.body = None;
    }

    fn close_panel(&mut self) -> Vec<Effect> {
        self.deselect();
        vec![
            Effect::Clear(Editor::Closing),
            Effect::Clear(Editor::Comment),
        ]
    }

    fn acting(&mut self) -> Option<(Arc<SprintDoc>, SprintIssue)> {
        if self.busy.is_some() {
            return None;
        }
        let id = self.selected.clone()?;
        let found = self
            .live()
            .and_then(|doc| doc.issue(&id).cloned().map(|i| (doc, i)));
        if found.is_none() {
            self.say(STALE, true);
        }
        found
    }

    fn mutate(&mut self, issue: &SprintIssue, op: Op) -> Vec<Effect> {
        self.busy = Some(issue.id.clone());
        self.drafts.error = None;
        vec![Effect::Mutate {
            generation: self.latest,
            issue: issue.id.clone(),
            op,
        }]
    }

    fn fail(&mut self, text: &str) -> Vec<Effect> {
        self.drafts.error = Some(text.to_owned());
        Vec::new()
    }

    fn due_submit(&mut self) -> Vec<Effect> {
        let Some((_, issue)) = self.acting() else {
            return Vec::new();
        };
        let Some(text) = self.drafts.due.clone() else {
            return Vec::new();
        };
        let text = text.trim();
        let due = if text.is_empty() {
            None
        } else {
            match parse_date(text) {
                Some(d) => Some(d),
                None => return self.fail(BAD_DUE),
            }
        };
        if due == issue.due {
            self.drafts.due = None;
            return Vec::new();
        }
        self.mutate(&issue, Op::Due { due })
    }

    fn status(&mut self, state_id: &str) -> Vec<Effect> {
        let Some((doc, issue)) = self.acting() else {
            return Vec::new();
        };
        let Some(state) = doc.states.iter().find(|s| s.id == state_id) else {
            return Vec::new();
        };
        if state.name == issue.state_name && state.kind == issue.state_type {
            return Vec::new();
        }
        if state.kind == StateKind::Completed {
            return self.close_open();
        }
        let op = Op::State {
            state_id: state.id.clone(),
        };
        self.mutate(&issue, op)
    }

    fn take(&mut self) -> Vec<Effect> {
        let Some((doc, issue)) = self.acting() else {
            return Vec::new();
        };
        if !can_take(&doc, &issue) {
            return Vec::new();
        }
        let Some(started) = doc.started_state().map(|s| s.id.clone()) else {
            return Vec::new();
        };
        let due = if issue.due.is_none() {
            add_days(doc.today(), TAKE_DUE_DAYS)
        } else {
            None
        };
        self.mutate(&issue, Op::TakeInWork { started, due })
    }

    fn close_open(&mut self) -> Vec<Effect> {
        let Some((doc, issue)) = self.acting() else {
            return Vec::new();
        };
        if doc.done_state().is_none() {
            return self.fail(NO_DONE);
        }
        if !can_close(&doc, &issue, &self.drafts) {
            return Vec::new();
        }
        self.drafts.closing = Some(String::new());
        vec![Effect::Clear(Editor::Closing), Effect::Focus(CLOSING_ID)]
    }

    fn close_submit(&mut self) -> Vec<Effect> {
        let Some(text) = self.drafts.closing.clone() else {
            return Vec::new();
        };
        let comment = text.trim().to_owned();
        if comment.is_empty() {
            return self.fail(NO_COMMENT);
        }
        let Some((doc, issue)) = self.acting() else {
            return Vec::new();
        };
        let Some(done) = doc.done_state().map(|s| s.id.clone()) else {
            return self.fail(NO_DONE);
        };
        let started = (issue.state_type != StateKind::Started)
            .then(|| doc.started_state().map(|s| s.id.clone()))
            .flatten();
        let op = Op::Close {
            started,
            done,
            comment,
            from: self.drafts.close_from,
        };
        self.mutate(&issue, op)
    }

    fn labels(&mut self, add: Option<&str>, remove: Option<&str>) -> Vec<Effect> {
        let Some((_, issue)) = self.acting() else {
            return Vec::new();
        };
        let mut ids: Vec<String> = issue
            .label_ids
            .iter()
            .filter(|l| Some(l.as_str()) != remove)
            .cloned()
            .collect();
        if let Some(a) = add.filter(|a| !ids.iter().any(|l| l == a)) {
            ids.push(a.to_owned());
        }
        if ids.is_empty() {
            return self.fail(LAST_LABEL);
        }
        if ids == issue.label_ids {
            return Vec::new();
        }
        self.mutate(&issue, Op::Labels { ids })
    }

    fn comment_submit(&mut self) -> Vec<Effect> {
        let body = self.drafts.comment.trim().to_owned();
        if body.is_empty() {
            return Vec::new();
        }
        let Some((_, issue)) = self.acting() else {
            return Vec::new();
        };
        let parent = self.drafts.reply_to.as_ref().map(|r| r.id.clone());
        self.mutate(&issue, Op::Comment { body, parent })
    }

    fn mutated(
        &mut self,
        generation: u64,
        issue: &str,
        op: &Op,
        result: Result<(), Failed>,
    ) -> Vec<Effect> {
        if self.busy.as_deref() == Some(issue) {
            self.busy = None;
        }
        let here = self.selected.as_deref() == Some(issue);
        let name = self
            .doc
            .get()
            .and_then(|d| d.issue(issue))
            .map_or_else(|| issue.to_owned(), |i| i.identifier.clone());
        if let Err(f) = result {
            let text = op.failure(&f);
            if here {
                if let Op::Close { from, .. } = op {
                    self.drafts.close_from = from + f.done;
                }
                self.drafts.error = Some(text);
            } else {
                self.say(format!("{name} not changed: {text}"), true);
            }
            return self.refresh();
        }
        let mut fx = Vec::new();
        if here {
            match op {
                Op::Due { .. } => self.drafts.due = None,
                Op::Close { comment, .. } => {
                    self.drafts.close_from = 0;
                    if self.drafts.closing.as_deref().map(str::trim) == Some(comment) {
                        self.drafts.closing = None;
                        fx.push(Effect::Clear(Editor::Closing));
                    }
                }
                Op::Comment { body, .. } if self.drafts.comment.trim() == body => {
                    self.drafts.comment.clear();
                    self.drafts.reply_to = None;
                    fx.push(Effect::Clear(Editor::Comment));
                }
                _ => {}
            }
            if matches!(op, Op::Comment { .. } | Op::Close { .. }) {
                fx.push(Effect::FetchDetail {
                    issue: issue.to_owned(),
                });
            }
        }
        if generation == self.latest {
            self.say(format!("{name} {}", op.done_words()), false);
        } else {
            self.say(format!("{name}: {LANDED}"), false);
        }
        fx.extend(self.refresh());
        fx
    }

    fn live_issue(&mut self) -> Option<SprintIssue> {
        let id = self.selected.clone()?;
        let found = self.live().and_then(|doc| doc.issue(&id).cloned());
        if found.is_none() {
            self.say(STALE, true);
        }
        found
    }

    fn time(&mut self, op: TimeOp) -> Vec<Effect> {
        if self.time_busy {
            return Vec::new();
        }
        let Some(issue) = self.live_issue() else {
            return Vec::new();
        };
        let (issue, identifier) = (issue.id, issue.identifier);
        self.time_busy = true;
        self.drafts.time_error = None;
        vec![Effect::Time {
            issue,
            identifier,
            op,
        }]
    }

    fn plan_save(&mut self) -> Vec<Effect> {
        match parse_plan(&self.drafts.plan) {
            Ok(hours) => self.time(TimeOp::Plan(hours)),
            Err(e) => {
                self.drafts.time_error = Some(e.to_owned());
                Vec::new()
            }
        }
    }

    fn log(&mut self, hours: Result<f64, &'static str>) -> Vec<Effect> {
        let hours = match hours {
            Ok(h) => h,
            Err(e) => {
                self.drafts.time_error = Some(e.to_owned());
                return Vec::new();
            }
        };
        let Some(day) = parse_date(self.drafts.log_day.trim()) else {
            self.drafts.time_error = Some(BAD_DUE.replace("due date", "day"));
            return Vec::new();
        };
        let note = clean_note(&self.drafts.log_note);
        self.time(TimeOp::Log { day, hours, note })
    }

    fn time_written(
        &mut self,
        issue: &str,
        op: &TimeOp,
        result: Result<(), String>,
    ) -> Vec<Effect> {
        self.time_busy = false;
        let here = self.selected.as_deref() == Some(issue);
        if let Err(e) = result {
            if here {
                self.drafts.time_error = Some(e);
            } else {
                self.say(format!("time not saved: {e}"), true);
            }
            return Vec::new();
        }
        if here {
            match op {
                TimeOp::Plan(h) if parse_plan(&self.drafts.plan) == Ok(*h) => {
                    self.drafts.plan.clear();
                }
                TimeOp::Log { hours, note, .. }
                    if clean_note(&self.drafts.log_note) == *note
                        && parse_log(&self.drafts.log_hours)
                            .is_ok_and(|h| (h - *hours).abs() < f64::EPSILON) =>
                {
                    self.drafts.log_hours.clear();
                    self.drafts.log_note.clear();
                }
                _ => {}
            }
        }
        self.load_hours()
    }

    fn send(&mut self) -> Vec<Effect> {
        if self.sending {
            return Vec::new();
        }
        let Some(repo) = self.project else {
            return self.fail("Choose a project first");
        };
        let Some(issue) = self.live_issue() else {
            return Vec::new();
        };
        let project = self
            .projects
            .iter()
            .find(|p| p.id == repo)
            .map(|p| p.name.clone())
            .unwrap_or_default();
        let description = self
            .detail()
            .and_then(|d| d.detail.description.clone())
            .or_else(|| issue.description.clone());
        let prompt = agent_prompt(
            &issue.identifier,
            &issue.title,
            &issue.url,
            description.as_deref(),
        );
        let title = session_title(&issue.identifier, &issue.title);
        self.sending = true;
        vec![Effect::Handoff(Handoff {
            repo,
            project,
            title,
            prompt,
            checkout: self.checkout,
        })]
    }

    fn add_item(&mut self) {
        let due = self.doc.get().and_then(|d| d.weekdays().first().copied());
        let labels = self.draft.seed_labels(self.first_label().as_deref());
        let key = self.draft.add(due);
        for id in labels {
            self.draft.edit(&key, Edit::ToggleLabel(id));
        }
    }

    fn add_presets(&mut self, syncs: bool) {
        let Some(doc) = self.doc.get().cloned() else {
            self.say("the cycle is not read yet", true);
            return;
        };
        let first = self.first_label();
        let days = doc.weekdays();
        let presets = if syncs {
            sync_items(&days, &[])
        } else {
            consultation_item(&days, CONSULTATION_HOURS, &[])
                .into_iter()
                .collect()
        };
        if presets.is_empty() {
            self.say("the cycle has no day for it", true);
        } else if self.draft.add_presets(presets, first.as_deref()) == 0 {
            self.say("those rows are in the draft already", false);
        }
    }

    fn create(&mut self) -> Vec<Effect> {
        if self.creating {
            return Vec::new();
        }
        let Some(doc) = self.live() else {
            self.say(STALE, true);
            return Vec::new();
        };
        if doc.cycle.is_none() {
            self.say("the team has no such cycle", true);
            return Vec::new();
        }
        if doc.is_past() {
            self.say(PAST_CYCLE, true);
            return Vec::new();
        }
        let check = verdict(&doc, &self.draft);
        let valid = check.valid;
        self.check = Some(check);
        if !valid {
            self.say("the draft has problems, fix them first", true);
            return Vec::new();
        }
        let Some(state) = doc.new_issue_state() else {
            self.say("the team has no state for new issues", true);
            return Vec::new();
        };
        let state_id = state.id.clone();
        let items = self.draft.effective();
        self.creating = true;
        self.results.clear();
        vec![Effect::CreatePlan {
            doc,
            items,
            state_id,
        }]
    }

    fn created(&mut self, result: Result<Vec<CreateRow>, String>) -> Vec<Effect> {
        self.creating = false;
        let rows = match result {
            Ok(rows) => rows,
            Err(e) => {
                self.say(format!("plan not created: {e}"), true);
                return Vec::new();
            }
        };
        let made = rows.iter().filter(|r| r.identifier.is_some()).count();
        let failed = rows.iter().filter(|r| r.error.is_some()).count();
        let done: Vec<String> = rows
            .iter()
            .filter(|r| r.error.is_none())
            .map(|r| r.key.clone())
            .collect();
        self.draft.drop_keys(&done);
        self.results = rows;
        self.say(format!("{made} created, {failed} failed"), failed > 0);
        self.recheck();
        if made > 0 { self.refresh() } else { Vec::new() }
    }

    fn loaded(
        &mut self,
        generation: u64,
        which: Which,
        result: Result<Arc<SprintDoc>, String>,
    ) -> Vec<Effect> {
        let current = generation == self.latest;
        if current {
            self.loading = false;
        }
        if self.target.is_some_and(|(_, at)| generation > at) {
            self.target = None;
        }
        match result {
            Ok(doc)
                if doc.cycle.is_none() && which != Which::Active && self.doc.get().is_some() =>
            {
                if current {
                    self.asked = self.shown;
                    self.say("the team has no such cycle", true);
                }
                Vec::new()
            }
            Ok(doc) => {
                let left = self.selected_issue().map(|i| i.identifier.clone());
                if !self.doc.offer_newer(generation, doc) {
                    return Vec::new();
                }
                self.shown = which;
                self.recheck();
                if self.failed_read.is_some_and(|g| g < generation) {
                    self.notice = None;
                    self.failed_read = None;
                }
                let gone = self
                    .selected
                    .as_deref()
                    .is_some_and(|id| self.doc.get().is_some_and(|d| d.issue(id).is_none()));
                if gone {
                    let name = left.unwrap_or_default();
                    self.deselect();
                    self.say(format!("{name} is no longer in this cycle"), false);
                }
                self.load_hours()
            }
            Err(e) if current => {
                self.say(format!("cycle not read: {e}"), true);
                self.failed_read = Some(generation);
                Vec::new()
            }
            Err(_) => Vec::new(),
        }
    }

    fn hours_loaded(&mut self, ask: u64, result: Result<Arc<HoursDoc>, String>) {
        match result {
            Ok(h) => {
                self.hours.offer_newer(ask, h);
            }
            Err(e) if ask == self.hours_ask => self.say(format!("hours not read: {e}"), true),
            Err(_) => {}
        }
    }

    fn detail_loaded(&mut self, issue: String, result: Result<Arc<DetailDoc>, String>) {
        if self.selected.as_deref() != Some(issue.as_str()) {
            return;
        }
        match result {
            Ok(d) => self.body = Some((issue, d)),
            Err(e) => self.drafts.error = Some(format!("comments not read: {e}")),
        }
    }

    fn target_open(&mut self) -> Vec<Effect> {
        self.target_box = Some(self.target().to_string());
        vec![Effect::Focus(TARGET_ID)]
    }

    fn target_submit(&mut self) -> Vec<Effect> {
        let Some(text) = self.target_box.clone() else {
            return Vec::new();
        };
        let parsed = Setting::LinearWeekTargetHours
            .parse(&text)
            .and_then(|p| p.text().parse::<u16>().map_err(mono_core::err::text));
        match parsed {
            Ok(hours) => vec![Effect::SaveTarget {
                generation: self.latest,
                hours,
            }],
            Err(e) => {
                self.say(format!("week target: {e}"), true);
                Vec::new()
            }
        }
    }

    fn target_saved(&mut self, generation: u64, hours: u16, result: Result<(), String>) {
        match result {
            Ok(()) => {
                self.target = Some((u32::from(hours), generation.max(self.latest)));
                self.target_box = None;
                self.say(format!("week target {hours} h"), false);
            }
            Err(e) => self.say(format!("week target not saved: {e}"), true),
        }
    }

    fn escape(&mut self) -> Vec<Effect> {
        if self.target_box.take().is_some() {
            return Vec::new();
        }
        if self.drafts.closing.take().is_some() {
            return vec![Effect::Clear(Editor::Closing)];
        }
        if self.drafts.reply_to.take().is_some() {
            return Vec::new();
        }
        if self.selected.is_some() {
            self.deselect();
            return Vec::new();
        }
        self.notice = None;
        Vec::new()
    }

    pub(crate) fn update(&mut self, msg: Msg) -> Vec<Effect> {
        match msg {
            Msg::Loaded {
                generation,
                which,
                result,
            } => self.loaded(generation, which, result),
            Msg::Action(CalendarAction::Refresh) => self.refresh(),
            Msg::Action(CalendarAction::PlanWeek) => {
                self.plan_open = true;
                self.ensure()
            }
            Msg::Opened => self.ensure(),
            Msg::Visible(on) => self.visible(on),
            Msg::Tick { seq, now } => self.tick(seq, now),
            Msg::NoStore => {
                self.say(NO_STORE, true);
                Vec::new()
            }
            Msg::Step(step) => self.step(step),
            Msg::Select(id) => self.select(id),
            Msg::Copy(text) => {
                self.say(format!("copied {text}"), false);
                vec![Effect::Copy(text)]
            }
            Msg::UrlOpened(r) => {
                if let Err(e) = r {
                    self.say(format!("link not opened: {e}"), true);
                }
                Vec::new()
            }
            Msg::OpenInLinear => match self.selected_issue().map(|i| i.url.clone()) {
                Some(url) => self.open_url(&url),
                None => Vec::new(),
            },
            Msg::Link(url) if url.is_empty() => Vec::new(),
            Msg::Link(url) => self.open_url(&url),
            other => self.panel(other),
        }
    }

    fn panel(&mut self, msg: Msg) -> Vec<Effect> {
        match msg {
            Msg::DueEdited(t) => {
                self.drafts.due = Some(t);
                Vec::new()
            }
            Msg::DueSubmit => self.due_submit(),
            Msg::StatusPicked(id) => self.status(&id),
            Msg::TakeInWork => self.take(),
            Msg::CloseOpen => self.close_open(),
            Msg::ClosingEdited(t) => {
                if let Some(c) = &mut self.drafts.closing {
                    *c = t;
                }
                Vec::new()
            }
            Msg::CloseSubmit => self.close_submit(),
            Msg::CloseCancel => {
                self.drafts.closing = None;
                vec![Effect::Clear(Editor::Closing)]
            }
            Msg::LabelAdd(id) => self.labels(Some(&id), None),
            Msg::LabelRemove(id) => self.labels(None, Some(&id)),
            Msg::Mutated {
                generation,
                issue,
                op,
                result,
            } => self.mutated(generation, &issue, &op, result),
            other => self.time_panel(other),
        }
    }

    fn time_panel(&mut self, msg: Msg) -> Vec<Effect> {
        match msg {
            Msg::PlanEdited(t) => self.drafts.plan = t,
            Msg::PlanSave => return self.plan_save(),
            Msg::PlanReset => return self.time(TimeOp::Plan(None)),
            Msg::LogDayEdited(t) => self.drafts.log_day = t,
            Msg::Quick(h) => return self.log(Ok(h)),
            Msg::LogHoursEdited(t) => self.drafts.log_hours = t,
            Msg::LogNoteEdited(t) => self.drafts.log_note = t,
            Msg::LogSubmit => return self.log(parse_log(&self.drafts.log_hours)),
            Msg::EntryDelete(id) => return self.time(TimeOp::Delete(id)),
            Msg::HoursLoaded { ask, result } => self.hours_loaded(ask, result),
            Msg::TimeWritten { issue, op, result } => {
                return self.time_written(&issue, &op, result);
            }
            Msg::DetailLoaded { issue, result } => self.detail_loaded(issue, result),
            Msg::ToggleDescription => {
                self.drafts.full_description = !self.drafts.full_description;
            }
            Msg::CommentEdited(t) => self.drafts.comment = t,
            Msg::CommentSubmit => return self.comment_submit(),
            Msg::Reply(to) => {
                self.drafts.reply_to = to;
                return vec![Effect::Focus(COMMENT_ID)];
            }
            Msg::ProjectPicked(id) => self.project = Some(id),
            Msg::PlacePicked(c) => self.checkout = c,
            Msg::SendToAgent => return self.send(),
            Msg::Sent(r) => {
                self.sending = false;
                match r {
                    Ok(()) => self.checkout = Checkout::Worktree,
                    Err(e) => self.say(e, true),
                }
            }
            other => return self.plan_week(other),
        }
        Vec::new()
    }

    fn plan_week(&mut self, msg: Msg) -> Vec<Effect> {
        match msg {
            Msg::TogglePlan => self.plan_open = !self.plan_open,
            Msg::Offered(p) => return self.offered(p),
            Msg::OfferAnswer(yes) => return self.answer_offer(yes),
            Msg::AddItem => {
                self.add_item();
                self.recheck();
            }
            Msg::AddSyncs => {
                self.add_presets(true);
                self.recheck();
            }
            Msg::AddConsultations => {
                self.add_presets(false);
                self.recheck();
            }
            Msg::Remove(key) => {
                self.draft.remove(&key);
                self.recheck();
            }
            Msg::Edit { key, edit } => {
                self.draft.edit(&key, edit);
                self.recheck();
            }
            Msg::Create => return self.create(),
            Msg::Created(r) => return self.created(r),
            Msg::TargetOpen => return self.target_open(),
            Msg::TargetEdited(t) => {
                if self.target_box.is_some() {
                    self.target_box = Some(t);
                }
            }
            Msg::TargetSubmit => return self.target_submit(),
            Msg::TargetSaved {
                generation,
                hours,
                result,
            } => self.target_saved(generation, hours, result),
            Msg::Dismiss => self.notice = None,
            Msg::Escape => return self.escape(),
            Msg::Deselect => return self.close_panel(),
            _ => {}
        }
        Vec::new()
    }
}

impl CalendarModel {
    pub(crate) fn own_rows(&self) -> usize {
        self.draft
            .items
            .iter()
            .filter(|i| !i.key.starts_with(PLAN_KEY))
            .count()
    }

    fn offered(&mut self, p: WeekPlan) -> Vec<Effect> {
        self.plan_open = true;
        if self.own_rows() == 0 {
            return self.adopt(p);
        }
        self.offer = Some(p);
        Vec::new()
    }

    fn answer_offer(&mut self, yes: bool) -> Vec<Effect> {
        match self.offer.take() {
            Some(p) if yes => self.adopt(p),
            _ => Vec::new(),
        }
    }

    fn adopt(&mut self, p: WeekPlan) -> Vec<Effect> {
        let hours: u32 = p.items.iter().map(|i| i.estimate).sum();
        let n = p.items.len();
        self.offer = None;
        self.draft.items = p.items;
        self.say(format!("the planner sent {n} items, {hours} h"), false);
        self.recheck();
        if self.number() == Some(p.cycle) {
            Vec::new()
        } else {
            vec![self.fetch(Which::Number(p.cycle))]
        }
    }
}

pub(crate) fn done_off_due(doc: &SprintDoc, issue: &SprintIssue) -> Option<(Date, bool)> {
    let due = issue.due?;
    let day = doc.placed_day(issue)?;
    (is_done(issue) && day != due).then_some((due, day > due))
}
