use std::sync::Arc;

use mono_agents::linear::sprint::{Comment, IssueDetail, Label};
use mono_core::domain::RepoId;
use mono_core::rules::planning::Summary;
use mono_core::rules::sprint::{SprintIssue, StateKind, format_date, is_done};
use mono_core::settings::Checkout;
use mono_core::store::planning::EntryId;
use time::Date;

use super::doc::SprintDoc;
use crate::views::repo::model::MdDoc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Op {
    State {
        state_id: String,
    },
    Due {
        due: Option<Date>,
    },
    Labels {
        ids: Vec<String>,
    },
    TakeInWork {
        started: String,
        due: Option<Date>,
    },
    Close {
        started: Option<String>,
        done: String,
        comment: String,
        from: u8,
    },
    Comment {
        body: String,
        parent: Option<String>,
    },
}

impl Op {
    pub(crate) fn done_words(&self) -> &'static str {
        match self {
            Op::State { .. } => "moved",
            Op::Due { .. } => "due date set",
            Op::Labels { .. } => "labels set",
            Op::TakeInWork { .. } => "taken in work",
            Op::Close { .. } => "closed",
            Op::Comment { .. } => "commented",
        }
    }
}

impl Op {
    pub(crate) fn steps(&self) -> &'static [&'static str] {
        match self {
            Op::TakeInWork { .. } => &["moved to In Progress", "set the due date"],
            Op::Close { .. } => &["moved to In Progress", "posted the comment", "marked Done"],
            _ => &[],
        }
    }

    pub(crate) fn failure(&self, f: &Failed) -> String {
        let done = &self.steps()[..usize::from(f.done).min(self.steps().len())];
        if done.is_empty() {
            f.error.clone()
        } else {
            format!("{} (already done: {})", f.error, done.join(", "))
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Failed {
    pub(crate) done: u8,
    pub(crate) error: String,
}

impl Failed {
    pub(crate) fn at_once(error: impl Into<String>) -> Self {
        Self {
            done: 0,
            error: error.into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum TimeOp {
    Plan(Option<f64>),
    Log { day: Date, hours: f64, note: String },
    Delete(EntryId),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ProjectChoice {
    pub(crate) id: RepoId,
    pub(crate) name: String,
}

impl std::fmt::Display for ProjectChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.name)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Handoff {
    pub(crate) repo: RepoId,
    pub(crate) project: String,
    pub(crate) title: String,
    pub(crate) prompt: String,
    pub(crate) checkout: Checkout,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PlaceChoice(pub(crate) Checkout);

impl PlaceChoice {
    pub(crate) const ALL: [PlaceChoice; 2] = [
        PlaceChoice(Checkout::Worktree),
        PlaceChoice(Checkout::Current),
    ];
}

impl std::fmt::Display for PlaceChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(crate::views::repo::start::checkout_word(self.0))
    }
}

#[derive(Debug)]
pub(crate) struct DetailDoc {
    pub(crate) detail: IssueDetail,
    pub(crate) markdown: Option<MdDoc>,
    pub(crate) summary: Option<Summary>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReplyTo {
    pub(crate) id: String,
    pub(crate) author: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Drafts {
    pub(crate) due: Option<String>,
    pub(crate) closing: Option<String>,
    pub(crate) plan: String,
    pub(crate) log_day: String,
    pub(crate) log_hours: String,
    pub(crate) log_note: String,
    pub(crate) comment: String,
    pub(crate) reply_to: Option<ReplyTo>,
    pub(crate) full_description: bool,
    pub(crate) close_from: u8,
    pub(crate) error: Option<String>,
    pub(crate) time_error: Option<String>,
}

impl Drafts {
    pub(crate) fn new(today: Date) -> Self {
        Self {
            log_day: format_date(today),
            ..Self::default()
        }
    }
}

pub(crate) fn due_text(drafts: &Drafts, issue: &SprintIssue) -> String {
    drafts
        .due
        .clone()
        .unwrap_or_else(|| issue.due.map(format_date).unwrap_or_default())
}

pub(crate) fn can_take(doc: &SprintDoc, issue: &SprintIssue) -> bool {
    doc.started_state().is_some()
        && issue.state_type != StateKind::Started
        && issue.child_count == 0
}

pub(crate) fn can_close(doc: &SprintDoc, issue: &SprintIssue, drafts: &Drafts) -> bool {
    doc.done_state().is_some() && !is_done(issue) && drafts.closing.is_none()
}

pub(crate) fn closing_hint(issue: &SprintIssue) -> &'static str {
    if issue.state_type == StateKind::Started {
        "Posts the comment, then marks Done."
    } else {
        "Moves to In Progress, posts the comment, then marks Done."
    }
}

pub(crate) fn labels_to_add<'a>(doc: &'a SprintDoc, issue: &SprintIssue) -> Vec<&'a Label> {
    doc.labels
        .iter()
        .filter(|l| !issue.label_ids.contains(&l.id))
        .collect()
}

pub(crate) fn thread(comments: &[Comment]) -> Vec<(usize, &Comment)> {
    let known = |id: &str| comments.iter().any(|c| c.id == id);
    let mut out = Vec::new();
    for top in comments
        .iter()
        .filter(|c| c.parent_id.as_deref().is_none_or(|p| !known(p)))
    {
        out.push((0, top));
        for reply in comments
            .iter()
            .filter(|c| c.parent_id.as_deref() == Some(top.id.as_str()))
        {
            out.push((1, reply));
        }
    }
    out
}

pub(crate) type Body = Option<(String, Arc<DetailDoc>)>;
